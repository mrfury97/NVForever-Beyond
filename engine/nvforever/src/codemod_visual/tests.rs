use super::*;
use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy, transform::TransformPlugin};
use fnv_game::nif_blocks::{ModelView, SceneEdit};
use nvf_assets::{
    actor::{ActorCtx, ActorParts, PreparedSkeleton, spawn_actor},
    model::ModelCtx,
};
use nvf_play::hitvol::ActorParts as HitParts;
use nvf_play::{codemods::Launch, control::Pov, script::fixtures};

const CAPE_COMPONENT: &[u8] =
    include_bytes!("../../../../examples/codemods/cape/test-component.wasm");
const CAPE_MANIFEST: &str = include_str!("../../../../examples/codemods/cape/codemod.toml");
const ANCHOR: &str = "Bip01 Spine2";

/// Builds the synthetic cape NIF bytes (mirroring `examples/codemods/cape/make_fixture.py`).
fn cape_nif() -> Vec<u8> {
    const NONE: u32 = 0xFFFF_FFFF;
    const IDENTITY: [f32; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
    const HANG: [f32; 3] = [0., -5., -15.];
    const STRINGS: [&str; 13] = [
        "Cape root",
        "Bip01 Spine2",
        "Cape1",
        "Cape2",
        "Cape3",
        "Cape4",
        "Cape mesh",
        "stiffness",
        "damping",
        "gravity",
        "material",
        "cloth",
        "segments",
    ];

    fn u32s(out: &mut Vec<u8>, values: &[u32]) {
        for &v in values {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn u16s(out: &mut Vec<u8>, values: &[u16]) {
        for &v in values {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn f32s(out: &mut Vec<u8>, values: &[f32]) {
        for &v in values {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn text(out: &mut Vec<u8>, value: &str) {
        u32s(out, &[value.len() as u32]);
        out.extend_from_slice(value.as_bytes());
    }
    fn av_object(name: u32, position: [f32; 3], extras: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        u32s(&mut out, &[name, extras.len() as u32]);
        u32s(&mut out, extras);
        u32s(&mut out, &[NONE, 14]);
        f32s(&mut out, &position);
        f32s(&mut out, &IDENTITY);
        f32s(&mut out, &[1.0]);
        u32s(&mut out, &[0, NONE]);
        out
    }
    fn node(name: u32, children: &[u32], position: [f32; 3], extras: &[u32]) -> Vec<u8> {
        let mut out = av_object(name, position, extras);
        u32s(&mut out, &[children.len() as u32]);
        u32s(&mut out, children);
        u32s(&mut out, &[0]);
        out
    }
    fn geometry() -> Vec<u8> {
        let mut vertices = Vec::with_capacity(10);
        for row in 0..5 {
            for x in [-14.0_f32, 14.0] {
                vertices.push([x, row as f32 * HANG[1], row as f32 * HANG[2]]);
            }
        }
        let n = vertices.len() as u16;
        let mut out = Vec::new();
        u32s(&mut out, &[0]);
        u16s(&mut out, &[n]);
        out.extend_from_slice(&[0, 0, 1]);
        for point in &vertices {
            f32s(&mut out, point);
        }
        u16s(&mut out, &[0]);
        out.push(1);
        for _ in 0..vertices.len() {
            f32s(&mut out, &[0.0, -1.0, 0.0]);
        }
        f32s(&mut out, &[0.0, -10.0, -30.0, 40.0]);
        out.push(1);
        for _ in 0..vertices.len() {
            f32s(&mut out, &[0.28, 0.07, 0.55, 1.0]);
        }
        u16s(&mut out, &[0]);
        u32s(&mut out, &[NONE]);
        u16s(&mut out, &[n - 2, 1, n]);
        out.push(1);
        for idx in 0..n {
            u16s(&mut out, &[idx]);
        }
        out
    }
    fn skin_data() -> Vec<u8> {
        fn push_transform(out: &mut Vec<u8>, row: i32) {
            f32s(out, &IDENTITY);
            f32s(
                out,
                &[
                    row as f32 * HANG[0],
                    row as f32 * HANG[1],
                    row as f32 * HANG[2],
                ],
            );
            f32s(out, &[1.0]);
        }
        let mut out = Vec::new();
        push_transform(&mut out, 0);
        u32s(&mut out, &[5]);
        out.push(1);
        for row in 0..5_i32 {
            push_transform(&mut out, -row);
            f32s(&mut out, &[0.0, 0.0, 0.0, 15.0]);
            u16s(&mut out, &[2, (row * 2) as u16]);
            f32s(&mut out, &[1.0]);
            u16s(&mut out, &[(row * 2 + 1) as u16]);
            f32s(&mut out, &[1.0]);
        }
        out
    }
    fn float_extra(name: u32, value: f32) -> Vec<u8> {
        let mut out = Vec::new();
        u32s(&mut out, &[name]);
        f32s(&mut out, &[value]);
        out
    }
    fn u32_extra(a: u32, b: u32) -> Vec<u8> {
        let mut out = Vec::new();
        u32s(&mut out, &[a, b]);
        out
    }

    let mut tri_strips = av_object(6, [0.0; 3], &[]);
    u32s(&mut tri_strips, &[7, 8, 0, NONE]);
    tri_strips.push(0);
    let mut skin_inst = Vec::new();
    u32s(&mut skin_inst, &[9, NONE, 0, 5, 1, 2, 3, 4, 5]);

    let mut blocks: Vec<(&str, Vec<u8>)> = vec![
        ("NiNode", node(0, &[1, 6], [0.0; 3], &[10, 11, 12, 13, 14])),
        ("NiNode", node(1, &[2], [0.0; 3], &[])),
    ];
    for i in 2..6_u32 {
        let children: &[u32] = if i < 5 { &[i + 1] } else { &[] };
        blocks.push(("NiNode", node(i, children, HANG, &[])));
    }
    blocks.extend([
        ("NiTriStrips", tri_strips),
        ("NiTriStripsData", geometry()),
        ("NiSkinInstance", skin_inst),
        ("NiSkinData", skin_data()),
        ("NiFloatExtraData", float_extra(7, 0.75)),
        ("NiFloatExtraData", float_extra(8, 0.125)),
        ("NiFloatExtraData", float_extra(9, 368.0)),
        ("NiStringExtraData", u32_extra(10, 11)),
        ("NiIntegerExtraData", u32_extra(12, 4)),
    ]);

    let mut types: Vec<&str> = blocks.iter().map(|(kind, _)| *kind).collect();
    types.sort_unstable();
    types.dedup();

    let mut out = Vec::new();
    out.extend_from_slice(b"Gamebryo File Format, Version 20.2.0.7\n");
    u32s(&mut out, &[0x1402_0007]);
    out.push(1);
    u32s(&mut out, &[11, blocks.len() as u32, 34]);
    out.extend_from_slice(&[1, 0, 1, 0, 1, 0]);
    u16s(&mut out, &[types.len() as u16]);
    for kind in &types {
        text(&mut out, kind);
    }
    for (kind, _) in &blocks {
        let idx = types.iter().position(|t| t == kind).unwrap() as u16;
        u16s(&mut out, &[idx]);
    }
    for (_, payload) in &blocks {
        u32s(&mut out, &[payload.len() as u32]);
    }
    let max_len = STRINGS.iter().map(|s| s.len()).max().unwrap() as u32;
    u32s(&mut out, &[STRINGS.len() as u32, max_len]);
    for s in STRINGS {
        text(&mut out, s);
    }
    u32s(&mut out, &[0]);
    for (_, payload) in &blocks {
        out.extend_from_slice(payload);
    }
    u32s(&mut out, &[1, 0]);
    out
}

fn spawn_rig(
    mut commands: Commands,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
) -> Entity {
    let mut ctx = ActorCtx {
        cache: &mut parts,
        models: &mut models,
    };
    let part = ctx
        .part("meshes/cape.nif")
        .expect("decode and prepare the synthetic cape");
    assert!(!part.shapes.is_empty());
    assert_eq!(part.extra_data.float_data(None, "gravity"), Some(368.0));
    let skel = Arc::new(PreparedSkeleton {
        names: vec![Some("Actor Root".into()), Some(ANCHOR.into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::from_xyz(0., 0., 90.)],
        by_name: [(ANCHOR.into(), 1)].into(),
        ..default()
    });
    let root = commands
        .spawn(Transform::from_rotation(Quat::from_rotation_x(
            -std::f32::consts::FRAC_PI_2,
        )))
        .id();
    let uses = [PartUse {
        part,
        materials: vec![],
        layers: vec![],
        meshes: vec![],
        hidden_shapes: vec![],
        hidden_indices: vec![],
        allow_partial_skin: false,
        by_ancestor: false,
        no_shadow: false,
    }];
    let actor = spawn_actor(&mut commands, root, Transform::IDENTITY, &skel, &uses);
    assert!(
        !actor.drawn.is_empty(),
        "the armor must really skin to the actor"
    );
    worn_model_extras(&mut commands, &actor, PLAYER, &uses, |_| {
        Some(FormId(0x01000800))
    });
    commands
        .entity(actor.root)
        .insert(nvf_play::RefVisual(PLAYER));
    commands.insert_resource(PlayerBody::synthetic_script_models(
        (
            actor.root,
            ActorRig {
                reference: PLAYER,
                base: FormId::PLAYER_BASE.0,
                body: FormId::PLAYER_BASE.0,
                skeleton: "authored.nif".into(),
                skel,
                nodes: actor.nodes,
                base_scale: 1.0,
            },
        ),
        None,
    ));
    actor.root
}

fn scene(app: &mut App, read: impl FnOnce(&mut fnv_game::nif_blocks::SceneMirror)) {
    read(
        &mut app
            .world_mut()
            .resource_mut::<ScriptState>()
            .rt
            .as_mut()
            .unwrap()
            .game
            .scene,
    );
}

#[test]
fn codemod_cape_runs_in_production_mirror_and_bone_override_schedule() {
    let (mut app, files) = crate::outfits::tests::asset_fixture_with(|data| {
        std::fs::write(data.join("meshes/cape.nif"), cape_nif()).unwrap();
    });
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        crate::nif_mirror::NifMirrorPlugin,
        crate::limbs::LimbsPlugin,
    ))
    .insert_resource(PlayerControl {
        pov: Pov::Third,
        ..default()
    })
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    let package = tempfile::tempdir().unwrap();
    std::fs::write(package.path().join("codemod.toml"), CAPE_MANIFEST).unwrap();
    std::fs::write(package.path().join("mod.wasm"), CAPE_COMPONENT).unwrap();
    let mut launch = Launch::discover(
        None,
        Arc::new(fnv_vfs::Vfs::open(files.path(), &[]).unwrap()),
        &[],
        Some(package.path()),
    )
    .unwrap();
    install(&mut app, &mut launch);
    fixtures::insert_codemod_save_fixture(&mut app, &launch);
    app.world_mut()
        .spawn((Transform::from_xyz(0., 105., 180.), PlayerCamera));
    let root = app.world_mut().run_system_once(spawn_rig).unwrap();
    let host = nvf_play::codemods::visual_host(app.world().resource::<ScriptState>()).unwrap();
    // This checks the schedule, not the ~1 ms tick deadline: a loaded runner that
    // pauses the thread past it would stop the tier and fail the frames below.
    host.lock().unwrap().set_visual_epochs(u64::MAX / 2);
    assert!(host.lock().unwrap().visual_active("cape"));
    // This test checks the schedule, not time. The tick's wall-clock limits (1 ms of epochs
    // on the one engine every parallel test advances, 2 ms of frame budget) stopped the cape's
    // tick on a busy CI runner, which dropped the actor so its base pose read None (#7906).
    // The limits have their own tests in fnv-codemod.
    host.lock().unwrap().lift_visual_time_limit();
    app.world_mut().resource_mut::<VisualRuntime>().budget = Duration::MAX;
    let skel = app.world().get::<LiveSkeleton>(root).unwrap();
    let anchor = skel.bone(ANCHOR).unwrap();
    let bones: [_; 4] = std::array::from_fn(|i| {
        let index = skel.bone(&format!("Cape{}", i + 1)).unwrap();
        let bone = skel.get(index).unwrap();
        (index, bone.entity, bone.bind)
    });
    let (_, rig) = app.world().resource::<PlayerBody>().third_rig().unwrap();
    app.world_mut().entity_mut(root).insert((
        rig,
        InheritedVisibility::VISIBLE,
        crate::limbs::LimbRig {
            data: FormId(1),
            chains: vec![(
                0,
                fnv_combat::data::Limb::Torso,
                vec![bones[0].1, bones[1].1],
                None,
            )],
            radii: vec![],
            models: vec![],
        },
    ));
    app.init_resource::<HitParts>();
    scene(&mut app, |scene| scene.watch(FormId::PLAYER_REF));
    app.update();

    let mut previous: Option<[Vec3; 4]> = None;
    let mut moved = [false; 4];
    for frame in 0..12 {
        let translation = [frame as f32 * 0.25, 0.0, 90.0];
        scene(&mut app, |scene| {
            scene.push_edit(SceneEdit::ForModel {
                view: ModelView::ThirdPerson,
                edit: Box::new(SceneEdit::Translation {
                    r: FormId::PLAYER_REF,
                    node: ANCHOR.into(),
                    v: translation,
                }),
            });
        });
        app.update();
        let world = app.world();
        let base = world.resource::<BoneOverrides>();
        assert_eq!(
            base.local_transform(root, anchor)
                .unwrap()
                .translation
                .to_array(),
            translation
        );
        let positions = bones.map(|(index, entity, bind)| {
            assert_eq!(base.local_transform(root, index), Some(bind));
            let parent = world.get::<ChildOf>(entity).unwrap().parent();
            let local = world.get::<Transform>(entity).unwrap();
            let applied = world.get::<GlobalTransform>(entity).unwrap().translation();
            let expected = world
                .get::<GlobalTransform>(parent)
                .unwrap()
                .transform_point(local.translation);
            assert!(
                applied.abs_diff_eq(expected, 0.0001),
                "the same frame propagated the overlay"
            );
            applied
        });
        let segment = &world.resource::<HitParts>().by_ref[&PLAYER].segments[0];
        let base_point = |index| {
            Vec3::from(space::to_game(
                base.world_transform(root, index).unwrap().translation,
            ))
        };
        assert!(Vec3::from(segment.a).abs_diff_eq(base_point(bones[0].0), 0.0001));
        assert!(Vec3::from(segment.b).abs_diff_eq(base_point(bones[1].0), 0.0001));
        if let Some(previous) = previous {
            for (i, (&previous, &current)) in previous.iter().zip(&positions).enumerate() {
                let step = current.distance(previous);
                assert!(
                    step < 10.0,
                    "Cape{} jumped {step} units in one frame",
                    i + 1
                );
                moved[i] |= step > 0.0001;
            }
        }
        previous = Some(positions);
        scene(&mut app, |scene| {
            let published = scene
                .node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, ANCHOR)
                .unwrap();
            assert_eq!(published.translation, translation);
        });
    }
    assert_eq!(moved, [true; 4]);
    assert!(
        bones
            .iter()
            .all(|&(_, e, bind)| *app.world().get::<Transform>(e).unwrap() != bind)
    );
    assert!(
        host.lock().unwrap().visual_active("cape"),
        "the real Wasm tier is still active"
    );

    app.world_mut().resource_mut::<PlayerControl>().pov = Pov::First;
    app.update();
    for (_, entity, bind) in bones {
        assert_eq!(app.world().get::<Transform>(entity), Some(&bind));
    }
    app.world_mut().resource_mut::<PlayerControl>().pov = Pov::Third;
    app.update();
    assert_ne!(app.world().get::<Transform>(bones[0].1), Some(&bones[0].2));

    assert!(app.world_mut().despawn(root));
    app.update();
    assert!(
        app.world()
            .resource::<BoneOverrides>()
            .local_transform(root, anchor)
            .is_none()
    );
    let new_root = app.world_mut().run_system_once(spawn_rig).unwrap();
    app.update();
    let skel = app.world().get::<LiveSkeleton>(new_root).unwrap();
    let bone = skel.get(skel.bone("Cape1").unwrap()).unwrap();
    let (entity, bind) = (bone.entity, bone.bind);
    assert_ne!(app.world().get::<Transform>(entity), Some(&bind));
    host.lock().unwrap().shutdown();
    app.update();
    assert_eq!(app.world().get::<Transform>(entity), Some(&bind));
    assert!(!host.lock().unwrap().visual_active("cape"));
    assert!(app.world().resource::<VisualActors>().by_ref.is_empty());
}

#[test]
fn mirror_publishes_base_pose_even_across_a_visual_override() {
    use fnv_game::game::RunCtx;
    use fnv_script::vm::XVal;

    let (mut app, _files) = crate::outfits::tests::asset_fixture();
    app.add_plugins((
        TransformPlugin,
        crate::nif_mirror::NifMirrorPlugin,
        BoneOverridePlugin,
    ))
    .insert_resource(fixtures::over_plugins(&[]));
    let parent = app.world_mut().spawn(Transform::IDENTITY).id();
    let skel = Arc::new(PreparedSkeleton {
        names: vec![Some("Actor Root".into()), Some(ANCHOR.into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY, Transform::from_xyz(0., 0., 90.)],
        by_name: [(ANCHOR.into(), 1)].into(),
        ..default()
    });
    let actor = app
        .world_mut()
        .run_system_once(move |mut commands: Commands| {
            let actor = spawn_actor(&mut commands, parent, Transform::IDENTITY, &skel, &[]);
            commands.insert_resource(PlayerBody::synthetic_script_models(
                (
                    actor.root,
                    ActorRig {
                        reference: PLAYER,
                        base: FormId::PLAYER_BASE.0,
                        body: FormId::PLAYER_BASE.0,
                        skeleton: "".into(),
                        skel: skel.clone(),
                        nodes: actor.nodes.clone(),
                        base_scale: 1.0,
                    },
                ),
                None,
            ));
            actor
        })
        .unwrap();
    let root = actor.root;
    let bone = actor.nodes[1];
    app.world_mut()
        .resource_mut::<BoneOverrides>()
        .track_actor(root);
    app.add_systems(
        PostUpdate,
        (move |mut overrides: ResMut<BoneOverrides>| {
            overrides.set_local_override("authored", 0, root, 1, Transform::from_xyz(42., 0., 90.));
        })
        .in_set(BoneOverrideSystems::Visual),
    );
    scene(&mut app, |scene| scene.watch(FormId::PLAYER_REF));
    app.update();

    for x in [10.0, 20.0] {
        let world = app.world_mut();
        let mut script = world.resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        fnv_extender::nvse::call(
            game,
            &RunCtx::default(),
            "setnifblocktranslation",
            Some(FormId::PLAYER_REF),
            &[
                XVal::Str(ANCHOR.into()),
                XVal::Num(x),
                XVal::Num(0.),
                XVal::Num(90.),
                XVal::Num(1.),
            ],
        )
        .unwrap()
        .unwrap();
        app.update();
        app.update(); // An unedited publication must also see the restored base.
        let world = app.world();
        let expected = Vec3::new(x as f32, 0., 90.);
        assert_eq!(
            world
                .resource::<BoneOverrides>()
                .local_transform(root, 1)
                .unwrap()
                .translation,
            expected
        );
        assert_eq!(
            world.get::<GlobalTransform>(bone).unwrap().translation().x,
            42.0
        );
        scene(&mut app, |scene| {
            assert_eq!(
                scene
                    .node_for_model(FormId::PLAYER_REF, ModelView::ThirdPerson, ANCHOR)
                    .unwrap()
                    .translation,
                expected.to_array()
            );
        });
    }
}

#[test]
fn codemod_world_queries_use_live_static_physics_and_water() {
    use fnv_phys::WaterArea;

    let mut world = World::new();
    let mut phys = PhysState::default();
    let heights = vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE];
    phys.world.add_terrain((0, 0), &heights);
    phys.world.set_water(WaterArea::Exterior(0, 0), Some(64.0));
    world.insert_resource(phys);
    let start = wit_vec(Vec3::new(512.0, 512.0, 128.0));
    let end = wit_vec(Vec3::new(512.0, 512.0, -16.0));
    let adapter = Adapter::default();
    assert!(
        adapter.raycast(start, end).is_none(),
        "outside the render callback"
    );
    adapter.with_frame(&mut world, || {
        let hit = adapter
            .raycast(start, end)
            .expect("the segment hits static terrain");
        assert!(hit.point.z.abs() < 2.0);
        assert!(hit.normal.z > 0.99);
        assert_eq!(adapter.water_height_at(start), Some(64.0));
        assert_eq!(
            adapter.water_height_at(wit_vec(Vec3::new(-512.0, 512.0, 128.0))),
            None
        );
        assert!(adapter.raycast(start, start).is_none());
    });
}

/// #8910: `skeleton-of(PLAYER)` finds the held weapon's nodes (the Animator's extra
/// nodes, `##Slide`, `##Hammer`) by name after the rig's own bones, reads them through
/// the holder up to `Weapon` as any bone, and takes a local override that moves the node.
#[test]
fn player_skeleton_reads_and_overrides_the_held_weapons_nodes() {
    use nvf_assets::{actor::attach_held_nodes, model::ModelNode};
    let mut app = App::new();
    app.add_plugins((TransformPlugin, BoneOverridePlugin));
    let names = ["Bip01", "Bip01 R Hand", "Weapon"];
    let skel = PreparedSkeleton {
        names: names.map(|n| Some(n.to_owned())).to_vec(),
        parents: vec![None, Some(0), Some(1)],
        locals: vec![
            Transform::IDENTITY,
            Transform::from_xyz(0., 10., 40.).with_rotation(Quat::from_rotation_y(0.4)),
            Transform::from_xyz(2., 0., 1.),
        ],
        by_name: names
            .iter()
            .enumerate()
            .map(|(i, n)| ((*n).to_owned(), i))
            .collect(),
        ..default()
    };
    // The model's nodes, a child listed before its parent: `##Hammer` under an
    // unnamed node under `##Slide`.
    let model_node = |name: Option<&str>, parent, x: f32| ModelNode {
        name: name.map(str::to_owned),
        parent,
        local: bevy::math::Affine3A::from_translation(Vec3::new(x, 0., 1.)),
        billboard: None,
        addon: None,
        damage_stages: None,
    };
    let model = [
        model_node(Some("##Hammer"), Some(2), 1.),
        model_node(Some("##Slide"), None, 3.),
        model_node(None, Some(1), -2.),
    ];
    let holder_place = Transform::from_xyz(0., 0., 5.).with_rotation(Quat::from_rotation_x(0.3));
    let world = app.world_mut();
    let parent = world.spawn(Transform::from_xyz(100., 0., 0.)).id();
    let rig = {
        let mut commands = world.commands();
        let rig = spawn_actor(&mut commands, parent, Transform::IDENTITY, &skel, &[]);
        let holder = commands.spawn((holder_place, Visibility::Inherited)).id();
        commands.entity(rig.nodes[2]).add_child(holder);
        let entities = crate::player_body::spawn_weapon_nodes(&mut commands, holder, &model);
        let held = crate::player_body::held_weapon_bones(
            rig.nodes[2],
            holder,
            holder_place,
            &model,
            &entities,
        );
        attach_held_nodes(&mut commands, rig.root, holder, held);
        rig
    };
    world.flush();
    let adapter = Adapter::default();
    world.insert_resource(VisualRuntime {
        adapter: adapter.clone(),
        order: [("weapon-fix".to_owned(), 0)].into(),
        budget: Duration::ZERO,
        host: None,
    });
    world.init_resource::<BaseGlobals>();
    let mut actors = VisualActors::default();
    actors.by_ref.insert(PLAYER, rig.root);
    world.insert_resource(actors);
    world.resource_mut::<BoneOverrides>().track_actor(rig.root);
    app.update();

    let overlay = BoneTransform {
        translation: VisualVec3 {
            x: 9.,
            y: 0.,
            z: 0.,
        },
        rotation: BoneRotation {
            x: 0.,
            y: 0.,
            z: 0.,
            w: 1.,
        },
        scale: 1.,
    };
    let (slide, hammer) = {
        let world = app.world_mut();
        let hammer_entity = {
            let skeleton = world.get::<LiveSkeleton>(rig.root).unwrap();
            skeleton
                .get(skeleton.bone("##Hammer").unwrap())
                .unwrap()
                .entity
        };
        let global = world
            .get::<GlobalTransform>(hammer_entity)
            .unwrap()
            .translation();
        let mut found = None;
        adapter.with_frame(world, || {
            let Ok(skeleton) = adapter.skeleton_of(PLAYER) else {
                panic!("the player's skeleton");
            };
            assert_eq!(
                skeleton.bone_names(),
                ["Bip01", "Bip01 R Hand", "Weapon", "##Slide", "##Hammer"]
            );
            assert_eq!(skeleton.bone("Weapon"), Some(2));
            let slide = skeleton.bone("##Slide").expect("##Slide");
            let hammer = skeleton.bone("##Hammer").expect("##Hammer");
            let holder = skeleton.parent(slide).unwrap();
            assert_eq!(
                skeleton.parent(holder),
                Some(2),
                "the holder hangs from Weapon"
            );
            let unnamed = skeleton.parent(hammer).unwrap();
            assert_eq!(skeleton.parent(unnamed), Some(slide));
            let local = skeleton.local_transform(hammer).unwrap();
            assert_eq!((local.translation.x, local.translation.z), (1., 1.));
            let world_pose = skeleton.world_transform(hammer).unwrap();
            let want = Vec3::from(space::to_game(global));
            let got = Vec3::new(
                world_pose.translation.x,
                world_pose.translation.y,
                world_pose.translation.z,
            );
            assert!(got.abs_diff_eq(want, 1e-3), "{got} != {want}");
            adapter.set_local_override("weapon-fix", PLAYER, hammer, overlay);
            found = Some((slide, hammer));
        });
        found.unwrap()
    };
    app.update();
    let world = app.world();
    let skeleton = world.get::<LiveSkeleton>(rig.root).unwrap();
    let hammer_entity = skeleton.get(hammer).unwrap().entity;
    assert_eq!(
        world.get::<Transform>(hammer_entity).unwrap().translation,
        Vec3::new(9., 0., 0.)
    );
    assert!(skeleton.get(slide).is_some());

    // Cleared, the node takes its own place again on the next frame.
    let world = app.world_mut();
    adapter.with_frame(world, || {
        adapter.clear_override("weapon-fix", PLAYER, hammer)
    });
    app.update();
    let world = app.world();
    assert_eq!(
        world.get::<Transform>(hammer_entity).unwrap().translation,
        Vec3::new(1., 0., 1.)
    );
}

#[test]
fn held_weapon_bones_survive_a_parent_index_past_the_node_list() {
    use nvf_assets::model::ModelNode;
    let node = |parent| ModelNode {
        name: Some("##Clip".to_owned()),
        parent,
        local: bevy::math::Affine3A::IDENTITY,
        billboard: None,
        addon: None,
        damage_stages: None,
    };
    // A malformed model: the second node names a parent that is not there.
    let model = [node(None), node(Some(7))];
    let mut world = World::new();
    let weapon = world.spawn_empty().id();
    let holder = world.spawn_empty().id();
    let entities = [world.spawn_empty().id(), world.spawn_empty().id()];
    let held = crate::player_body::held_weapon_bones(
        weapon,
        holder,
        Transform::IDENTITY,
        &model,
        &entities,
    );
    assert_eq!(held.len(), 3);
    // The node with the missing parent hangs from the holder.
    assert!(held.iter().any(|(parent, bone)| bone.entity == entities[1] && *parent == holder));
}
