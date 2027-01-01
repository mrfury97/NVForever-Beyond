//! The drawn nodes for JIP's NIF block functions (fnv_game::nif_blocks;
//! docs/design/nif-blocks.md): each frame the scripts' node changes are applied to the
//! entities of the reference they name, and the node tree of every reference a script
//! asked about is told back. A reference's root is its actor rig (each player model
//! separately, `PlayerBody::script_rig`), told as the skeleton's root node
//! (`Scene Root` [observed: the original's head parents end there, #2132]), else the
//! topmost entity drawing it. A shape's NiMaterialProperty values (JIP's Get/SetMaterialPropertyValue)
//! are read from the reference's model file, once per model, with the scripts' changes
//! over them; a change draws the shape with its own copy of the material. The vertices of
//! the shapes a script asked for (SUP's NifBlockGetVerticles) are told back each frame.
//! A created item drawn as flat shapes (`nvf_play::dropped`, a weapon on the ground) has
//! no node entities: its tree is told from its model file (names, parents, local
//! transforms), with the scripts' set transforms over it (#2132).

use crate::limbs::ActorRig;
use bevy::prelude::*;
use bevy::camera::primitives::Aabb;
use fnv_game::nif_blocks::{ModelView, NodeInfo, SceneEdit, SceneIdentity, SceneNode, SceneTarget};
use fnv_sim::FormId;
use nvf_assets::{bone_overrides::BoneOverrideSystems, GameData, NifHidden, NifMaterial};
use nvf_play::script::ScriptState;
use nvf_play::RefVisual;
pub(crate) use nvf_play::visual_root_cache::VisualRootCache;
use std::collections::{HashMap, HashSet};

pub struct NifMirrorPlugin;

#[path = "nif_attach_model_probe.rs"]
mod attach_model_probe;

impl Plugin for NifMirrorPlugin {
    fn build(&self, app: &mut App) {
        attach_model_probe::install(app);
        crate::camera_overlay::install(app);
        crate::nif_attachments::install(app);
        nvf_play::visual_root_cache::install(app);
        app.configure_sets(PostUpdate, MirrorSystems.before(BoneOverrideSystems::Record));
        app.add_systems(Startup, enable_separate_player_models);
        app.add_systems(
            PostUpdate,
            (
                crate::camera_overlay::sync,
                crate::nif_attachments::produce,
                attach_model_nodes,
                mirror,
            )
                .chain()
                .in_set(MirrorSystems)
                .before(TransformSystems::Propagate),
        );
    }
}

/// A rig's root, posed in the world, as the reference at `pos` with `angles` (radians)
/// holds it: what `fnv_game::nif_blocks::node_place` turns and moves back, with the
/// rotation a reference is drawn with (`fnv_world::transform::ref_rotation`, #9109).
fn root_in_reference(posed: Transform, pos: [f32; 3], angles: [f32; 3]) -> Transform {
    let undo = Quat::from_euler(EulerRot::ZYX, angles[2], angles[1], angles[0]);
    Transform { translation: undo * (posed.translation - Vec3::from(pos)), rotation: undo * posed.rotation, scale: posed.scale }
}

/// Record the host setting before the first Update initializes or restores the runtime.
fn enable_separate_player_models(script: Option<ResMut<ScriptState>>) {
    if let Some(mut script) = script {
        script.set_separate_player_models();
    }
}

/// [design] The scripted NIF edits ([`mirror`]), for systems that must see their material
/// changes applied (mesh_terrain_blend.rs converts after them).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MirrorSystems;

/// Monotonic counter bumped whenever `nif_mirror` writes bit 0 (`NifHidden`) on a node,
/// so temporary overrides like Pip-Boy glow unhiding can detect a script's later flag write
/// even when `NifHidden` was already absent on the entity [design, #6697].
#[derive(Component, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NifHiddenRevision(pub u64);

/// Cache key for the last published drawn-tree snapshot of `(ref, view)` [design].
#[derive(Clone, Copy, PartialEq)]
struct PublishedModelKey {
    root: Entity,
    is_rig_root: bool,
    root_told: Option<Transform>,
    node_count: usize,
    has_data: bool,
    has_assets: bool,
    has_placed_particles: bool,
}

/// Cached per-node static metadata for a published `(ref, view)` tree so animation-only
/// updates can rebuild `Vec<SceneNode>` without walking ECS trees, hashing names, or
/// probing material/property tables [design].
struct CachedSceneNode {
    entity: Entity,
    walked_index: usize,
    parent: Option<usize>,
    is_rig_root_node: bool,
    shown: String,
    attached_flags_base: u32,
    material: Option<[f32; 9]>,
    alpha: Option<[f32; 2]>,
    stencil: Option<[f32; 3]>,
    uses_live_material: bool,
    last_rot: Quat,
    last_euler: [f32; 3],
}

struct PublishedModelCache {
    key: PublishedModelKey,
    skel: Option<std::sync::Arc<nvf_assets::actor::PreparedSkeleton>>,
    rig_nodes: Vec<Entity>,
    walked: Vec<(Entity, Option<usize>)>,
    walked_has_transform: Vec<bool>,
    nodes: Vec<CachedSceneNode>,
    bounds: Vec<Option<[f32; 4]>>,
    model: Option<String>,
    has_live_material_fallback: bool,
    has_attached_emitters: bool,
    last_checked_epoch: u64,
}

/// What the mirror keeps between frames: the references it logged, the held transforms,
/// the models' material values, the scripts' material values and the shapes drawn with
/// their own material since.
#[derive(Default)]
struct Memory {
    logged: std::collections::HashSet<u32>,
    // File-only models retain the explicitly legacy name-based contract.
    held: HashMap<(u32, ModelView, String), Held>,
    // Entity-backed edits live only as long as this exact model and node.
    bound_held: HashMap<(u32, ModelView, SceneIdentity), OrderedHeld>,
    // Cold writes wait by name, pin the first available model, then promote once.
    pending_held: HashMap<(u32, ModelView, String), PendingHeld>,
    edit_order: u64,
    tables: HashMap<String, HashMap<String, [f32; 9]>>,
    materials: HashMap<(u32, ModelView, String), [f32; 9]>,
    alpha_props: HashMap<(u32, ModelView, String), [f32; 2]>,
    stencil_props: HashMap<(u32, ModelView, String), [f32; 3]>,
    owned: HashMap<Entity, Handle<NifMaterial>>,
    /// Shapes whose `AlphaMode::Opaque` was promoted to `AlphaMode::Blend` by a runtime
    /// `SetMaterialPropertyValue` alpha edit (`id == 7`, `< 1.0`) so raising alpha back to
    /// `>= 1.0` restores `AlphaMode::Opaque` [hypothesis, #6760].
    alpha_promoted_opaque: HashSet<Entity>,
    attachment_materials: HashMap<Entity, [f32; 9]>,
    attachment_alpha: HashMap<Entity, [f32; 2]>,
    attachment_stencil: HashMap<Entity, [f32; 3]>,
    /// Each model's shapes' NiAlphaProperty and NiStencilProperty values, by shape name.
    props: HashMap<String, HashMap<String, Props>>,
    /// Each model's node tree as its file holds it, for items drawn as flat shapes.
    files: HashMap<String, Vec<FileNode>>,
    /// Monotonic revision bumped whenever `held` or `materials` changes, used to skip
    /// rebuilding unchanged `drawn_flat` model trees every frame [design].
    flat_revision: u64,
    /// Last `(model, flat_revision)` published to `game.scene` for each `drawn_flat` ref [design].
    flat_published: HashMap<u32, (String, u64)>,
    /// Reusable per-node sphere buckets for `compute_node_bounds` to avoid allocating
    /// hundreds of `Vec`s per watched rig each frame [design].
    bounds_scratch: Vec<Vec<(Vec3, f32)>>,
    /// Last published drawn-tree cache per `(ref, view)` so watched rigs/models whose node
    /// transforms/hierarchy/visibility did not change skip `compute_node_bounds` and
    /// `Vec<SceneNode>` rebuilding, and transform-only updates reuse static metadata [design].
    published_models: HashMap<(u32, ModelView), PublishedModelCache>,
    /// Monotonic per-invocation epoch used to retain only hierarchical cache entries whose
    /// inputs were actually examined during the current `mirror` pass [design].
    cache_epoch: u64,
    #[cfg(test)]
    full_rebuilds: u64,
    #[cfg(test)]
    fast_updates: u64,
    /// The nodes marked [`ScriptHeldNode`] as of the last frame, and those found holding a
    /// turn or a place this frame (gathered, then swapped in).
    held_nodes: HashSet<Entity>,
    held_nodes_now: HashSet<Entity>,
    /// Which of the watched references are looked at each frame.
    watch: WatchedDrawn,
}

/// The watched references worth a look in a frame. A load order's scripts may watch
/// thousands of references of which a handful are drawn [observed: 9,104 watched, 3 drawn,
/// 300+ plugins, standing in Goodsprings], and the walk over all of them each frame was
/// most of this system's time there. A reference that is not drawn and was not told last
/// frame has nothing to tell or to forget, so only these are walked: the ones newly
/// watched (once, as before), the ones told last frame (so a model that went is
/// forgotten), and the ones with something drawn now [design].
#[derive(Default)]
struct WatchedDrawn {
    /// SceneMirror::watched_stamp when seen was taken.
    stamp: Option<u64>,
    /// The watched references.
    seen: HashSet<u32>,
    /// VisualRootCache::refs_revision when visual was taken.
    cache_revision: Option<u64>,
    /// The watched references with a marked entity.
    visual: Vec<u32>,
    /// The watched references with a model last frame.
    told: Vec<u32>,
}

impl WatchedDrawn {
    /// This frame's references, each once: watched is read only when stamp differs
    /// from the last call's, marked (the references with a marked entity) only then or
    /// when marked_revision differs; others are the references drawn some other way
    /// (rigs, dropped items, the player).
    fn candidates(
        &mut self,
        stamp: u64,
        watched: impl Iterator<Item = FormId>,
        marked_revision: u64,
        marked: impl Iterator<Item = u32>,
        others: impl Iterator<Item = u32>,
    ) -> Vec<FormId> {
        let mut out: Vec<u32> = Vec::new();
        let same = self.stamp == Some(stamp);
        if !same {
            let before = std::mem::replace(&mut self.seen, watched.map(|r| r.0).collect());
            out.extend(self.seen.iter().filter(|r| !before.contains(r)));
            self.stamp = Some(stamp);
        }
        if !same || self.cache_revision != Some(marked_revision) {
            self.visual.clear();
            self.visual.extend(marked.filter(|r| self.seen.contains(r)));
            self.cache_revision = Some(marked_revision);
        }
        let mut have: HashSet<u32> = out.iter().copied().collect();
        // Watched ones only: what another mirror was told (a loaded game) is not this one's.
        let drawn = self.told.iter().chain(&self.visual).copied().chain(others).filter(|r| self.seen.contains(r));
        for r in drawn {
            if have.insert(r) {
                out.push(r);
            }
        }
        out.into_iter().map(FormId).collect()
    }
}

/// A node of a model file: its name, its parent's index, its local transform.
#[derive(Clone)]
struct FileNode {
    name: String,
    parent: Option<usize>,
    translation: Vec3,
    rotation: Quat,
    scale: f32,
}

/// A model file's nodes and shapes (under meshes), depth first from its root, children in
/// stored order, as `walk` tells drawn ones.
/// A reference's node tree from its model file's nodes (`file`): names (a repeated name
/// as "name:0", "name:1" …), parents and local transforms, with the scripts' held
/// transforms and materials over them.
fn file_scene(
    r: FormId,
    file: &[FileNode],
    table: &HashMap<String, [f32; 9]>,
    held: &HashMap<(u32, ModelView, String), Held>,
    materials: &HashMap<(u32, ModelView, String), [f32; 9]>,
) -> Vec<SceneNode> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    file.iter()
        .map(|f| {
            let n = seen.entry(f.name.to_ascii_lowercase()).or_insert(0);
            let shown = if *n == 0 { f.name.clone() } else { format!("{}:{}", f.name, *n - 1) };
            *n += 1;
            let h = held.get(&(r.0, ModelView::Reference, shown.clone())).copied().unwrap_or_default();
            let (z, y, x) = h.rotation.unwrap_or(f.rotation).to_euler(EulerRot::ZYX);
            let material = materials.get(&(r.0, ModelView::Reference, shown.clone())).or_else(|| table.get(&f.name)).copied();
            SceneNode {
                name: shown,
                parent: f.parent,
                translation: h.translation.unwrap_or(f.translation).to_array(),
                rotation: [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                scale: h.scale.unwrap_or(f.scale),
                flags: 0,
                material,
                info: None,
            }
        })
        .collect()
}

fn file_tree(data: &GameData, model: &str) -> Vec<FileNode> {
    let mut out = Vec::new();
    if model.is_empty() {
        return out;
    }
    let Some(bytes) = data.read(&format!("meshes\\{model}")) else { return out };
    let Ok(file) = fnv_nif::NifFile::parse(&bytes, Some(&data.schema)) else { return out };
    let dec = fnv_nif::scene::Decoded::new(&file, &bytes, &data.schema);
    let objects = fnv_nif::scene::scene_objects(&file, &dec);
    let by_block: HashMap<usize, &fnv_nif::scene::SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    let mut stack: Vec<(usize, Option<usize>)> = objects.iter().filter(|o| o.parent.is_none()).map(|o| (o.block, None)).rev().collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((b, parent)) = stack.pop() {
        let Some(o) = by_block.get(&b).filter(|_| seen.insert(b)) else { continue };
        let t = &o.transform;
        // The stored rows taken as columns: the angles the original reads of a file's node
        // [observed: GetNifBlockRotation of the 10mm pistol's ProjectileNode, 90 0 90, is
        // this matrix's; the transpose nvf_assets::nif_spawn draws with gives its inverse].
        let m = Mat3::from_cols_array(&t.rotation);
        let at = out.len();
        out.push(FileNode { name: o.name.clone().unwrap_or_default(), parent, translation: Vec3::from_array(t.translation), rotation: Quat::from_mat3(&m), scale: t.scale });
        stack.extend(o.children.iter().rev().map(|&c| (c, Some(at))));
    }
    out
}

/// The node trees of the model files AttachModel attaches, read for the scene mirror
/// (`SceneMirror::wanted_models`), so a script reads an attached model's nodes in the
/// statement after its AttachModel (#5922): names, parents and local transforms as the
/// file holds them, a few files a frame [design].
fn attach_model_nodes(mut script: Option<ResMut<ScriptState>>, data: Option<Res<GameData>>) {
    let (Some(rt), Some(data)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), data) else { return };
    for model in rt.game.scene.wanted_models().into_iter().take(4) {
        let nodes = file_tree(&data, &model)
            .into_iter()
            .map(|f| {
                let (z, y, x) = f.rotation.to_euler(EulerRot::ZYX);
                SceneNode {
                    name: f.name,
                    parent: f.parent,
                    translation: f.translation.to_array(),
                    rotation: [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                    scale: f.scale,
                    flags: 0,
                    material: None,
                    info: None,
                }
            })
            .collect();
        rt.game.scene.set_model_nodes(&model, nodes);
    }
}

/// A shape's alpha (flags, threshold) and stencil (flags, reference, mask) properties.
type Props = (Option<[f32; 2]>, Option<[f32; 3]>);

/// Each named shape's NiAlphaProperty and NiStencilProperty values in a model file (under
/// meshes), for JohnnyGuitar's Get…PropertyValue [documented: nif.xml's fields;
/// hypothesis: the functions' item order is the fields'].
fn property_table(data: &GameData, model: &str) -> HashMap<String, Props> {
    let mut out: HashMap<String, Props> = HashMap::new();
    if model.is_empty() {
        return out;
    }
    let Some(bytes) = data.read(&format!("meshes\\{model}")) else { return out };
    let Ok(file) = fnv_nif::NifFile::parse(&bytes, Some(&data.schema)) else { return out };
    let dec = fnv_nif::scene::Decoded::new(&file, &bytes, &data.schema);
    for i in 0..file.blocks.len() {
        let Some(s) = dec.get(i as i32) else { continue };
        let Some(name) = s.text("name").filter(|n| !n.is_empty()) else { continue };
        for &r in s.refs("properties").unwrap_or_default() {
            let (Some(b), Some(p)) = (file.blocks.get(r as usize), dec.get(r)) else { continue };
            let int = |k: &str| p.int(k).map(|v| v as f32);
            let e = out.entry(name.to_string()).or_default();
            match b.type_name.as_str() {
                "NiAlphaProperty" => e.0 = Some([int("flags").unwrap_or(0.0), int("threshold").unwrap_or(0.0)]),
                "NiStencilProperty" => {
                    let reference = int("stencil_ref").or_else(|| int("stencil_reference")).unwrap_or(0.0);
                    let mask = int("stencil_mask").unwrap_or(0.0);
                    e.1 = Some([int("flags").unwrap_or(0.0), reference, mask]);
                }
                _ => {}
            }
        }
    }
    out
}

/// Zero-allocation ASCII case-insensitive `&str` key for deduplicating sibling/node names
/// during `nif_mirror` scene publishing [design].
#[derive(Clone, Copy)]
struct CiStr<'a>(&'a str);

impl PartialEq for CiStr<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for CiStr<'_> {}

impl std::hash::Hash for CiStr<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for b in self.0.bytes() {
            state.write_u8(b.to_ascii_lowercase());
        }
        state.write_u8(0xff);
    }
}

/// The world-space bounding sphere of every node in `tree` and what lies under it: of its
/// shapes' boxes, or the node's own place (radius 0) without any. Computes all nodes in one
/// `O(N + S * depth)` pass (only visiting entities that actually carry an `Aabb`) and reuses
/// `buckets` across rigs to avoid per-node heap allocations [design].
fn compute_node_bounds(
    tree: &[(Entity, Option<usize>)],
    globals: &Query<&GlobalTransform>,
    boxes: &Query<&Aabb>,
    buckets: &mut Vec<Vec<(Vec3, f32)>>,
) -> Vec<Option<[f32; 4]>> {
    if buckets.len() < tree.len() {
        buckets.resize_with(tree.len(), Vec::new);
    }
    for b in buckets.iter_mut().take(tree.len()) {
        b.clear();
    }
    for (k, &(e, _)) in tree.iter().enumerate() {
        if let (Ok(b), Ok(g)) = (boxes.get(e), globals.get(e)) {
            let aff = g.affine();
            let c = Vec3::from(aff.transform_point3a(b.center));
            let m = aff.matrix3;
            let s = m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
            let sphere = (c, Vec3::from(b.half_extents).length() * s);
            let mut up = Some(k);
            while let Some(i) = up {
                buckets[i].push(sphere);
                up = tree[i].1;
            }
        }
    }
    tree.iter()
        .enumerate()
        .map(|(at, &(e, _))| {
            let own = globals.get(e).ok()?.translation();
            let spheres = &buckets[at];
            let (centre, radius) = if spheres.is_empty() {
                (own, 0.0)
            } else {
                let (lo, hi) = spheres.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), (c, r)| (lo.min(*c - *r), hi.max(*c + *r)));
                let mid = (lo + hi) / 2.0;
                (mid, spheres.iter().map(|(c, r)| c.distance(mid) + r).fold(0.0, f32::max))
            };
            let g = nvf_play::space::to_game(centre);
            Some([g[0], g[1], g[2], radius])
        })
        .collect()
}

/// What the mirror reads beside the nodes: their places in the world and boxes (bounds),
/// and the particle systems.
/// With the simulation: the played world, where the references stand (outside a game turn
/// the game's own world is a stand-in, `nvf_play::script::with_world`).
type Extra<'w, 's> = (Query<'w, 's, &'static GlobalTransform>, Query<'w, 's, &'static Aabb>, Option<ResMut<'w, crate::particles::Particles>>, Option<Res<'w, crate::world::WorldData>>, Option<Res<'w, nvf_play::sim::SimState>>);

/// Each named shape's NiMaterialProperty values in a model file (under meshes), in
/// GetMaterialPropertyValue's order: specular R G B, emissive R G B, glossiness, alpha,
/// emissive mult [documented: the page's value IDs; the fields: nif.xml
/// NiMaterialProperty]. The emissive mult is 1 in files without it.
fn material_table(data: &GameData, model: &str) -> HashMap<String, [f32; 9]> {
    let mut out = HashMap::new();
    if model.is_empty() {
        return out;
    }
    let Some(bytes) = data.read(&format!("meshes\\{model}")) else { return out };
    let Ok(file) = fnv_nif::NifFile::parse(&bytes, Some(&data.schema)) else { return out };
    let dec = fnv_nif::scene::Decoded::new(&file, &bytes, &data.schema);
    for i in 0..file.blocks.len() {
        let Some(s) = dec.get(i as i32) else { continue };
        let Some(name) = s.text("name").filter(|n| !n.is_empty()) else { continue };
        for &r in s.refs("properties").unwrap_or_default() {
            if !file.blocks.get(r as usize).is_some_and(|b| b.type_name == "NiMaterialProperty") {
                continue;
            }
            let Some(m) = dec.get(r) else { continue };
            let c = |f: &str| m.floats(f).filter(|v| v.len() >= 3).map_or([0.0; 3], |v| [v[0], v[1], v[2]]);
            let (sp, em) = (c("specular_color"), c("emissive_color"));
            let v = [sp[0], sp[1], sp[2], em[0], em[1], em[2], m.float("glossiness").unwrap_or(0.0), m.float("alpha").unwrap_or(1.0), m.float("emissive_mult").unwrap_or(1.0)];
            out.entry(name.to_string()).or_insert(v);
        }
    }
    out
}

/// A shape's material drawn with these values: the specular tint, the emitted light
/// (colour times mult), the roughness of the glossiness, the alpha [hypothesis: the
/// spawn's own display tuning of the emitted light is not redone here]. `changed` is the
/// index of the value the script set (the others are written back as they were). On a
/// material shaded from an authored set (#2981) the glossiness and the specular colour go to
/// its legacy look, so an edit of another value leaves the set's roughness and highlight as
/// they are, and the scripted values apply if the set comes off
/// (`nvf_assets::authored::set_legacy_roughness`, `set_legacy_specular_tint`); a specular
/// colour the script itself set is drawn at once. When a script writes material alpha
/// (`changed == 7`) below `1.0` onto an `AlphaMode::Opaque` shape, promote it to
/// `AlphaMode::Blend` and record `promoted_opaque` so resetting alpha to `>= 1.0` restores
/// `AlphaMode::Opaque` without altering pre-existing `Mask`/`Blend` modes [hypothesis, #6760].
fn set_material(m: &mut NifMaterial, v: &[f32; 9], changed: usize, promoted_opaque: &mut bool) {
    nvf_assets::authored::set_legacy_specular_tint(m, Color::linear_rgb(v[0], v[1], v[2]), changed < 3);
    m.base.emissive = LinearRgba::rgb(v[3] * v[8], v[4] * v[8], v[5] * v[8]);
    nvf_assets::authored::set_legacy_roughness(m, nvf_assets::nif_spawn::gloss_roughness(v[6]));
    let alpha = v[7].clamp(0.0, 1.0);
    m.base.base_color.set_alpha(alpha);
    if changed == 7 {
        if alpha < 1.0 {
            if m.base.alpha_mode == AlphaMode::Opaque {
                m.base.alpha_mode = AlphaMode::Blend;
                *promoted_opaque = true;
                nvf_assets::authored::recheck_height(m);
            }
        } else if *promoted_opaque {
            m.base.alpha_mode = AlphaMode::Opaque;
            *promoted_opaque = false;
        }
    }
}

/// Exact inverse of `nvf_assets::nif_spawn::gloss_roughness` (`r = (2 / (gloss + 2))^(1/4)`),
/// recovering the Blinn-Phong glossiness from a perceptual roughness made by
/// `gloss_roughness` (clamped sensibly for degenerate inputs).
fn roughness_gloss(roughness: f32) -> f32 {
    if !roughness.is_finite() || roughness >= 1.0 {
        return 0.0;
    }
    let r = roughness.max(0.05);
    (2.0 / r.powi(4) - 2.0).clamp(0.0, 1000.0)
}

/// Read fallback `NiMaterialProperty` values `[spec r,g,b, emis r,g,b, gloss, alpha, mult]`
/// from a drawn shape entity's persistent `NifMaterial` when the shape is an equipped
/// biped/first-person mesh not present in the actor's base `MODL` file or `AttachModel`
/// table [design, #6760]. Prefers the legacy look (`extension.legacy`) so PBR-set shapes
/// (#2981) keep their legacy specular tint and glossiness rather than reading the set's
/// `base` values, inverting roughness via [`roughness_gloss`]. Returns `None` for non-mesh
/// bone/transform nodes.
fn live_material_values(
    e: Entity,
    drawn: &DrawnMaterials,
    assets: Option<&Assets<NifMaterial>>,
) -> Option<[f32; 9]> {
    let assets = assets?;
    let (handle, blend, drawing, fading, holed, projected) = drawn.get(e).ok()?;
    let handle = nvf_assets::nif_surface_blend::source_material(handle, blend)?;
    let persistent = nvf_play::fade::persistent_material(handle, drawing, fading, holed, projected);
    let m = assets.get(persistent)?;
    let (spec_color, roughness) = match m.extension.legacy.as_ref() {
        Some(legacy) => (legacy.scripted_tint.unwrap_or(legacy.specular_tint), legacy.roughness),
        None => (m.base.specular_tint, m.base.perceptual_roughness),
    };
    let spec = spec_color.to_linear();
    let em = m.base.emissive;
    let gloss = roughness_gloss(roughness);
    Some([spec.red, spec.green, spec.blue, em.red, em.green, em.blue, gloss, m.base.base_color.alpha(), 1.0])
}

/// Apply live `NiAlphaProperty` values (`[flags, threshold]`) to a shape's private
/// `NifMaterial` via the engine's canonical `nif_spawn::alpha_mode` mapping [design]. A
/// height map the new mode no longer allows comes off (`authored::recheck_height`); going
/// back to opaque does not put it on again [design].
fn set_alpha_property(m: &mut NifMaterial, v: &[f32; 2]) {
    m.base.alpha_mode = nvf_assets::nif_spawn::alpha_mode(v[0].round() as i64, v[1].round() as i64);
    nvf_assets::authored::recheck_height(m);
}

/// Apply live `NiStencilProperty` draw-mode bits (`flags` bits 10-11) to a shape's
/// private `NifMaterial` [documented: nif.xml StencilDrawMode; design: Bevy's
/// `StandardMaterial` does not expose per-material hardware stencil ref/mask]. A double-sided
/// shape takes no height map (`authored::recheck_height`).
fn set_stencil_property(m: &mut NifMaterial, v: &[f32; 3]) {
    let (double_sided, cull_mode) = nvf_assets::nif_spawn::stencil_cull(v[0].round() as i64);
    m.base.double_sided = double_sided;
    m.base.cull_mode = cull_mode;
    nvf_assets::authored::recheck_height(m);
}

/// Shape material components queried by [`mirror`] and [`mutate_shape_material`].
type DrawnMaterials<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static MeshMaterial3d<NifMaterial>>,
        Option<&'static crate::mesh_terrain_blend::BlendShape>,
        Option<&'static nvf_assets::nif_material::MaterialOverride>,
        Option<&'static nvf_play::fade::Fading>,
        Option<&'static nvf_assets::nif_material::HoledCopy>,
        Option<&'static nvf_assets::nif_material::ProjectedCopy>,
    ),
>;

/// Snapshot of a live particle system's name, emitter object name, and script values.
type EmitterSummary = (String, Option<String>, [f32; 21]);

/// Clone-on-write a shape entity's `NifMaterial` (sharing one private copy across
/// multiple edits in the same frame via `made_now` / `owned`) and run `mutate`.
/// While a fade or `SetActorAlpha` owns a see-through copy (`nvf_play::fade::Fading`),
/// edits target the mesh's own persistent material and refresh the see-through copy in
/// place so the edit survives when the fade ends [design, #3105]. While an effect shader's
/// holes play (`HoledCopy`) or an extra camera projects onto the shape (`ProjectedCopy`),
/// edits target the material beneath, which they then copy again [design, #5134].
#[allow(clippy::too_many_arguments)]
fn mutate_shape_material(
    e: Entity,
    drawn: &DrawnMaterials,
    assets: Option<&mut Assets<NifMaterial>>,
    owned: &mut HashMap<Entity, Handle<NifMaterial>>,
    made_now: &mut HashMap<Entity, Handle<NifMaterial>>,
    commands: &mut Commands,
    mutate: impl FnOnce(&mut NifMaterial),
) {
    let Some(assets) = assets else { return };
    let Ok((handle, blend, drawing, fading, holed, projected)) = drawn.get(e) else { return };
    let Some(handle) = nvf_assets::nif_surface_blend::source_material(handle, blend) else { return };
    // A private copy made earlier in this drain is not drawn yet (deferred
    // insert): a later edit of the same shape goes to that copy, or a second
    // copy of the old material would win with the first edit lost (#2981).
    let source = match made_now.get(&e) {
        Some(h) => h.clone(),
        None => nvf_play::fade::persistent_material(handle, drawing, fading, holed, projected).clone(),
    };
    // Beneath a holed or projected copy an edit in place would not be seen (their owners copy
    // the material again when the mark's source changes): a fresh copy then (#5134). Only a
    // mark naming the copy worn counts (the material resolved through it differs).
    let marked = !made_now.contains_key(&e) && *nvf_play::fade::persistent_material(handle, drawing, fading, None, None) != source;
    let h = match owned.get(&e).filter(|h| **h == source && !marked).cloned() {
        Some(h) => {
            if let Some(mut m) = assets.get_mut(&h) {
                mutate(&mut m);
            }
            h
        }
        None => {
            let Some(mut m) = assets.get(&source).cloned() else { return };
            mutate(&mut m);
            let h = assets.add(m);
            owned.insert(e, h.clone());
            made_now.insert(e, h.clone());
            h
        }
    };
    nvf_play::fade::put_own_material(commands, e, h, handle, drawing, fading, holed, projected);
}

/// Drop the private material copies (`Memory::owned`) that `keep` no longer wants: their
/// shape despawned, or something else's material is on it now.
fn prune_owned(owned: &mut HashMap<Entity, Handle<NifMaterial>>, keep: impl Fn(Entity, &Handle<NifMaterial>) -> bool) {
    owned.retain(|e, h| keep(*e, h));
}

/// Whether shape `e` lives and wears `h` as its own material (seen through a mesh-terrain
/// blend, a fade's see-through copy and an effect shader's holed copy).
fn wears(drawn: &DrawnMaterials, e: Entity, h: &Handle<NifMaterial>) -> bool {
    drawn.get(e).is_ok_and(|(m, blend, drawing, fading, holed, projected)| {
        nvf_assets::nif_surface_blend::source_material(m, blend).is_some_and(|m| nvf_play::fade::persistent_material(m, drawing, fading, holed, projected) == h)
    })
}

/// A node transform a script set, held over the animation.
#[derive(Clone, Copy, Default)]
struct Held {
    translation: Option<Vec3>,
    rotation: Option<Quat>,
    scale: Option<f32>,
}

#[derive(Default)]
struct PendingHeld {
    model: Option<u64>,
    value: OrderedHeld,
}

/// Per-property chronology matters when different pending names later resolve to
/// one node, or an old pending request meets a newer already-bound request.
#[derive(Clone, Copy, Default)]
struct OrderedHeld {
    value: Held,
    order: [u64; 3],
}

/// Draw-only entities (the full-detail ring, `nvf_play::DrawOnly`) are not the game's: the
/// scripts' NIF functions never find them.
pub(crate) type Visuals<'w, 's> = Query<'w, 's, (Entity, &'static RefVisual, Option<&'static ChildOf>), (crate::lights::NotLightSource, Without<nvf_play::DrawOnly>)>;

/// Distinguish an explicit NIF rename from factory entity labels on actor roots.
/// The marker dies with the entity; it is not a FormId/name override for a new rig.
#[derive(Component)]
pub(crate) struct RenamedNifNode;

/// Marks a node entity created by `InsertNode` so `PlayerBody`'s `Animator` can bind
/// KF tracks targeting inserted attachment points (e.g. B42 Inject's `B42AttachPointL`)
/// without clobbering script-posed nodes that no clip drives [design].
#[derive(Component)]
pub(crate) struct InsertedNode;

/// Marks a node entity whose transform has been written by `nif_mirror` from a script
/// (`SetNifBlockTranslation`, `SetNifBlockRotation`, `SetNifBlockScale`) so `PlayerBody`
/// only walks live ECS transforms on sighting chains that scripts actually edited [design].
#[derive(Component)]
pub(crate) struct ScriptTransformedNode;

/// Marks a node a script holds a turn or a place on (SetNifBlockRotation,
/// SetNifBlockTranslation: the mirror's bound holds) for as long as the hold lives, so other
/// systems can ask it of a node: the third-person body motion stands down while a script
/// turns or moves the player's spine, neck or head, or a node above them
/// (`player_body::script_moves_body`) [design].
#[derive(Component)]
pub(crate) struct ScriptHeldNode;

pub(crate) type NodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static Name>,
        &'static mut Transform,
        Option<&'static Children>,
        Has<NifHidden>,
        Has<RenamedNifNode>,
        Option<&'static crate::nif_attachments::AttachedNode>,
        Has<ScriptTransformedNode>,
    ),
>;

/// The actors' rigs and both built player models.
pub(crate) type Rigs<'w, 's> = (Query<'w, 's, (Entity, &'static ActorRig)>, Option<Res<'w, crate::player_body::PlayerBody>>);

pub(crate) fn concrete_view(r: u32, view: ModelView) -> ModelView {
    if r != FormId::PLAYER_REF.0 { ModelView::Reference }
    else if view == ModelView::Reference { ModelView::ThirdPerson }
    else { view }
}

fn selected_player_rig<T>(view: ModelView, third: impl FnOnce() -> Option<T>, first: impl FnOnce() -> Option<T>) -> Option<T> {
    if view == ModelView::FirstPerson { first() } else { third() }
}

/// Borrowed view of an actor or player rig for per-frame mirror lookups without cloning
/// `ActorRig` [design].
#[derive(Clone, Copy)]
struct RigRef<'a> {
    root: Entity,
    skel: &'a std::sync::Arc<nvf_assets::actor::PreparedSkeleton>,
    nodes: &'a [Entity],
}

/// A reference's rig: borrowed root, skeleton, and node-entity mapping.
fn rig_ref_of<'a>(r: u32, view: ModelView, rigs: &'a Rigs) -> Option<RigRef<'a>> {
    let (actors, player) = rigs;
    if r == FormId::PLAYER_REF.0 {
        // Player callers resolve the current-view sentinel before selecting a rig.
        if view == ModelView::Reference { return None; }
        return player.as_deref().and_then(|p| {
            selected_player_rig(view, || p.script_rig_ref(false), || p.script_rig_ref(true))
                .map(|(root, skel, nodes)| RigRef { root, skel, nodes })
        });
    }
    actors
        .iter()
        .find(|(_, a)| a.reference == r)
        .map(|(root, a)| RigRef { root, skel: &a.skel, nodes: &a.nodes })
}

/// The root entity of a reference's drawing.
pub(crate) fn root_of(r: u32, view: ModelView, rigs: &Rigs, visuals: &Visuals) -> Option<Entity> {
    if let Some(rig) = rig_ref_of(r, view, rigs) {
        return Some(rig.root);
    }
    if r == FormId::PLAYER_REF.0 { return None; }
    visuals.iter().filter(|(_, v, _)| v.0 == r).find(|(_, _, p)| p.is_none_or(|p| visuals.get(p.parent()).map_or(true, |(_, v, _)| v.0 != r))).map(|(e, _, _)| e)
}

fn cached_visual_root(reference: u32, visuals: &Visuals, cache: &VisualRootCache) -> Option<Entity> {
    cache.entities(reference).iter().copied().find(|&entity| {
        visuals.get(entity).ok().is_some_and(|(_, visual, parent)| {
            visual.0 == reference
                && parent.is_none_or(|p| visuals.get(p.parent()).map_or(true, |(_, v, _)| v.0 != reference))
        })
    })
}

/// Cached root lookup for sibling systems (`nif_attachments`, `extra_camera`) [design].
pub(crate) fn root_of_cached(
    r: u32,
    view: ModelView,
    rigs: &Rigs,
    visuals: &Visuals,
    cache: Option<&VisualRootCache>,
) -> Option<Entity> {
    if let Some(rig) = rig_ref_of(r, view, rigs) {
        return Some(rig.root);
    }
    if r == FormId::PLAYER_REF.0 {
        return None;
    }
    if let Some(cache) = cache {
        return cached_visual_root(r, visuals, cache);
    }
    visuals
        .iter()
        .filter(|(_, v, _)| v.0 == r)
        .find(|(_, _, p)| p.is_none_or(|p| visuals.get(p.parent()).map_or(true, |(_, v, _)| v.0 != r)))
        .map(|(e, _, _)| e)
}

/// Zero-clone view of an actor's skeleton node names for per-frame mirror walks [design].
#[derive(Default)]
struct RigNamesRef<'a> {
    root: Option<Entity>,
    names: HashMap<Entity, &'a str>,
}

fn walk_ref(root: Entity, nodes: &NodeQuery, rig: &RigNamesRef<'_>) -> Vec<(Entity, Option<usize>)> {
    let mut out = Vec::new();
    let mut stack: Vec<(Entity, Option<usize>)> = Vec::new();
    let top = if rig.root == Some(root) {
        out.push((root, None));
        Some(0)
    } else {
        None
    };
    if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(root) {
        stack.extend(ch.iter().rev().map(|c| (c, top)));
    }
    while let Some((e, parent)) = stack.pop() {
        let at = out.len();
        out.push((e, parent));
        if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(e) {
            stack.extend(ch.iter().rev().map(|c| (c, Some(at))));
        }
    }
    out
}

fn name_of_ref<'a>(e: Entity, nodes: &'a NodeQuery, rig: &RigNamesRef<'a>) -> &'a str {
    let node = nodes.get(e).ok();
    if let Some(name) = node.as_ref().filter(|n| n.4).and_then(|n| n.0) {
        return name.as_str();
    }
    if rig.root == Some(e) {
        if let Some(&n) = rig.names.get(&e) {
            return n;
        }
    }
    node.and_then(|n| n.0.map(|n| n.as_str())).or_else(|| rig.names.get(&e).copied()).unwrap_or("")
}

fn find_ref(root: Entity, name: &str, nodes: &NodeQuery, rig: &RigNamesRef<'_>) -> Option<Entity> {
    let mut ci_match = None;
    if rig.root == Some(root) {
        let n = name_of_ref(root, nodes, rig);
        if n == name {
            return Some(root);
        }
        if n.eq_ignore_ascii_case(name) {
            ci_match = Some(root);
        }
    }
    let mut stack: Vec<Entity> = Vec::new();
    if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(root) {
        stack.extend(ch.iter().rev());
    }
    while let Some(e) = stack.pop() {
        let n = name_of_ref(e, nodes, rig);
        if n == name {
            return Some(e);
        }
        if ci_match.is_none() && n.eq_ignore_ascii_case(name) {
            ci_match = Some(e);
        }
        if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(e) {
            stack.extend(ch.iter().rev());
        }
    }
    ci_match
}

/// The node entities under `root`, depth first, with their parent's index; an actor's
/// root first (its skeleton's root node), the rest under it.
fn walk(root: Entity, nodes: &NodeQuery, rig: &RigNames) -> Vec<(Entity, Option<usize>)> {
    let mut out = Vec::new();
    let mut stack: Vec<(Entity, Option<usize>)> = Vec::new();
    let top = if rig.root == Some(root) {
        out.push((root, None));
        Some(0)
    } else {
        None
    };
    if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(root) {
        stack.extend(ch.iter().rev().map(|c| (c, top)));
    }
    while let Some((e, parent)) = stack.pop() {
        let at = out.len();
        out.push((e, parent));
        if let Ok((_, _, Some(ch), _, _, _, _)) = nodes.get(e) {
            stack.extend(ch.iter().rev().map(|c| (c, Some(at))));
        }
    }
    out
}

/// An actor's skeleton node names, by entity (its node entities carry no `Name`), and its
/// root entity (named by the skeleton, not by the `Name` the spawn gives it).
#[derive(Default)]
pub(crate) struct RigNames {
    root: Option<Entity>,
    names: HashMap<Entity, String>,
}

impl RigNames {
    pub(crate) fn is_root(&self, e: Entity) -> bool {
        self.root == Some(e)
    }

    pub(crate) fn name_of(&self, e: Entity) -> Option<&str> {
        self.names.get(&e).map(String::as_str)
    }
}

pub(crate) fn rig_names(r: u32, view: ModelView, rigs: &Rigs) -> RigNames {
    rig_ref_of(r, view, rigs)
        .map(|rig| RigNames { root: Some(rig.root), names: rig.nodes.iter().zip(&rig.skel.names).filter_map(|(e, n)| n.clone().map(|n| (*e, n))).collect() })
        .unwrap_or_default()
}

/// A node's name: an actor root's from its skeleton, else its `Name`, else the rig's.
fn name_of(e: Entity, nodes: &NodeQuery, rig: &RigNames) -> String {
    let node = nodes.get(e).ok();
    if let Some(name) = node.as_ref().filter(|n| n.4).and_then(|n| n.0) {
        return name.as_str().to_string();
    }
    if rig.root == Some(e) {
        if let Some(n) = rig.names.get(&e) {
            return n.clone();
        }
    }
    node.and_then(|n| n.0.map(|n| n.as_str().to_string())).or_else(|| rig.names.get(&e).cloned()).unwrap_or_default()
}

/// The node of that name under `root`: exactly, else without regard to case.
pub(crate) fn find(root: Entity, name: &str, nodes: &NodeQuery, rig: &RigNames) -> Option<Entity> {
    let all = walk(root, nodes, rig);
    all.iter().map(|(e, _)| *e).find(|&e| name_of(e, nodes, rig) == name).or_else(|| all.iter().map(|(e, _)| *e).find(|&e| name_of(e, nodes, rig).eq_ignore_ascii_case(name)))
}

type HeldModels = HashMap<(u32, ModelView, String), Held>;

fn remember_transform(view: ModelView, edit: &SceneEdit, held: &mut HeldModels) -> bool {
    match edit {
        SceneEdit::Translation { r, node, v } => {
            held.entry((r.0, view, node.clone())).or_default().translation = Some(Vec3::from(*v));
        }
        SceneEdit::Rotation { r, node, v } => {
            let [x, y, z] = v.map(f32::to_radians);
            held.entry((r.0, view, node.clone())).or_default().rotation = Some(Quat::from_euler(EulerRot::ZYX, z, y, x));
        }
        SceneEdit::Scale { r, node, v } => {
            held.entry((r.0, view, node.clone())).or_default().scale = Some(*v);
        }
        _ => return false,
    }
    true
}

/// Fast-path hop budget for [`bound_entity`] before switching to a cycle-safe
/// visited-set upward traversal with no depth limit [design].
const BOUND_ANCESTOR_FAST_LIMIT: usize = 64;

pub(crate) fn is_rig_root(r: u32, view: ModelView, rigs: &Rigs, root: Entity) -> bool {
    rig_ref_of(r, view, rigs).is_some_and(|rig| rig.root == root)
}

/// Resolve an opaque published identity only inside the actual current model in `O(depth)`.
/// Entity bits include the generation; live query membership rejects stale rig
/// selections, and upward `ChildOf` ancestry rejects a node moved outside this model subtree.
pub(crate) fn bound_entity(
    root: Entity,
    identity: SceneIdentity,
    is_rig_root: bool,
    nodes: &NodeQuery,
    parents: &Query<&ChildOf>,
) -> Option<Entity> {
    if identity.model != root.to_bits() || nodes.get(root).is_err() {
        return None;
    }
    let entity = Entity::try_from_bits(identity.node)?;
    if nodes.get(entity).is_err() {
        return None;
    }
    if entity == root {
        return is_rig_root.then_some(entity);
    }
    let mut cur = entity;
    for _ in 0..BOUND_ANCESTOR_FAST_LIMIT {
        let Ok(parent) = parents.get(cur) else {
            return None;
        };
        let up = parent.parent();
        if up == root {
            return Some(entity);
        }
        if nodes.get(up).is_err() {
            return None;
        }
        cur = up;
    }
    // Deep hierarchy (> BOUND_ANCESTOR_FAST_LIMIT edges): continue upward with a
    // cycle-safe visited set so valid depths match `walk()` without an arbitrary cutoff.
    let mut visited = HashSet::new();
    visited.insert(cur);
    loop {
        let Ok(parent) = parents.get(cur) else {
            return None;
        };
        let up = parent.parent();
        if up == root {
            return Some(entity);
        }
        if nodes.get(up).is_err() || !visited.insert(up) {
            return None;
        }
        cur = up;
    }
}

fn hold_value(edit: &SceneEdit, held: &mut OrderedHeld, order: u64) -> bool {
    match edit {
        SceneEdit::Translation { v, .. } => {
            held.value.translation = Some(Vec3::from(*v));
            held.order[0] = order;
        }
        SceneEdit::Rotation { v, .. } => {
            let [x, y, z] = v.map(f32::to_radians);
            held.value.rotation = Some(Quat::from_euler(EulerRot::ZYX, z, y, x));
            held.order[1] = order;
        }
        SceneEdit::Scale { v, .. } => {
            held.value.scale = Some(*v);
            held.order[2] = order;
        }
        _ => return false,
    }
    true
}

fn merge_held(target: &mut OrderedHeld, source: OrderedHeld) {
    if source.value.translation.is_some() && source.order[0] > target.order[0] {
        target.value.translation = source.value.translation;
        target.order[0] = source.order[0];
    }
    if source.value.rotation.is_some() && source.order[1] > target.order[1] {
        target.value.rotation = source.value.rotation;
        target.order[1] = source.order[1];
    }
    if source.value.scale.is_some() && source.order[2] > target.order[2] {
        target.value.scale = source.value.scale;
        target.order[2] = source.order[2];
    }
}

/// A held rotation is in the scripts' angles, whose rotation is the transpose (the
/// inverse) of the one a node is drawn with (`fnv_game::nif_blocks::SceneNode::rotation`).
fn apply_value(entity: Entity, held: Held, nodes: &mut NodeQuery, commands: &mut Commands) -> bool {
    if held.translation.is_none() && held.rotation.is_none() && held.scale.is_none() {
        return false;
    }
    let Ok(mut t) = nodes.get_mut(entity) else {
        return false;
    };
    let mut changed = false;
    if let Some(v) = held.translation {
        if t.1.translation != v {
            t.1.translation = v;
            changed = true;
        }
    }
    if let Some(q) = held.rotation {
        let inv = q.inverse();
        if t.1.rotation != inv {
            t.1.rotation = inv;
            changed = true;
        }
    }
    if let Some(s) = held.scale {
        let vs = Vec3::splat(s);
        if t.1.scale != vs {
            t.1.scale = vs;
            changed = true;
        }
    }
    if !t.6 {
        commands.entity(entity).insert_if_new(ScriptTransformedNode);
    }
    changed
}

#[cfg(test)]
fn apply_held(root: Entity, node: &str, held: Held, nodes: &mut NodeQuery, rig: &RigNames, commands: &mut Commands) {
    if held.translation.is_none() && held.rotation.is_none() && held.scale.is_none() {
        return;
    }
    if let Some(entity) = find(root, node, nodes, rig) {
        apply_value(entity, held, nodes, commands);
    }
}

/// The material side of [`mirror`]: the data files, the shapes' materials, the assets.
type Materials<'w, 's> = (Option<Res<'w, GameData>>, DrawnMaterials<'w, 's>, Option<ResMut<'w, Assets<NifMaterial>>>);

/// The roots of created items (`nvf_play::dropped`) and the entities with children: an
/// item whose shapes hang straight from its root is drawn flat.
type Dropped<'w, 's> = (Query<'w, 's, (&'static nvf_play::dropped::DroppedRoot, Option<&'static nvf_play::dropped::DroppedModel>, Option<&'static Children>)>, Query<'w, 's, (), With<Children>>);

/// On the node of a light a script attached (JIP's AttachLight) to the player's or an actor's
/// model: it goes with them, so the bounce light's capture leaves it out of the room
/// (rtgi_collect/capture.rs) [design]. Said when it is attached, as the player's rigs hang under
/// the world's root and not under its reference.
#[derive(Component)]
pub(crate) struct OnActor;

/// Per-frame O(1) lookup index for [`mirror_game`], built with a single scan over
/// `rigs`, `dropped`, and `visuals` instead of rescanning every `RefVisual` for each
/// watched or edited reference (`O(V + R + D + W)` instead of `O(W * V)`).
#[derive(Default)]
struct MirrorIndex<'a> {
    player_third: Option<RigRef<'a>>,
    player_first: Option<RigRef<'a>>,
    rigs_by_ref: HashMap<u32, RigRef<'a>>,
    visual_roots: HashMap<u32, Entity>,
    flat_by_ref: HashMap<u32, String>,
}

impl<'a> MirrorIndex<'a> {
    fn build_from_cache(
        wanted_refs: &HashSet<u32>,
        rigs: &'a Rigs,
        visuals: &Visuals,
        (roots, nested): &Dropped,
        cache: &VisualRootCache,
    ) -> Self {
        if wanted_refs.is_empty() {
            return Self::default();
        }
        let (actors, player) = rigs;
        let (player_third, player_first) = if wanted_refs.contains(&FormId::PLAYER_REF.0) {
            match player.as_deref() {
                Some(p) => (
                    p.script_rig_ref(false).map(|(root, skel, nodes)| RigRef { root, skel, nodes }),
                    p.script_rig_ref(true).map(|(root, skel, nodes)| RigRef { root, skel, nodes }),
                ),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let mut rigs_by_ref = HashMap::new();
        for (e, a) in actors.iter() {
            if wanted_refs.contains(&a.reference) {
                rigs_by_ref
                    .entry(a.reference)
                    .or_insert(RigRef { root: e, skel: &a.skel, nodes: &a.nodes });
            }
        }
        let mut flat_by_ref = HashMap::new();
        for (d, m, ch) in roots.iter() {
            if wanted_refs.contains(&d.0)
                && !flat_by_ref.contains_key(&d.0)
                && ch.is_some_and(|c| c.iter().all(|e| !nested.contains(e)))
            {
                let m = m.map(|m| m.0.as_str()).unwrap_or_default();
                let m = m.get(..7).filter(|p| p.eq_ignore_ascii_case("meshes\\")).map_or(m, |_| &m[7..]).to_string();
                flat_by_ref.insert(d.0, m);
            }
        }
        let mut visual_roots = HashMap::new();
        for &r in wanted_refs {
            if r == FormId::PLAYER_REF.0 || rigs_by_ref.contains_key(&r) {
                continue;
            }
            if let Some(e) = cached_visual_root(r, visuals, cache) {
                visual_roots.insert(r, e);
            }
        }
        Self { player_third, player_first, rigs_by_ref, visual_roots, flat_by_ref }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn build(
        wanted_refs: &HashSet<u32>,
        rigs: &'a Rigs,
        visuals: &Visuals,
        (roots, nested): &Dropped,
    ) -> Self {
        if wanted_refs.is_empty() {
            return Self::default();
        }
        let (actors, player) = rigs;
        let (player_third, player_first) = if wanted_refs.contains(&FormId::PLAYER_REF.0) {
            match player.as_deref() {
                Some(p) => (
                    p.script_rig_ref(false).map(|(root, skel, nodes)| RigRef { root, skel, nodes }),
                    p.script_rig_ref(true).map(|(root, skel, nodes)| RigRef { root, skel, nodes }),
                ),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let mut rigs_by_ref = HashMap::new();
        for (e, a) in actors.iter() {
            if wanted_refs.contains(&a.reference) {
                rigs_by_ref
                    .entry(a.reference)
                    .or_insert(RigRef { root: e, skel: &a.skel, nodes: &a.nodes });
            }
        }
        let mut flat_by_ref = HashMap::new();
        for (d, m, ch) in roots.iter() {
            if wanted_refs.contains(&d.0)
                && !flat_by_ref.contains_key(&d.0)
                && ch.is_some_and(|c| c.iter().all(|e| !nested.contains(e)))
            {
                // The drop's path is under meshes already; the tables here take it without.
                let m = m.map(|m| m.0.as_str()).unwrap_or_default();
                let m = m.get(..7).filter(|p| p.eq_ignore_ascii_case("meshes\\")).map_or(m, |_| &m[7..]).to_string();
                flat_by_ref.insert(d.0, m);
            }
        }
        let needs_visuals = wanted_refs
            .iter()
            .any(|&r| r != FormId::PLAYER_REF.0 && !rigs_by_ref.contains_key(&r));
        let mut visual_roots = HashMap::new();
        if needs_visuals {
            for (e, v, p) in visuals.iter() {
                if !wanted_refs.contains(&v.0)
                    || v.0 == FormId::PLAYER_REF.0
                    || rigs_by_ref.contains_key(&v.0)
                    || visual_roots.contains_key(&v.0)
                {
                    continue;
                }
                if p.is_none_or(|p| visuals.get(p.parent()).map_or(true, |(_, pv, _)| pv.0 != v.0)) {
                    visual_roots.insert(v.0, e);
                }
            }
        }
        Self { player_third, player_first, rigs_by_ref, visual_roots, flat_by_ref }
    }

    fn rig_of(&self, r: u32, view: ModelView) -> Option<RigRef<'a>> {
        if r == FormId::PLAYER_REF.0 {
            if view == ModelView::Reference { return None; }
            return selected_player_rig(view, || self.player_third, || self.player_first);
        }
        self.rigs_by_ref.get(&r).copied()
    }

    fn root_of(&self, r: u32, view: ModelView) -> Option<Entity> {
        if let Some(rig) = self.rig_of(r, view) {
            return Some(rig.root);
        }
        if r == FormId::PLAYER_REF.0 { return None; }
        self.visual_roots.get(&r).copied()
    }

    fn is_rig_root(&self, r: u32, view: ModelView, root: Entity) -> bool {
        self.rig_of(r, view).is_some_and(|rig| rig.root == root)
    }

    fn rig_names_ref(&self, r: u32, view: ModelView) -> RigNamesRef<'a> {
        self.rig_of(r, view)
            .map(|rig| {
                let mut names = HashMap::with_capacity(rig.nodes.len());
                for (e, n) in rig.nodes.iter().zip(&rig.skel.names) {
                    if let Some(n) = n.as_deref() {
                        names.insert(*e, n);
                    }
                }
                RigNamesRef { root: Some(rig.root), names }
            })
            .unwrap_or_default()
    }

    fn drawn_flat(&self, r: u32) -> Option<&str> {
        self.flat_by_ref.get(&r).map(String::as_str)
    }
}

fn edit_ref(edit: &SceneEdit) -> Option<FormId> {
    match edit {
        SceneEdit::Translation { r, .. }
        | SceneEdit::Rotation { r, .. }
        | SceneEdit::Scale { r, .. }
        | SceneEdit::Flags { r, .. }
        | SceneEdit::ChildFlags { r, .. }
        | SceneEdit::Rename { r, .. }
        | SceneEdit::Remove { r, .. }
        | SceneEdit::Insert { r, .. }
        | SceneEdit::Attach { r, .. }
        | SceneEdit::Light { r, .. }
        | SceneEdit::Material { r, .. }
        | SceneEdit::AlphaProperty { r, .. }
        | SceneEdit::StencilProperty { r, .. }
        | SceneEdit::Particle { r, .. } => Some(*r),
        SceneEdit::ForModel { edit, .. } => edit_ref(edit),
    }
}

/// The model of `r` when it is a created item drawn as flat shapes (no node entities).
#[cfg(test)]
fn drawn_flat(r: u32, (roots, nested): &Dropped) -> Option<String> {
    roots.iter().find(|(d, _, ch)| d.0 == r && ch.is_some_and(|c| c.iter().all(|e| !nested.contains(e)))).map(|(_, m, _)| {
        // The drop's path is under meshes already; the tables here take it without.
        let m = m.map(|m| m.0.as_str()).unwrap_or_default();
        m.get(..7).filter(|p| p.eq_ignore_ascii_case("meshes\\")).map_or(m, |_| &m[7..]).to_string()
    })
}

/// The shapes' meshes, for SUP's NifBlockGetVerticles.
type Shapes<'w, 's> = (Query<'w, 's, &'static Mesh3d>, Option<Res<'w, Assets<Mesh>>>);

type ChangedNodes<'w, 's> = (
    Query<
        'w,
        's,
        (),
        Or<(
            Changed<Children>,
            Changed<Name>,
            Changed<RenamedNifNode>,
            Changed<crate::nif_attachments::AttachedNode>,
            Changed<ActorRig>,
        )>,
    >,
    Query<
        'w,
        's,
        (),
        Or<(
            Changed<NifHidden>,
            Changed<GlobalTransform>,
            Changed<Aabb>,
        )>,
    >,
    Query<
        'w,
        's,
        (),
        Or<(
            Changed<MeshMaterial3d<NifMaterial>>,
            Changed<crate::mesh_terrain_blend::BlendShape>,
            Changed<nvf_assets::nif_material::MaterialOverride>,
            Changed<nvf_play::fade::Fading>,
            Changed<nvf_assets::nif_material::HoledCopy>,
            Changed<nvf_assets::nif_material::ProjectedCopy>,
        )>,
    >,
);

#[derive(Default)]
struct RemovedSets {
    structure: HashSet<Entity>,
    visual: HashSet<Entity>,
    material: HashSet<Entity>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct RemovedMaterialNodes<'w, 's> {
    mesh_mat: RemovedComponents<'w, 's, MeshMaterial3d<NifMaterial>>,
    blend_shape: RemovedComponents<'w, 's, crate::mesh_terrain_blend::BlendShape>,
    mat_override: RemovedComponents<'w, 's, nvf_assets::nif_material::MaterialOverride>,
    fading: RemovedComponents<'w, 's, nvf_play::fade::Fading>,
    holed: RemovedComponents<'w, 's, nvf_assets::nif_material::HoledCopy>,
    projected: RemovedComponents<'w, 's, nvf_assets::nif_material::ProjectedCopy>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct RemovedNodes<'w, 's> {
    children: RemovedComponents<'w, 's, Children>,
    name: RemovedComponents<'w, 's, Name>,
    renamed: RemovedComponents<'w, 's, RenamedNifNode>,
    attached: RemovedComponents<'w, 's, crate::nif_attachments::AttachedNode>,
    transform: RemovedComponents<'w, 's, Transform>,
    rig: RemovedComponents<'w, 's, ActorRig>,
    hidden: RemovedComponents<'w, 's, NifHidden>,
    aabb: RemovedComponents<'w, 's, Aabb>,
    global_transform: RemovedComponents<'w, 's, GlobalTransform>,
    material: RemovedMaterialNodes<'w, 's>,
}

impl RemovedNodes<'_, '_> {
    fn drain_into(&mut self, out: &mut RemovedSets) {
        out.structure.extend(self.children.read());
        out.structure.extend(self.name.read());
        out.structure.extend(self.renamed.read());
        out.structure.extend(self.attached.read());
        out.structure.extend(self.transform.read());
        out.structure.extend(self.rig.read());
        out.visual.extend(self.hidden.read());
        out.visual.extend(self.aabb.read());
        out.visual.extend(self.global_transform.read());
        out.material.extend(self.material.mesh_mat.read());
        out.material.extend(self.material.blend_shape.read());
        out.material.extend(self.material.mat_override.read());
        out.material.extend(self.material.fading.read());
        out.material.extend(self.material.holed.read());
        out.material.extend(self.material.projected.read());
    }

    fn drain(&mut self) {
        self.children.read().for_each(drop);
        self.name.read().for_each(drop);
        self.renamed.read().for_each(drop);
        self.attached.read().for_each(drop);
        self.transform.read().for_each(drop);
        self.rig.read().for_each(drop);
        self.hidden.read().for_each(drop);
        self.aabb.read().for_each(drop);
        self.global_transform.read().for_each(drop);
        self.material.mesh_mat.read().for_each(drop);
        self.material.blend_shape.read().for_each(drop);
        self.material.mat_override.read().for_each(drop);
        self.material.fading.read().for_each(drop);
        self.material.holed.read().for_each(drop);
        self.material.projected.read().for_each(drop);
    }
}

#[allow(clippy::too_many_arguments)]
fn mirror(
    mut script: Option<ResMut<ScriptState>>,
    rigs: Rigs,
    visuals: Visuals,
    visual_cache: Option<Res<VisualRootCache>>,
    parents: Query<&ChildOf>,
    nodes: NodeQuery,
    changed_nodes: ChangedNodes,
    mut removed_nodes: RemovedNodes,
    commands: Commands,
    mut mem: Local<Memory>,
    materials: Materials,
    shapes: Shapes,
    extra: Extra,
    dropped: Dropped,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        removed_nodes.drain();
        mem.published_models.clear();
        mem.flat_published.clear();
        return;
    };
    mirror_game_impl(
        &mut rt.game,
        rigs,
        visuals,
        parents,
        nodes,
        Some(&changed_nodes),
        Some(&mut removed_nodes),
        commands,
        &mut mem,
        materials,
        shapes,
        extra,
        dropped,
        visual_cache.as_deref(),
    );
}

/// The real mirror producer, separated from ScriptState acquisition so authored
/// CPU controls can exercise the PlayerBody-to-script-to-ECS pipeline without a
/// game-data loader or renderer.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
fn mirror_game(
    game: &mut fnv_game::game::Game<'_>,
    rigs: Rigs,
    visuals: Visuals,
    parents: Query<&ChildOf>,
    nodes: NodeQuery,
    commands: Commands,
    mem: &mut Memory,
    materials: Materials,
    shapes: Shapes,
    extra: Extra,
    dropped: Dropped,
) {
    mirror_game_impl(game, rigs, visuals, parents, nodes, None, None, commands, mem, materials, shapes, extra, dropped, None);
}

#[allow(clippy::too_many_arguments)]
fn mirror_game_impl(
    game: &mut fnv_game::game::Game<'_>,
    rigs: Rigs,
    visuals: Visuals,
    parents: Query<&ChildOf>,
    mut nodes: NodeQuery,
    changed_nodes: Option<&ChangedNodes>,
    removed_nodes: Option<&mut RemovedNodes>,
    mut commands: Commands,
    mem: &mut Memory,
    (data, drawn, mut assets): Materials,
    (shapes, meshes): Shapes,
    (globals, boxes, mut particles, world, sim): Extra,
    dropped: Dropped,
    visual_cache: Option<&VisualRootCache>,
) {
    let Memory {
        logged,
        held,
        bound_held,
        pending_held,
        edit_order,
        tables,
        materials,
        alpha_props,
        stencil_props,
        owned,
        alpha_promoted_opaque,
        attachment_materials,
        attachment_alpha,
        attachment_stencil,
        props,
        files,
        flat_revision,
        flat_published,
        bounds_scratch,
        published_models,
        cache_epoch,
        #[cfg(test)]
        full_rebuilds,
        #[cfg(test)]
        fast_updates,
        held_nodes,
        held_nodes_now,
        watch,
    } = mem;
    *cache_epoch = cache_epoch.wrapping_add(1);
    let epoch = *cache_epoch;
    game.scene.use_separate_player_models();
    let edits = game.scene.take_targeted_edits();
    let mut dirty_refs: HashSet<u32> = HashSet::with_capacity(edits.len());
    for queued in &edits {
        if let Some(r) = edit_ref(&queued.edit) {
            dirty_refs.insert(r.0);
        }
    }
    let mut removed_sets = RemovedSets::default();
    if let Some(removed) = removed_nodes {
        removed.drain_into(&mut removed_sets);
    }
    // Collect watched refs and wanted vertices upfront so a single per-frame pass
    // indexes rigs, flat drops, and RefVisual roots for every ref touched this frame.
    // With the marked entities' index, only the watched references that can have a model
    // ([WatchedDrawn]); without it (tests) all of them.
    let mut watched: Vec<FormId> = match visual_cache {
        Some(cache) => watch.candidates(
            game.scene.watched_stamp(),
            game.scene.watched(),
            cache.refs_revision(),
            cache.references(),
            rigs.0.iter().map(|(_, a)| a.reference).chain(dropped.0.iter().map(|(d, _, _)| d.0)).chain([FormId::PLAYER_REF.0]),
        ),
        None => game.scene.watched().collect(),
    };
    let mut told_now: Vec<u32> = Vec::new();
    // The player's and created references' trees, every frame from the first, when the
    // load order's scripts use NIF block functions; a load order without them walks
    // only the watched trees (docs/design/nif-blocks.md, #2133, #5247).
    if game.scene.tells_created_trees() {
        let mut seen_watched: HashSet<u32> = watched.iter().map(|r| r.0).collect();
        let created = rigs.0.iter().map(|(_, a)| a.reference).filter(|r| r >> 24 == 0xFF).chain(dropped.0.iter().map(|(d, _, _)| d.0));
        for r in std::iter::once(FormId::PLAYER_REF.0).chain(created) {
            if seen_watched.insert(r) {
                watched.push(FormId(r));
            }
        }
    }
    let wanted: Vec<(FormId, String)> = game.scene.wanted_vertices().cloned().collect();
    // Fast path: when no scripts/mods hold, edit, watch, or query any NIF node trees and no
    // private mirrored materials/holds are live, drain removed entities and skip MirrorIndex,
    // HashSet allocations, and particle ref-set scans completely.
    if edits.is_empty()
        && held.is_empty()
        && pending_held.is_empty()
        && bound_held.is_empty()
        && watched.is_empty()
        && wanted.is_empty()
        && owned.is_empty()
        && attachment_materials.is_empty()
        && attachment_alpha.is_empty()
        && attachment_stencil.is_empty()
        && held_nodes.is_empty()
    {
        // No model was examined this epoch. Changed/Removed events may
        // expire before a watcher returns, so no cached tree is reusable.
        published_models.clear();
        return;
    }
    let mut wanted_refs: HashSet<u32> = HashSet::with_capacity(
        edits.len() + held.len() + pending_held.len() + bound_held.len() + watched.len() + wanted.len(),
    );
    for queued in &edits {
        if let Some(r) = edit_ref(&queued.edit) {
            wanted_refs.insert(r.0);
        }
    }
    wanted_refs.extend(held.keys().map(|(r, _, _)| *r));
    wanted_refs.extend(pending_held.keys().map(|(r, _, _)| *r));
    wanted_refs.extend(bound_held.keys().map(|(r, _, _)| *r));
    wanted_refs.extend(watched.iter().map(|r| r.0));
    wanted_refs.extend(wanted.iter().map(|(r, _)| r.0));
    let index = if wanted_refs.is_empty() {
        MirrorIndex::default()
    } else if let Some(visual_cache) = visual_cache {
        MirrorIndex::build_from_cache(&wanted_refs, &rigs, &visuals, &dropped, visual_cache)
    } else {
        MirrorIndex::build(&wanted_refs, &rigs, &visuals, &dropped)
    };
    let mut edits_rest = Vec::new();
    for queued in edits {
        let (view, edit) = queued.edit.into_model();
        let Some(r) = edit_ref(&edit) else { continue };
        let view = concrete_view(r.0, view);
        // File-only publications deliberately keep their original legacy contract:
        // transforms are remembered even when no RefVisual root can be resolved,
        // and non-transforms still reach the original name-based handlers below.
        if queued.target == SceneTarget::Legacy && index.drawn_flat(r.0).is_some() {
            if remember_transform(view, &edit, held) {
                *flat_revision = flat_revision.wrapping_add(1);
            } else {
                edits_rest.push((view, edit, None));
            }
            continue;
        }
        // Never wrap chronology and let an old entity request beat a later one.
        // The file-only legacy route above keeps its existing behavior.
        let Some(order) = edit_order.checked_add(1) else { continue };
        *edit_order = order;
        let root = index.root_of(r.0, view);
        if matches!(queued.target, SceneTarget::Legacy | SceneTarget::Model(_)) {
            let captured = match queued.target { SceneTarget::Model(model) => Some(model), _ => None };
            if captured.is_some_and(|model| root.is_none_or(|root| root.to_bits() != model || nodes.get(root).is_err())) {
                continue;
            }
            let name = match &edit {
                SceneEdit::Translation { node, .. } | SceneEdit::Rotation { node, .. }
                | SceneEdit::Scale { node, .. } => Some(node),
                _ => None,
            };
            if let Some(name) = name {
                let model = captured.or_else(|| root.filter(|root| nodes.get(*root).is_ok()).map(Entity::to_bits));
                let pending = pending_held.entry((r.0, view, name.clone())).or_default();
                // Acquiring the first root must retain the other TRS components
                // requested while cold. An explicit request in a new model replaces
                // a pending value from the old model; absence never unpins one.
                if let Some(model) = model {
                    if pending.model.is_some_and(|old| old != model) { pending.value = OrderedHeld::default(); }
                    pending.model = Some(model);
                }
                hold_value(&edit, &mut pending.value, order);
                continue;
            }
            // Main's prepublication structural edits are consume-once name lookups
            // on an already drawn root, never deferred destructive requests.
            if root.is_some() { edits_rest.push((view, edit, None)); }
            continue;
        }
        let Some(root) = root else { continue };
        let is_rig_root = index.is_rig_root(r.0, view, root);
        let entity = match queued.target {
            SceneTarget::Node(identity) => {
                let Some(entity) = bound_entity(root, identity, is_rig_root, &nodes, &parents) else { continue };
                if matches!(&edit, SceneEdit::Translation { .. } | SceneEdit::Rotation { .. } | SceneEdit::Scale { .. }) {
                    hold_value(&edit, bound_held.entry((r.0, view, identity)).or_default(), order);
                    continue;
                }
                entity
            }
            SceneTarget::Legacy | SceneTarget::Model(_) | SceneTarget::Missing => continue,
        };
        edits_rest.push((view, edit, Some(entity)));
    }
    let mut rig_cache: HashMap<(u32, ModelView), RigNamesRef<'_>> = HashMap::new();
    // The private material copies made in this drain, by shape (`SceneEdit::Material`).
    let mut made_now: HashMap<Entity, Handle<NifMaterial>> = HashMap::new();
    for (view, edit, entity) in edits_rest {
        let Some(r) = edit_ref(&edit) else { continue };
        let Some(root) = index.root_of(r.0, view) else { continue };
        // Cold compatibility and the legacy file path resolve once by name/index. Keeping
        // an absent entity is significant: particle/material handlers historically
        // did work before or without finding a concrete shape.
        let entity = entity.or_else(|| {
            let rig = rig_cache.entry((r.0, view)).or_insert_with(|| index.rig_names_ref(r.0, view));
            match &edit {
                SceneEdit::ChildFlags { node, child, .. } => find_ref(root, node, &nodes, rig)
                    .and_then(|p| nodes.get(p).ok().and_then(|(_, _, ch, _, _, _, _)| ch.and_then(|c| c.iter().nth(*child)))),
                SceneEdit::Insert { target, .. } | SceneEdit::Attach { target, .. } | SceneEdit::Light { target, .. } => find_ref(root, target, &nodes, rig),
                SceneEdit::Flags { node, .. } | SceneEdit::Rename { node, .. }
                | SceneEdit::Remove { node, .. } | SceneEdit::Material { node, .. }
                | SceneEdit::AlphaProperty { node, .. } | SceneEdit::StencilProperty { node, .. }
                | SceneEdit::Particle { node, .. } => find_ref(root, node, &nodes, rig),
                _ => None,
            }
        });
        match edit {
            SceneEdit::ForModel { .. } => {}
            SceneEdit::Translation { .. } | SceneEdit::Rotation { .. } | SceneEdit::Scale { .. } => {}
            // Published ChildFlags captures the actual child identity; the cold
            // compatibility branch resolves its name/index once above.
            SceneEdit::Flags { flags, .. } | SceneEdit::ChildFlags { flags, .. } => {
                if let Some(entity) = entity {
                    commands.queue(move |world: &mut World| {
                        let Ok(mut node) = world.get_entity_mut(entity) else { return };
                        let visibility = if flags & 1 != 0 {
                            node.insert(NifHidden);
                            Visibility::Hidden
                        } else {
                            node.remove::<NifHidden>();
                            Visibility::Inherited
                        };
                        let next_rev = node.get::<NifHiddenRevision>().map_or(1, |r| r.0.wrapping_add(1));
                        node.insert(NifHiddenRevision(next_rev));
                        if !node.get_mut::<crate::player_body::BipedShape>().is_some_and(|mut shape| shape.remember_visibility(visibility)) {
                            node.insert(visibility);
                        }
                    });
                }
            }
            SceneEdit::Rename { node, to, .. } => {
                if let Some(entity) = entity {
                    commands.entity(entity).insert((Name::new(to.clone()), RenamedNifNode));
                    if let Some(value) = held.remove(&(r.0, view, node)) {
                        held.insert((r.0, view, to), value);
                        *flat_revision = flat_revision.wrapping_add(1);
                    }
                }
            }
            SceneEdit::Remove { node, .. } => {
                if let Some(entity) = entity {
                    commands.entity(entity).despawn();
                    bound_held.retain(|(reference, model, identity), _| !(*reference == r.0 && *model == view && identity.node == entity.to_bits()));
                }
                if held.remove(&(r.0, view, node)).is_some() {
                    *flat_revision = flat_revision.wrapping_add(1);
                }
            }
            SceneEdit::Insert { name, as_parent, .. } => {
                let Some(t) = entity else { continue };
                let new = commands.spawn((Name::new(name), Transform::IDENTITY, Visibility::Inherited, InsertedNode)).id();
                if as_parent {
                    let above = parents.get(t).map(|p| p.parent()).unwrap_or(root);
                    commands.entity(above).add_child(new);
                    commands.entity(new).add_child(t);
                } else {
                    commands.entity(t).add_child(new);
                }
            }
            // The attachment producer consumed structural registration before this
            // mirror, with a deferred-command barrier before publication.
            SceneEdit::Attach { .. } => {}
            // JIP's AttachLight: a node of that name under the target at the offset, lit
            // by the LIGH's colour, brightness and radius as a muzzle flash's light is
            // (`crate::shot_fx`; docs/spec-notes/ext-unlisted-commands.md §2.1).
            SceneEdit::Light { target, name, light, offset, .. } => {
                let Some(t) = entity else { continue };
                let data = world.as_deref().and_then(|w| fnv_world::lighting::light_data(w.lo, w.schema, light.0));
                let new = commands.spawn((Name::new(name), Transform::from_translation(Vec3::from(offset)), Visibility::Inherited)).id();
                // Under the player's or an actor's node, said here: their rigs need not be above it.
                if r.0 == FormId::PLAYER_REF.0 || index.rig_of(r.0, view).is_some() {
                    commands.entity(new).insert(OnActor);
                }
                if let Some(l) = data.filter(|l| l.radius > 0.0) {
                    let color = crate::lights::display_color(l.color.map(|b| b as f32 / 255.0));
                    let intensity = crate::lights::lumens(l.fade.max(0.0), crate::sky::light_unit());
                    // It casts lamp shadows as a placed light does (`crate::light_shadows`).
                    commands.entity(new).insert((
                        PointLight { color, intensity, range: l.radius, shadow_maps_enabled: false, ..default() },
                        crate::light_shadows::ShadowSource(crate::light_shadows::SourceKind::Attached),
                    ));
                    info!("nif mirror: light {:08X} on {:08X}'s {target}, radius {:.0}", light.0, r.0, l.radius);
                }
                commands.entity(t).add_child(new);
            }
            // A placed or attached/overlay model's particle system of that name (or
            // emitting from a node of that name), changed while it lives (JohnnyGuitar's
            // SetNiPSysModifierValue / SetParticleEmitterSpawnRate). Attached nodes
            // mutate only their own instance's emitter, never a namesake placed system.
            SceneEdit::Particle { node, id, v, .. } => {
                let attached = entity.and_then(|e| nodes.get(e).ok()).and_then(|n| n.5).cloned();
                if let Some(attached) = attached {
                    let Some(owner) = attached.emitter_owner else { continue };
                    if let Some(p) = particles.as_deref_mut() {
                        for d in crate::particles::instance_systems(p, owner) {
                            if d.name.eq_ignore_ascii_case(&node) || d.emitter.object.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(&node)) {
                                crate::particles::set_script_value(d, id, v);
                            }
                        }
                    }
                    continue;
                }
                if let Some(p) = particles.as_deref_mut() {
                    for d in crate::particles::placed_systems(p, r.0) {
                        if d.name.eq_ignore_ascii_case(&node) || d.emitter.object.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(&node)) {
                            crate::particles::set_script_value(d, id, v);
                        }
                    }
                }
            }
            // The mirror has the value already; the shape is drawn with its own copy of
            // the material from now on [hypothesis: the original's change is this
            // reference's; the page's note puts an inventory reference's on the base].
            SceneEdit::Material { node, id, v, .. } => {
                // The player's base MODL is not an owned first-person shape source.
                // Refuse this unqualified path instead of borrowing third-person data.
                let attached = entity.and_then(|e| nodes.get(e).ok()).and_then(|n| n.5).cloned();
                let vals = if let Some(attached) = attached {
                    let Some(initial) = attached.material else { continue };
                    let values = attachment_materials.entry(entity.expect("attached entity")).or_insert(initial);
                    values[id] = v;
                    *values
                } else {
                    let start = if view != ModelView::FirstPerson {
                        data.as_deref().and_then(|d| {
                            let model = fnv_game::nif_blocks::model_of(game, r).unwrap_or_default();
                            let table = tables.entry(model.clone()).or_insert_with(|| material_table(d, &model));
                            let base = node.split(':').next().unwrap_or(&node);
                            table.get(&node).or_else(|| table.get(base)).copied()
                        })
                    } else {
                        None
                    }
                    .or_else(|| entity.and_then(|e| live_material_values(e, &drawn, assets.as_deref())));
                    let Some(start) = start else { continue };
                    let vals = materials.entry((r.0, view, node.clone())).or_insert(start);
                    vals[id] = v;
                    *flat_revision = flat_revision.wrapping_add(1);
                    *vals
                };
                let Some(e) = entity else { continue };
                let mut promoted = alpha_promoted_opaque.contains(&e);
                mutate_shape_material(e, &drawn, assets.as_deref_mut(), owned, &mut made_now, &mut commands, |m| {
                    set_material(m, &vals, id, &mut promoted);
                });
                if promoted {
                    alpha_promoted_opaque.insert(e);
                } else {
                    alpha_promoted_opaque.remove(&e);
                }
            }
            // Live NiAlphaProperty override (JohnnyGuitar's SetAlphaPropertyValue):
            // updates the drawn shape's private NifMaterial `alpha_mode` across items 0..=5.
            SceneEdit::AlphaProperty { node, item, v, .. } => {
                if item >= 6 { continue; }
                let attached = entity.and_then(|e| nodes.get(e).ok()).and_then(|n| n.5).cloned();
                let vals = if let Some(attached) = attached {
                    let Some(initial) = attached.source.alpha else { continue };
                    let values = attachment_alpha.entry(entity.expect("attached entity")).or_insert(initial);
                    if !fnv_game::nif_blocks::alpha_item_set(values, item, v) { continue; }
                    *values
                } else {
                    if view == ModelView::FirstPerson { continue; }
                    let Some(d) = data.as_deref() else { continue };
                    let model = fnv_game::nif_blocks::model_of(game, r).unwrap_or_default();
                    let table = props.entry(model.clone()).or_insert_with(|| property_table(d, &model));
                    let base = node.split(':').next().unwrap_or(&node);
                    let Some(start) = table.get(&node).or_else(|| table.get(base)).and_then(|p| p.0) else { continue };
                    let vals = alpha_props.entry((r.0, view, node.clone())).or_insert(start);
                    if !fnv_game::nif_blocks::alpha_item_set(vals, item, v) { continue; }
                    *vals
                };
                let Some(e) = entity else { continue };
                alpha_promoted_opaque.remove(&e);
                mutate_shape_material(e, &drawn, assets.as_deref_mut(), owned, &mut made_now, &mut commands, |m| {
                    set_alpha_property(m, &vals);
                });
            }
            // Live NiStencilProperty override (JohnnyGuitar's SetStencilPropertyValue):
            // updates the drawn shape's private NifMaterial `double_sided` / `cull_mode`
            // when drawMode (item 1) changes; other items (0, 2..=7) stay mirrored.
            SceneEdit::StencilProperty { node, item, v, .. } => {
                if item >= 8 { continue; }
                let attached = entity.and_then(|e| nodes.get(e).ok()).and_then(|n| n.5).cloned();
                let vals = if let Some(attached) = attached {
                    let Some(initial) = attached.source.stencil else { continue };
                    let values = attachment_stencil.entry(entity.expect("attached entity")).or_insert(initial);
                    if !fnv_game::nif_blocks::stencil_item_set(values, item, v) { continue; }
                    *values
                } else {
                    if view == ModelView::FirstPerson { continue; }
                    let Some(d) = data.as_deref() else { continue };
                    let model = fnv_game::nif_blocks::model_of(game, r).unwrap_or_default();
                    let table = props.entry(model.clone()).or_insert_with(|| property_table(d, &model));
                    let base = node.split(':').next().unwrap_or(&node);
                    let Some(start) = table.get(&node).or_else(|| table.get(base)).and_then(|p| p.1) else { continue };
                    let vals = stencil_props.entry((r.0, view, node.clone())).or_insert(start);
                    if !fnv_game::nif_blocks::stencil_item_set(vals, item, v) { continue; }
                    *vals
                };
                if item == 1 {
                    if let Some(e) = entity {
                        mutate_shape_material(e, &drawn, assets.as_deref_mut(), owned, &mut made_now, &mut commands, |m| {
                            set_stencil_property(m, &vals);
                        });
                    }
                }
            }
        }
    }
    // The held transforms, over this frame's pose.
    for (&(r, view, ref node), &h) in held.iter() {
        if h.translation.is_none() && h.rotation.is_none() && h.scale.is_none() {
            continue;
        }
        let Some(root) = index.root_of(r, view) else { continue };
        let rig = rig_cache.entry((r, view)).or_insert_with(|| index.rig_names_ref(r, view));
        if let Some(entity) = find_ref(root, node, &nodes, rig) {
            apply_value(entity, h, &mut nodes, &mut commands);
        }
    }
    // Name-based startup holds acquire a model as soon as it exists. They may
    // wait for a late child only in that model, then become concrete node holds.
    pending_held.retain(|&(r, view, ref name), pending| {
        let Some(root) = index.root_of(r, view) else { return pending.model.is_none() };
        if nodes.get(root).is_err() { return pending.model.is_none() }
        let model = root.to_bits();
        if pending.model.is_some_and(|captured| captured != model) { return false }
        pending.model = Some(model);
        let rig = rig_cache.entry((r, view)).or_insert_with(|| index.rig_names_ref(r, view));
        let Some(entity) = find_ref(root, name, &nodes, rig) else { return true };
        let identity = SceneIdentity { model, node: entity.to_bits() };
        let is_rig_root = rig.root == Some(root);
        if bound_entity(root, identity, is_rig_root, &nodes, &parents).is_none() { return true }
        let value = bound_held.entry((r, view, identity)).or_default();
        merge_held(value, pending.value);
        false
    });
    // An edit holds over animation only while this exact model/node lives. A
    // disappearance, immediate root replacement, child ABA or subtree departure expires it.
    bound_held.retain(|&(r, view, identity), value| {
        let Some(root) = index.root_of(r, view) else { return false };
        let is_rig_root = index.is_rig_root(r, view, root);
        let Some(entity) = bound_entity(root, identity, is_rig_root, &nodes, &parents) else { return false };
        apply_value(entity, value.value, &mut nodes, &mut commands);
        if value.value.translation.is_some() || value.value.rotation.is_some() {
            held_nodes_now.insert(entity);
        }
        true
    });
    // Mark the nodes a turn or a place is held on, writing only the changes.
    for &e in held_nodes_now.difference(held_nodes) {
        commands.entity(e).try_insert(ScriptHeldNode);
    }
    for &e in held_nodes.difference(held_nodes_now) {
        commands.entity(e).try_remove::<ScriptHeldNode>();
    }
    std::mem::swap(held_nodes, held_nodes_now);
    held_nodes_now.clear();
    attachment_materials.retain(|e, _| {
        let alive = nodes.get(*e).is_ok_and(|n| n.5.is_some());
        if !alive { owned.remove(e); }
        alive
    });
    attachment_alpha.retain(|e, _| {
        let alive = nodes.get(*e).is_ok_and(|n| n.5.is_some());
        if !alive { owned.remove(e); }
        alive
    });
    attachment_stencil.retain(|e, _| {
        let alive = nodes.get(*e).is_ok_and(|n| n.5.is_some());
        if !alive { owned.remove(e); }
        alive
    });
    // A private copy is kept only while its shape lives and still wears it (or took it in
    // this drain, the insert being deferred): a despawned shape's entry is never read again
    // and would hold the copy and its images for the session (#5134).
    prune_owned(owned, |e, h| made_now.contains_key(&e) || wears(&drawn, e, h));
    alpha_promoted_opaque.retain(|e| owned.contains_key(e));
    // The trees of the references scripts asked about.
    // Once scripts use the NIF functions (a reference was asked about; the set never
    // shrinks), the player's tree and those of references scripts created (actors placed
    // with PlaceAtMe, dropped items) are told every frame, watched or not: the original
    // has their 3D at once, so a script's first read finds it [observed: the nif-blocks
    // set's first reads of the player, of Doc's copy and of the pistol, #2132]. Any other
    // reference is told from the frame after a script first asks about it. A game whose
    // scripts never use them walks no tree here.
    let placed_particle_refs: HashSet<u32> = particles.as_deref().map(crate::particles::placed_ref_set).unwrap_or_default();
    let mut undrawn_new = 0usize;
    let mut undrawn_first: Option<u32> = None;
    for r in watched {
        let views: &[ModelView] = if r == FormId::PLAYER_REF {
            &[ModelView::ThirdPerson, ModelView::FirstPerson]
        } else { &[ModelView::Reference] };
        if watch.seen.contains(&r.0) && (index.drawn_flat(r.0).is_some() || views.iter().any(|v| index.root_of(r.0, *v).is_some())) {
            told_now.push(r.0);
        }
        if let Some(model) = index.drawn_flat(r.0) {
            for &view in views {
                published_models.remove(&(r.0, view));
            }
            if flat_published.get(&r.0).is_some_and(|(m, rev)| m == model && *rev == *flat_revision)
                && game.scene.has_tree(r, ModelView::Reference)
            {
                continue;
            }
            let Some(d) = data.as_deref() else { continue };
            let file = files.entry(model.to_string()).or_insert_with(|| file_tree(d, model));
            let table = tables.entry(model.to_string()).or_insert_with(|| material_table(d, model));
            let tree = file_scene(r, file, table, held, materials);
            if logged.insert(r.0 ^ 0x4000_0000) {
                info!("nif mirror: {:08X} told from its model file {model:?} (drawn flat), {} nodes, first {:?}", r.0, tree.len(), tree.iter().take(4).map(|n| n.name.as_str()).collect::<Vec<_>>());
            }
            game.scene.set_tree(r, tree);
            flat_published.insert(r.0, (model.to_string(), *flat_revision));
            continue;
        }
        flat_published.remove(&r.0);
        for &view in views {
            let Some(root) = index.root_of(r.0, view) else {
                // Each such reference is counted once per run and told in one line per
                // frame below: a load order whose scripts give runtime nodes to thousands
                // of forms watches them all, and a line each flooded the log [design].
                if logged.insert(r.0) {
                    undrawn_new += 1;
                    undrawn_first.get_or_insert(r.0);
                }
                published_models.remove(&(r.0, view));
                game.scene.forget_model(r, view);
                // No first-person rig will come (the body failed or has none, or this run
                // draws no player body): what waits for it stops waiting (#7900).
                if r == FormId::PLAYER_REF && view == ModelView::FirstPerson && rigs.1.as_deref().is_none_or(|p| p.first_person_built() == Some(false)) {
                    game.scene.set_model_missing(r, view);
                }
                continue;
            };
            // A rig resource can outlive the root's drawable Transform query.
            // Observing that absence must not publish authority for a later node.
            if nodes.get(root).is_err() {
                published_models.remove(&(r.0, view));
                game.scene.forget_model(r, view);
                continue;
            }
            // A player rig's root is told in the reference's own frame (its position and
            // angles), as the world positions compose it back (`fnv_game::nif_blocks::
            // node_place`): its pose, not the entity's transform, which the first-person
            // lens holds at the eye and the third person in the world. Without it a
            // first-person node's world position was the player's feet [observed: B42
            // True Leaning's `B42TLCamB` at the feet, its sideways ray along the ground].
            let posed = rigs.1.as_deref().filter(|_| r == FormId::PLAYER_REF).and_then(|p| p.posed_root(view == ModelView::FirstPerson));
            let placed = sim.as_deref().and_then(|s| s.world.peek(r)).map(|s| (s.pos, s.rot));
            let root_told = posed.zip(placed).map(|(p, (rp, ra))| root_in_reference(p, rp, ra));
            let rig_entry = index.rig_of(r.0, view);
            let is_rig_root = rig_entry.is_some_and(|rig| rig.root == root);
            let has_placed_particles = view != ModelView::FirstPerson && placed_particle_refs.contains(&r.0);
            let assets_changed = assets.as_ref().is_some_and(DetectChanges::is_changed);
            let mut resolved_model: Option<Option<String>> = None;
            // Fast path: check cached subtree entities without calling rig_names_ref or walk_ref.
            // Tier 1 skips Vec<SceneNode> rebuilding completely when nothing changed.
            // Tier 2 (animation-only / bound-only / hidden-only) reuses cached names, materials,
            // properties, and unchanged Euler angles without tree walks or hash lookups [design].
            if let (Some((changed_struct, changed_vis, changed_mat)), Some(cached)) =
                (changed_nodes, published_models.get_mut(&(r.0, view)))
            {
                let rig_matches = match (&cached.skel, rig_entry) {
                    (Some(cached_skel), Some(live)) => {
                        std::sync::Arc::ptr_eq(cached_skel, live.skel)
                            && cached.rig_nodes.as_slice() == live.nodes
                    }
                    (None, None) => cached.rig_nodes.is_empty(),
                    _ => false,
                };
                let key_meta_matches = !has_placed_particles
                    && !cached.key.has_placed_particles
                    && !dirty_refs.contains(&r.0)
                    && cached.key.root == root
                    && cached.key.is_rig_root == is_rig_root
                    && rig_matches
                    && cached.key.has_data == data.is_some()
                    && cached.key.has_assets == assets.is_some()
                    && game.scene.has_tree(r, view);
                if key_meta_matches && !cached.has_attached_emitters {
                    let mut struct_ok = !changed_struct.contains(root)
                        && !removed_sets.structure.contains(&root)
                        && !changed_mat.contains(root)
                        && !removed_sets.material.contains(&root);
                    let mut vis_bounds_changed = changed_vis.contains(root) || removed_sets.visual.contains(&root);
                    let mut any_transform_changed = false;
                    if struct_ok {
                        for (&(e, _), &had_transform) in cached.walked.iter().zip(&cached.walked_has_transform) {
                            if changed_struct.contains(e)
                                || removed_sets.structure.contains(&e)
                                || changed_mat.contains(e)
                                || removed_sets.material.contains(&e)
                            {
                                struct_ok = false;
                                break;
                            }
                            if !vis_bounds_changed && (changed_vis.contains(e) || removed_sets.visual.contains(&e)) {
                                vis_bounds_changed = true;
                            }
                            match nodes.get_mut(e) {
                                Ok(n) => {
                                    if !had_transform {
                                        struct_ok = false;
                                        break;
                                    }
                                    if n.1.is_changed() {
                                        any_transform_changed = true;
                                    }
                                }
                                Err(_) => {
                                    if had_transform {
                                        struct_ok = false;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if struct_ok {
                        // Resolve and verify current MODL before allowing Tier 1 so a same-root
                        // base/MODL replacement refreshes material and property tables immediately.
                        let model = if view == ModelView::FirstPerson { None }
                            else { fnv_game::nif_blocks::model_of(game, r) };
                        if model == cached.model {
                            let mat_ok = !cached.has_live_material_fallback || !assets_changed;
                            if !vis_bounds_changed
                                && !any_transform_changed
                                && mat_ok
                                && cached.key.root_told == root_told
                            {
                                cached.last_checked_epoch = epoch;
                                continue;
                            }
                            if vis_bounds_changed {
                                cached.bounds = compute_node_bounds(&cached.walked, &globals, &boxes, bounds_scratch);
                            }
                            let refresh_live_mats = cached.has_live_material_fallback && assets_changed;
                            let mut tree = Vec::with_capacity(cached.nodes.len());
                            let mut aborted = false;
                            for c in &mut cached.nodes {
                                let Ok((_, raw_t, _, hidden, _, _, _)) = nodes.get(c.entity) else {
                                    aborted = true;
                                    break;
                                };
                                let t = root_told.filter(|_| c.is_rig_root_node).unwrap_or(*raw_t);
                                let rotation = if t.rotation == c.last_rot {
                                    c.last_euler
                                } else {
                                    let (z, y, x) = t.rotation.inverse().to_euler(EulerRot::ZYX);
                                    let euler = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
                                    c.last_rot = t.rotation;
                                    c.last_euler = euler;
                                    euler
                                };
                                if refresh_live_mats && c.uses_live_material {
                                    c.material = if view == ModelView::FirstPerson {
                                        live_material_values(c.entity, &drawn, assets.as_deref()).map(|live| {
                                            (!materials.is_empty())
                                                .then(|| materials.get(&(r.0, view, c.shown.clone())).copied())
                                                .flatten()
                                                .unwrap_or(live)
                                        })
                                    } else {
                                        live_material_values(c.entity, &drawn, assets.as_deref())
                                    };
                                }
                                let info = NodeInfo {
                                    identity: Some(SceneIdentity { model: root.to_bits(), node: c.entity.to_bits() }),
                                    bound: cached.bounds[c.walked_index],
                                    emitter: None,
                                    alpha: c.alpha,
                                    stencil: c.stencil,
                                };
                                tree.push(SceneNode {
                                    name: c.shown.clone(),
                                    parent: c.parent,
                                    translation: t.translation.to_array(),
                                    rotation,
                                    scale: t.scale.x,
                                    flags: c.attached_flags_base | u32::from(hidden),
                                    material: c.material,
                                    info: Some(Box::new(info)),
                                });
                            }
                            if !aborted {
                                cached.key.root_told = root_told;
                                cached.last_checked_epoch = epoch;
                                #[cfg(test)]
                                {
                                    *fast_updates += 1;
                                }
                                game.scene.set_identified_model_for(r, view, root.to_bits(), tree);
                                continue;
                            }
                        }
                        resolved_model = Some(model);
                    }
                }
            }
            let rig = rig_cache.entry((r.0, view)).or_insert_with(|| index.rig_names_ref(r.0, view));
            let walked = walk_ref(root, &nodes, rig);
            let publish_key = PublishedModelKey {
                root,
                is_rig_root,
                root_told,
                node_count: walked.len(),
                has_data: data.is_some(),
                has_assets: assets.is_some(),
                has_placed_particles,
            };
            // Per-view cache keys do not establish per-view file ownership. Until
            // the first-person model's actual shape source is supplied, metadata
            // from MODL/placed systems of the reference is unavailable for that rig.
            let model = resolved_model.unwrap_or_else(|| {
                if view == ModelView::FirstPerson { None }
                else { fnv_game::nif_blocks::model_of(game, r) }
            });
            if let (Some(d), Some(m)) = (data.as_deref(), model.as_deref()) {
                tables.entry(m.to_string()).or_insert_with(|| material_table(d, m));
                props.entry(m.to_string()).or_insert_with(|| property_table(d, m));
            }
            let table = model.as_deref().and_then(|m| tables.get(m));
            let prop_table = model.as_deref().and_then(|m| props.get(m));
            let systems: Vec<(String, Option<String>, [f32; 21])> = if !has_placed_particles { Vec::new() } else { particles
                .as_deref_mut()
                .map(|p| crate::particles::placed_systems(p, r.0).into_iter().map(|d| (d.name.clone(), d.emitter.object.clone(), crate::particles::script_values(d))).collect())
                .unwrap_or_default() };
            let bounds = compute_node_bounds(&walked, &globals, &boxes, bounds_scratch);
            let mut attached_emitters: HashMap<Entity, Vec<EmitterSummary>> = HashMap::new();
            let mut has_attached_emitters = false;
            if let Some(p) = particles.as_deref_mut() {
                for &(e, _) in &walked {
                    if let Some(owner) = nodes.get(e).ok().and_then(|n| n.5).and_then(|a| a.emitter_owner) {
                        has_attached_emitters = true;
                        attached_emitters.entry(owner).or_insert_with(|| {
                            crate::particles::instance_systems(p, owner)
                                .into_iter()
                                .map(|d| (d.name.clone(), d.emitter.object.clone(), crate::particles::script_values(d)))
                                .collect()
                        });
                    }
                }
            } else {
                has_attached_emitters = walked.iter().any(|&(e, _)| nodes.get(e).ok().and_then(|n| n.5).and_then(|a| a.emitter_owner).is_some());
            }
            let mut seen: HashMap<CiStr<'_>, u32> = HashMap::with_capacity(walked.len());
            let mut walked_has_transform = Vec::with_capacity(walked.len());
            let mut cached_nodes = Vec::with_capacity(walked.len());
            let mut has_live_material_fallback = false;
            let mut tree: Vec<SceneNode> = Vec::with_capacity(walked.len());
            for (k, &(e, parent)) in walked.iter().enumerate() {
                let base = name_of_ref(e, &nodes, rig);
                let Ok((_, t, _, hidden, _, attached, _)) = nodes.get(e) else {
                    walked_has_transform.push(false);
                    continue;
                };
                walked_has_transform.push(true);
                let is_rig_root_node = k == 0 && rig.root == Some(e);
                let t = root_told.filter(|_| is_rig_root_node).unwrap_or(*t);
                // A name seen before gets ":0", ":1" … [observed: "Object", "Object:0"].
                let n = seen.entry(CiStr(base)).or_insert(0);
                let shown = if *n == 0 { base.to_string() } else { format!("{base}:{}", *n - 1) };
                *n += 1;
                // Told in the scripts' angles: the drawn rotation's inverse (`apply_value`).
                let (z, y, x) = t.rotation.inverse().to_euler(EulerRot::ZYX);
                let euler = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
                let mut uses_live_material = false;
                let material = if let Some(attached) = attached {
                    attachment_materials.get(&e).copied().or(attached.material)
                } else if view == ModelView::FirstPerson {
                    uses_live_material = drawn.get(e).is_ok_and(|(m, blend, ..)| m.is_some() || blend.is_some());
                    live_material_values(e, &drawn, assets.as_deref()).map(|live| {
                        (!materials.is_empty())
                            .then(|| materials.get(&(r.0, view, shown.clone())).copied())
                            .flatten()
                            .unwrap_or(live)
                    })
                } else {
                    let from_override = (!materials.is_empty())
                        .then(|| materials.get(&(r.0, view, shown.clone())).copied())
                        .flatten();
                    let from_table = from_override.or_else(|| table.and_then(|t| t.get(base)).copied());
                    from_table.or_else(|| {
                        uses_live_material = drawn.get(e).is_ok_and(|(m, blend, ..)| m.is_some() || blend.is_some());
                        live_material_values(e, &drawn, assets.as_deref())
                    })
                };
                has_live_material_fallback |= uses_live_material;
                let (alpha, stencil) = if let Some(attached) = attached {
                    (
                        attachment_alpha.get(&e).copied().or(attached.source.alpha),
                        attachment_stencil.get(&e).copied().or(attached.source.stencil),
                    )
                } else {
                    let (base_alpha, base_stencil) = prop_table.and_then(|p| p.get(base)).copied().unwrap_or_default();
                    (
                        (!alpha_props.is_empty()).then(|| alpha_props.get(&(r.0, view, shown.clone())).copied()).flatten().or(base_alpha),
                        (!stencil_props.is_empty()).then(|| stencil_props.get(&(r.0, view, shown.clone())).copied()).flatten().or(base_stencil),
                    )
                };
                let emitter = if let Some(attached) = attached {
                    attached.emitter_owner
                        .and_then(|owner| attached_emitters.get(&owner))
                        .and_then(|list| list.iter().find(|(n, o, _)| n.eq_ignore_ascii_case(base) || o.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(base))).map(|s| s.2))
                } else {
                    systems.iter().find(|(n, o, _)| n.eq_ignore_ascii_case(base) || o.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(base))).map(|s| s.2)
                };
                let attached_flags_base = attached.map_or(0, |n| n.source.flags & !1);
                let info = NodeInfo { identity: Some(SceneIdentity { model: root.to_bits(), node: e.to_bits() }), bound: bounds[k], emitter, alpha, stencil };
                cached_nodes.push(CachedSceneNode {
                    entity: e,
                    walked_index: k,
                    parent,
                    is_rig_root_node,
                    shown: shown.clone(),
                    attached_flags_base,
                    material,
                    alpha,
                    stencil,
                    uses_live_material,
                    last_rot: t.rotation,
                    last_euler: euler,
                });
                tree.push(SceneNode {
                    name: shown,
                    parent,
                    translation: t.translation.to_array(),
                    rotation: euler,
                    scale: t.scale.x,
                    flags: attached_flags_base | u32::from(hidden),
                    material,
                    info: Some(Box::new(info)),
                });
            }
            // A model drawn without its nodes' names, or without node entities (a cell model's,
            // TestTraps' pitching machine, #3128), is told from its file instead, as
            // a flat-drawn item is, so scripts and FireWeapon find its nodes by name.
            let unnamed = tree.iter().all(|n| n.name.is_empty() || n.name.starts_with(':'));
            if let (true, ModelView::Reference, Some(d), Some(model)) = (unnamed, view, data.as_deref(), model.as_deref()) {
                let file = files.entry(model.to_string()).or_insert_with(|| file_tree(d, model));
                if !file.is_empty() {
                    let table = tables.entry(model.to_string()).or_insert_with(|| material_table(d, model));
                    let tree = file_scene(r, file, table, held, materials);
                    if logged.insert(r.0 ^ 0x2000_0000) {
                        info!("nif mirror: {:08X} drawn without node names: told from its model file {model:?}, {} nodes, first {:?}", r.0, tree.len(), tree.iter().take(4).map(|n| n.name.as_str()).collect::<Vec<_>>());
                    }
                    published_models.remove(&(r.0, view));
                    game.scene.set_tree(r, tree);
                    continue;
                }
            }
            if logged.insert(r.0 | 0x8000_0000) {
                info!("nif mirror: {:08X} told, {} nodes, first {:?}", r.0, tree.len(), tree.iter().take(4).map(|n| n.name.as_str()).collect::<Vec<_>>());
            }
            #[cfg(test)]
            {
                *full_rebuilds += 1;
            }
            game.scene.set_identified_model_for(r, view, root.to_bits(), tree);
            if has_placed_particles {
                published_models.remove(&(r.0, view));
            } else {
                published_models.insert(
                    (r.0, view),
                    PublishedModelCache {
                        key: publish_key,
                        skel: rig_entry.map(|rig| std::sync::Arc::clone(rig.skel)),
                        rig_nodes: rig_entry.map_or_else(Vec::new, |rig| rig.nodes.to_vec()),
                        walked,
                        walked_has_transform,
                        nodes: cached_nodes,
                        bounds,
                        model,
                        has_live_material_fallback,
                        has_attached_emitters,
                        last_checked_epoch: epoch,
                    },
                );
            }
        }
    }
    published_models.retain(|_, c| c.last_checked_epoch == epoch && nodes.get(c.key.root).is_ok());
    watch.told = told_now;
    if let Some(first) = undrawn_first {
        info!("nif mirror: {undrawn_new} more watched reference(s) not drawn, first {first:08X}");
    }
    // The vertices of the shapes scripts asked about (SUP's NifBlockGetVerticles), in the
    // shape's own space as its mesh holds them; none for a mesh kept on the GPU only
    // [hypothesis: a skinned shape's are its bind pose].
    for (r, node) in wanted {
        let view = concrete_view(r.0, ModelView::Reference);
        let verts = index
            .root_of(r.0, view)
            .and_then(|root| {
                let rig = rig_cache.entry((r.0, view)).or_insert_with(|| index.rig_names_ref(r.0, view));
                find_ref(root, &node, &nodes, rig)
            })
            .and_then(|e| shapes.get(e).ok())
            .and_then(|m| meshes.as_deref()?.get(&m.0))
            // `try_`: a mesh extracted to the render world gives none, where `attribute` panics (#2202).
            .and_then(|mesh| match mesh.try_attribute_option(Mesh::ATTRIBUTE_POSITION).ok()?? {
                bevy::mesh::VertexAttributeValues::Float32x3(v) => Some(v.clone()),
                _ => None,
            });
        game.scene.set_vertices(r, &node, verts);
    }
}


#[cfg(test)]
pub(crate) fn install_test_mirror(app: &mut App) {
    app.add_systems(PostUpdate, mirror.in_set(MirrorSystems));
}

#[cfg(test)]
#[path = "nif_mirror/player_models_tests.rs"]
mod player_models_tests;

#[cfg(test)]
#[path = "nif_mirror/bounds_and_cache_tests.rs"]
mod bounds_and_cache_tests;

#[cfg(test)]
#[path = "nif_attachments/tests.rs"]
mod attachment_tests;

#[cfg(test)]
#[path = "camera_overlay/tests.rs"]
mod camera_overlay_tests;

#[cfg(test)]
#[path = "nif_mirror/visual_index_tests.rs"]
mod visual_index_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// An opaque, single-sided material wearing a height map, as a set's `_p` puts it on.
    fn height_mapped(images: &mut Assets<Image>) -> NifMaterial {
        let mut m = NifMaterial::default();
        let legacy = nvf_assets::authored::LegacyLook {
            normal: None,
            specular: None,
            roughness: 0.5,
            reflectance: 0.5,
            metallic: 0.0,
            tangents: true,
            specular_tint: Color::WHITE,
            parallax: nvf_assets::authored::Parallax::default(),
            scripted_tint: None,
        };
        nvf_assets::authored::Parallax::height(images.add(Image::default()), 0.03).put(&mut m.base);
        m.extension.height_overlay = true;
        m.extension.legacy = Some(legacy);
        m
    }

    /// #5134: a despawned shape's private copy is dropped, so its last strong handle goes; a
    /// live shape wearing it keeps it.
    #[test]
    fn owned_copies_of_despawned_shapes_are_dropped() {
        let mut world = World::new();
        world.init_resource::<Assets<NifMaterial>>();
        let (kept, gone) = {
            let mut assets = world.resource_mut::<Assets<NifMaterial>>();
            (assets.add(NifMaterial::default()), assets.add(NifMaterial::default()))
        };
        let live = world.spawn(MeshMaterial3d(kept.clone())).id();
        let dead = world.spawn(MeshMaterial3d(gone.clone())).id();
        let gone_id = gone.id();
        let owned = HashMap::from([(live, kept.clone()), (dead, gone)]);
        world.despawn(dead);
        let owned_out = world
            .run_system_once(move |drawn: DrawnMaterials| {
                let mut out = owned.clone();
                prune_owned(&mut out, |e, h| wears(&drawn, e, h));
                out
            })
            .unwrap();
        assert_eq!(owned_out.keys().copied().collect::<Vec<_>>(), vec![live]);
        assert!(!owned_out.values().any(|h| h.id() == gone_id));
    }

    /// #5134 (d): a script's material edit while an effect shader's holes play goes to the
    /// material beneath the holed copy, as the mark's source, the holed copy staying worn (no
    /// frame without holes); the play copies the edited material (the old holed copy goes), a
    /// second edit makes a fresh private copy the play copies again, and the play's end gives
    /// the last edited material back, unholed.
    #[test]
    fn a_script_material_edit_during_holes_is_kept_when_the_play_ends() {
        fn edit(app: &mut App, e: Entity, owned: HashMap<Entity, Handle<NifMaterial>>, vals: [f32; 9], changed: usize) -> HashMap<Entity, Handle<NifMaterial>> {
            let mut owned_in = owned;
            app.world_mut()
                .run_system_once(move |drawn: DrawnMaterials, mut assets: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
                    let mut owned = std::mem::take(&mut owned_in);
                    let mut made_now = HashMap::new();
                    mutate_shape_material(e, &drawn, Some(&mut assets), &mut owned, &mut made_now, &mut commands, |m| {
                        let mut promoted = false;
                        set_material(m, &vals, changed, &mut promoted);
                    });
                    owned
                })
                .unwrap()
        }
        let worn = |app: &App, e: Entity| app.world().get::<MeshMaterial3d<NifMaterial>>(e).unwrap().0.clone();
        let mat = |app: &App, h: &Handle<NifMaterial>| app.world().resource::<Assets<NifMaterial>>().get(h).cloned();
        let mark = |app: &App, e: Entity| app.world().get::<nvf_assets::nif_material::HoledCopy>(e).map(|h| (h.source.clone(), h.copy.clone()));
        let (mut app, _files, mesh, own, _) = crate::effect_shaders::holes_fixture(0xFF00_0013);
        app.update();
        let first_holed = worn(&app, mesh);
        assert_eq!(mark(&app, mesh), Some((own.clone(), first_holed.clone())));

        let owned = edit(&mut app, mesh, HashMap::new(), [0.2, 0.3, 0.4, 0.9, 0.1, 0.2, 20.0, 1.0, 1.0], 3);
        let private = owned[&mesh].clone();
        assert_ne!(private, own);
        assert_ne!(private, first_holed, "the edit copies the material beneath the holed copy");
        assert_eq!(worn(&app, mesh), first_holed, "the holed copy stays worn until the play copies the edit");
        assert_eq!(mark(&app, mesh), Some((private.clone(), first_holed.clone())));
        app.update();
        let (source, holed) = mark(&app, mesh).expect("still holed");
        assert_eq!(source, private);
        assert_eq!(worn(&app, mesh), holed);
        assert!(mat(&app, &first_holed).is_none(), "the old holed copy is gone");
        let m = mat(&app, &holed).unwrap();
        assert_eq!(m.base.emissive, LinearRgba::rgb(0.9, 0.1, 0.2));
        assert!(m.extension.holes_texture.is_some());

        // A second edit makes a fresh private copy (one changed in place would not be seen
        // beneath the holed copy), and the play copies it again.
        let owned = edit(&mut app, mesh, owned, [0.2, 0.3, 0.4, 0.1, 0.8, 0.1, 20.0, 1.0, 1.0], 4);
        let second = owned[&mesh].clone();
        assert_ne!(second, private);
        assert_eq!(worn(&app, mesh), holed);
        app.update();
        let (source, holed) = mark(&app, mesh).expect("still holed");
        assert_eq!(source, second);
        assert_eq!(worn(&app, mesh), holed);
        assert_eq!(mat(&app, &holed).unwrap().base.emissive, LinearRgba::rgb(0.1, 0.8, 0.1));
        let private = second;

        app.world_mut().resource_mut::<crate::effect_shaders::PlaybackTestGame>().0.script_looks.shaders.clear();
        app.update();
        assert_eq!(worn(&app, mesh), private);
        let m = mat(&app, &private).expect("the edited material exists");
        assert!(m.extension.holes_texture.is_none());
        assert_eq!(m.base.emissive, LinearRgba::rgb(0.1, 0.8, 0.1));
        assert_eq!(m.base.alpha_mode, AlphaMode::Opaque);
        assert!(mark(&app, mesh).is_none());
    }

    /// A live alpha or stencil edit that makes the shape blended or double-sided takes its
    /// height map off (#5134); back to opaque, it stays off.
    #[test]
    fn alpha_and_stencil_edits_recheck_the_height_map() {
        let mut images = Assets::<Image>::default();
        let baseline = nvf_assets::authored::Parallax::default();
        // Blend on (flags bit 0, source 6 / destination 7): blended.
        let mut m = height_mapped(&mut images);
        set_alpha_property(&mut m, &[(1 | (6 << 1) | (7 << 5)) as f32, 0.0]);
        assert!(matches!(m.base.alpha_mode, AlphaMode::Blend));
        assert!(m.base.depth_map.is_none());
        assert!(!m.extension.height_overlay);
        assert_eq!(nvf_assets::authored::Parallax::of(&m.base), baseline, "the legacy look's parallax fields");
        // Back to opaque: one way, the height map is not put on again.
        set_alpha_property(&mut m, &[0.0, 0.0]);
        assert!(matches!(m.base.alpha_mode, AlphaMode::Opaque));
        assert!(m.base.depth_map.is_none());
        // Stencil draw mode 3 (both sides, flags bits 10-11).
        let mut m = height_mapped(&mut images);
        set_stencil_property(&mut m, &[(3 << 10) as f32, 0.0, 0.0]);
        assert!(m.base.double_sided);
        assert!(m.base.depth_map.is_none());
        assert!(!m.extension.height_overlay);
        // An edit that keeps it opaque and single-sided leaves it on.
        let mut m = height_mapped(&mut images);
        set_alpha_property(&mut m, &[0.0, 0.0]);
        set_stencil_property(&mut m, &[0.0, 0.0, 0.0]);
        assert!(m.base.depth_map.is_some());
    }

    /// The light in the air draws solid cores of some shapes (solid_cores.rs, #3032), loose
    /// entities of their own: switching it on and off leaves the shapes' components (their
    /// archetype) and children, the reference's root, the node walk and a dropped item's flat
    /// look as they were.
    #[test]
    fn the_lights_solid_cores_leave_the_model_as_it_is() {
        use crate::solid_cores::tests as cores;
        const R: u32 = 7;
        let mut app = cores::app(Some(true));
        let m = cores::add(&mut app, cores::tank());
        let plain = cores::add(&mut app, nvf_assets::nif_material(StandardMaterial::default()));
        // A reference drawn as two flat shapes of its cell, one with a core; one with nodes.
        let w = app.world_mut();
        let cell = w.spawn((Transform::IDENTITY, Visibility::Inherited)).id();
        let root = w.spawn((nvf_play::RefVisual(8), Transform::IDENTITY, Visibility::Inherited)).id();
        let item = w.spawn((nvf_play::dropped::DroppedRoot(9), nvf_play::dropped::DroppedModel("meshes\\item.nif".into()), Transform::IDENTITY, Visibility::Inherited)).id();
        let shapes = [(&m, cell, R), (&plain, cell, R), (&m, root, 8), (&m, item, 9)].map(|(m, parent, r)| {
            let e = cores::place(&mut app, m);
            app.world_mut().entity_mut(e).insert((nvf_play::RefVisual(r), Name::new("Shape"), ChildOf(parent)));
            e
        });
        app.world_mut().spawn((Transform::IDENTITY, Visibility::Inherited, Name::new("Below"), ChildOf(shapes[2])));
        let mut told = |on: bool| {
            app.insert_resource(crate::medium_air_demand::AirDraws(on));
            app.update();
            assert_eq!(cores::cores(&mut app).len(), if on { 3 } else { 0 });
            let w = app.world_mut();
            let kept = [cell, root, item, shapes[0], shapes[1], shapes[2], shapes[3]].map(|e| (w.entity(e).archetype().id(), w.get::<Children>(e).map(|c| c.to_vec())));
            let seen = w
                .run_system_once(move |rigs: Rigs, visuals: Visuals, nodes: NodeQuery, dropped: Dropped| {
                    let tops = [R, 8, 9].map(|r| root_of(r, ModelView::Reference, &rigs, &visuals));
                    let drawn: Vec<Entity> = visuals.iter().map(|v| v.0).collect();
                    (tops, drawn, walk(root, &nodes, &RigNames::default()), drawn_flat(9, &dropped))
                })
                .unwrap();
            (kept, seen)
        };
        let off = told(false);
        assert_eq!(off.1.2.len(), 2, "the shape and the node below it");
        assert_eq!(off.1.3.as_deref(), Some("item.nif"));
        for on in [true, false, true] {
            assert!(told(on) == off, "light {on}");
        }
    }

    /// #2981: a script's alpha-only edit writes every value back, glossiness included; on an
    /// authored material the set's roughness and reflectance stay, the glossiness goes to the
    /// legacy look and applies when the look is restored. A legacy material takes it at once.
    #[test]
    fn a_material_edit_keeps_an_authored_roughness_and_restores_the_scripted_gloss() {
        use nvf_assets::authored::{restore, LegacyLook, AUTHORED_MARK};
        let look = LegacyLook { normal: None, specular: None, roughness: 0.6, reflectance: 2.0, metallic: 0.0, tangents: true, specular_tint: Color::WHITE, parallax: Default::default(), scripted_tint: None };
        let mut m = nvf_assets::nif_material(StandardMaterial { perceptual_roughness: 0.8, reflectance: 0.5, ..default() });
        m.extension.emissive_rule.w = AUTHORED_MARK;
        m.extension.legacy = Some(look.clone());
        // Specular, emissive, glossiness 50, alpha 0.5 (the edit), emissive mult.
        let v = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 50.0, 0.5, 1.0];
        let mut promoted = false;
        set_material(&mut m, &v, 7, &mut promoted);
        assert_eq!((m.base.perceptual_roughness, m.base.reflectance, m.base.base_color.alpha()), (0.8, 0.5, 0.5));
        let scripted = nvf_assets::nif_spawn::gloss_roughness(50.0);
        let kept = m.extension.legacy.clone().unwrap();
        assert_eq!(kept.roughness, scripted);
        restore(&mut m, &kept);
        assert_eq!((m.base.perceptual_roughness, m.base.reflectance), (scripted, 2.0));
        // A legacy material: drawn and kept alike.
        let mut l = nvf_assets::nif_material(StandardMaterial::default());
        l.extension.legacy = Some(look);
        let mut promoted_l = false;
        set_material(&mut l, &v, 7, &mut promoted_l);
        assert_eq!((l.base.perceptual_roughness, l.extension.legacy.unwrap().roughness), (scripted, scripted));
        // No legacy look (no set possible): as before.
        let mut plain = nvf_assets::nif_material(StandardMaterial::default());
        let mut promoted_p = false;
        set_material(&mut plain, &v, 7, &mut promoted_p);
        assert_eq!(plain.base.perceptual_roughness, scripted);
    }

    /// #2981: Bevy draws `specular_tint x reflectance`, and the mirror writes the stored
    /// specular colour back on every edit. An alpha-only edit on an authored shape whose stored
    /// colour is black keeps the set's highlight (white tint) and leaves the black colour for
    /// the legacy look; a colour the script sets itself is drawn; a legacy shape takes the
    /// stored colour as before.
    #[test]
    fn an_alpha_edit_keeps_an_authored_highlight_whatever_the_stored_specular_colour() {
        use nvf_assets::authored::{restore, LegacyLook, AUTHORED_MARK};
        let look = LegacyLook { normal: None, specular: None, roughness: 0.6, reflectance: 2.0, metallic: 0.0, tangents: true, specular_tint: Color::WHITE, parallax: Default::default(), scripted_tint: None };
        let black = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 0.5, 1.0];
        let mut m = nvf_assets::nif_material(StandardMaterial { reflectance: 0.5, ..default() });
        m.extension.emissive_rule.w = AUTHORED_MARK;
        m.extension.legacy = Some(look.clone());
        let mut promoted = false;
        set_material(&mut m, &black, 7, &mut promoted);
        assert_eq!((m.base.specular_tint, m.base.reflectance), (Color::WHITE, 0.5), "the set's highlight stays");
        assert_eq!(m.base.base_color.alpha(), 0.5);
        let kept = m.extension.legacy.clone().unwrap();
        assert_eq!(kept.specular_tint, Color::linear_rgb(0.0, 0.0, 0.0));
        let mut restored = m.clone();
        restore(&mut restored, &kept);
        assert_eq!(restored.base.specular_tint, Color::linear_rgb(0.0, 0.0, 0.0), "the scripted colour applies once the set is off");
        // The script sets the colour itself: drawn at once, set or not.
        let red = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 0.5, 1.0];
        set_material(&mut m, &red, 0, &mut promoted);
        assert_eq!(m.base.specular_tint, Color::linear_rgb(1.0, 0.0, 0.0));
        // A legacy shape, and one with no legacy look: the stored colour, as before.
        let mut l = nvf_assets::nif_material(StandardMaterial::default());
        l.extension.legacy = Some(look);
        let mut promoted_l = false;
        set_material(&mut l, &black, 7, &mut promoted_l);
        let mut plain = nvf_assets::nif_material(StandardMaterial::default());
        let mut promoted_p = false;
        set_material(&mut plain, &black, 7, &mut promoted_p);
        for x in [&l, &plain] {
            assert_eq!(x.base.specular_tint, Color::linear_rgb(0.0, 0.0, 0.0));
        }
    }

    /// Runtime `SetMaterialPropertyValue` trait 7 (material alpha) below `1.0` promotes an
    /// `AlphaMode::Opaque` shape to `AlphaMode::Blend`, restores `AlphaMode::Opaque` when
    /// raised back to `>= 1.0`, and preserves pre-existing `Mask`/`Blend`/`Add` modes.
    #[test]
    fn runtime_material_alpha_promotes_opaque_to_blend_and_restores() {
        let mut opaque = nvf_assets::nif_material(StandardMaterial::default());
        assert_eq!(opaque.base.alpha_mode, AlphaMode::Opaque);
        let mut promoted = false;

        // Non-alpha edit (trait 3) leaves Opaque untouched even if v[7] < 1.0.
        let emissive_only = [0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 10.0, 0.4, 1.0];
        set_material(&mut opaque, &emissive_only, 3, &mut promoted);
        assert_eq!(opaque.base.alpha_mode, AlphaMode::Opaque);
        assert!(!promoted);

        // Trait 7 alpha < 1.0 (e.g. 0.0) promotes Opaque -> Blend.
        let fade_out = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 1.0];
        set_material(&mut opaque, &fade_out, 7, &mut promoted);
        assert_eq!(opaque.base.alpha_mode, AlphaMode::Blend);
        assert_eq!(opaque.base.base_color.alpha(), 0.0);
        assert!(promoted);

        // Trait 7 alpha >= 1.0 restores Opaque.
        let full_opaque = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 1.0, 1.0];
        set_material(&mut opaque, &full_opaque, 7, &mut promoted);
        assert_eq!(opaque.base.alpha_mode, AlphaMode::Opaque);
        assert_eq!(opaque.base.base_color.alpha(), 1.0);
        assert!(!promoted);

        // Pre-existing Mask, Blend, and Add modes are preserved across < 1.0 and >= 1.0 edits.
        for initial_mode in [AlphaMode::Mask(0.5), AlphaMode::Blend, AlphaMode::Add] {
            let mut mat = nvf_assets::nif_material(StandardMaterial {
                alpha_mode: initial_mode,
                ..default()
            });
            let mut mat_promoted = false;
            set_material(&mut mat, &fade_out, 7, &mut mat_promoted);
            assert_eq!(mat.base.alpha_mode, initial_mode);
            assert!(!mat_promoted);
            set_material(&mut mat, &full_opaque, 7, &mut mat_promoted);
            assert_eq!(mat.base.alpha_mode, initial_mode);
            assert!(!mat_promoted);
        }
    }

    #[test]
    fn first_person_equipped_shape_mirrors_live_material_and_promotes_opaque_only_when_edited() {
        let mut world = World::new();
        let mut assets = Assets::<NifMaterial>::default();
        let shared = assets.add(nvf_assets::nif_material(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 1.0),
            alpha_mode: AlphaMode::Opaque,
            ..default()
        }));
        let bone = world.spawn(Transform::IDENTITY).id();
        let edited_shape = world.spawn((Transform::IDENTITY, MeshMaterial3d(shared.clone()))).id();
        let untouched_shape = world.spawn((Transform::IDENTITY, MeshMaterial3d(shared.clone()))).id();
        world.insert_resource(assets);

        // Equipped/1P shapes absent from the actor's base MODL table read back their live
        // material values, while bone-only nodes return None.
        let mut vals = world
            .run_system_once(move |drawn: DrawnMaterials, assets: Res<Assets<NifMaterial>>| {
                assert_eq!(live_material_values(bone, &drawn, Some(&assets)), None);
                let live = live_material_values(edited_shape, &drawn, Some(&assets)).expect("drawn shape material");
                assert!((live[7] - 1.0).abs() < 1e-6);
                live
            })
            .unwrap();

        // Mutating trait 7 alpha < 1.0 on the edited shape clones its material, promotes
        // Opaque -> Blend, and leaves the untouched sibling opaque.
        vals[7] = 0.25;
        let mut owned = HashMap::new();
        let mut made_now = HashMap::new();
        let mut promoted = false;
        (owned, promoted) = world
            .run_system_once(move |drawn: DrawnMaterials, mut assets: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
                mutate_shape_material(edited_shape, &drawn, Some(&mut assets), &mut owned, &mut made_now, &mut commands, |m| {
                    set_material(m, &vals, 7, &mut promoted);
                });
                (std::mem::take(&mut owned), promoted)
            })
            .unwrap();
        assert!(promoted);
        let edited_handle = owned.get(&edited_shape).expect("private copy").clone();
        {
            let assets = world.resource::<Assets<NifMaterial>>();
            let edited_mat = assets.get(&edited_handle).unwrap();
            assert_eq!(edited_mat.base.alpha_mode, AlphaMode::Blend);
            assert!((edited_mat.base.base_color.alpha() - 0.25).abs() < 1e-6);
            let untouched_mat = assets.get(&shared).unwrap();
            assert_eq!(untouched_mat.base.alpha_mode, AlphaMode::Opaque);
            assert!((untouched_mat.base.base_color.alpha() - 1.0).abs() < 1e-6);
        }
        world
            .run_system_once(move |drawn: DrawnMaterials, assets: Res<Assets<NifMaterial>>| {
                let untouched = live_material_values(untouched_shape, &drawn, Some(&assets)).expect("untouched shape material");
                assert!((untouched[7] - 1.0).abs() < 1e-6);
            })
            .unwrap();

        // Raising alpha back to 1.0 restores Opaque on the promoted shape.
        vals[7] = 1.0;
        let mut made_now = HashMap::new();
        promoted = world
            .run_system_once(move |drawn: DrawnMaterials, mut assets: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
                mutate_shape_material(edited_shape, &drawn, Some(&mut assets), &mut owned, &mut made_now, &mut commands, |m| {
                    set_material(m, &vals, 7, &mut promoted);
                });
                promoted
            })
            .unwrap();
        assert!(!promoted);
        let assets = world.resource::<Assets<NifMaterial>>();
        let restored = assets.get(&edited_handle).unwrap();
        assert_eq!(restored.base.alpha_mode, AlphaMode::Opaque);
        assert!((restored.base.base_color.alpha() - 1.0).abs() < 1e-6);
        assert_eq!(assets.get(&shared).unwrap().base.alpha_mode, AlphaMode::Opaque);
    }

    /// #6760 review: `live_material_values` reads glossiness and specular tint from
    /// `extension.legacy` when present (preserving PBR-set materials) and inverts
    /// `gloss_roughness` via the exact inverse `2 / r^4 - 2`, so an alpha-only round trip
    /// leaves authored glossiness and specular unchanged.
    #[test]
    fn live_material_values_round_trip_preserves_glossiness_and_specular_on_legacy_and_pbr_materials() {
        use nvf_assets::authored::{LegacyLook, AUTHORED_MARK};

        // Exact inverse sanity across representative glossiness values and degenerate bounds.
        for g in [0.0_f32, 10.0, 25.0, 50.0, 100.0] {
            let r = nvf_assets::nif_spawn::gloss_roughness(g);
            assert!((roughness_gloss(r) - g).abs() < 1e-4, "gloss {g} -> r {r}");
        }
        assert_eq!(roughness_gloss(1.0), 0.0);
        assert_eq!(roughness_gloss(f32::NAN), 0.0);
        assert!(roughness_gloss(0.0).is_finite() && roughness_gloss(0.0) <= 1000.0);

        let vanilla_gloss = 10.0_f32;
        let vanilla_rough = nvf_assets::nif_spawn::gloss_roughness(vanilla_gloss);
        let legacy_spec = Color::linear_rgb(0.35, 0.55, 0.75);

        let mut world = World::new();
        let mut assets = Assets::<NifMaterial>::default();

        // 1. Plain legacy shape (no LegacyLook): roughness from gloss_roughness(10.0).
        let legacy_handle = assets.add(nvf_assets::nif_material(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 1.0),
            perceptual_roughness: vanilla_rough,
            specular_tint: legacy_spec,
            alpha_mode: AlphaMode::Opaque,
            ..default()
        }));
        let legacy_shape = world.spawn((Transform::IDENTITY, MeshMaterial3d(legacy_handle))).id();

        // 2. PBR-set shape: base holds the set's ORM roughness (0.9) and white specular tint,
        //    while extension.legacy holds the shape's legacy roughness and specular tint.
        let mut pbr_mat = nvf_assets::nif_material(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 1.0),
            perceptual_roughness: 0.9,
            specular_tint: Color::WHITE,
            alpha_mode: AlphaMode::Opaque,
            ..default()
        });
        pbr_mat.extension.emissive_rule.w = AUTHORED_MARK;
        pbr_mat.extension.legacy = Some(LegacyLook {
            normal: None,
            specular: None,
            roughness: vanilla_rough,
            reflectance: 2.0,
            metallic: 0.0,
            tangents: true,
            specular_tint: legacy_spec,
            parallax: Default::default(),
            scripted_tint: None,
        });
        let pbr_handle = assets.add(pbr_mat);
        let pbr_shape = world.spawn((Transform::IDENTITY, MeshMaterial3d(pbr_handle))).id();
        world.insert_resource(assets);

        // Both shapes report the exact authored glossiness (10.0) and legacy specular tint.
        let (mut legacy_vals, mut pbr_vals) = world
            .run_system_once(move |drawn: DrawnMaterials, assets: Res<Assets<NifMaterial>>| {
                let lv = live_material_values(legacy_shape, &drawn, Some(&assets)).expect("legacy live");
                let pv = live_material_values(pbr_shape, &drawn, Some(&assets)).expect("pbr live");
                (lv, pv)
            })
            .unwrap();
        for vals in [legacy_vals, pbr_vals] {
            assert!((vals[0] - 0.35).abs() < 1e-6);
            assert!((vals[1] - 0.55).abs() < 1e-6);
            assert!((vals[2] - 0.75).abs() < 1e-6);
            assert!((vals[6] - vanilla_gloss).abs() < 1e-4, "expected gloss {vanilla_gloss}, got {}", vals[6]);
            assert!((vals[7] - 1.0).abs() < 1e-6);
        }

        // Alpha-only round trip (trait 7 -> 0.4) leaves glossiness and specular tint unchanged
        // on both the legacy shape and the PBR-set shape.
        legacy_vals[7] = 0.4;
        pbr_vals[7] = 0.4;
        let mut owned = HashMap::new();
        let mut made_now = HashMap::new();
        owned = world
            .run_system_once(move |drawn: DrawnMaterials, mut assets: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
                let mut promoted_l = false;
                mutate_shape_material(legacy_shape, &drawn, Some(&mut assets), &mut owned, &mut made_now, &mut commands, |m| {
                    set_material(m, &legacy_vals, 7, &mut promoted_l);
                });
                let mut promoted_p = false;
                mutate_shape_material(pbr_shape, &drawn, Some(&mut assets), &mut owned, &mut made_now, &mut commands, |m| {
                    set_material(m, &pbr_vals, 7, &mut promoted_p);
                });
                std::mem::take(&mut owned)
            })
            .unwrap();

        let assets = world.resource::<Assets<NifMaterial>>();
        let edited_legacy = assets.get(owned.get(&legacy_shape).expect("legacy copy")).unwrap();
        assert!((edited_legacy.base.perceptual_roughness - vanilla_rough).abs() < 1e-6);
        assert_eq!(edited_legacy.base.specular_tint, legacy_spec);
        assert!((edited_legacy.base.base_color.alpha() - 0.4).abs() < 1e-6);

        let edited_pbr = assets.get(owned.get(&pbr_shape).expect("pbr copy")).unwrap();
        assert!((edited_pbr.base.perceptual_roughness - 0.9).abs() < 1e-6, "PBR base roughness stays untouched");
        assert_eq!(edited_pbr.base.specular_tint, Color::WHITE, "PBR base specular tint stays untouched");
        let kept = edited_pbr.extension.legacy.as_ref().expect("legacy look kept");
        assert!((kept.roughness - vanilla_rough).abs() < 1e-6, "legacy roughness stays unchanged");
        assert_eq!(kept.specular_tint, legacy_spec, "legacy specular tint stays unchanged");
        assert_eq!(kept.scripted_tint, None);
        assert!((edited_pbr.base.base_color.alpha() - 0.4).abs() < 1e-6);
    }

    #[test]
    fn a_light_source_is_not_a_references_root() {
        const R: u32 = 0x301;
        fn root(world: &mut World) -> Option<Entity> {
            world.run_system_once(|rigs: Rigs, visuals: Visuals| root_of(R, ModelView::Reference, &rigs, &visuals)).unwrap()
        }
        // Without a parent, so that each entity passes the test on its parent and only the
        // filter on light sources can leave it out.
        let mut world = World::new();
        world.spawn((PointLight::default(), RefVisual(R)));
        world.spawn((SpotLight::default(), RefVisual(R)));
        assert_eq!(root(&mut world), None, "its light sources alone");
        let drawn = world.spawn((Transform::IDENTITY, RefVisual(R))).id();
        assert_eq!(root(&mut world), Some(drawn), "not a light source beside it");
    }

    /// #2701: the full-detail ring's draw-only copy of a reference (`nvf_play::DrawOnly`) is
    /// never what the scripts' NIF functions find: only the loaded cell's own entity.
    #[test]
    fn a_draw_only_entity_is_not_a_references_root() {
        const R: u32 = 0x302;
        fn root(world: &mut World) -> Option<Entity> {
            world.run_system_once(|rigs: Rigs, visuals: Visuals| root_of(R, ModelView::Reference, &rigs, &visuals)).unwrap()
        }
        let mut world = World::new();
        world.spawn((Transform::IDENTITY, RefVisual(R), nvf_play::DrawOnly));
        assert_eq!(root(&mut world), None, "the ring's copy alone");
        assert_eq!(world.run_system_once(|v: Visuals| v.iter().count()).unwrap(), 0);
        let drawn = world.spawn((Transform::IDENTITY, RefVisual(R))).id();
        assert_eq!(root(&mut world), Some(drawn), "the loaded cell's entity");
    }

    #[test]
    fn explicitly_selected_player_root_does_not_fall_back_to_another_rig() {
        let mut world = World::new();
        let third = world.spawn(Transform::IDENTITY).id();
        let first = world.spawn(Transform::IDENTITY).id();
        assert_eq!(selected_player_rig(ModelView::ThirdPerson, || Some(third), || Some(first)), Some(third));
        assert_eq!(selected_player_rig(ModelView::FirstPerson, || Some(third), || Some(first)), Some(first));
        assert_eq!(selected_player_rig(ModelView::FirstPerson, || Some(third), || None::<Entity>), None);
        assert_eq!(selected_player_rig(ModelView::ThirdPerson, || None::<Entity>, || Some(first)), None);
    }

    #[test]
    fn legacy_default_is_third_person_and_explicit_selection_stays_concrete() {
        assert_eq!(concrete_view(FormId::PLAYER_REF.0, ModelView::Reference), ModelView::ThirdPerson);
        assert_eq!(concrete_view(FormId::PLAYER_REF.0, ModelView::FirstPerson), ModelView::FirstPerson);
        assert_eq!(concrete_view(0x301, ModelView::FirstPerson), ModelView::Reference);
    }

    #[test]
    fn tagged_held_edits_use_each_rigs_names_and_transform_entities() {
        let mut world = World::new();
        let third = world.spawn(Transform::IDENTITY).id();
        let first = world.spawn(Transform::IDENTITY).id();
        // Skeleton entities have no Name. Both rigs reuse the same authored bone
        // name; choosing the right rig's skeleton map matters as much as its root.
        let third_bone = world.spawn((Transform::from_xyz(30.0, 0.0, 0.0), ChildOf(third))).id();
        let first_bone = world.spawn((Transform::from_xyz(10.0, 0.0, 0.0), ChildOf(first))).id();
        let third_names = RigNames { root: Some(third), names: [(third, "ThirdRoot".into()), (third_bone, "SharedBone".into())].into() };
        let first_names = RigNames { root: Some(first), names: [(first, "FirstRoot".into()), (first_bone, "SharedBone".into())].into() };
        let mut held = HeldModels::new();
        for (view, edit) in [
            (ModelView::FirstPerson, SceneEdit::Translation { r: FormId::PLAYER_REF, node: "SharedBone".into(), v: [1.0, 2.0, 3.0] }),
            (ModelView::FirstPerson, SceneEdit::Scale { r: FormId::PLAYER_REF, node: "SharedBone".into(), v: 2.0 }),
            (ModelView::ThirdPerson, SceneEdit::Scale { r: FormId::PLAYER_REF, node: "SharedBone".into(), v: 3.0 }),
        ] {
            let (view, edit) = SceneEdit::ForModel { view, edit: Box::new(edit) }.into_model();
            assert!(remember_transform(view, &edit, &mut held));
        }
        assert_eq!(held.len(), 2, "one held entry per concrete player model");
        world.run_system_once(move |mut nodes: NodeQuery, mut commands: Commands| {
            for view in [ModelView::ThirdPerson, ModelView::FirstPerson] {
                let (root, names) = selected_player_rig(view, || Some((third, &third_names)), || Some((first, &first_names))).unwrap();
                assert_eq!(find(root, "SharedBone", &nodes, names), Some(if view == ModelView::FirstPerson { first_bone } else { third_bone }));
                apply_held(root, "SharedBone", held[&(FormId::PLAYER_REF.0, view, "SharedBone".into())], &mut nodes, names, &mut commands);
            }
        }).unwrap();
        assert_eq!(world.get::<Transform>(first_bone).unwrap().translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(world.get::<Transform>(third_bone).unwrap().translation, Vec3::new(30.0, 0.0, 0.0));
        assert_eq!(world.get::<Transform>(first_bone).unwrap().scale, Vec3::splat(2.0));
        assert_eq!(world.get::<Transform>(third_bone).unwrap().scale, Vec3::splat(3.0));
    }

    /// #3105: a script material edit (`mutate_shape_material`) made while a presence fade
    /// (or overlapping `SetActorAlpha`) runs targets the mesh's own persistent material,
    /// refreshes the see-through copy in place at the combined opacity, and survives after
    /// the fade ends.
    #[test]
    fn a_script_material_edit_during_a_fade_is_kept_after_the_fade_ends() {
        let mut world = World::new();
        world.init_resource::<Assets<NifMaterial>>();
        let mut mat = nvf_assets::nif_material(StandardMaterial::default());
        mat.extension.depth_write = true;
        let own = world.resource_mut::<Assets<NifMaterial>>().add(mat);
        let e = world.spawn(MeshMaterial3d(own.clone())).id();
        // Start both presence fade (0.5) and actor alpha (0.5) -> combined factor 0.25.
        nvf_play::fade::apply_factor(&mut world, e, nvf_play::fade::FadeChannel::Presence, Some(0.5));
        nvf_play::fade::apply_factor(&mut world, e, nvf_play::fade::FadeChannel::ActorAlpha, Some(0.5));
        let fade_copy = world.get::<nvf_play::fade::Fading>(e).unwrap().copy().clone();
        let mut owned = HashMap::new();
        let mut made_now = HashMap::new();
        // First script edit during the fade: emissive + alpha = 0.8 + glossiness.
        let vals = [0.2, 0.3, 0.4, 0.9, 0.1, 0.2, 20.0, 0.8, 1.0];
        let mut owned_out = std::mem::take(&mut owned);
        let mut made_out = std::mem::take(&mut made_now);
        world.run_system_once(move |drawn: DrawnMaterials, mut assets: ResMut<Assets<NifMaterial>>, mut commands: Commands| {
            mutate_shape_material(e, &drawn, Some(&mut assets), &mut owned_out, &mut made_out, &mut commands, |m| {
                let mut promoted = false;
                set_material(m, &vals, 3, &mut promoted);
            });
            // A second edit in the same frame updates the same private persistent copy.
            let vals2 = [0.2, 0.3, 0.4, 0.9, 0.5, 0.2, 20.0, 0.8, 1.0];
            mutate_shape_material(e, &drawn, Some(&mut assets), &mut owned_out, &mut made_out, &mut commands, |m| {
                let mut promoted = false;
                set_material(m, &vals2, 4, &mut promoted);
            });
            assert_eq!(owned_out.len(), 1);
        }).unwrap();
        let edited = world.get::<nvf_play::fade::Fading>(e).expect("still fading").original().clone();
        assert_ne!(edited, own, "edit created a private persistent material");
        // While fading: the see-through copy shows the edited emissive and 0.8 * 0.25 alpha.
        {
            let mats = world.resource::<Assets<NifMaterial>>();
            let drawn = mats.get(&fade_copy).unwrap();
            assert_eq!(drawn.base.emissive, LinearRgba::rgb(0.9, 0.5, 0.2));
            assert!((drawn.base.base_color.alpha() - 0.8 * 0.25).abs() < 1e-6);
            // The persistent material itself keeps full edited alpha (0.8) and opaque mode.
            let base = mats.get(&edited).unwrap();
            assert_eq!(base.base.emissive, LinearRgba::rgb(0.9, 0.5, 0.2));
            assert!((base.base.base_color.alpha() - 0.8).abs() < 1e-6);
            assert_eq!(base.base.alpha_mode, AlphaMode::Opaque);
            assert!(base.extension.depth_write);
        }
        // End both fades: the edited material is put back, not the pre-edit original.
        nvf_play::fade::apply_factor(&mut world, e, nvf_play::fade::FadeChannel::Presence, None);
        nvf_play::fade::apply_factor(&mut world, e, nvf_play::fade::FadeChannel::ActorAlpha, None);
        assert!(world.get::<nvf_play::fade::Fading>(e).is_none());
        assert_eq!(world.get::<MeshMaterial3d<NifMaterial>>(e).unwrap().0, edited);
        let final_mat = world.resource::<Assets<NifMaterial>>().get(&edited).unwrap();
        assert_eq!(final_mat.base.emissive, LinearRgba::rgb(0.9, 0.5, 0.2));
        assert!((final_mat.base.base_color.alpha() - 0.8).abs() < 1e-6);
        assert_eq!(final_mat.base.alpha_mode, AlphaMode::Opaque);
    }

    #[test]
    fn mirror_index_matches_root_of_and_drawn_flat_across_hierarchies_and_drops() {
        const PARENT_CHILD_REF: u32 = 0x401;
        const CHILD_UNDER_OTHER_REF: u32 = 0x402;
        const LIGHT_ONLY_REF: u32 = 0x403;
        const DRAW_ONLY_REF: u32 = 0x404;
        const FLAT_DROP_REF: u32 = 0xFF00_0010;
        const NESTED_DROP_REF: u32 = 0xFF00_0011;
        const MISSING_REF: u32 = 0x4200_1234;

        let mut world = World::new();
        // Hierarchy where parent and child share the same RefVisual: parent wins.
        let top = world.spawn((Transform::IDENTITY, RefVisual(PARENT_CHILD_REF))).id();
        world.spawn((Transform::IDENTITY, RefVisual(PARENT_CHILD_REF), ChildOf(top)));
        // RefVisual entity parented under a different RefVisual: still its own root.
        let nested_other = world.spawn((Transform::IDENTITY, RefVisual(CHILD_UNDER_OTHER_REF), ChildOf(top))).id();
        // Light-only and DrawOnly entities are excluded.
        world.spawn((PointLight::default(), RefVisual(LIGHT_ONLY_REF)));
        world.spawn((Transform::IDENTITY, RefVisual(DRAW_ONLY_REF), nvf_play::DrawOnly));
        // Flat dropped item (children have no children of their own).
        let flat_root = world.spawn((
            nvf_play::dropped::DroppedRoot(FLAT_DROP_REF),
            nvf_play::dropped::DroppedModel("Meshes\\weapons\\pistol.nif".into()),
        )).id();
        world.spawn((Transform::IDENTITY, ChildOf(flat_root)));
        // Nested dropped item (child has a grandchild, so not drawn flat).
        let nested_root = world.spawn((
            nvf_play::dropped::DroppedRoot(NESTED_DROP_REF),
            nvf_play::dropped::DroppedModel("meshes\\clutter\\box.nif".into()),
        )).id();
        let nested_mid = world.spawn((Transform::IDENTITY, ChildOf(nested_root))).id();
        world.spawn((Transform::IDENTITY, ChildOf(nested_mid)));

        let all_refs = [
            PARENT_CHILD_REF,
            CHILD_UNDER_OTHER_REF,
            LIGHT_ONLY_REF,
            DRAW_ONLY_REF,
            FLAT_DROP_REF,
            NESTED_DROP_REF,
            MISSING_REF,
            FormId::PLAYER_REF.0,
        ];
        world.run_system_once(move |rigs: Rigs, visuals: Visuals, dropped: Dropped| {
            let wanted: HashSet<u32> = all_refs.into_iter().collect();
            let index = MirrorIndex::build(&wanted, &rigs, &visuals, &dropped);
            for r in all_refs {
                for view in [ModelView::Reference, ModelView::ThirdPerson, ModelView::FirstPerson] {
                    assert_eq!(
                        index.root_of(r, view),
                        root_of(r, view, &rigs, &visuals),
                        "root mismatch for 0x{r:08X} ({view:?})",
                    );
                }
                assert_eq!(
                    index.drawn_flat(r).map(str::to_string),
                    drawn_flat(r, &dropped),
                    "drawn_flat mismatch for 0x{r:08X}",
                );
            }
            assert_eq!(index.root_of(PARENT_CHILD_REF, ModelView::Reference), Some(top));
            assert_eq!(index.root_of(CHILD_UNDER_OTHER_REF, ModelView::Reference), Some(nested_other));
            assert_eq!(index.root_of(LIGHT_ONLY_REF, ModelView::Reference), None);
            assert_eq!(index.root_of(DRAW_ONLY_REF, ModelView::Reference), None);
            assert_eq!(index.drawn_flat(FLAT_DROP_REF), Some("weapons\\pistol.nif"));
            assert_eq!(index.drawn_flat(NESTED_DROP_REF), None);
            assert_eq!(index.root_of(MISSING_REF, ModelView::Reference), None);
        }).unwrap();
    }

    #[test]
    fn mirror_index_handles_thousands_of_watched_undrawn_refs_and_scene_visuals() {
        let mut world = World::new();
        let mut expected_root = None;
        for i in 0..2_000u32 {
            let r = 0x0010_0000 + i;
            let parent = world.spawn((Transform::IDENTITY, RefVisual(r))).id();
            world.spawn((Transform::IDENTITY, RefVisual(r), ChildOf(parent)));
            if i == 1_500 {
                expected_root = Some((r, parent));
            }
        }
        let (drawn_ref, drawn_entity) = expected_root.unwrap();
        let mut wanted: HashSet<u32> = (0..1_600u32).map(|i| 0x4200_0000 + i).collect();
        wanted.insert(drawn_ref);

        world.run_system_once(move |rigs: Rigs, visuals: Visuals, dropped: Dropped| {
            let index = MirrorIndex::build(&wanted, &rigs, &visuals, &dropped);
            assert_eq!(index.root_of(drawn_ref, ModelView::Reference), Some(drawn_entity));
            assert_eq!(index.visual_roots.len(), 1, "unwatched scene visuals must not populate the index");
            for i in 0..1_600u32 {
                assert_eq!(index.root_of(0x4200_0000 + i, ModelView::Reference), None);
            }
        }).unwrap();
    }

    #[test]
    fn enable_separate_player_models_system_sets_host_flag_before_runtime_init() {
        let mut state = ScriptState::over_plugins(&[]);
        state.rt = None;
        assert!(!state.separate_player_models_enabled());

        let mut app = App::new();
        app.insert_resource(state).add_plugins(NifMirrorPlugin);
        app.world_mut().run_schedule(Startup);

        assert!(
            app.world().resource::<ScriptState>().separate_player_models_enabled(),
            "NifMirrorPlugin::enable_separate_player_models must record separate player models even while ScriptState::rt is None"
        );
    }
}
