use crate::{
    GameData, NifMaterial,
    actor::{
        LiveBone, LiveSkeleton, PartUse, PreparedSkeleton, SpawnedActor, attach_held_nodes,
        prepare_part_into, spawn_actor, spawn_parts,
    },
    anim_play::{self, AnimState, Clip, Playing},
    bone_overrides::{BoneOverridePlugin, BoneOverrideSystems, BoneOverrides},
    model::ModelSink,
    nif_spawn::TextureSource,
};
use bevy::{
    mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    prelude::*,
    transform::TransformPlugin,
};
use fnv_nif::{
    Header, NifFile, Schema,
    anim::{Channel, Key, KeyKind, Keys, TransformTrack},
    header::{BsHeader, Footer, RawString, V20_2_0_7},
    scene::Decoded,
};
use std::{path::Path, sync::Arc, time::Duration};

const NONE: u32 = u32::MAX;
const ROTATION: [f32; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

fn words(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn block_u16(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn nif(blocks: &[(&str, Vec<u8>)], strings: &[&str]) -> Vec<u8> {
    let mut types: Vec<&str> = blocks.iter().map(|(kind, _)| *kind).collect();
    types.sort_unstable();
    types.dedup();
    let raw = |value: &str| RawString(value.as_bytes().to_vec());
    let header = Header {
        header_string: b"Gamebryo File Format, Version 20.2.0.7".to_vec(),
        version: V20_2_0_7,
        endian: 1,
        user_version: 11,
        num_blocks: blocks.len() as u32,
        bs: Some(BsHeader {
            bs_version: 34,
            author: vec![1, 0],
            unknown_int: None,
            process_script: Some(vec![1, 0]),
            export_script: vec![1, 0],
            max_filepath: None,
        }),
        block_types: types.iter().map(|kind| raw(kind)).collect(),
        block_type_index: blocks
            .iter()
            .map(|(kind, _)| types.binary_search(kind).unwrap() as u16)
            .collect(),
        block_sizes: Some(blocks.iter().map(|(_, data)| data.len() as u32).collect()),
        max_string_length: strings.iter().map(|s| s.len() as u32).max(),
        strings: Some(strings.iter().map(|value| raw(value)).collect()),
        groups: Vec::new(),
    };
    let mut bytes = Vec::new();
    header.write(&mut bytes);
    for (_, block) in blocks {
        bytes.extend_from_slice(block);
    }
    Footer { roots: vec![0] }.write(&mut bytes);
    bytes
}

fn object(name: u32, y: f32, scale: f32, rotation: &[f32; 9], extras: &[u32]) -> Vec<u8> {
    let mut block = Vec::new();
    words(&mut block, &[name, extras.len() as u32]);
    words(&mut block, extras);
    words(&mut block, &[NONE, 14]); // controller, flags
    floats(&mut block, &[0., y, 0.]);
    floats(&mut block, rotation);
    floats(&mut block, &[scale]);
    words(&mut block, &[0, NONE]); // properties, collision
    block
}

fn node(name: u32, y: f32, scale: f32, extras: &[u32], children: &[u32]) -> Vec<u8> {
    with_children(object(name, y, scale, &ROTATION, extras), children)
}

fn with_children(mut block: Vec<u8>, children: &[u32]) -> Vec<u8> {
    words(&mut block, &[children.len() as u32]);
    words(&mut block, children);
    words(&mut block, &[0]); // effects
    block
}

fn cape_geometry() -> Vec<u8> {
    let mut block = Vec::new();
    words(&mut block, &[0]); // group ID
    block.extend(4u16.to_le_bytes());
    block.extend([0, 0, 1]); // keep, compress, has vertices
    floats(
        &mut block,
        &[0., 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.],
    );
    block.extend(0u16.to_le_bytes()); // data flags
    block.push(0); // normals
    floats(&mut block, &[0.5, 0.5, 0., 1.]); // bounds
    block.push(0); // vertex colours
    block.extend(0u16.to_le_bytes()); // consistency
    words(&mut block, &[NONE]); // additional data
    for v in [2u16, 1, 4] {
        block.extend(v.to_le_bytes());
    } // triangles, strips, strip length
    block.push(1); // has points
    for v in [0u16, 1, 2, 3] {
        block.extend(v.to_le_bytes());
    }
    block
}

fn skin_data() -> Vec<u8> {
    let transform = |block: &mut Vec<u8>, y| {
        floats(block, &ROTATION);
        floats(block, &[0., y, 0., 1.]);
    };
    let mut block = Vec::new();
    transform(&mut block, 0.);
    words(&mut block, &[5]);
    block.push(1); // has weights
    // Skin order deliberately differs from hierarchy order. Cape2 is unweighted
    // but still parents Cape3. Each other joint owns one vertex of the strip.
    for (y, vertex) in [
        (-10., Some(3u16)),
        (0., Some(0)),
        (-6., Some(2)),
        (-1., Some(1)),
        (-3., None),
    ] {
        transform(&mut block, y);
        floats(&mut block, &[0., 0., 0., 1.]);
        block.extend(u16::from(vertex.is_some()).to_le_bytes());
        if let Some(v) = vertex {
            block.extend(v.to_le_bytes());
            floats(&mut block, &[1.]);
        }
    }
    block
}

fn cape_nif(duplicate_names: bool, cape3_scale: f32, cape3_rotation: &[f32; 9]) -> Vec<u8> {
    cape_nif_with(duplicate_names, cape3_scale, cape3_rotation, false)
}

/// A controller of its own (nif.xml NiTimeController, NiSingleInterpController): next
/// controller, flags 72 (Active, as the worn models' [observed: #6515]; bits 1-2 0:
/// loop), frequency 1, phase 0, start 0, `stop`, `target`, `interpolator`.
fn own_controller(stop: f32, target: u32, interpolator: u32) -> Vec<u8> {
    let mut block = Vec::new();
    words(&mut block, &[NONE]);
    block.extend(72u16.to_le_bytes());
    floats(&mut block, &[1., 0., 0., stop]);
    words(&mut block, &[target, interpolator]);
    block
}

/// NiFloatData: linear keys (KeyType 1) as `(time, value)`.
fn float_data(keys: &[(f32, f32)]) -> Vec<u8> {
    let mut block = Vec::new();
    words(&mut block, &[keys.len() as u32, 1]);
    for &(time, value) in keys {
        floats(&mut block, &[time, value]);
    }
    block
}

/// The cape, its shape listing a texturing property whose base texture scrolls along U
/// (`NiTextureTransformController`, TT_TRANSLATE_U, 0 to 1 over 2 s) and a material
/// property whose alpha falls from 1 to 0 over 1 s (`NiAlphaController`), both looping
/// controllers of their own, as on the worn models of #6515. Authored from nif.xml's
/// field lists (`schemas/nif`), no game file copied.
fn animated_cape_nif() -> Vec<u8> {
    cape_nif_with(false, 1., &ROTATION, true)
}

fn cape_nif_with(duplicate_names: bool, cape3_scale: f32, cape3_rotation: &[f32; 9], animated: bool) -> Vec<u8> {
    let mut shape = object(6, 0., 1., &ROTATION, &[]);
    if animated {
        // The two words `object` ends with: no properties, no collision object.
        shape.truncate(shape.len() - 8);
        words(&mut shape, &[2, 18, 19, NONE]);
    }
    words(&mut shape, &[7, 8, 0, NONE]); // data, skin, materials, active material
    shape.push(0); // material needs update
    let mut skin = Vec::new();
    words(&mut skin, &[9, NONE, 0, 5, 2, 1, 3, 5, 4]);
    let extra = |name, value| {
        let mut block = Vec::new();
        words(&mut block, &[name, value]);
        block
    };
    let (cape4_y, cape3_name, cape3_children, cape1_children): (f32, u32, &[u32], &[u32]) =
        if duplicate_names {
            (9., 5, &[], &[4, 2])
        } else {
            (4., 4, &[2], &[4])
        };
    let mut blocks = vec![
            ("NiNode", node(0, 0., 1., &[10, 11, 12, 13, 14], &[1, 6])),
            ("NiNode", node(1, 0., 1., &[], &[5])),
            ("NiNode", node(5, cape4_y, 1., &[], &[])), // Cape4 precedes its ancestors in the file
            (
                "NiNode",
                with_children(
                    object(cape3_name, 3., cape3_scale, cape3_rotation, &[]),
                    cape3_children,
                ),
            ),
            ("NiNode", node(3, 2., 1., &[], &[3])),
            ("NiNode", node(2, 1., 1., &[15, 16, 17], cape1_children)),
            ("NiTriStrips", shape),
            ("NiTriStripsData", cape_geometry()),
            ("NiSkinInstance", skin),
            ("NiSkinData", skin_data()),
            ("NiFloatExtraData", extra(7, 0.75f32.to_bits())),
            ("NiFloatExtraData", extra(8, 0.125f32.to_bits())),
            ("NiFloatExtraData", extra(9, (-9.5f32).to_bits())),
            ("NiStringExtraData", extra(10, 11)),
            ("NiIntegerExtraData", extra(12, 4)),
            ("NiFloatExtraData", extra(8, 0.25f32.to_bits())),
            ("NiStringExtraData", extra(10, 13)),
            ("NiIntegerExtraData", extra(12, (-2i32) as u32)),
        ];
    if animated {
        // NiObjectNET (no name, no extras, its controller), then the property's own fields.
        let net = |controller: u32| {
            let mut block = Vec::new();
            words(&mut block, &[NONE, 0, controller]);
            block
        };
        // A base texture (TexDesc: source, map flags, no transform of its own), so the
        // shape is drawn rather than taken for a helper.
        let mut texturing = net(20);
        block_u16(&mut texturing, 0); // flags
        words(&mut texturing, &[1]); // texture count
        texturing.push(1);
        words(&mut texturing, &[26]);
        block_u16(&mut texturing, 0);
        texturing.push(0);
        texturing.extend([0; 4]); // no dark, detail, gloss or glow texture
        words(&mut texturing, &[0]); // shader textures
        // NiSourceTexture: external file `cape.dds` (string 14), no pixel data, format
        // preferences, static, direct render, no persistent render data.
        let mut source = net(NONE);
        source.push(1);
        words(&mut source, &[14, NONE, 0, 0, 0]);
        source.extend([1, 1, 0]);
        let mut material = net(21);
        floats(&mut material, &[0., 0., 0., 0., 0., 0., 10., 1., 1.]); // specular, emissive, glossiness, alpha, emissive multiplier
        let mut scroll = own_controller(2., 18, 22);
        scroll.push(0); // shader map
        words(&mut scroll, &[0, 0]); // base texture, TT_TRANSLATE_U
        let interpolator = |data: u32| {
            let mut block = Vec::new();
            floats(&mut block, &[f32::MAX]);
            words(&mut block, &[data]);
            block
        };
        blocks.extend([
            ("NiTexturingProperty", texturing),
            ("NiMaterialProperty", material),
            ("NiTextureTransformController", scroll),
            ("NiAlphaController", own_controller(1., 19, 23)),
            ("NiFloatInterpolator", interpolator(24)),
            ("NiFloatInterpolator", interpolator(25)),
            ("NiFloatData", float_data(&[(0., 0.), (2., 1.)])),
            ("NiFloatData", float_data(&[(0., 1.), (1., 0.)])),
            ("NiSourceTexture", source),
        ]);
    }
    nif(
        &blocks,
        &[
            "Cape Root",
            "Bip01 Spine2",
            "Cape1",
            "Cape2",
            "Cape3",
            "Cape4",
            "Cape Mesh",
            "stiffness",
            "damping",
            "gravity",
            "material",
            "cloth",
            "segments",
            "hem",
            "cape.dds",
        ],
    )
}

#[derive(Default)]
struct FixtureAssets {
    meshes: Assets<Mesh>,
    materials: Assets<NifMaterial>,
    binds: Assets<SkinnedMeshInverseBindposes>,
}

impl TextureSource for FixtureAssets {
    fn texture(&mut self, _: &str, _: bool) -> Option<Handle<Image>> {
        None
    }
    fn lacks_alpha(&self, _: &Handle<Image>) -> bool {
        true
    }
    fn alpha_is_mask(&self, _: &str) -> bool {
        false
    }
    fn alpha_is_opaque(&self, _: &str) -> bool {
        true
    }
    fn resolve(&self, path: &str) -> String {
        path.to_owned()
    }
    fn pbr_set(&mut self, _: &str) -> Option<crate::authored::PbrSet> {
        None
    }
    fn authored_on(&self) -> bool {
        false
    }
}

impl ModelSink for FixtureAssets {
    fn data(&self) -> &GameData {
        unreachable!("fixture decodes bytes in memory")
    }
    fn mesh(&mut self, mesh: Mesh) -> Handle<Mesh> {
        self.meshes.add(mesh)
    }
    fn material(&mut self, material: NifMaterial) -> Handle<NifMaterial> {
        self.materials.add(material)
    }
    fn bindposes(
        &mut self,
        binds: SkinnedMeshInverseBindposes,
    ) -> Handle<SkinnedMeshInverseBindposes> {
        self.binds.add(binds)
    }
    fn morph(&mut self, _: AssetId<Mesh>, _: Arc<crate::morph::ShapeMorph>) {
        unreachable!("fixture has no morphs")
    }
}

fn cape() -> (FixtureAssets, PartUse) {
    cape_with(false, 1., &ROTATION)
}

fn cape_with(
    duplicate_names: bool,
    cape3_scale: f32,
    cape3_rotation: &[f32; 9],
) -> (FixtureAssets, PartUse) {
    cape_from(cape_nif(duplicate_names, cape3_scale, cape3_rotation), &[])
}

/// The cape prepared from `bytes`, the textures it names (which the fixture does not
/// load) being `missing`.
fn cape_from(bytes: Vec<u8>, missing: &[&str]) -> (FixtureAssets, PartUse) {
    let schema =
        Schema::load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap();
    let file = NifFile::parse(&bytes, Some(&schema)).unwrap();
    let decoded = Decoded::new(&file, &bytes, &schema);
    for (block, value) in file.blocks.iter().zip(&decoded.blocks) {
        assert!(value.is_ok(), "{}: {value:?}", block.type_name);
    }
    let mut sink = FixtureAssets::default();
    let mut failures = Vec::new();
    let part = prepare_part_into(
        &mut sink,
        "cape.nif",
        Ok((file, bytes, decoded)),
        &mut failures,
    )
    .unwrap();
    let expected: Vec<String> = missing.iter().map(|t| format!("cape.nif: texture {t} not loaded")).collect();
    assert_eq!(failures, expected);
    assert_eq!(part.shapes.len(), 1);
    assert!(part.shapes[0].skin.is_some());
    assert_eq!(part.shapes[0].cpu.count_vertices(), 4);
    let (joints, weights) = crate::actor::skin_weights(&part.shapes[0].cpu).unwrap();
    assert_eq!(
        joints,
        &[[1, 0, 0, 0], [3, 0, 0, 0], [2, 0, 0, 0], [0, 0, 0, 0]]
    );
    assert_eq!(weights, &[[1., 0., 0., 0.]; 4]);
    let use_part = PartUse {
        layers: vec![Some(part.shapes[0].material.clone())],
        part: Arc::new(part),
        materials: Vec::new(),
        meshes: Vec::new(),
        hidden_shapes: Vec::new(),
        hidden_indices: Vec::new(),
        allow_partial_skin: false,
        by_ancestor: false,
        no_shadow: false,
    };
    (sink, use_part)
}

fn skeleton() -> PreparedSkeleton {
    PreparedSkeleton {
        names: ["Skeleton", "Bip01 Spine2", "Still Bone"]
            .map(|name| Some(name.to_owned()))
            .to_vec(),
        parents: vec![None, Some(0), Some(1)],
        locals: vec![
            Transform::IDENTITY,
            Transform::from_xyz(0., 2., 0.)
                .with_rotation(Quat::from_rotation_z(0.25))
                .with_scale(Vec3::splat(1.5)),
            Transform::from_xyz(0., 0., 2.)
                .with_rotation(Quat::from_rotation_x(0.5))
                .with_scale(Vec3::splat(0.5)),
        ],
        by_name: [
            ("Skeleton".into(), 0),
            ("Bip01 Spine2".into(), 1),
            ("Still Bone".into(), 2),
        ]
        .into(),
        ..default()
    }
}

fn draw(world: &mut World, skel: &PreparedSkeleton, parts: &[PartUse]) -> SpawnedActor {
    let parent = world.spawn(Transform::from_xyz(10., 0., 0.)).id();
    let actor = spawn_actor(
        &mut world.commands(),
        parent,
        Transform::from_xyz(3., 0., 0.),
        skel,
        parts,
    );
    world.flush();
    actor
}

#[test]
fn reads_typed_extra_data_at_root_and_named_nodes() {
    let (_, usage) = cape();
    let data = &usage.part.extra_data;
    assert_eq!(data.string_data(None, "material"), Some("cloth"));
    assert_eq!(
        data.string_data(Some("Cape Root"), "material"),
        Some("cloth")
    );
    assert_eq!(data.float_data(None, "stiffness"), Some(0.75));
    assert_eq!(data.float_data(None, "damping"), Some(0.125));
    assert_eq!(data.float_data(None, "gravity"), Some(-9.5));
    assert_eq!(data.int_data(None, "segments"), Some(4));
    assert_eq!(data.string_data(Some("Cape1"), "material"), Some("hem"));
    assert_eq!(data.float_data(Some("Cape1"), "damping"), Some(0.25));
    assert_eq!(data.int_data(Some("Cape1"), "segments"), Some(-2));
    assert_eq!(data.float_data(Some("Cape1"), "gravity"), None);
    assert_eq!(data.int_data(None, "missing"), None);
    assert_eq!(data.string_data(Some("missing"), "material"), None);
    assert_eq!(data.string_data(None, "segments"), None);
}

#[test]
fn cape_binds_in_skin_order_and_its_bones_follow_the_outfit_lifetime() {
    let (sink, usage) = cape();
    let mut world = World::new();
    let skel = skeleton();
    let mut actor = draw(&mut world, &skel, std::slice::from_ref(&usage));
    assert_eq!(actor.unbound, 0);
    assert_eq!(actor.nodes.len(), 3);
    let skeleton = world.get::<LiveSkeleton>(actor.root).unwrap();
    assert_eq!(
        skeleton.bone_names().collect::<Vec<_>>(),
        [
            "Skeleton",
            "Bip01 Spine2",
            "Still Bone",
            "Cape1",
            "Cape2",
            "Cape3",
            "Cape4"
        ]
    );
    let mut parent = (1, actor.nodes[1]);
    let mut cape_entities = Vec::new();
    for (index, name) in ["Cape1", "Cape2", "Cape3", "Cape4"].into_iter().enumerate() {
        let id = skeleton.bone(name).unwrap();
        let bone = skeleton.get(id).unwrap();
        assert_eq!(skeleton.parent(id), Some(parent.0));
        assert_eq!(
            world.get::<ChildOf>(bone.entity).unwrap().parent(),
            parent.1
        );
        assert_eq!(world.get::<Name>(bone.entity).unwrap().as_str(), name);
        assert_eq!(bone.bind, Transform::from_xyz(0., index as f32 + 1., 0.));
        assert_eq!(world.get::<Transform>(bone.entity), Some(&bone.bind));
        cape_entities.push(bone.entity);
        parent = (id, bone.entity);
    }
    assert_eq!(actor.drawn.len(), 2);
    for &shape in &actor.drawn {
        let skin = world.get::<SkinnedMesh>(shape).unwrap();
        assert_eq!(
            skin.joints,
            [
                cape_entities[3],
                actor.nodes[1],
                cape_entities[2],
                cape_entities[0],
                cape_entities[1]
            ]
        );
        let binds = sink.binds.get(&skin.inverse_bindposes).unwrap();
        let y: Vec<_> = binds.iter().map(|matrix| matrix.w_axis.y).collect();
        assert_eq!(y, [-10., 0., -6., -1., -3.]);
    }
    let stale_index = skeleton.bone("Cape4").unwrap();
    world.despawn(actor.drawn[0]);
    world.flush();
    assert!(world.get_entity(cape_entities[3]).is_ok());
    // Redress removes the last old mesh and attaches its replacement in the same
    // command batch, while keeping the skeleton used by the animation player.
    {
        let mut commands = world.commands();
        commands.entity(actor.drawn[1]).despawn();
        spawn_parts(&mut commands, &skel, &[usage], &mut actor);
    }
    world.flush();
    for entity in cape_entities {
        assert!(world.get_entity(entity).is_err());
    }
    let live = world.get::<LiveSkeleton>(actor.root).unwrap();
    let replacement = live.get(live.bone("Cape4").unwrap()).unwrap().entity;
    assert!(live.get(stale_index).is_none());
    world.despawn(actor.root);
    world.flush();
    assert!(world.get_entity(replacement).is_err());
}

/// #8910: a held model's nodes (the weapon's `##Slide`) join the skeleton after its own
/// bones, through an unnamed holder under the bone that holds it; they read, pose and
/// take overrides as any bone does, and leave with the holder.
#[test]
fn held_model_nodes_join_the_skeleton_and_leave_with_their_holder() {
    let mut app = App::new();
    app.add_plugins((TransformPlugin, BoneOverridePlugin));
    let skel = skeleton();
    let actor = draw(app.world_mut(), &skel, &[]);
    let hand = actor.nodes[2];
    let holder_place = Transform::from_xyz(0., 1., 0.).with_rotation(Quat::from_rotation_z(0.5));
    let slide_place = Transform::from_xyz(5., 0., 0.);
    let world = app.world_mut();
    let holder = world.spawn((holder_place, ChildOf(hand))).id();
    let slide = world.spawn((slide_place, ChildOf(holder), Name::new("##Slide"))).id();
    let shadow = world.spawn((Transform::IDENTITY, ChildOf(slide))).id();
    let bone = |name: Option<&str>, entity, bind| LiveBone {
        name: name.map(str::to_owned),
        entity,
        parent: None,
        bind,
    };
    attach_held_nodes(
        &mut world.commands(),
        actor.root,
        holder,
        vec![
            (hand, bone(None, holder, holder_place)),
            (holder, bone(Some("##Slide"), slide, slide_place)),
            // A name the skeleton already has: the skeleton's own bone wins.
            (slide, bone(Some("Bip01 Spine2"), shadow, Transform::IDENTITY)),
        ],
    );
    world.flush();
    let skeleton = world.get::<LiveSkeleton>(actor.root).unwrap();
    assert_eq!(
        skeleton.bone_names().collect::<Vec<_>>(),
        ["Skeleton", "Bip01 Spine2", "Still Bone", "##Slide", "Bip01 Spine2"],
        "the unnamed holder is not listed"
    );
    let index = skeleton.bone("##Slide").unwrap();
    assert_eq!(index, 4);
    assert_eq!(skeleton.parent(index), Some(3));
    assert_eq!(skeleton.get(3).unwrap().entity, holder);
    assert_eq!(skeleton.parent(3), Some(2));
    assert_eq!(skeleton.bone("Bip01 Spine2"), Some(1));
    assert_eq!(skeleton.generation(), 6);

    world
        .resource_mut::<BoneOverrides>()
        .track_actor(actor.root);
    app.update();
    let world = app.world();
    let overrides = world.resource::<BoneOverrides>();
    assert_eq!(overrides.local_transform(actor.root, index), Some(slide_place));
    let pose = overrides.world_transform(actor.root, index).unwrap();
    let global = world.get::<GlobalTransform>(slide).unwrap().compute_transform();
    assert!(pose.translation.abs_diff_eq(global.translation, 1e-4), "{pose:?} {global:?}");
    assert!(pose.rotation.abs_diff_eq(global.rotation, 1e-4));

    let overlay = Transform::from_xyz(7., 0., 0.);
    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .set_local_override("visual", 0, actor.root, index, overlay);
    app.update();
    let world = app.world();
    assert_eq!(world.get::<Transform>(slide), Some(&overlay));
    assert_eq!(
        world.resource::<BoneOverrides>().local_transform(actor.root, index),
        Some(slide_place),
        "the recorded base is the model's own place"
    );

    // A weapon swap despawns the holder: its nodes and their override go.
    app.world_mut().entity_mut(holder).despawn();
    app.update();
    let world = app.world();
    let skeleton = world.get::<LiveSkeleton>(actor.root).unwrap();
    assert_eq!(skeleton.bone("##Slide"), None);
    assert!(skeleton.get(index).is_none(), "its index is retired");
    assert_eq!(skeleton.bones().count(), 3);
    assert_eq!(skeleton.generation(), 6);
    assert_eq!(
        world.resource::<BoneOverrides>().local_transform(actor.root, index),
        None
    );
}

fn translation_clip() -> Clip {
    let key = |time, x| Key {
        time,
        value: [x, 2., 0.],
        forward: [0.; 3],
        backward: [0.; 3],
        tbc: [0.; 3],
    };
    let mut clip = Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
    clip.stop = 10.;
    clip.tracks.push((
        "Bip01 Spine2".into(),
        Arc::new(TransformTrack {
            translation: Channel::Keys(Keys {
                kind: KeyKind::Linear,
                keys: vec![key(0., 0.), key(10., 10.)],
            }),
            rotation: Channel::Static(None),
            euler: None,
            scale: Channel::Static(None),
            per_cycle: None,
        }),
    ));
    clip
}

#[test]
fn extra_bone_duplicate_names_keep_distinct_parent_blocks_and_inverse_binds() {
    let (sink, usage) = cape_with(true, 1., &ROTATION);
    let mut world = World::new();
    let actor = draw(&mut world, &skeleton(), &[usage]);
    let skin = world.get::<SkinnedMesh>(actor.drawn[0]).unwrap();
    let first = skin.joints[0];
    let second = skin.joints[2];
    assert_ne!(first, second);
    for entity in [first, second] {
        assert_eq!(world.get::<Name>(entity).unwrap().as_str(), "Cape4");
    }
    assert_eq!(
        world.get::<ChildOf>(first).unwrap().parent(),
        skin.joints[3]
    ); // Cape1
    assert_eq!(
        world.get::<ChildOf>(second).unwrap().parent(),
        skin.joints[4]
    ); // Cape2
    let skeleton = world.get::<LiveSkeleton>(actor.root).unwrap();
    let cape4: Vec<_> = skeleton
        .bones()
        .filter(|(_, joint)| joint.name.as_deref() == Some("Cape4"))
        .collect();
    assert_eq!(cape4.len(), 2);
    assert_eq!(cape4[0].1.entity, first);
    assert_eq!(cape4[1].1.entity, second);
    let binds = sink.binds.get(&skin.inverse_bindposes).unwrap();
    assert_eq!(binds[0].w_axis.y, -10.);
    assert_eq!(binds[2].w_axis.y, -6.);
}

#[test]
fn extra_bone_invalid_bind_scale_uses_the_unbound_skin_fallback() {
    for scale in [0., f32::NAN, f32::INFINITY] {
        assert_cape_falls_back(scale, &ROTATION);
    }
}

#[test]
fn extra_bone_invalid_bind_rotation_uses_the_unbound_skin_fallback() {
    let mut reflected = ROTATION;
    reflected[0] = -1.;
    let mut non_finite = ROTATION;
    non_finite[8] = f32::NAN;
    for rotation in [
        [0.; 9],
        [1., 1., 0., 0., 0., 0., 0., 0., 1.], // unit-length columns, singular basis
        reflected,
        non_finite,
    ] {
        assert_cape_falls_back(1., &rotation);
    }
}

fn assert_cape_falls_back(scale: f32, rotation: &[f32; 9]) {
    let (sink, usage) = cape_with(false, scale, rotation);
    let mut world = World::new();
    world.insert_resource(sink.binds);
    let actor = draw(&mut world, &skeleton(), &[usage]);
    assert_eq!(actor.unbound, 1, "scale={scale}, rotation={rotation:?}");
    let live = world.get::<LiveSkeleton>(actor.root).unwrap();
    assert_eq!(live.bone("Cape3"), None);
    assert_eq!(live.bone("Cape4"), None);
    assert_eq!(live.bones().count(), actor.nodes.len());
    let skin = world.get::<SkinnedMesh>(actor.drawn[0]).unwrap();
    assert_eq!(skin.joints, [actor.drawn[0]; 5]);
}

#[test]
fn bone_override_records_post_update_writes_after_gameplay_reads_the_base() {
    #[derive(Resource, Default)]
    struct Published(Vec<Transform>);
    let mut app = App::new();
    app.add_plugins((TransformPlugin, BoneOverridePlugin))
        .init_resource::<Published>();
    let skel = skeleton();
    let actor = draw(app.world_mut(), &skel, &[]);
    let spine = actor.nodes[1];
    let base = skel.locals[1];
    let overlay = Transform::from_xyz(20., 3., 4.).with_scale(Vec3::splat(3.));
    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .set_local_override("visual", 0, actor.root, 1, overlay);
    app.add_systems(
        PostUpdate,
        (
            move |mut transforms: Query<&mut Transform>| {
                transforms.get_mut(spine).unwrap().translation.x += 1.;
            },
            move |transforms: Query<&Transform>, mut published: ResMut<Published>| {
                published.0.push(*transforms.get(spine).unwrap());
            },
        )
            .chain()
            .in_set(BoneOverrideSystems::BeforeRecord),
    );

    for frame in 1..=2 {
        app.update();
        let frame_base = Transform::from_xyz(frame as f32, 2., 0.)
            .with_rotation(base.rotation)
            .with_scale(base.scale);
        let world = app.world();
        let published = &world.resource::<Published>().0;
        assert_eq!(published.len(), frame);
        assert_eq!(published[frame - 1], frame_base);
        assert_eq!(
            world
                .resource::<BoneOverrides>()
                .local_transform(actor.root, 1),
            Some(frame_base)
        );
        assert_eq!(world.get::<Transform>(spine), Some(&overlay));
        assert_eq!(
            world.get::<GlobalTransform>(spine).unwrap().translation(),
            overlay.translation + 13. * Vec3::X
        );
    }
}

#[test]
fn bone_override_rejects_invalid_channels_and_normalizes_finite_rotations() {
    let mut app = App::new();
    app.add_plugins(BoneOverridePlugin);
    let actor = draw(app.world_mut(), &skeleton(), &[]);
    let valid =
        Transform::from_xyz(3., 2., 1.).with_rotation(Quat::from_xyzw(0., 0., f32::MAX, f32::MAX));
    let expected = Transform {
        rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        ..valid
    };
    {
        let mut overrides = app.world_mut().resource_mut::<BoneOverrides>();
        overrides.set_local_override("valid", 0, actor.root, 1, valid);
        for (invalid, transform) in [
            ("nan_translation", Transform::from_xyz(f32::NAN, 0., 0.)),
            (
                "infinite_scale",
                Transform::from_scale(Vec3::splat(f32::INFINITY)),
            ),
            (
                "nan_quaternion",
                Transform::from_rotation(Quat::from_xyzw(f32::NAN, 0., 0., 1.)),
            ),
            (
                "infinite_quaternion",
                Transform::from_rotation(Quat::from_xyzw(f32::INFINITY, 0., 0., 1.)),
            ),
            (
                "zero_quaternion",
                Transform::from_rotation(Quat::from_xyzw(0., 0., 0., 0.)),
            ),
            (
                "tiny_quaternion",
                Transform::from_rotation(Quat::from_xyzw(1e-7, 0., 0., 0.)),
            ),
        ] {
            overrides.set_local_override(invalid, 1, actor.root, 1, transform);
            overrides.set_local_override("valid", 1, actor.root, 1, transform);
        }
    }
    app.update();
    let actual = app.world().get::<Transform>(actor.nodes[1]).unwrap();
    assert_eq!(actual.translation, expected.translation);
    assert_eq!(actual.scale, expected.scale);
    assert!(actual.rotation.is_normalized());
    assert!(actual.rotation.abs_diff_eq(expected.rotation, 1e-6));
    assert_eq!(
        app.world()
            .resource::<BoneOverrides>()
            .conflicts(actor.root, 1)
            .count(),
        0
    );
}

#[test]
fn bone_override_world_pose_rejects_singular_or_non_finite_ancestors() {
    let mut app = App::new();
    app.add_plugins(BoneOverridePlugin);
    let skel = skeleton();
    let actor = draw(app.world_mut(), &skel, &[]);
    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .track_actor(actor.root);
    app.update();
    assert!(
        app.world()
            .resource::<BoneOverrides>()
            .world_transform(actor.root, 2)
            .is_some()
    );

    let anchor = app.world().get::<ChildOf>(actor.root).unwrap().parent();
    for (ancestor, scale) in [
        (actor.nodes[1], Vec3::new(0., 1., 1.)),
        (anchor, Vec3::new(1., 0., 1.)),
        (anchor, Vec3::new(1., f32::INFINITY, 1.)),
        (anchor, Vec3::splat(f32::MAX)),
    ] {
        let mut local = app.world_mut().get_mut::<Transform>(ancestor).unwrap();
        let original = local.scale;
        local.scale = scale;
        app.update();
        let poses = app.world().resource::<BoneOverrides>();
        assert_eq!(poses.world_transform(actor.root, 2), None);
        assert_eq!(poses.local_transform(actor.root, 2), Some(skel.locals[2]));
        app.world_mut()
            .get_mut::<Transform>(ancestor)
            .unwrap()
            .scale = original;
    }
}

#[test]
fn bone_override_preserves_animation_bind_and_world_poses_across_frames_and_clears() {
    let (_, usage) = cape();
    let mut app = App::new();
    app.add_plugins((TransformPlugin, BoneOverridePlugin))
        .init_resource::<Time>()
        .init_resource::<AnimState>()
        .add_systems(Update, anim_play::advance);
    let skel = skeleton();
    let actor = draw(app.world_mut(), &skel, &[usage]);
    let root = actor.root;
    let spine = actor.nodes[1];
    let still = actor.nodes[2];
    let live = app.world().get::<LiveSkeleton>(root).unwrap();
    let tip_index = live.bone("Cape4").unwrap();
    let tip = live.get(tip_index).unwrap();
    let (tip_entity, tip_bind) = (tip.entity, tip.bind);
    app.world_mut().resource_mut::<AnimState>().playing =
        Some(Playing::new("cape fixture", &translation_clip(), |_| {
            Some(spine)
        }));
    let early = Transform::from_xyz(100., 3., 4.)
        .with_rotation(Quat::from_rotation_y(1.))
        .with_scale(Vec3::new(2., 3., 4.));
    let late = Transform::from_xyz(200., 4., 5.)
        .with_rotation(Quat::from_rotation_x(1.5))
        .with_scale(Vec3::new(5., 4., 3.));
    {
        let mut bones = app.world_mut().resource_mut::<BoneOverrides>();
        // Queue the later mod first to distinguish load order from call order.
        bones.set_local_override("late", 9, root, 1, late);
        bones.set_local_override("early", 3, root, 1, early);
        bones.set_local_override("early", 3, root, 2, early);
        bones.set_local_override("late", 9, root, tip_index, late);
    }
    let spine_bind = skel.locals[1];
    let base_spine = move |x| Transform {
        translation: Vec3::new(x, 2., 0.),
        ..spine_bind
    };
    let base_still = skel.locals[2];
    let step = |app: &mut App| {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(1));
        app.update();
    };
    app.add_systems(
        PostUpdate,
        (move |poses: Res<BoneOverrides>, time: Res<Time>| {
            if let Some(pose) = poses.local_transform(root, 1) {
                assert_eq!(pose, base_spine(time.elapsed_secs()));
            }
        })
        .in_set(BoneOverrideSystems::Visual),
    );
    for frame in 1..=2 {
        step(&mut app);
        let world = app.world();
        let poses = world.resource::<BoneOverrides>();
        assert_eq!(
            poses.local_transform(root, 1),
            Some(base_spine(frame as f32))
        );
        assert_eq!(poses.local_transform(root, 2), Some(base_still));
        assert_eq!(poses.local_transform(root, tip_index), Some(tip_bind));
        assert_eq!(
            poses.conflicts(root, 1).collect::<Vec<_>>(),
            [("early", "late")]
        );
        assert_eq!(world.get::<Transform>(spine), Some(&late));
        assert_eq!(world.get::<Transform>(still), Some(&early));
        assert_eq!(world.get::<Transform>(tip_entity), Some(&late));
        assert_eq!(
            world.get::<GlobalTransform>(spine).unwrap().translation(),
            late.translation + 13. * Vec3::X
        );
        let tip_world = poses.world_transform(root, tip_index).unwrap();
        let expected = Transform::from_xyz(13., 0., 0.)
            * base_spine(frame as f32)
            * Transform::from_xyz(0., 10., 0.);
        assert!(
            tip_world
                .to_matrix()
                .abs_diff_eq(expected.to_matrix(), 0.00001)
        );
    }

    {
        let mut poses = app.world_mut().resource_mut::<BoneOverrides>();
        poses.clear_override("late", root, 1);
        poses.clear_override("late", root, tip_index);
    }
    step(&mut app);
    assert_eq!(app.world().get::<Transform>(spine), Some(&early));
    assert_eq!(app.world().get::<Transform>(tip_entity), Some(&tip_bind));
    {
        let mut poses = app.world_mut().resource_mut::<BoneOverrides>();
        poses.set_local_override("late", 9, root, tip_index, late);
        poses.clear_mod("early");
    }
    step(&mut app);
    assert_eq!(app.world().get::<Transform>(spine), Some(&base_spine(4.)));
    assert_eq!(app.world().get::<Transform>(still), Some(&base_still));
    assert_eq!(app.world().get::<Transform>(tip_entity), Some(&late));
    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .clear_actor(root);
    step(&mut app);
    assert_eq!(app.world().get::<Transform>(tip_entity), Some(&tip_bind));
    assert_eq!(
        app.world()
            .resource::<BoneOverrides>()
            .local_transform(root, tip_index),
        None
    );

    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .set_local_override("late", 9, root, tip_index, late);
    step(&mut app);
    assert_eq!(app.world().get::<Transform>(tip_entity), Some(&late));
    app.world_mut().despawn(root);
    step(&mut app);
    assert_eq!(
        app.world()
            .resource::<BoneOverrides>()
            .local_transform(root, tip_index),
        None
    );
}

/// #6515: a skinned worn part's controllers of their own (a texture transform on its
/// texturing property, an alpha controller on its material) are kept when the part is
/// prepared, and every drawn shape they name carries them, their values moving as the
/// clock advances, each on its own looping cycle.
#[test]
fn skinned_part_carries_its_own_texture_transform_and_alpha_tracks() {
    use crate::actor::OwnMaterialTracks;
    use crate::anim_play::MaterialTarget;

    let (_assets, part) = cape_from(animated_cape_nif(), &["cape.dds"]);
    assert!(part.part.shapes[0].skin.is_some(), "the fixture's shape is skinned");
    assert!(!part.part.plays_itself, "a skinned part is not drawn as a model of its own");
    let mut targets: Vec<MaterialTarget> = part.part.own_materials.iter().map(|t| t.target).collect();
    targets.sort_by_key(|t| format!("{t:?}"));
    assert_eq!(targets, [MaterialTarget::Alpha, MaterialTarget::UvOffset(0)]);
    assert!(part.part.own_materials.iter().all(|t| t.shape == "Cape Mesh" && t.cycle.is_some()));

    let mut world = World::new();
    let actor = draw(&mut world, &skeleton(), &[part]);
    // The shape and its second layer (`cape_with`), each with the tracks.
    let carriers: Vec<Entity> = actor.drawn.iter().copied().filter(|&e| world.get::<OwnMaterialTracks>(e).is_some()).collect();
    assert_eq!(carriers.len(), 2);

    let at = |world: &mut World, e: Entity, clock: f32| {
        world.get_mut::<OwnMaterialTracks>(e).unwrap().clock = clock;
        let own = world.get::<OwnMaterialTracks>(e).unwrap();
        let mut values = Vec::new();
        own.values(&mut values);
        let of = |target| values.iter().find(|v| v.1 == target).map(|v| v.2[0]).unwrap();
        (of(MaterialTarget::UvOffset(0)), of(MaterialTarget::Alpha))
    };
    let e = carriers[0];
    let (u0, a0) = at(&mut world, e, 0.0);
    let (u1, a1) = at(&mut world, e, 0.5);
    let (u2, a2) = at(&mut world, e, 1.5);
    assert!(u0.abs() < 1e-5 && (a0 - 1.0).abs() < 1e-5, "{u0} {a0}");
    assert!((u1 - 0.25).abs() < 1e-5 && (a1 - 0.5).abs() < 1e-5, "{u1} {a1}");
    // U runs on over its 2 s cycle; alpha has looped its 1 s one.
    assert!((u2 - 0.75).abs() < 1e-5 && (a2 - 0.5).abs() < 1e-5, "{u2} {a2}");
}

/// A part whose file has no controllers of its own carries none (#6515).
#[test]
fn part_without_own_controllers_carries_no_tracks() {
    let (_assets, part) = cape();
    assert!(part.part.own_materials.is_empty());
    let mut world = World::new();
    let actor = draw(&mut world, &skeleton(), &[part]);
    assert!(actor.drawn.iter().all(|&e| world.get::<crate::actor::OwnMaterialTracks>(e).is_none()));
}
