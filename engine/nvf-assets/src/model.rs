//! Prepared static models: a NIF parsed once into a flat list of (mesh, material,
//! transform) so that thousands of references to the same model share GPU meshes and
//! materials (Bevy batches identical mesh/material pairs).
//!
//! Shapes whose object or ancestors are hidden (flag bit 0), editor markers and helper
//! geometry (see `Props::is_helper`) are dropped. Skinned shapes are drawn in their bind
//! pose: their vertices are stored in the shape's own space (docs/spec-notes/nif.md §6).
//!
//! Models with an embedded `Idle` (or, failing that, `SpecialIdle`) sequence also get a
//! [`Rig`]: their node hierarchy, spawned per reference so the sequence can move nodes
//! and skinned shapes (waving flags, windmills).

use crate::anim_play::{Clip, MaterialTarget, MaterialTrack, OwnCycle, Playing};
use crate::material_anim::{MaterialSlot, RigMaterials};
use crate::data::GameData;
use crate::nif_material::NifMaterial;
use crate::nif_spawn::{affine, is_editor_marker, shaded_model, shape_material_with, shape_props, to_bevy, AdmittedShape, NumericRejections, StoreTextures, TextureSource};
use crate::read_pool::ReadPriority;
use crate::texture::{worker_texture, worker_texture_exact, TextureCache, TextureSnapshot, TextureUsage, WorkerTextures};
use bevy::asset::AssetHandleProvider;
use bevy::image::CompressedImageFormats;
use bevy::tasks::{futures::check_ready, Task};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::DynamicSkinnedMeshBounds;
use bevy::ecs::system::SystemParam;
use bevy::image::CompressedImageFormatSupport;
use bevy::math::Affine3A;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use fnv_nif::anim::{geom_morphers, sequences, transform_track, value_track, BoolTrack, Channel, GeomMorpher, TransformTrack, ValueTrack};
use fnv_nif::scene::{scene_objects, segment_triangles, Decoded, SceneObject};
use fnv_nif::{NifFile, Struct};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub use fnv_world::alt_textures::AltTexture;
mod attachment;
pub mod geometry;
pub use attachment::ModelObject;

/// Compact CPU geometry kept on purely static, opaque/mask shapes so outer-ring and
/// distant cells can merge repeated `STAT`/`SCOL` meshes on worker threads without
/// duplicating GPU `Mesh` assets or re-reading BSAs.
#[derive(Debug)]
pub struct StaticShapeCpu {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    /// SpeedTree leaf card corner offsets (`UV_1`, local card-plane `[cx, cy]`) when
    /// offloaded to `OuterWorldGpu` (packed as f16x2 into `tangent_snorm8x4`).
    pub leaf_corners: Option<Vec<[f32; 2]>>,
    pub indices: Vec<u32>,
    /// Un-transformed local centroid (midpoint of AABB) for O(1) cell-quadrant bucketing.
    pub center: Vec3,
    /// Un-transformed local bounding sphere radius (half AABB diagonal) for shadow culling.
    pub radius: f32,
    /// Local-space AABB padding (tree sway / leaf-card reach) applied in `compute_world_bounds`.
    pub bounds_pad: f32,
}

impl StaticShapeCpu {
    /// Maximum vertices per individual shape kept for static batching; mega-meshes
    /// already warrant their own draw call.
    pub const MAX_SHAPE_VERTS: usize = 20_000;

    pub fn from_mesh(mesh: &Mesh) -> Option<Arc<Self>> {
        Self::from_mesh_with_limit(mesh, Self::MAX_SHAPE_VERTS)
    }

    /// Build CPU static geometry without the CPU-batching vertex cap (for GPU mega-buffer
    /// offload such as distant LOD object blocks).
    pub fn from_mesh_unbounded(mesh: &Mesh) -> Option<Arc<Self>> {
        Self::from_mesh_with_limit(mesh, usize::MAX)
    }

    fn from_mesh_with_limit(mesh: &Mesh, max_verts: usize) -> Option<Arc<Self>> {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let VertexAttributeValues::Float32x3(pos) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else {
            return None;
        };
        if pos.len() < 3 || pos.len() > max_verts {
            return None;
        }
        let VertexAttributeValues::Float32x3(norm) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)? else {
            return None;
        };
        if norm.len() != pos.len() {
            return None;
        }
        let indices: Vec<u32> = match mesh.indices()? {
            bevy::mesh::Indices::U32(v) => v.clone(),
            bevy::mesh::Indices::U16(v) => v.iter().map(|&i| i as u32).collect(),
        };
        if indices.len() < 3 || !indices.len().is_multiple_of(3) {
            return None;
        }
        let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) if v.len() == pos.len() => Some(v.clone()),
            Some(_) => return None,
            None => None,
        };
        let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) if v.len() == pos.len() => Some(v.clone()),
            Some(_) => return None,
            None => None,
        };
        let tangents = match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(v)) if v.len() == pos.len() => Some(v.clone()),
            Some(_) => return None,
            None => None,
        };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for &p in pos {
            let v = Vec3::from_array(p);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        Some(Arc::new(Self {
            positions: pos.clone(),
            normals: norm.clone(),
            uvs,
            colors,
            tangents,
            leaf_corners: None,
            indices,
            center: (lo + hi) * 0.5,
            radius: (hi - lo).length() * 0.5,
            bounds_pad: 0.0,
        }))
    }
}

#[derive(Debug, Clone)]
pub struct PreparedShape {
    pub mesh: Handle<Mesh>,
    pub material: Handle<NifMaterial>,
    /// Shape transform in NIF (game) space relative to the root node's own frame: the
    /// root's transform is not included (see [`PreparedModel::root`]).
    pub transform: Affine3A,
    pub name: Option<String>,
    /// Names of the nodes above the shape, nearest first, the root excluded (parts of
    /// a weapon model are shown, hidden and attached by them: animation.md §9.7).
    pub ancestors: Vec<String>,
    /// The node the shape is under ([`PreparedModel::nodes`]; `None`: the root) and its
    /// own transform below that node. `transform` is the nodes' transforms from the root
    /// down times this.
    pub node: Option<usize>,
    pub own: Affine3A,
    /// CPU copy of the mesh, kept only for models loaded with
    /// [`ModelCtx::model_with_cpu`]. GPU meshes are render-world only: once uploaded,
    /// their vertex data can no longer be read from the main world.
    pub cpu: Option<Arc<Mesh>>,
    /// Compact CPU geometry kept on static opaque/mask shapes for async outer-ring,
    /// active-cell, and distant static mesh batching.
    pub static_cpu: Option<Arc<StaticShapeCpu>>,
    /// Compact CPU geometry kept on small static `AlphaMode::Blend` shapes (decals, grime,
    /// cobwebs, window panes, `<= 2048` verts) for fine-grained `512 u` sub-cell batching.
    pub trans_cpu: Option<Arc<StaticShapeCpu>>,
    /// The triangles of each segment of a BSSegmentedTriShape, as ranges into the mesh's
    /// triangle list (`fnv_nif::scene::segment_triangles`); empty for other shapes. Object
    /// LOD blocks group their triangles by cell this way (docs/spec-notes/world.md §7).
    pub segments: Vec<std::ops::Range<usize>>,
    /// The shader property sets BSShaderFlags bit 29 "External_Emittance": a reference
    /// that names an emittance source (REFR XEMI) drives its colour.
    pub external_emittance: bool,
    /// Its material's stored glow and alpha, for clips that drive them (a held weapon's
    /// bulbs, `material_anim`).
    pub look: crate::material_anim::Look,
    /// The diffuse texture the shape names when it could not be loaded (as the NIF names
    /// it), so its material has no base texture: nvforever's distant LOD logs it (#3096).
    pub missing_diffuse: Option<String>,
    /// The number of its block in the file, the same in every variant of the model
    /// ([`geometry`]).
    pub block: u32,
}

#[derive(Debug, Clone, Default)]
pub struct PreparedModel {
    /// Typed extras from the source NIF, shared between prepared variants.
    pub extra_data: Arc<crate::NifExtraData>,
    /// Source graph for `model_for_attachment`, from that same cached decode.
    /// Ordinary/streamed models leave this empty.
    pub objects: Vec<ModelObject>,
    pub shapes: Vec<PreparedShape>,
    /// The root node's own transform. A placed reference's transform replaces it, so
    /// world references draw shapes at `reference ∘ shape.transform`; geometry drawn
    /// without a reference (LOD blocks) uses `root ∘ shape.transform` [observed:
    /// docs/spec-notes/world.md §4].
    pub root: Affine3A,
    /// Model-space bounds in NIF (game) space, root transform included.
    pub bounds: Option<(Vec3, Vec3)>,
    pub triangles: usize,
    /// Skinned shapes among `shapes` (drawn in their bind pose).
    pub skinned: usize,
    pub rig: Option<Rig>,
    /// The nodes below the root, parents before children: for callers that pose the
    /// model's nodes themselves (a weapon's moving parts, animation.md §9.8).
    pub nodes: Vec<ModelNode>,
    /// The file holds particle systems (`NiParticleSystem`, `BSStripParticleSystem`),
    /// read by `ModelCtx::particles` (a placed fire's flames).
    pub particles: bool,
    /// The first named point or spot light of the file, when a sequence of the rig
    /// drives it (docs/spec-notes/model-lights.md): where it hangs in the rig, so that the
    /// light of a LIGH reference can follow its model (nvforever `lights.rs`).
    pub light: Option<ModelLight>,
    /// Standalone light intensity animation for a LIGH source using this model.
    pub light_dimmer: Option<Arc<ModelLightDimmer>>,
    /// The file joins Havok bodies with constraints (a swinging trap's log and chains,
    /// a hanging lamp): its rig is built though no sequence moves it, so that the bodies
    /// can move its nodes (nvforever `swing_traps.rs`).
    pub jointed: bool,
    /// The file has two or more dynamic Havok bodies and no constraints: loose parts, a
    /// destroyed car's doors, hood and trunk (`vehicles\carhulk01.nif`) modelled where
    /// the blast throws them. Its rig is built too, so that the bodies can move its nodes
    /// once they fall (nvforever `wrecks.rs`).
    pub loose: bool,
    /// Where a door's handle stands, in model space below the root (as the shapes'
    /// `transform`): the middle of the slice across the model's width where it is
    /// thickest, when one slice is clearly thicker than the leaf around it (a knob or
    /// lever stands out of the face; [`handle_point`]). Read by nvforever's ajar door to
    /// hinge on the other edge [design, #8227].
    pub handle: Option<Vec3>,
}

/// An active standalone NiLightDimmerController and its target's rest values.
#[derive(Debug)]
pub struct ModelLightDimmer {
    values: Channel<1>,
    cycle: OwnCycle,
    fallback: f32,
    diffuse: Option<[f32; 3]>,
}

impl ModelLightDimmer {
    /// Prepare a float track with finite controller timing and a stored fallback dimmer.
    pub fn from_track(values: Channel<1>, cycle: OwnCycle, fallback: f32, diffuse: Option<[f32; 3]>) -> Option<Self> {
        if ![cycle.start, cycle.stop, cycle.phase, cycle.frequency, cycle.stop - cycle.start].into_iter().all(f32::is_finite)
            || cycle.stop < cycle.start
        {
            return None;
        }
        let fallback = if fallback.is_finite() { fallback } else { 1.0 };
        Some(Self { values, cycle, fallback, diffuse })
    }

    /// The nonnegative intensity multiplier after elapsed seconds of playback.
    pub fn at(&self, elapsed: f32) -> f32 {
        let t = self.cycle.time(elapsed);
        let sample = t.is_finite().then(|| self.values.sample(t)).flatten();
        sample.map_or(self.fallback, |v| v[0]).max(0.0)
    }

    /// The target's undimmed colour for a LIGH with a black DATA colour.
    pub fn diffuse(&self) -> Option<[f32; 3]> {
        self.diffuse
    }
}

/// A light inside a model whose colour or dimmer a sequence drives. Lights are not
/// scene objects (not rig nodes); the light hangs from its parent node.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelLight {
    /// The light's own name: the node name its sequences' tracks give (`object0`).
    pub name: String,
    /// The rig node listing it as a child (`None`: no node does).
    pub parent: Option<String>,
    /// Its transform under that node.
    pub local: Transform,
    /// Its stored diffuse colour and dimmer (nif.xml NiLight) [documented].
    pub diffuse: [f32; 3],
    pub dimmer: f32,
}

/// A node of a model below its root.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelNode {
    pub name: Option<String>,
    /// Index in [`PreparedModel::nodes`]; `None`: the root.
    pub parent: Option<usize>,
    /// Local transform in NIF (game) space.
    pub local: Affine3A,
    /// A `NiBillboardNode`: its billboard mode [documented: nif.xml BillboardMode].
    pub billboard: Option<u16>,
    /// A `BSValueNode`: its value, the node index of the ADDN whose particle effect it
    /// stands for [observed: the value is the number in the node's name `AddOnNode<n>`
    /// in every file looked at; docs/spec-notes/particles.md].
    pub addon: Option<i32>,
    /// A `BSDamageStage`: the model damage stages, lowest and highest, its children are
    /// shown at (its `min` and `max`, from the name `DamageStage<min>-<max>`)
    /// [documented: nif.xml BSRangeNode fields; hypothesis: their meaning,
    /// docs/spec-notes/destruction-stages.md].
    pub damage_stages: Option<(i32, i32)>,
}

/// How many of a file's Havok bodies are dynamic: motion systems 1 to 5, 8 and 9, as
/// `fnv_collide::nif::motion` reads them [documented: nif.xml hkMotionType].
fn dynamic_bodies(file: &NifFile, dec: &Decoded) -> usize {
    let motion = |i: usize| dec.blocks[i].as_ref().ok().and_then(|b| b.strukt("rigid_body_info")).and_then(|s| s.int("motion_system"));
    file.blocks.iter().enumerate().filter(|(i, b)| b.type_name.starts_with("bhkRigidBody") && is_dynamic_motion(motion(*i))).count()
}

/// Whether a body's stored motion system moves it under physics.
fn is_dynamic_motion(system: Option<i64>) -> bool {
    matches!(system, Some(1..=5 | 8 | 9))
}

/// The model damage stages node `i` of `nodes` is shown at: the overlap of the ranges of
/// the `BSDamageStage` nodes it is, or is below; `None`: at every stage.
pub fn damage_stages_of(nodes: &[ModelNode], i: usize) -> Option<(i32, i32)> {
    let mut out: Option<(i32, i32)> = None;
    let mut at = Some(i);
    while let Some(n) = at {
        if let Some((lo, hi)) = nodes[n].damage_stages {
            out = Some(out.map_or((lo, hi), |(a, b)| (a.max(lo), b.min(hi))));
        }
        at = nodes[n].parent;
    }
    out
}

/// A `NiBillboardNode` drawn as an entity of its own: its billboard mode and its rotation
/// in the file. nvforever turns it towards the camera each frame (`world::face_camera`,
/// docs/spec-notes/billboard-nodes.md): the glow cards of placed torches and fires, and
/// those of the effect models.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Billboard {
    pub mode: u16,
    pub bind: Quat,
}

/// The nearest billboard node at or above node `n` of `nodes` (`None`: under none, or
/// the root itself).
pub fn billboard_above(nodes: &[ModelNode], n: Option<usize>) -> Option<usize> {
    let mut at = n;
    while let Some(i) = at {
        if nodes[i].billboard.is_some() {
            return Some(i);
        }
        at = nodes[i].parent;
    }
    None
}

/// Whether a clip of the model scales node `name` (stored scale `stored`; `root`: the
/// model's root) so that its drawn scale is not the reference's scale alone (#8385,
/// `nif_spawn::Props::scale_animated`): a scale channel with keys (`keyed`, names in lower
/// case); a pose scale (`posed`) that differs from the stored one by more than
/// `nif_material::SOFT_SCALE_SAME`; and on the root any scale channel at all, a pose
/// equal to the stored scale included: a reference's transform replaces the root's, and
/// the pose then replaces that.
fn clip_scales_node(keyed: &HashSet<String>, posed: &[(String, f32)], name: Option<&str>, stored: f32, root: bool) -> bool {
    name.map(str::to_ascii_lowercase).is_some_and(|n| {
        keyed.contains(&n) || posed.iter().any(|(m, v)| *m == n && (root || (v - stored).abs() > crate::nif_material::SOFT_SCALE_SAME))
    })
}

/// Node `n`'s transform from the model's root (the root's own excluded, as in
/// [`PreparedShape::transform`]); `None`: the root, the identity.
pub fn node_from_root(nodes: &[ModelNode], n: Option<usize>) -> Affine3A {
    let mut m = Affine3A::IDENTITY;
    let mut at = n;
    while let Some(i) = at {
        m = nodes[i].local * m;
        at = nodes[i].parent;
    }
    m
}

/// The billboard nodes of a model drawn with its shapes baked (a placed model with no
/// node hierarchy of its own: render streaming's static path, a reference enabled by
/// script): each shape below a billboard node goes under an entity for that node, which
/// carries [`Billboard`] and so can turn, instead of being baked in the file's pose
/// (#2549). One per reference; a node's entity is made when a shape first needs it. A
/// billboard node below another is turned alone, the outer one staying baked.
#[derive(Default)]
pub struct BakedBillboards {
    made: HashMap<usize, Entity>,
}

impl BakedBillboards {
    /// Where shape `s` of `model`, placed by `rt` under `parent`, goes: `None` when it is
    /// under no billboard node (baked as before, `rt ∘ s.transform`); else the billboard
    /// node's entity (made the first time, under a holder at `rt ∘` the node's parent from
    /// the root) and the shape's transform below it. `tag` goes on the holder when it is
    /// made: render streaming's static path gives it the reference's `RefVisual`, so that
    /// what moves or redraws a reference by its drawn children of the cell (nvf-play
    /// moved.rs `follow`, destroyed.rs `swap_models`) takes the billboard's shapes along.
    pub fn place<B: Bundle>(&mut self, commands: &mut Commands, parent: Entity, model: &PreparedModel, rt: Affine3A, s: &PreparedShape, tag: B) -> Option<(Entity, Affine3A)> {
        let b = billboard_above(&model.nodes, s.node)?;
        let node = &model.nodes[b];
        let e = *self.made.entry(b).or_insert_with(|| {
            let above = rt * node_from_root(&model.nodes, node.parent);
            let holder = commands
                .spawn((
                    Transform::from_matrix(Mat4::from(above)),
                    Visibility::Inherited,
                    bevy::camera::visibility::NoCpuCulling,
                    tag,
                    ChildOf(parent),
                ))
                .id();
            let t = Transform::from_matrix(Mat4::from(node.local));
            commands
                .spawn((
                    t,
                    Visibility::Inherited,
                    bevy::camera::visibility::NoCpuCulling,
                    Billboard { mode: node.billboard.unwrap_or(0), bind: t.rotation },
                    ChildOf(holder),
                ))
                .id()
        });
        Some((e, node_from_root(&model.nodes, Some(b)).inverse() * s.transform))
    }

    /// How many billboard nodes were made.
    pub fn len(&self) -> usize {
        self.made.len()
    }

    pub fn is_empty(&self) -> bool {
        self.made.is_empty()
    }
}

/// Where a light model's light sits, as a transform from the model's root: its node
/// named `AttachLight` (or `AttachLight<n>`), with the nodes above it
/// (docs/spec-notes/model-lights.md §4). `None`: no such node.
pub fn attach_light(nodes: &[ModelNode]) -> Option<Affine3A> {
    let is_attach = |n: &ModelNode| {
        n.name.as_deref().is_some_and(|s| s.len() >= 11 && s[..11].eq_ignore_ascii_case("AttachLight") && s[11..].bytes().all(|b| b.is_ascii_digit()))
    };
    let mut at = Some(nodes.iter().position(is_attach)?);
    let mut t = Affine3A::IDENTITY;
    while let Some(n) = at {
        t = nodes[n].local * t;
        at = nodes[n].parent;
    }
    Some(t)
}

/// The nodes of a file below its roots, parents before children, and each one's index
/// by block.
pub fn model_nodes(objects: &[SceneObject]) -> (Vec<ModelNode>, HashMap<usize, usize>) {
    let by_block: HashMap<usize, &SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    let mut nodes = Vec::new();
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut queue: Vec<usize> = objects.iter().filter(|o| o.is_node && o.parent.is_none()).map(|o| o.block).collect();
    let mut i = 0;
    while i < queue.len() {
        let b = queue[i];
        i += 1;
        for &c in &by_block[&b].children {
            // An object listed by two nodes belongs to the first (`scene_objects`).
            let Some(co) = by_block.get(&c).filter(|co| co.is_node && co.parent == Some(b)) else { continue };
            if index.contains_key(&c) {
                continue;
            }
            index.insert(c, nodes.len());
            // The mode is the caller's to fill in (`ModelCtx::load`): it is not among
            // a scene object's fields.
            let billboard = (co.type_name == "NiBillboardNode").then_some(0);
            let addon = (co.type_name == "BSValueNode").then_some(-1);
            let damage_stages = (co.type_name == "BSDamageStage").then_some((0, i32::MAX));
            nodes.push(ModelNode { name: co.name.clone(), parent: index.get(&b).copied(), local: affine(&co.transform), billboard, addon, damage_stages });
            queue.push(c);
        }
    }
    (nodes, index)
}

/// The way down from the root to the first node with one of `names` (letter case
/// ignored): indices into `nodes`, the named node last.
pub fn node_path(nodes: &[ModelNode], names: &[&str]) -> Option<Vec<usize>> {
    let mut at = nodes.iter().position(|n| n.name.as_deref().is_some_and(|x| names.iter().any(|name| x.eq_ignore_ascii_case(name))));
    let mut path = Vec::new();
    while let Some(i) = at {
        path.push(i);
        at = nodes[i].parent;
    }
    path.reverse();
    (!path.is_empty()).then_some(path)
}

/// A node of a [`Rig`]; node 0 is the model root, whose own transform a placed
/// reference replaces (so it is the identity here).
#[derive(Debug, Clone)]
pub struct RigNode {
    pub name: Option<String>,
    pub parent: Option<usize>,
    /// Local transform in NIF (game) space.
    pub local: Transform,
    pub hidden: bool,
    /// A `NiBillboardNode`: its billboard mode; spawned with a [`Billboard`].
    pub billboard: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct RigShape {
    /// The node entity the mesh goes on.
    pub node: usize,
    pub mesh: Handle<Mesh>,
    pub material: Handle<NifMaterial>,
    /// Inverse bind poses and the joint nodes, for skinned shapes.
    pub skin: Option<(Handle<SkinnedMeshInverseBindposes>, Vec<usize>)>,
    /// The shape's name and its material's stored emissive colour, emissive multiplier
    /// and alpha: what a track that drives one of them leaves the others at
    /// (`crate::material_anim`).
    pub look: (String, [f32; 3], f32, f32),
    /// Its stored refraction strength (0 unless it refracts).
    pub refraction: f32,
    /// A clip of the rig drives the shape's material.
    pub animated: bool,
    /// [design, #2685] Manager morphs bound by sequence name, sampled per instance.
    pub morph: Option<Arc<crate::morph::SequenceMorph>>,
    /// As [`PreparedShape::block`].
    pub block: u32,
}

type IndexedRig = (Entity, Vec<(Entity, u32)>, HashMap<String, Entity>, Vec<Entity>);

impl RigShape {
    /// The shape's material slot ([`RigMaterials`]), drawn on `entity`.
    pub fn slot(&self, entity: Entity) -> MaterialSlot {
        let (name, emissive, mult, alpha) = self.look.clone();
        let mut slot = MaterialSlot::new(name, entity, self.material.clone(), emissive, mult, alpha);
        slot.refraction = self.refraction;
        slot
    }
}

/// A door model's "Open" and "Close" sequences (docs/spec-notes/doors.md).
#[derive(Debug, Clone)]
pub struct DoorClips {
    pub open: Clip,
    pub close: Clip,
}

/// An animated model's scene graph, spawned per reference.
#[derive(Debug, Clone)]
pub struct Rig {
    pub nodes: Vec<RigNode>,
    pub shapes: Vec<RigShape>,
    /// The sequence played in a loop [hypothesis: placed objects play their embedded
    /// `Idle` sequence from load, else `SpecialIdle` (windmills); docs/spec-notes/nif.md
    /// §6].
    pub idle: Option<Clip>,
    /// A door's sequences, played when it opens or closes (nvf-play `doors`); the rig is
    /// drawn in its stored pose until then.
    pub door: Option<DoorClips>,
    /// Every named sequence that moves a node or drives a material of this file, in file
    /// order: the animation groups scripts play by name (PlayGroup, nvforever
    /// `object_anims.rs`; docs/spec-notes/activators.md §5). Sequences that drive only
    /// the file's particle systems are among them when a script plays one (#7223,
    /// `particle_only_groups`).
    pub groups: Vec<Clip>,
    /// What the model plays once from when it is put in the world as an effect (an
    /// explosion, an impact, a muzzle flash; `nvforever::shot_fx`): its `Idle` or
    /// `SpecialIdle…` sequence with every controller of the file that no sequence drives
    /// ([`effect_clip`]). `None`: nothing in the file moves.
    pub effect: Option<Clip>,
}

impl Rig {
    /// The sequence of animation group `name` (case-insensitive).
    pub fn group(&self, name: &str) -> Option<&Clip> {
        self.groups.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Whether the model has a sequence besides those played by themselves or by doors
    /// (Idle, SpecialIdle, Open, Close): one only a script plays.
    pub fn has_script_groups(&self) -> bool {
        self.groups.iter().any(|c| !NOT_SCRIPT_GROUPS.iter().any(|n| c.name.eq_ignore_ascii_case(n)))
    }

    /// Per-node mask of rig nodes that are dynamic: hidden, billboarded, or targeted by any clip
    /// transform/visibility track. Shared between [`Self::animated_shape_blocks`] and model
    /// preparation so static sibling shapes on multi-shape rigged NIFs still build `static_cpu`.
    pub(crate) fn dynamic_node_mask(&self) -> Vec<bool> {
        let mut anim_names: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut collect_clip = |clip: &Clip| {
            for (name, _) in &clip.tracks {
                anim_names.insert(name.to_ascii_lowercase());
            }
            for (name, _, _) in &clip.visibility {
                anim_names.insert(name.to_ascii_lowercase());
            }
            for (name, _, _) in &clip.free {
                anim_names.insert(name.to_ascii_lowercase());
            }
            for (name, _, _) in &clip.free_visibility {
                anim_names.insert(name.to_ascii_lowercase());
            }
        };
        if let Some(c) = &self.idle {
            collect_clip(c);
        }
        if let Some(d) = &self.door {
            collect_clip(&d.open);
            collect_clip(&d.close);
        }
        for c in &self.groups {
            collect_clip(c);
        }
        if let Some(c) = &self.effect {
            collect_clip(c);
        }

        self.nodes
            .iter()
            .map(|n| {
                n.hidden
                    || n.billboard.is_some()
                    || n.name
                        .as_deref()
                        .is_some_and(|name| anim_names.contains(&name.to_ascii_lowercase()))
            })
            .collect()
    }

    /// Whether `node` or any of its ancestors in `self.nodes` is flagged in `node_dynamic`.
    pub(crate) fn node_is_dynamic(&self, node: usize, node_dynamic: &[bool]) -> bool {
        let mut cur = Some(node);
        let mut hops = 0usize;
        while let Some(idx) = cur {
            if node_dynamic.get(idx).copied().unwrap_or(false) {
                return true;
            }
            cur = self.nodes.get(idx).and_then(|n| n.parent);
            hops += 1;
            if hops > 128 {
                return true;
            }
        }
        false
    }

    /// Return the set of NIF shape block IDs (`RigShape::block`) that are animated, morphing,
    /// skinned, or descend from any node targeted by a clip transform/visibility track, hidden
    /// flag, or billboard. Any shape whose block is NOT in this set is strictly static and can
    /// be safely offloaded to static batching / GPU outer-world / GPU static shadows while
    /// keeping the animated sub-tree on the ECS rig.
    pub fn animated_shape_blocks(&self) -> std::collections::HashSet<u32> {
        let node_dynamic = self.dynamic_node_mask();
        let mut blocks = std::collections::HashSet::new();
        for s in &self.shapes {
            if s.animated || s.morph.is_some() || s.skin.is_some() || self.node_is_dynamic(s.node, &node_dynamic) {
                blocks.insert(s.block);
            }
        }
        blocks
    }
}

impl Rig {
    /// Spawn the rig under `parent` with the root at `transform`, playing the idle clip.
    /// Returns the root entity and the entities that carry meshes.
    pub fn spawn(&self, commands: &mut Commands, parent: Entity, transform: Transform, source: &str) -> (Entity, Vec<Entity>) {
        self.spawn_at_phase(commands, parent, transform, source, 0.0)
    }

    /// Like [`Self::spawn`], with the idle clip starting at `phase` (0–1) of its cycle:
    /// for base objects flagged "Random Anim Start", so copies of one model do not move
    /// in step (docs/spec-notes/animation.md §8).
    pub fn spawn_at_phase(&self, commands: &mut Commands, parent: Entity, transform: Transform, source: &str, phase: f32) -> (Entity, Vec<Entity>) {
        let (root, drawn, _) = self.spawn_nodes(commands, parent, transform, source, phase);
        (root, drawn)
    }

    /// Like [`Self::spawn_at_phase`], also returning the node entities by name (to bind
    /// other clips later, as doors do).
    pub fn spawn_nodes(
        &self,
        commands: &mut Commands,
        parent: Entity,
        transform: Transform,
        source: &str,
        phase: f32,
    ) -> (Entity, Vec<Entity>, HashMap<String, Entity>) {
        self.spawn_playing(commands, parent, transform, source, phase, self.idle.as_ref())
    }

    /// Like [`Self::spawn_nodes`], playing `clip` instead of the idle clip (an effect
    /// model's [`Rig::effect`], `nvforever::shot_fx`).
    pub fn spawn_playing(
        &self,
        commands: &mut Commands,
        parent: Entity,
        transform: Transform,
        source: &str,
        phase: f32,
        clip: Option<&Clip>,
    ) -> (Entity, Vec<Entity>, HashMap<String, Entity>) {
        let (root, drawn, names, _) = self.spawn_indexed(commands, parent, transform, source, phase, clip);
        (root, drawn, names)
    }

    /// Like [`Self::spawn_nodes`], skipping shapes whose NIF `block` ID is in `skip_blocks`
    /// (already offloaded to static batching / GPU outer-world) and returning `(entity, block)`
    /// pairs for the shapes that remain on the ECS rig.
    pub fn spawn_nodes_filtered(
        &self,
        commands: &mut Commands,
        parent: Entity,
        transform: Transform,
        source: &str,
        phase: f32,
        skip_blocks: Option<&std::collections::HashSet<u32>>,
    ) -> (Entity, Vec<(Entity, u32)>, HashMap<String, Entity>) {
        let (root, drawn, names, _) =
            self.spawn_indexed_filtered(commands, (parent, transform), source, phase, self.idle.as_ref(), skip_blocks);
        (root, drawn, names)
    }

    /// The existing rig producer plus its exact node vector, independent of names.
    pub fn spawn_indexed(
        &self, commands: &mut Commands, parent: Entity, transform: Transform,
        source: &str, phase: f32, clip: Option<&Clip>,
    ) -> (Entity, Vec<Entity>, HashMap<String, Entity>, Vec<Entity>) {
        let (root, drawn, by_name, entities) =
            self.spawn_indexed_filtered(commands, (parent, transform), source, phase, clip, None);
        let drawn_entities = drawn.into_iter().map(|(e, _)| e).collect();
        (root, drawn_entities, by_name, entities)
    }

    fn spawn_indexed_filtered(
        &self,
        commands: &mut Commands,
        (parent, transform): (Entity, Transform),
        source: &str,
        phase: f32,
        clip: Option<&Clip>,
        skip_blocks: Option<&std::collections::HashSet<u32>>,
    ) -> IndexedRig {
        let mut node_has_shape = vec![false; self.nodes.len()];
        for s in &self.shapes {
            if !skip_blocks.is_some_and(|skip| skip.contains(&s.block)) {
                if let Some(slot) = node_has_shape.get_mut(s.node) {
                    *slot = true;
                }
            }
        }
        let entities: Vec<Entity> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let local = if i == 0 { transform } else { n.local };
                let vis = if n.hidden { Visibility::Hidden } else { Visibility::Inherited };
                let mut e = commands.spawn((local, vis));
                if !node_has_shape[i] {
                    e.insert(bevy::camera::visibility::NoCpuCulling);
                }
                if let Some(mode) = n.billboard.filter(|_| i > 0) {
                    e.insert(Billboard { mode, bind: local.rotation });
                }
                e.id()
            })
            .collect();
        commands.entity(parent).add_child(entities[0]);
        for (i, n) in self.nodes.iter().enumerate().skip(1) {
            commands.entity(entities[n.parent.unwrap_or(0)]).add_child(entities[i]);
        }
        let mut drawn = Vec::with_capacity(self.shapes.len());
        for s in &self.shapes {
            if skip_blocks.is_some_and(|skip| skip.contains(&s.block)) {
                continue;
            }
            let e = entities[s.node];
            let mut cmd = commands.entity(e);
            cmd.insert((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone())));
            if let Some(morph) = &s.morph {
                cmd.insert(crate::morph::PlayingMorph::new(entities[0], morph.clone()));
            }
            if let Some((binds, joints)) = &s.skin {
                let joints = joints.iter().map(|&j| entities[j]).collect();
                cmd.insert((SkinnedMesh { inverse_bindposes: binds.clone(), joints }, DynamicSkinnedMeshBounds));
            }
            drawn.push((e, s.block));
        }
        let mut by_name: HashMap<String, Entity> = HashMap::new();
        for (n, e) in self.nodes.iter().zip(&entities) {
            if let Some(name) = &n.name {
                by_name.entry(name.clone()).or_insert(*e);
            }
        }
        if let Some(idle) = clip {
            let playing = Playing::new(source, idle, |n| by_name.get(n).copied()).at_phase(phase);
            commands.entity(entities[0]).insert(playing);
        }
        let slots: Vec<MaterialSlot> = self
            .shapes
            .iter()
            .filter(|s| s.animated && !skip_blocks.is_some_and(|skip| skip.contains(&s.block)))
            .map(|s| s.slot(entities[s.node]))
            .collect();
        if !slots.is_empty() {
            let idle = Arc::new(clip.map(|c| c.materials.clone()).unwrap_or_default());
            commands.entity(entities[0]).insert(RigMaterials { slots, idle, dark: false, fade: 1.0 });
        }
        (entities[0], drawn, by_name, entities)
    }
}

/// The material tracks of the controllers in a file that are not driven by a sequence:
/// `NiTextureTransformController`s on a shape's `NiTexturingProperty` that move, scale or
/// turn its base texture, and `NiAlphaController`s, `NiMaterialColorController`s of the
/// emissive colour and `BSMaterialEmittanceMultController`s on its `NiMaterialProperty`
/// (glowing consoles, laser tripwires, effects: docs/spec-notes/effects-animation-audit.md
/// §3). Each keeps its own timing ([`OwnCycle`]). Effect meshes are built so: the smoke wisps
/// (`effects/ambient/fxsmokewisps01.nif`: V in 36.67 s, U in 44.1 s, both looping) and
/// the ground smoke at camp fires (`dlcpitt/effects/dlcpittfxgroundsmoke01.nif`: V in
/// 13.3 s) [observed: `fnvtool nif decode`; docs/spec-notes/nif.md §6 "Controllers
/// outside sequences"].
///
/// Taken: controllers with the Active flag (bit 3) and without the "manager controlled"
/// flag (bit 5), whose interpolator gives float values [documented: nif.xml
/// NiTimeController flags]; a controller a sequence drives is played with that sequence.
pub fn free_material_tracks(file: &NifFile, dec: &Decoded) -> Vec<MaterialTrack> {
    material_tracks_of_own(file, dec, false)
}

/// For each named shape, the other named shapes that list the same `NiMaterialProperty`
/// block (lower-case names). A sequence's material track names one shape, but its
/// controller animates the property block, which every shape listing it wears
/// [documented: nif.xml NiTimeController "Target", ControlledBlock "Node Name" /
/// "Property Type"; properties are shared by reference]: the vintage radio's Open and
/// Close name `VintageRadioBody:0`, whose material the needle and the glass dial (with the
/// glow-mapped dial face) list too [observed: `vintageradio01.nif`, docs/spec-notes/activators.md §2].
pub fn material_sharers(file: &NifFile, dec: &Decoded) -> HashMap<String, Vec<String>> {
    property_sharers(file, dec, "NiMaterialProperty")
}

/// For each named shape, the other named shapes that list the same `NiTexturingProperty`
/// block (lower-case names), as [`material_sharers`] for the material: a texture
/// transform track names one shape, but its controller moves the property's base
/// texture, which every shape listing it wears. The Hidden Valley sand storm's
/// SpecialIdle names `NVSandstorm01:0`; its 17 other dust sheets list the same
/// `NiTexturingProperty` (and `NiMaterialProperty`) [observed:
/// `effects\nv\nvsandstormnight.nif`, `fnvtool nif decode`], and only the first one
/// scrolled (#2450).
pub fn texturing_sharers(file: &NifFile, dec: &Decoded) -> HashMap<String, Vec<String>> {
    property_sharers(file, dec, "NiTexturingProperty")
}

/// For each named shape, the other named shapes listing the same property block of type
/// `kind` (lower-case names).
fn property_sharers(file: &NifFile, dec: &Decoded, kind: &str) -> HashMap<String, Vec<String>> {
    let mut users: HashMap<i32, Vec<String>> = HashMap::new();
    for b in dec.blocks.iter().flatten() {
        let Some(name) = b.text("name").filter(|n| !n.is_empty()) else { continue };
        for &r in b.refs("properties").unwrap_or_default() {
            if file.blocks.get(r as usize).is_some_and(|p| p.type_name == kind) {
                let v = users.entry(r).or_default();
                if !v.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    v.push(name.to_ascii_lowercase());
                }
            }
        }
    }
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for names in users.values().filter(|v| v.len() > 1) {
        for n in names {
            let e = out.entry(n.clone()).or_default();
            for m in names.iter().filter(|m| *m != n) {
                if !e.contains(m) {
                    e.push(m.clone());
                }
            }
        }
    }
    out
}

/// Give the shapes that share a driven shape's property block (named as the file names
/// them in `names`) the same tracks: the members a `NiMaterialProperty` holds (emissive
/// colour and multiplier, alpha) go to the shapes wearing the same material
/// ([`material_sharers`]), the base texture's offset, scale and rotation to those
/// wearing the same `NiTexturingProperty` ([`texturing_sharers`]); refraction (on the
/// shader property) is not shared. A shape the clip already drives for a member keeps
/// its own track. Returns the shapes added.
pub fn share_material_tracks(clip: &mut Clip, material: &HashMap<String, Vec<String>>, texturing: &HashMap<String, Vec<String>>, names: &HashMap<String, String>) -> Vec<String> {
    let mut added: Vec<MaterialTrack> = Vec::new();
    for t in &clip.materials {
        let sharers = match t.target {
            MaterialTarget::SelfIllum | MaterialTarget::EmissiveMult | MaterialTarget::Alpha => material,
            MaterialTarget::UvOffset(_) | MaterialTarget::UvScale(_) | MaterialTarget::UvRotate => texturing,
            MaterialTarget::Refraction => continue,
        };
        for other in sharers.get(&t.shape.to_ascii_lowercase()).into_iter().flatten() {
            let Some(name) = names.get(other) else { continue };
            let driven = |m: &MaterialTrack| m.target == t.target && m.shape.eq_ignore_ascii_case(name);
            if clip.materials.iter().any(driven) || added.iter().any(driven) {
                continue;
            }
            added.push(MaterialTrack { shape: name.clone(), ..t.clone() });
        }
    }
    let mut shapes: Vec<String> = Vec::new();
    for t in &added {
        if !shapes.contains(&t.shape) {
            shapes.push(t.shape.clone());
        }
    }
    clip.materials.extend(added);
    shapes
}

/// The material tracks of the controllers no sequence drives ([`free_material_tracks`]);
/// `inactive` also takes those without the Active flag, for effect models
/// ([`effect_clip`]). The one reader of such controllers: placed objects play them
/// looping on their own cycles, effects once.
fn material_tracks_of_own(file: &NifFile, dec: &Decoded, inactive: bool) -> Vec<MaterialTrack> {
    // The shapes that list each property.
    let mut users: HashMap<i32, Vec<String>> = HashMap::new();
    for b in dec.blocks.iter().flatten() {
        let Some(name) = b.text("name").filter(|n| !n.is_empty()) else { continue };
        for r in b.refs("properties").unwrap_or_default() {
            users.entry(*r).or_default().push(name.to_string());
        }
    }
    let mut out = Vec::new();
    for (i, b) in file.blocks.iter().enumerate() {
        let target = match b.type_name.as_str() {
            "NiTextureTransformController" | "NiAlphaController" | "NiMaterialColorController" | "BSMaterialEmittanceMultController" | "BSRefractionStrengthController" => b.type_name.as_str(),
            _ => continue,
        };
        let Ok(c) = &dec.blocks[i] else { continue };
        let flags = c.int("flags").unwrap_or(0);
        if (!inactive && flags & 0x8 == 0) || flags & 0x20 != 0 {
            continue;
        }
        let Some(prop) = c.block_ref("target").filter(|&t| t >= 0) else { continue };
        let what = match target {
            "NiTextureTransformController" => {
                // Base texture (slot 0) of the NiTexturingProperty; operation 0
                // TT_TRANSLATE_U, 1 TT_TRANSLATE_V, 2 TT_ROTATE, 3 TT_SCALE_U, 4
                // TT_SCALE_V [documented: nif.xml TransformMember].
                if c.int("texture_slot").unwrap_or(0) != 0 || c.int("shader_map").unwrap_or(0) != 0 {
                    continue;
                }
                match c.int("operation") {
                    Some(0) => MaterialTarget::UvOffset(0),
                    Some(1) => MaterialTarget::UvOffset(1),
                    Some(2) => MaterialTarget::UvRotate,
                    Some(3) => MaterialTarget::UvScale(0),
                    Some(4) => MaterialTarget::UvScale(1),
                    _ => continue,
                }
            }
            // On the shape's shader property, not its material.
            "BSRefractionStrengthController" if dec.is_a(prop as usize, "BSShaderPPLightingProperty") => MaterialTarget::Refraction,
            "BSRefractionStrengthController" => continue,
            _ if !file.blocks.get(prop as usize).is_some_and(|p| p.type_name == "NiMaterialProperty") => continue,
            "NiAlphaController" => MaterialTarget::Alpha,
            // The emissive colour (TC_SELF_ILLUM, 3) [documented: nif.xml MaterialColor];
            // the other colours are not drawn from the material here.
            "NiMaterialColorController" if c.int("target_color") == Some(3) => MaterialTarget::SelfIllum,
            "BSMaterialEmittanceMultController" => MaterialTarget::EmissiveMult,
            _ => continue,
        };
        let Some(interp) = c.block_ref("interpolator").filter(|&r| r >= 0) else { continue };
        let Some(kind) = file.blocks.get(interp as usize).map(|b| b.type_name.clone()) else { continue };
        let Some(values) = value_track(dec, interp, &kind) else { continue };
        // A rotation or scale held at no change (0, 1) all along: the screens' and many
        // effects' controllers that only restate the identity [observed:
        // `nvsecuritron*screen01.nif`, effects-animation-audit.md §2]; not worth a rig.
        let identity = match what {
            MaterialTarget::UvRotate => Some(0.0),
            MaterialTarget::UvScale(_) => Some(1.0),
            _ => None,
        };
        if identity.is_some() && constant_value(&values) == identity {
            continue;
        }
        let cycle = own_cycle(c, flags);
        if cycle.stop <= cycle.start {
            continue;
        }
        let values = Arc::new(values);
        for shape in users.get(&prop).into_iter().flatten() {
            out.push(MaterialTrack { shape: shape.clone(), target: what, values: values.clone(), cycle: Some(cycle), priority: 0 });
        }
    }
    out
}

/// The vertex morphs a model plays by shape block (docs/spec-notes/vertex-morphs.md §3):
/// `NiGeomMorpherController`s that run by themselves (Active, not manager controlled),
/// whose shape moves, with relative targets whose morph 0 has the shape's vertex count.
/// A clamped one whose
/// weights end where they start is played looping: the NCR, Nevada and Followers flags
/// (clamped, -2 s to 22.8 or 34.7 s, every weight back at its start value at the stop
/// time [observed: `examples/morph_survey.rs`]) are cycles meant to repeat
/// [hypothesis]; other clamped ones are left out [hypothesis: they play once when
/// something starts them (the tripwire's snap, the dart gun's band, an explosion's
/// splash); on a world object's clock they would have ended before anyone sees them].
fn shape_morphs(file: &NifFile, dec: &Decoded) -> HashMap<usize, GeomMorpher> {
    let mut out = HashMap::new();
    for mut g in geom_morphers(file, dec) {
        let Ok(target) = usize::try_from(g.target) else { continue };
        if !g.is_free() {
            continue;
        }
        let n = g.num_vertices;
        if (g.flags >> 1) & 3 == 2 {
            let seam = (1..g.morphs.len()).map(|i| (g.weight_at(i, g.start_time) - g.weight_at(i, g.stop_time)).abs()).fold(0.0, f32::max);
            if seam > 0.01 {
                continue;
            }
            g.flags &= !0x6;
        }
        if !g.relative || g.morphs.len() < 2 || g.morphs.iter().any(|m| m.vectors.len() != n) || !g.moves() {
            continue;
        }
        out.insert(target, g);
    }
    out
}

/// The first point or spot light of a file that has a name, with the node that lists it
/// as a child (the lowest-index one, as `scene_objects` takes parents).
fn model_light(file: &NifFile, dec: &Decoded) -> Option<ModelLight> {
    let (i, s) = file.blocks.iter().enumerate().filter(|(_, b)| matches!(b.type_name.as_str(), "NiPointLight" | "NiSpotLight")).find_map(|(i, _)| {
        let s = dec.blocks[i].as_ref().ok()?;
        s.text("name").filter(|n| !n.is_empty()).map(|_| (i, s))
    })?;
    let parent = dec.blocks.iter().find_map(|b| {
        let b = b.as_ref().ok()?;
        b.refs("children")?.contains(&(i as i32)).then(|| b.text("name").map(str::to_string)).flatten()
    });
    let diffuse = s.floats("diffuse_color").filter(|c| c.len() >= 3).map_or([0.0; 3], |c| [c[0], c[1], c[2]]);
    Some(ModelLight {
        name: s.text("name")?.to_string(),
        parent,
        local: to_bevy(&fnv_nif::scene::Transform::from_struct(s).unwrap_or(fnv_nif::scene::Transform::IDENTITY)),
        diffuse,
        dimmer: s.float("dimmer").unwrap_or(1.0),
    })
}

/// `clip` when it can be played ([`Clip::check`]); a broken one is logged and dropped
/// (once per model: prepared models are cached).
/// The names of the groups a model's own idle and door logic plays, not a script
/// (`Rig::has_script_groups`).
const NOT_SCRIPT_GROUPS: [&str; 4] = ["idle", "specialidle", "open", "close"];

/// Whether `seq` has a track on a particle system of the file (`systems`, their names):
/// a `NiPSys…` controller, the emitter's birth rate and on/off or one of its speed,
/// radius, life span or gravity [observed: #7223, `dlc04fxceilingcrashdebris.nif`'s
/// `Forward`].
fn drives_particles(seq: &fnv_nif::anim::Sequence, systems: &HashSet<String>) -> bool {
    seq.tracks.iter().any(|t| t.controller_type.as_deref().is_some_and(|c| c.starts_with("NiPSys")) && t.node_name.as_ref().is_some_and(|n| systems.contains(n)))
}

/// [design, #7223] The named sequences of a model that drive its particle systems and
/// nothing `moves` counts (no node, material, visibility, light or morph of the file),
/// as clips: every one of them when at least one is a group only scripts play
/// (`Forward`, not Idle, SpecialIdle, Open or Close), else none, so a model whose
/// particle-only sequence is just its Idle keeps emitting on its own, unrigged, as before.
fn particle_only_groups(seqs: &[fnv_nif::anim::Sequence], systems: &HashSet<String>, moves: impl Fn(&Clip) -> bool) -> Vec<Clip> {
    let found: Vec<Clip> = seqs
        .iter()
        .filter(|s| s.name.as_deref().is_some_and(|n| !n.is_empty()) && drives_particles(s, systems))
        .map(Clip::from_sequence)
        .filter(|c| !moves(c))
        .collect();
    let scripted = found.iter().any(|c| !NOT_SCRIPT_GROUPS.iter().any(|n| c.name.eq_ignore_ascii_case(n)));
    if scripted { found } else { Vec::new() }
}

/// The Idle among particle-only groups, else the SpecialIdle: what a rigged particle
/// model plays from load, so its idle emitters keep running.
fn particle_idle(groups: &[Clip]) -> Option<Clip> {
    ["idle", "specialidle"].iter().find_map(|want| groups.iter().find(|c| c.name.eq_ignore_ascii_case(want)).cloned())
}

fn playable(path: &str, clip: Clip) -> Option<Clip> {
    match clip.check() {
        Ok(()) => Some(clip),
        Err(e) => {
            warn!("{path}: clip {} not played: {e}", clip.name);
            None
        }
    }
}

/// A controller's own timing (fields of NiTimeController [documented: nif.xml]).
fn own_cycle(c: &Struct, flags: i64) -> OwnCycle {
    OwnCycle {
        start: c.float("start_time").unwrap_or(0.0),
        stop: c.float("stop_time").unwrap_or(0.0),
        frequency: c.float("frequency").filter(|f| *f > 0.0).unwrap_or(1.0),
        phase: c.float("phase").unwrap_or(0.0),
        cycle_type: (flags >> 1) & 3,
    }
}

/// A free float controller targeting a point or spot light
/// [hypothesis: docs/spec-notes/model-lights.md].
fn model_light_dimmer(file: &NifFile, dec: &Decoded) -> Option<ModelLightDimmer> {
    let kind = |index: i32| file.blocks.get(index as usize).map(|b| b.type_name.as_str());
    file.blocks.iter().zip(&dec.blocks).filter(|(b, _)| b.type_name == "NiLightDimmerController").find_map(|(_, block)| {
        let controller = block.as_ref().ok()?;
        let flags = controller.int("flags").unwrap_or(0);
        if flags & 0x8 == 0 || flags & 0x20 != 0 {
            return None;
        }
        let target = controller.block_ref("target")?;
        if !matches!(kind(target), Some("NiPointLight" | "NiSpotLight")) {
            return None;
        }
        let light = dec.get(target)?;
        let interp = controller.block_ref("interpolator")?;
        let ValueTrack::Float(values) = value_track(dec, interp, kind(interp)?)? else { return None };
        let diffuse = light.floats("diffuse_color")
            .and_then(|c| c.get(..3))
            .and_then(|c| <[f32; 3]>::try_from(c).ok())
            .filter(|c| c.iter().all(|v| v.is_finite()) && c.iter().any(|v| *v > 0.0));
        ModelLightDimmer::from_track(values, own_cycle(controller, flags), light.float("dimmer").unwrap_or(1.0), diffuse)
    })
}

/// What a node controller no sequence drives plays.
enum NodeTrack {
    Transform(Arc<TransformTrack>),
    Visibility(BoolTrack),
}

/// The `NiTransformController`s and `NiVisController`s on the nodes of a file that no
/// sequence drives (not manager controlled [documented: nif.xml]): node name, track, own
/// timing; `inactive` also takes those without the Active flag. The one reader of such
/// controllers, for placed objects ([`free_transform_tracks`]) and effects
/// ([`effect_clip`]).
fn node_tracks_of_own(file: &NifFile, dec: &Decoded, inactive: bool) -> Vec<(String, NodeTrack, OwnCycle)> {
    let name_of = |b: i32| dec.get(b).and_then(|n| n.text("name")).filter(|n| !n.is_empty()).map(str::to_string);
    let mut out = Vec::new();
    for (i, b) in file.blocks.iter().enumerate() {
        if !matches!(b.type_name.as_str(), "NiTransformController" | "NiVisController") {
            continue;
        }
        let Ok(c) = &dec.blocks[i] else { continue };
        let flags = c.int("flags").unwrap_or(0);
        if (!inactive && flags & 0x8 == 0) || flags & 0x20 != 0 {
            continue;
        }
        let (Some(node), Some(interp)) = (c.block_ref("target").and_then(name_of), c.block_ref("interpolator").filter(|&r| r >= 0)) else { continue };
        let Some(kind) = file.blocks.get(interp as usize).map(|b| b.type_name.as_str()) else { continue };
        let track = if b.type_name == "NiVisController" {
            let Some(t) = fnv_nif::anim::bool_track(dec, interp) else { continue };
            NodeTrack::Visibility(t)
        } else {
            let Some(t) = transform_track(dec, interp, kind) else { continue };
            NodeTrack::Transform(Arc::new(t))
        };
        out.push((node, track, own_cycle(c, flags)));
    }
    out
}

/// The transform tracks of the `NiTransformController`s in a file that are not driven by
/// a sequence and move their node: by node name, each with its own timing ([`OwnCycle`]),
/// played looping on placed objects (`Clip::free`). The vultures circling over the
/// wasteland (`effects\ambient\fxvultures01.nif`), the turning light-ray fans
/// (`effects\ambient\megatonfanltrays01.nif`), the Mothership's holograms are built so
/// [observed: `crates/fnv-nif/examples/effect_anim_survey.rs`,
/// docs/spec-notes/effects-animation-audit.md §3]. Taken as [`free_material_tracks`]
/// takes its controllers (Active, not manager controlled); a controller whose node stays
/// where it is over its span is left out (most of them only restate the node's place).
pub fn free_transform_tracks(file: &NifFile, dec: &Decoded) -> Vec<(String, Arc<TransformTrack>, OwnCycle)> {
    node_tracks_of_own(file, dec, false)
        .into_iter()
        .filter_map(|(node, t, cycle)| match t {
            NodeTrack::Transform(t) if cycle.stop > cycle.start && moves(&t, cycle.start, cycle.stop) => Some((node, t, cycle)),
            _ => None,
        })
        .collect()
}

/// The visibility tracks of the `NiVisController`s in a file that are not driven by a
/// sequence: by node name, each with its own timing ([`OwnCycle`]), played looping on
/// placed objects (`Clip::free_visibility`). Taken as [`free_transform_tracks`] takes its
/// controllers (Active, not manager controlled). The dust tube placed near Goodsprings
/// (`effects\ambient\fxdustmeshtube01.nif`) is built so: one such controller, looping,
/// that shows its mesh for part of a 56.7 s cycle [observed: `fnvtool nif decode`,
/// docs/spec-notes/nif.md §6 "Visibility controllers"]. A track whose value never
/// changes over its keys is kept: it holds a node the file hides shown, or the reverse.
///
/// Left out: controllers on `##` nodes, the weapon parts the holder's clips show and hide
/// (animation.md §9.7, effects-animation-audit.md §1). A placed frag mine
/// (`weapons\1handminedrop\minefrag.nif`) holds one on `##FMine` (shown from 0 s,
/// clamped) [observed]; played, it made the mine an animated rig, whose shapes lost the
/// light parts `nvf_play::mines` shows from the mine's state.
pub fn free_visibility_tracks(file: &NifFile, dec: &Decoded) -> Vec<(String, BoolTrack, OwnCycle)> {
    node_tracks_of_own(file, dec, false)
        .into_iter()
        .filter_map(|(node, t, cycle)| match t {
            NodeTrack::Visibility(t) if !node.starts_with("##") && (!t.keys.is_empty() || t.value.is_some()) => Some((node, t, cycle)),
            _ => None,
        })
        .collect()
}

/// Whether a transform track's pose changes between `start` and `stop` (sampled).
fn moves(t: &TransformTrack, start: f32, stop: f32) -> bool {
    let at = |x: f32| (t.translation.sample(x), t.rotation_at(x), t.scale.sample(x));
    let first = at(start);
    (1..=32).any(|k| {
        let x = at(start + (stop - start) * k as f32 / 32.0);
        let moved = match (x.0, first.0) {
            (Some(p), Some(q)) => p.iter().zip(q).any(|(u, v)| (u - v).abs() > 1e-3),
            _ => false,
        };
        let turned = match (x.1, first.1) {
            (Some(p), Some(q)) => p.iter().zip(q).map(|(u, v)| u * v).sum::<f32>().abs() < 0.99999,
            _ => false,
        };
        let scaled = matches!((x.2, first.2), (Some([p]), Some([q])) if (p - q).abs() > 1e-3);
        moved || turned || scaled
    })
}

/// The value of a float track that never changes, if it does not.
fn constant_value(v: &ValueTrack) -> Option<f32> {
    match v {
        ValueTrack::Float(Channel::Static(Some([x]))) => Some(*x),
        ValueTrack::Float(Channel::Keys(k)) => {
            let first = k.keys.first()?.value[0];
            k.keys.iter().all(|key| key.value[0] == first && key.forward[0] == 0.0 && key.backward[0] == 0.0).then_some(first)
        }
        _ => None,
    }
}

/// What an effect model plays once from when it is put in the world
/// (docs/spec-notes/explosion-effects.md §2): `base`, its `Idle` or `SpecialIdle…`
/// sequence, if any, with every controller of the file that no sequence drives
/// (`NiTransformController`s and `NiVisController`s on its nodes, the material
/// controllers of [`material_tracks_of_own`]), whether or not it has the Active flag.
///
/// Reading [hypothesis]: impact models hold only such controllers, none with the Active
/// flag (flags 69: "APP_INIT", clamp [documented: nif.xml TimeControllerFlags]), and
/// some of their shapes store alpha 0 that only their alpha controller raises
/// (`impactexplosiondirt.nif`'s `FastMesh02`, `FastMesh03`), so the game must start
/// them when it shows the effect. Their transform and visibility keys are taken at the
/// effect's own time from 0: the keys span the controller's start and stop times, and
/// the first and last key hold outside them, which is what clamping to those times does
/// [observed: `FastMesh03` keys from 0.133 s to 0.467 s, `FastMesh01` from 0 s to
/// 0.333 s, two splashes one after the other]. A looping one of these (the muzzle
/// flashes', flags 72) plays its keys once; the flashes last 0.04 s.
pub fn effect_clip(file: &NifFile, dec: &Decoded, base: Option<Clip>) -> Option<Clip> {
    let mut tracks = Vec::new();
    let mut visibility = Vec::new();
    let mut stop = 0.0f32;
    for (node, track, cycle) in node_tracks_of_own(file, dec, true) {
        match track {
            NodeTrack::Visibility(t) => visibility.push((node, 0, t)),
            NodeTrack::Transform(t) => tracks.push((node, t)),
        }
        stop = stop.max(cycle.stop);
    }
    let materials = material_tracks_of_own(file, dec, true);
    for m in &materials {
        stop = stop.max(m.cycle.map_or(0.0, |c| c.stop));
    }
    if tracks.is_empty() && visibility.is_empty() && materials.is_empty() {
        return base;
    }
    let mut clip = base.unwrap_or_else(|| Clip { name: "Effect".into(), cycle_type: 2, stop: 0.0, ..Clip::from_controllers(Vec::new(), Vec::new(), Vec::new()) });
    clip.stop = clip.stop.max(stop);
    clip.priorities.extend(std::iter::repeat_n(0, tracks.len()));
    clip.tracks.extend(tracks);
    clip.visibility.extend(visibility);
    clip.materials.extend(materials);
    Some(clip)
}

/// A mesh with its material, ready to spawn.
pub type MeshAndMaterial = (Handle<Mesh>, Handle<NifMaterial>);

/// Prepared models by archive path; `None` remembers a failure.
#[derive(Resource, Default)]
pub struct ModelCache {
    map: HashMap<String, Option<Arc<PreparedModel>>>,
    /// The particle systems of files by archive path (`particles.rs`).
    pub(crate) particles: HashMap<String, Option<Arc<crate::particles::PreparedParticles>>>,
    /// The meshes of morphing shapes (`morph.rs`), rewritten every frame.
    pub morphs: crate::morph::MorphMeshes,
    /// The colour of the light inside files by archive path (`model_light.rs`).
    pub(crate) light_colours: HashMap<String, Option<[f32; 3]>>,
    /// VATS camera shot models by archive path (`camera_shot.rs`).
    pub(crate) camera_models: HashMap<String, Option<Arc<crate::camera_shot::CameraModel>>>,
    /// Tree billboards keyed by TREE FormID; `None` remembers a failure.
    billboards: HashMap<u32, Option<MeshAndMaterial>>,
    /// [`ModelCtx::node_strings`] by (archive path, key).
    node_strings: HashMap<(String, String), Arc<HashMap<String, String>>>,
    pub failures: Vec<String>,
    /// Models prepared on worker threads ([`ModelCtx::models_ready`]) by cache key: the
    /// work under way, and the work done that waits for [`ModelCtx::take_fetched`].
    fetching: HashMap<String, Task<Fetched>>,
    /// The read pool's tickets of the work in `fetching` asked for here ([`ModelCtx::fetch`]),
    /// to move it up or give it up while it waits for a thread, each with the priority it
    /// was last asked or raised with, so asking again with the same one locks no queue.
    tickets: HashMap<String, (crate::read_pool::ReadTicket, ReadPriority)>,
    fetched: HashMap<String, Fetched>,
    /// Worker completions and main-thread take-ins counted so far ([`Self::pool_completions`]).
    pool_done: u64,
    /// The copy of the texture cache's list last sent to workers, with the cache's
    /// generation then; reused while a worker still holds it and the cache is unchanged.
    snapshot: Option<(u64, std::sync::Weak<TextureSnapshot>)>,
    /// The meshes each cached model drew that the other variants of its file may share
    /// ([`SharedGeometry`]): by path, then by cache key, each mesh by its [`GeometryKey`]
    /// and asset id. No handle is held here: the handles are the cached models' own, so an
    /// entry is no reason to keep a mesh.
    geometry: HashMap<String, HashMap<String, DrawnGeometry>>,
}

impl ModelCache {
    pub fn billboard(&self, id: u32) -> Option<Option<MeshAndMaterial>> {
        self.billboards.get(&id).cloned()
    }
    pub fn set_billboard(&mut self, id: u32, b: Option<MeshAndMaterial>) {
        self.billboards.insert(id, b);
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Models being prepared on worker threads or waiting to be taken in.
    pub fn in_flight(&self) -> usize {
        self.fetching.len() + self.fetched.len()
    }

    /// [design] Give up the models of `gone` (the cells the streamer let go of) still waiting
    /// for a read-pool thread, unless `kept` (the cells it still reads ahead) asks for them
    /// too: their work is dropped without running. One begun runs to its end and is taken in
    /// as before. Another asker that still wants one (a ring cell, a distant object) asks
    /// for it again the next time it looks and is queued anew. The number given up.
    pub fn give_up_keyed<'k>(&mut self, gone: impl IntoIterator<Item = &'k ReadyKey>, kept: impl IntoIterator<Item = &'k ReadyKey>) -> usize {
        if self.tickets.is_empty() {
            return 0;
        }
        let kept: std::collections::HashSet<&str> = kept.into_iter().map(|k| k.key.as_str()).collect();
        let mut n = 0;
        for k in gone {
            if kept.contains(k.key.as_str()) {
                continue;
            }
            let Some((ticket, _)) = self.tickets.get(&k.key).copied() else { continue };
            if ticket.cancel() {
                // Dropping the task with its ticket given up: the job never begins.
                self.fetching.remove(&k.key);
                self.tickets.remove(&k.key);
                n += 1;
            }
        }
        n
    }

    /// Monotonic progress counter for worker-prepared models: [`ModelCtx::take_fetched`]
    /// increments it both when a worker task finishes and when a fetched model is taken in
    /// on the main thread, so a wait for the read pool sees progress while workers finish
    /// and while the main thread drains `fetched` under a frame budget
    /// (`nvforever::world`) [design].
    pub fn pool_completions(&self) -> u64 {
        self.pool_done
    }

    /// Prepared models held now (remembered failures not counted).
    pub fn held(&self) -> usize {
        self.map.values().filter(|m| m.is_some()).count()
    }

    /// Drop the prepared models and tree billboards nothing else holds, after their grace
    /// time (`crate::release`); the number dropped.
    pub fn release(&mut self, s: &mut crate::release::ModelSweeps, hints: &mut crate::release::ImageHints, materials: &Assets<NifMaterial>, now: f64, keep: crate::release::KeepLimits) -> usize {
        use crate::release::held_beyond;
        let copies = self.mesh_copies();
        let entries = self.map.iter().filter_map(|(k, m)| m.as_ref().map(|m| (k.clone(), model_in_use(m, &copies))));
        let drop = s.models.sweep_timed(now, entries.collect::<Vec<_>>(), keep.secs, keep.max, |_| None);
        for (k, since) in &drop {
            self.forget_geometry(k);
            if let Some(Some(m)) = self.map.remove(k) {
                let rig = m.rig.iter().flat_map(|r| &r.shapes).map(|s| &s.material);
                for h in m.shapes.iter().map(|s| &s.material).chain(rig) {
                    hints.note(materials, h, *since, now);
                }
            }
        }
        let entries = self.billboards.iter().filter_map(|(&k, b)| b.as_ref().map(|(m, t)| (k, held_beyond(m, 1) || held_beyond(t, 1))));
        let gone = s.billboards.sweep_timed(now, entries.collect::<Vec<_>>(), keep.secs, keep.max, |_| None);
        for (k, since) in &gone {
            if let Some(Some((_, m))) = self.billboards.remove(k) {
                hints.note(materials, &m, *since, now);
            }
        }
        // Particle definitions (`ModelCtx::particles`): unused when nothing holds the
        // `Arc` (a live system copies the definitions, its entity the materials) and no
        // material is held elsewhere. Remembered failures are kept.
        let entries = self.particles.iter().filter_map(|(k, p)| {
            let p = p.as_ref()?;
            let mut h = crate::release::Holders::default();
            for d in &p.systems {
                h.add(&d.material);
            }
            Some((k.clone(), Arc::strong_count(p) > 1 || h.held_elsewhere()))
        });
        let fx = s.particles.sweep_timed(now, entries.collect::<Vec<_>>(), keep.secs, keep.max, |_| None);
        for (k, since) in &fx {
            if let Some(Some(p)) = self.particles.remove(k) {
                for d in &p.systems {
                    hints.note(materials, &d.material, *since, now);
                }
            }
        }
        drop.len() + gone.len() + fx.len()
    }
}

impl ModelCache {
    /// The particle definitions held, for the stress census (`release::CacheShare`): an
    /// entry is idle when only the cache holds its `Arc` and its materials.
    pub fn particle_share(&self, materials: &Assets<NifMaterial>) -> crate::release::CacheShare {
        let mut s = crate::release::CacheShare::default();
        for p in self.particles.values().flatten() {
            s.entries += 1;
            let mut h = crate::release::Holders::default();
            for d in &p.systems {
                h.add(&d.material);
                s.images_of(materials, &d.material);
            }
            s.idle += usize::from(Arc::strong_count(p) == 1 && !h.held_elsewhere());
        }
        s
    }
}

/// Whether anything besides the cache holds a prepared model: its `Arc` (rigs, other
/// caches) or a handle of its shapes or rig (spawned entities). `mesh_copies`: the copies of
/// each mesh handle the whole cache holds ([`ModelCache::mesh_copies`]).
///
/// [design] A mesh is counted against the copies of every cached model, not of this one
/// alone: variants of a file share the meshes they draw alike ([`SharedGeometry`]), and
/// counted against its own copies only, each variant would see the others' copies as a
/// holder and none would ever go. A mesh no other entry shares counts as before. A holder
/// of a shared mesh cannot be told apart by variant, so every variant sharing it stays
/// while it is drawn (they go together once nothing draws it); materials and skins are
/// never shared and count per entry as before.
fn model_in_use(m: &Arc<PreparedModel>, mesh_copies: &HashMap<usize, usize>) -> bool {
    if Arc::strong_count(m) > 1 {
        return true;
    }
    let rig = m.rig.iter().flat_map(|r| &r.shapes).map(|s| &s.mesh);
    for mesh in m.shapes.iter().map(|s| &s.mesh).chain(rig) {
        if let Handle::Strong(a) = mesh {
            if Arc::strong_count(a) > mesh_copies.get(&(Arc::as_ptr(a) as usize)).copied().unwrap_or(0) {
                return true;
            }
        }
    }
    let mut h = crate::release::Holders::default();
    for s in &m.shapes {
        h.add(&s.material);
    }
    for s in m.rig.iter().flat_map(|r| &r.shapes) {
        h.add(&s.material);
        if let Some((b, _)) = &s.skin {
            h.add(b);
        }
    }
    h.held_elsewhere()
}

/// [design] A drawn mesh by its shape's block and a hash of everything the GPU is given of
/// it ([`geometry_key`]).
pub(crate) type GeometryKey = (u32, u64);

/// The shareable meshes one preparation drew, each by its key and asset id.
type DrawnGeometry = Vec<(GeometryKey, AssetId<Mesh>)>;

/// The path part of a cache key: the marks of the variants follow it (`model_key`, `|cpu`,
/// `|swap…`, `|1stperson`, `|attachment`, `|overlay`, `|actor-idle-…`). Archive paths hold no `|`.
fn path_of_key(key: &str) -> &str {
    key.split_once('|').map_or(key, |(path, _)| path)
}

/// [design] Geometry shared between the variants of one file.
///
/// A file is cached once per variant: plain, with CPU meshes, first person, each list of
/// alternate textures, for attachments, per external idle. Each variant used to make every
/// mesh again, so the same vertex and index buffers went to the GPU once per variant. Now a
/// preparation is offered the meshes the cached variants of its file drew, by
/// [`GeometryKey`]: a mesh it makes with the same key is not put in the stores; the
/// sibling's handle is taken instead. Materials (and skins) are always its own.
///
/// What may share is decided by the mesh itself, not by the kind of variant: the key hashes
/// the finished mesh, after the material build changed it. A texture swap or the first-person
/// form usually draws the same arrays, but not always: a swap that adds a normal map (or an
/// authored set with one) gives the mesh tangents the base lacks, and then the hashes differ
/// and the variant keeps a mesh of its own. Never shared: meshes whose vertices morph (their
/// data stays in the main world and is rewritten by mesh id, `crate::morph`) and the rig's
/// skinned copies (each with skinned bounds and bind poses of its own).
///
/// Only what is already cached is offered: a variant prepared while its base is still on a
/// worker thread makes meshes of its own, as before. The file is still read and parsed for
/// each variant (its materials need its properties); only the GPU copies are saved.
#[derive(Default)]
pub(crate) struct SharedGeometry {
    /// The cached siblings' meshes this preparation may take.
    offered: HashMap<GeometryKey, Handle<Mesh>>,
    /// The meshes this preparation drew that a later sibling may take: made here or taken.
    drawn: DrawnGeometry,
}

impl SharedGeometry {
    /// The mesh for a shape's finished `mesh` (`block`: the shape's block): a cached
    /// sibling's with the same geometry, else `mesh` put into `sink`. `shareable`: false for
    /// a mesh that must stay this variant's own (see the type's notes).
    fn mesh(&mut self, sink: &mut impl ModelSink, block: u32, mesh: Mesh, shareable: bool) -> Handle<Mesh> {
        let key = if shareable { geometry_key(block, &mesh) } else { None };
        let handle = match key.and_then(|k| self.offered.get(&k)) {
            Some(h) => h.clone(),
            None => sink.mesh(mesh),
        };
        if let Some(k) = key {
            self.drawn.push((k, handle.id()));
        }
        handle
    }
}

/// [design] The key a drawn mesh is shared by ([`SharedGeometry`]): the shape's block and a
/// hash of the mesh's topology, asset usage, ray-tracing flag, box, every attribute (id,
/// format and bytes, in the mesh's own attribute order) and its indices. Two meshes of a
/// file's shape with the same key are taken to be the same: a 64 bit hash (the fixed
/// foldhash state, the same on every thread), compared only between meshes of one shape of
/// one file. `None` for a mesh whose data is gone (taken by the renderer) or that has
/// skinned bounds.
fn geometry_key(block: u32, mesh: &Mesh) -> Option<GeometryKey> {
    use std::hash::{BuildHasher, Hash, Hasher};
    if mesh.skinned_mesh_bounds().is_some() {
        return None;
    }
    let attributes = mesh.try_attributes().ok()?;
    let mut h = bevy::platform::hash::FixedHasher.build_hasher();
    mesh.primitive_topology().hash(&mut h);
    mesh.asset_usage.hash(&mut h);
    mesh.enable_raytracing.hash(&mut h);
    mesh.final_aabb.as_ref().map(|b| [b.min, b.max].map(|p| p.to_array().map(f32::to_bits))).hash(&mut h);
    for (attribute, values) in attributes {
        attribute.id.hash(&mut h);
        attribute.format.hash(&mut h);
        let bytes = values.get_bytes();
        bytes.len().hash(&mut h);
        h.write(bytes);
    }
    match mesh.try_indices() {
        Ok(bevy::mesh::Indices::U16(i)) => {
            1u8.hash(&mut h);
            i.hash(&mut h);
        }
        Ok(bevy::mesh::Indices::U32(i)) => {
            2u8.hash(&mut h);
            i.hash(&mut h);
        }
        Err(_) => 0u8.hash(&mut h),
    }
    Some((block, h.finish()))
}

impl ModelCache {
    /// Put a prepared model (`None`: a failure) under `key`, with the meshes it drew that
    /// the other variants of its file may share ([`SharedGeometry::drawn`]).
    fn put(&mut self, key: String, m: Option<Arc<PreparedModel>>, drawn: DrawnGeometry) {
        if m.is_some() && !drawn.is_empty() {
            self.geometry.entry(path_of_key(&key).to_string()).or_default().insert(key.clone(), drawn);
        }
        self.map.insert(key, m);
    }

    /// What the cached variants of the model at `path` (normalised) offer a new variant
    /// ([`SharedGeometry`]): their shareable meshes by key, the handles their own.
    fn shared_geometry(&self, path: &str) -> SharedGeometry {
        let mut offered = HashMap::new();
        for (key, drawn) in self.geometry.get(path).into_iter().flatten() {
            let Some(Some(m)) = self.map.get(key) else { continue };
            for (k, id) in drawn {
                if offered.contains_key(k) {
                    continue;
                }
                let rig = m.rig.iter().flat_map(|r| &r.shapes).map(|s| &s.mesh);
                if let Some(h) = m.shapes.iter().map(|s| &s.mesh).chain(rig).find(|h| h.id() == *id) {
                    offered.insert(*k, h.clone());
                }
            }
        }
        SharedGeometry { offered, drawn: Vec::new() }
    }

    /// Forget the shareable meshes of the entry under `key` (it is being dropped).
    fn forget_geometry(&mut self, key: &str) {
        let path = path_of_key(key);
        if let Some(keys) = self.geometry.get_mut(path) {
            keys.remove(key);
            if keys.is_empty() {
                self.geometry.remove(path);
            }
        }
    }

    /// The copies of each mesh handle the cached models hold, all entries told, by the
    /// handle's shared pointer (as `release::Holders` tells them): for [`model_in_use`].
    fn mesh_copies(&self) -> HashMap<usize, usize> {
        let mut out = HashMap::new();
        for m in self.map.values().flatten() {
            let rig = m.rig.iter().flat_map(|r| &r.shapes).map(|s| &s.mesh);
            for h in m.shapes.iter().map(|s| &s.mesh).chain(rig) {
                if let Handle::Strong(a) = h {
                    *out.entry(Arc::as_ptr(a) as usize).or_insert(0) += 1;
                }
            }
        }
        out
    }
}

/// The asset stores [`prepare_into`] puts a model's meshes, materials and skins into.
pub(crate) trait ModelSink: TextureSource {
    fn data(&self) -> &GameData;
    fn mesh(&mut self, mesh: Mesh) -> Handle<Mesh>;
    fn material(&mut self, material: NifMaterial) -> Handle<NifMaterial>;
    fn bindposes(&mut self, binds: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes>;
    /// A morphing shape's mesh ([`crate::morph::MorphMeshes`]).
    fn morph(&mut self, mesh: AssetId<Mesh>, morph: Arc<crate::morph::ShapeMorph>);
}

/// The main thread's asset stores.
pub(crate) struct Stores<'a> {
    textures: StoreTextures<'a>,
    meshes: &'a mut Assets<Mesh>,
    materials: &'a mut Assets<NifMaterial>,
    bindposes: &'a mut Assets<SkinnedMeshInverseBindposes>,
    morphs: &'a mut crate::morph::MorphMeshes,
}

impl TextureSource for Stores<'_> {
    fn texture(&mut self, raw_path: &str, srgb: bool) -> Option<Handle<Image>> {
        self.textures.texture(raw_path, srgb)
    }
    fn normal(&mut self, raw_path: &str) -> Option<(Handle<Image>, bool)> {
        self.textures.normal(raw_path)
    }
    fn lacks_alpha(&self, h: &Handle<Image>) -> bool {
        self.textures.lacks_alpha(h)
    }
    fn alpha_is_mask(&self, raw_path: &str) -> bool {
        self.textures.alpha_is_mask(raw_path)
    }
    fn alpha_is_opaque(&self, raw_path: &str) -> bool {
        self.textures.alpha_is_opaque(raw_path)
    }
    fn solid_texels(&self, raw_path: &str) -> crate::texture::SolidTexels {
        self.textures.solid_texels(raw_path)
    }
    fn resolve(&self, raw_path: &str) -> String {
        self.textures.resolve(raw_path)
    }
    fn pbr_set(&mut self, resolved_diffuse: &str) -> Option<crate::authored::PbrSet> {
        self.textures.pbr_set(resolved_diffuse)
    }
    fn authored_on(&self) -> bool {
        self.textures.authored_on()
    }
}

impl ModelSink for Stores<'_> {
    fn data(&self) -> &GameData {
        self.textures.data
    }
    fn mesh(&mut self, mesh: Mesh) -> Handle<Mesh> {
        self.meshes.add(mesh)
    }
    fn material(&mut self, material: NifMaterial) -> Handle<NifMaterial> {
        self.materials.add(material)
    }
    fn bindposes(&mut self, binds: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes> {
        self.bindposes.add(binds)
    }
    fn morph(&mut self, mesh: AssetId<Mesh>, morph: Arc<crate::morph::ShapeMorph>) {
        self.morphs.add(mesh, morph);
    }
}

/// A worker thread's stores: handles reserved from the main thread's stores, the assets
/// kept until the main thread puts them in ([`ModelCtx::take_fetched`]). Textures come
/// from the cache's list as it was when the work was sent, or are decoded here
/// (`texture::worker_texture`).
pub(crate) struct Deferred {
    data: GameData,
    providers: Providers,
    cached: Arc<TextureSnapshot>,
    workers: Arc<WorkerTextures>,
    bc_supported: bool,
    unmasked: HashMap<AssetId<Image>, bool>,
    out: DeferredAssets,
}

/// The handle providers of the asset stores a worker prepares into.
#[derive(Clone)]
struct Providers {
    meshes: AssetHandleProvider,
    materials: AssetHandleProvider,
    bindposes: AssetHandleProvider,
    images: AssetHandleProvider,
}

impl Deferred {
    /// What it made, for [`ModelCtx::put_in`].
    pub(crate) fn into_assets(self) -> DeferredAssets {
        self.out
    }
}

/// What a worker made for one model, by the handles it reserved.
#[derive(Default)]
pub(crate) struct DeferredAssets {
    meshes: Vec<(Handle<Mesh>, Mesh)>,
    materials: Vec<(Handle<NifMaterial>, NifMaterial)>,
    bindposes: Vec<(Handle<SkinnedMeshInverseBindposes>, SkinnedMeshInverseBindposes)>,
    morphs: Vec<(AssetId<Mesh>, Arc<crate::morph::ShapeMorph>)>,
}

impl TextureSource for Deferred {
    fn texture(&mut self, raw_path: &str, srgb: bool) -> Option<Handle<Image>> {
        let usage = if srgb { TextureUsage::Color } else { TextureUsage::Linear };
        let (h, _, unmasked) = worker_texture(raw_path, usage, &self.data, &self.cached, &self.workers, &self.providers.images, self.bc_supported)?;
        self.unmasked.insert(h.id(), unmasked);
        Some(h)
    }
    fn normal(&mut self, raw_path: &str) -> Option<(Handle<Image>, bool)> {
        let (h, _, unmasked) = worker_texture(raw_path, TextureUsage::Normal, &self.data, &self.cached, &self.workers, &self.providers.images, self.bc_supported)?;
        self.unmasked.insert(h.id(), unmasked);
        Some((h, unmasked))
    }
    fn lacks_alpha(&self, h: &Handle<Image>) -> bool {
        self.unmasked.get(&h.id()).copied().unwrap_or(false)
    }
    fn alpha_is_mask(&self, raw_path: &str) -> bool {
        self.workers.alpha_is_mask(raw_path, &self.data)
    }
    fn alpha_is_opaque(&self, raw_path: &str) -> bool {
        self.workers.alpha_is_opaque(raw_path, &self.data)
    }
    fn solid_texels(&self, raw_path: &str) -> crate::texture::SolidTexels {
        self.workers.solid_texels(raw_path, &self.data)
    }
    fn resolve(&self, raw_path: &str) -> String {
        crate::texture::resolved_path(raw_path, |p| self.data.vfs.exists(p))
    }
    fn authored_on(&self) -> bool {
        crate::authored::enabled()
    }
    fn pbr_set(&mut self, resolved_diffuse: &str) -> Option<crate::authored::PbrSet> {
        let (data, cached, workers, images, bc, unmasked) = (&self.data, &self.cached, &self.workers, &self.providers.images, self.bc_supported, &mut self.unmasked);
        crate::authored::find(data, crate::authored::enabled(), resolved_diffuse, &workers.authored, |path, usage| {
            let (h, format, no_alpha) = worker_texture_exact(path, usage, data, cached, workers, images, bc)?;
            unmasked.insert(h.id(), no_alpha);
            Some((h, Some(format)))
        })
    }
}

impl ModelSink for Deferred {
    fn data(&self) -> &GameData {
        &self.data
    }
    fn mesh(&mut self, mesh: Mesh) -> Handle<Mesh> {
        let h = self.providers.meshes.reserve_handle().typed::<Mesh>();
        self.out.meshes.push((h.clone(), mesh));
        h
    }
    fn material(&mut self, material: NifMaterial) -> Handle<NifMaterial> {
        let h = self.providers.materials.reserve_handle().typed::<NifMaterial>();
        self.out.materials.push((h.clone(), material));
        h
    }
    fn bindposes(&mut self, binds: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes> {
        let h = self.providers.bindposes.reserve_handle().typed::<SkinnedMeshInverseBindposes>();
        self.out.bindposes.push((h.clone(), binds));
        h
    }
    fn morph(&mut self, mesh: AssetId<Mesh>, morph: Arc<crate::morph::ShapeMorph>) {
        self.out.morphs.push((mesh, morph));
    }
}

/// Whether a model is landscape LOD (`meshes\landscape\lod\`: the LOD chunks and object
/// blocks nvforever's lod.rs draws), which takes no authored set (#2981).
pub(crate) fn is_lod_model(path: &str) -> bool {
    fnv_vfs::normalize(path).starts_with("meshes\\landscape\\lod\\")
}

/// A model prepared on a worker thread, waiting for the main thread, with the meshes it
/// drew that its file's other variants may share ([`SharedGeometry`]).
type Fetched = (Result<PreparedModel, String>, DeferredAssets, DrawnGeometry);

/// The cache key of a model: its normalised path, marked for the copy that keeps CPU
/// meshes, for the first-person copy and for a list of alternate textures (by the list's
/// hash). The CPU mark keeps a copy without CPU meshes from answering
/// [`ModelCtx::model_with_cpu`].
/// A triangle's plane in the model's space: its unit normal in thousandths, turned to
/// point to the positive side of its first non-zero axis, and its distance from the
/// origin in sixteenths of a unit.
type PlaneKey = [i32; 4];

/// A triangle by its plane and its extent (smallest and largest corner).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlaneTriangle {
    plane: PlaneKey,
    min: Vec3,
    max: Vec3,
}

/// The triangles of `mesh` placed by `t` (the shape's transform below the model's root),
/// by plane; degenerate ones are left out.
fn plane_triangles(mesh: &Mesh, t: Affine3A) -> Vec<PlaneTriangle> {
    let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return Vec::new() };
    let Some(indices) = mesh.indices() else { return Vec::new() };
    let indices: Vec<usize> = indices.iter().collect();
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|c| c.iter().all(|&i| i < p.len()))
        .filter_map(|c| {
            let [a, b, d] = [0, 1, 2].map(|k| t.transform_point3(Vec3::from_array(p[c[k]])));
            let n = (b - a).cross(d - a).try_normalize()?;
            let first = [n.x, n.y, n.z].into_iter().find(|v| v.abs() > 1e-3).unwrap_or(1.0);
            let n = if first < 0.0 { -n } else { n };
            let plane = [(n.x * 1000.0).round() as i32, (n.y * 1000.0).round() as i32, (n.z * 1000.0).round() as i32, (n.dot(a) * 16.0).round() as i32];
            Some(PlaneTriangle { plane, min: a.min(b).min(d), max: a.max(b).max(d) })
        })
        .collect()
}

/// Side of the cells [`CoplanarTriangles`] files triangles under (units).
const COPLANAR_CELL: f32 = 128.0;

/// The triangles of a model's shapes taken so far, by plane and by the cells of
/// [`COPLANAR_CELL`] units their extents touch, so a triangle is compared only with those
/// near it (a floor of thousands of triangles in one plane stays cheap). A triangle
/// touching more than [`MAX_CELLS`] cells is kept once, by plane alone.
#[derive(Default)]
struct CoplanarTriangles {
    cells: HashMap<(PlaneKey, [i32; 3]), Vec<Extent>>,
    large: HashMap<PlaneKey, Vec<Extent>>,
}

/// A triangle's smallest and largest corner.
type Extent = (Vec3, Vec3);

/// The most cells a triangle is filed under (see [`CoplanarTriangles`]).
const MAX_CELLS: i32 = 16;

/// The cells a triangle's extent touches, or none when it touches more than
/// [`MAX_CELLS`].
fn coplanar_cells(min: Vec3, max: Vec3) -> Option<impl Iterator<Item = [i32; 3]>> {
    let lo = (min / COPLANAR_CELL).floor().as_ivec3();
    let hi = (max / COPLANAR_CELL).floor().as_ivec3();
    let n = (hi - lo + IVec3::ONE).as_i64vec3();
    (n.x * n.y * n.z <= MAX_CELLS as i64).then(|| (lo.x..=hi.x).flat_map(move |x| (lo.y..=hi.y).flat_map(move |y| (lo.z..=hi.z).map(move |z| [x, y, z]))))
}

/// Whether two coplanar extents overlap by more than half a unit along two axes (not
/// only along an edge).
fn extents_overlap(a: Extent, b: Extent) -> bool {
    let o = a.1.min(b.1) - a.0.max(b.0);
    o.min_element() > -0.01 && [o.x, o.y, o.z].iter().filter(|&&v| v > 0.5).count() >= 2
}

impl CoplanarTriangles {
    /// Whether `tri` lies on a triangle taken before: the same plane and extents that
    /// overlap ([`extents_overlap`]).
    fn overlaps(&self, tri: &PlaneTriangle) -> bool {
        let e = (tri.min, tri.max);
        let hit = |list: Option<&Vec<Extent>>| list.is_some_and(|l| l.iter().any(|&x| extents_overlap(e, x)));
        if hit(self.large.get(&tri.plane)) {
            return true;
        }
        match coplanar_cells(tri.min, tri.max) {
            Some(mut cells) => cells.any(|cell| hit(self.cells.get(&(tri.plane, cell)))),
            // A large triangle: against every filed one of its plane.
            None => self.cells.iter().any(|((plane, _), l)| *plane == tri.plane && l.iter().any(|&x| extents_overlap(e, x))),
        }
    }

    fn extend(&mut self, tris: Vec<PlaneTriangle>) {
        for t in tris {
            match coplanar_cells(t.min, t.max) {
                Some(cells) => {
                    for cell in cells {
                        self.cells.entry((t.plane, cell)).or_default().push((t.min, t.max));
                    }
                }
                None => self.large.entry(t.plane).or_default().push((t.min, t.max)),
            }
        }
    }
}

/// Depth bias, towards the camera, of a shape that lies on an earlier shape of its model
/// (#5798): the decal's constant ([`crate::nif_material::DECAL_BIAS`]), a
/// few steps of the depth buffer.
pub const COINCIDENT_BIAS: f32 = crate::nif_material::DECAL_BIAS as f32;

/// A shape that lies on an earlier shape of its model, in the same plane (The Pitt's
/// `dlcpittmarketmidstr2way01.nif`: the torn wallpaper `:1` over the bare wall `:0`, both
/// alpha-tested; Lonesome Road's copy cuts the two into different triangles) is drawn
/// over it: with the same depths both pass the
/// depth test and the one drawn last would win, a different one from frame to frame. The
/// original draws a model's shapes in their file order, so the later one lies on top
/// [hypothesis, #5798]. Opaque and alpha-tested shapes only: on a blended shape the
/// material's depth bias would also move it in the draw order. Returns whether it was set.
fn draw_over_earlier(material: &mut NifMaterial) -> bool {
    if !matches!(material.base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)) {
        return false;
    }
    material.base.depth_bias += COINCIDENT_BIAS;
    true
}

fn model_key(path: &str, keep_cpu: bool, first_person: bool, swaps: &[AltTexture]) -> String {
    let mut key = if first_person { format!("{path}|1stperson") } else { path.to_string() };
    if keep_cpu {
        key.push_str("|cpu");
    }
    if !swaps.is_empty() {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        swaps.hash(&mut h);
        key = format!("{key}|swap{:016x}", h.finish());
    }
    key
}

/// [design] One plain model of a list asked for again and again
/// ([`ModelCtx::models_ready_keyed`]): its normalised path, alternate textures and cache key,
/// made once. A cell waiting for its models asks every frame, and building the path and
/// key anew for each of its references each time was an allocation per reference per
/// frame. The key is the one [`ModelCtx::models_ready`] makes for the same path and list;
/// it depends on nothing but them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyKey {
    key: String,
    path: String,
    swaps: Vec<AltTexture>,
}

impl ReadyKey {
    /// The key of the model at `path` drawn with `swaps` (none: the plain model).
    pub fn new(path: &str, swaps: Vec<AltTexture>) -> Self {
        let path = fnv_vfs::normalize(path);
        let key = model_key(&path, false, false, &swaps);
        Self { key, path, swaps }
    }
}

#[derive(SystemParam)]
pub struct ModelCtx<'w> {
    pub cache: ResMut<'w, ModelCache>,
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<NifMaterial>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub textures: ResMut<'w, TextureCache>,
    pub data: Res<'w, GameData>,
    pub formats: Option<Res<'w, CompressedImageFormatSupport>>,
    pub bindposes: ResMut<'w, Assets<SkinnedMeshInverseBindposes>>,
}

impl ModelCtx<'_> {
    /// The string extra data named `key` (`UPB`, `Prn`) of the model's named nodes, by
    /// node name. Reads the file again the first time: for the few models that need it (a
    /// weapon whose parts hang from different bones); cached, as every NPC holding the
    /// weapon asks (a weapon's file read and parsed again per NPC drawn).
    pub fn node_strings(&mut self, path: &str, key: &str) -> Arc<HashMap<String, String>> {
        let k = (fnv_vfs::normalize(path), key.to_ascii_lowercase());
        if let Some(out) = self.cache.node_strings.get(&k) {
            return out.clone();
        }
        // A panic reading a broken file counts as no strings (logged once: cached).
        let read = crate::guard::guarded(|| Ok(self.read_node_strings(path, key)));
        let out = Arc::new(read.unwrap_or_else(|e| {
            warn!("{path}: {key} strings not read: {e}");
            HashMap::new()
        }));
        self.cache.node_strings.insert(k, out.clone());
        out
    }

    fn read_node_strings(&mut self, path: &str, key: &str) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let Some(bytes) = self.data.read(path) else { return out };
        let schema = self.data.schema.clone();
        let Ok(file) = NifFile::parse(&bytes, Some(&schema)) else { return out };
        let dec = Decoded::new(&file, &bytes, &schema);
        for o in scene_objects(&file, &dec).iter().filter(|o| o.is_node) {
            let (Some(name), Some(Ok(node))) = (&o.name, dec.blocks.get(o.block)) else { continue };
            for &e in node.refs("extra_data").unwrap_or_default() {
                if let Some(x) = dec.get(e).filter(|x| x.text("name").is_some_and(|n| n.eq_ignore_ascii_case(key))) {
                    // Every `UPB` string of a node is kept (`actor::add_node_string`,
                    // #5327); of another key the last, as before.
                    match x.text("string_data") {
                        Some(s) if key.eq_ignore_ascii_case("UPB") => crate::actor::add_node_string(&mut out, name, s),
                        s => out.extend(s.map(|s| (name.clone(), s.to_string()))),
                    }
                }
            }
        }
        out
    }

    /// The prepared model at `path` (loaded on first use).
    pub fn model(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        self.load(path, false)
    }

    /// [design, #7980] A model prepared from `bytes` the caller has read itself (a code
    /// mod's own mesh, read from its package by `nvf_play::codemod_p2a::Phase2aBridge`),
    /// parsed and prepared as [`Self::model`] prepares a file of the game's archives.
    /// `name` names it in the log (it is not looked up in the archives); the textures it
    /// names are still found in the game's data. Not kept in the model cache (no path
    /// there can read it again): the caller keeps the model it gets.
    pub fn model_from_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<PreparedModel, String> {
        let mut share = SharedGeometry::default();
        let mut stores = Stores {
            textures: StoreTextures { textures: &mut self.textures, data: &self.data, images: &mut self.images, formats: self.formats.as_deref() },
            meshes: &mut self.meshes, materials: &mut self.materials,
            bindposes: &mut self.bindposes, morphs: &mut self.cache.morphs,
        };
        let asked = Asked { bytes: Some(bytes), ..default() };
        crate::guard::guarded(|| prepare_unguarded(&mut stores, name, asked, &mut share))
    }

    /// Attachment variant: capture node/property identities in the same decode as
    /// geometry. Stored in the ordinary model cache/sweeper under its own key, so
    /// ordinary world streaming does not retain an unused second scene graph.
    pub fn model_for_attachment(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        let path = fnv_vfs::normalize(path);
        let key = format!("{}|attachment", model_key(&path, false, false, &[]));
        if let Some(model) = self.cache.map.get(&key) { return model.clone(); }
        let mut share = self.cache.shared_geometry(&path);
        let mut stores = Stores {
            textures: StoreTextures { textures: &mut self.textures, data: &self.data, images: &mut self.images, formats: self.formats.as_deref() },
            meshes: &mut self.meshes, materials: &mut self.materials,
            bindposes: &mut self.bindposes, morphs: &mut self.cache.morphs,
        };
        let asked = Asked { attachments: true, ..default() };
        let model = match crate::guard::guarded(|| prepare_unguarded(&mut stores, &path, asked, &mut share)) {
            Ok(model) => Some(Arc::new(model)),
            Err(error) => { crate::guard::failed(&mut self.cache.failures, "model", format!("{key}: {error}")); None }
        };
        self.cache.put(key, model.clone(), share.drawn);
        model
    }

    /// Like [`Self::model`], also keeping a CPU copy of every shape's mesh (for code that
    /// derives new meshes from it later). Cached apart from the copy without CPU meshes.
    pub fn model_with_cpu(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        self.load(path, true)
    }

    /// [`Self::model_with_cpu`] without preparing on this thread: the model (`Some(None)`
    /// when it fails) once prepared, else `None` while a worker thread prepares it (asked
    /// for here the first time). For callers that can wait a few frames instead of
    /// reading and parsing a large file in one (`nvforever::lod` object blocks).
    pub fn model_with_cpu_ready(&mut self, path: &str) -> Option<Option<Arc<PreparedModel>>> {
        let path = fnv_vfs::normalize(path);
        let key = model_key(&path, true, false, &[]);
        if let Some(m) = self.cache.map.get(&key) {
            return Some(m.clone());
        }
        if let Some(f) = self.cache.fetched.remove(&key) {
            return Some(self.take_in(key, f));
        }
        if !self.cache.fetching.contains_key(&key) {
            self.fetch(key, path, true, Vec::new(), &mut None, ReadPriority::default());
        }
        None
    }

    /// Ask a worker thread for [`Self::model_with_cpu`]'s model unless it is prepared or
    /// under way; nothing is taken in here.
    pub fn request_model_with_cpu(&mut self, path: &str) {
        let path = fnv_vfs::normalize(path);
        let key = model_key(&path, true, false, &[]);
        let c = &self.cache;
        if !(c.map.contains_key(&key) || c.fetched.contains_key(&key) || c.fetching.contains_key(&key)) {
            self.fetch(key, path, true, Vec::new(), &mut None, ReadPriority::default());
        }
    }

    /// Like [`Self::model`], drawn with the first-person form of each texture that has
    /// one (`crate::texture::first_person_texture`): the weapon in the arms rig's hands.
    pub fn model_first_person(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        self.load_as(path, Asked { first_person: true, ..default() })
    }

    /// Like [`Self::model`] (or [`Self::model_first_person`]), with a record's alternate
    /// textures on the shapes they name (`fnv_world::alt_textures`; texture-swaps.md):
    /// a copy of the model of its own, cached by the list. No list: the plain model.
    pub fn model_swapped(&mut self, path: &str, first_person: bool, swaps: &[AltTexture]) -> Option<Arc<PreparedModel>> {
        self.load_as(path, Asked { first_person, swaps, ..default() })
    }

    fn load(&mut self, path: &str, keep_cpu: bool) -> Option<Arc<PreparedModel>> {
        self.load_as(path, Asked { keep_cpu, ..default() })
    }

    /// [design] Close-up overlays have their own near camera, far from the player
    /// camera that drives streaming. Pin their textures at the configured floor.
    pub fn model_pinned(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        self.load_as(path, Asked { overlay: true, ..default() })
    }

    /// Like [`Self::model_pinned`], retaining CPU meshes for the monitor screen.
    pub fn model_with_cpu_pinned(&mut self, path: &str) -> Option<Arc<PreparedModel>> {
        self.load_as(path, Asked { overlay: true, keep_cpu: true, ..default() })
    }

    fn load_as(&mut self, path: &str, asked: Asked<'_>) -> Option<Arc<PreparedModel>> {
        let path = fnv_vfs::normalize(path);
        let key = asked.cache_key(&path);
        if let Some(m) = self.cache.map.get(&key) {
            return m.clone();
        }
        // Prepared on a worker thread and not taken in yet. One still under way is
        // prepared here again (its work is dropped when it comes in): waiting for it could
        // mean waiting for the whole queue before it.
        if let Some(f) = self.cache.fetched.remove(&key) {
            return self.take_in(key, f);
        }
        // One still waiting for a read-pool thread is given up: a worker would only build it
        // again (begun, it runs to its end and is dropped when it comes in).
        if let Some(&(ticket, _)) = self.cache.tickets.get(&key) {
            if ticket.cancel() {
                self.cache.fetching.remove(&key);
                self.cache.tickets.remove(&key);
            }
        }
        let mut share = self.cache.shared_geometry(&path);
        let m = match self.prepare(&path, asked, &mut share) {
            Ok(m) => Some(Arc::new(m)),
            Err(e) => {
                crate::guard::failed(&mut self.cache.failures, "model", format!("{key}: {e}"));
                None
            }
        };
        self.cache_prepared(key, m, share.drawn)
    }

    /// Whether every model of `wanted` (path, alternate textures) is prepared (or known
    /// to fail), so drawing them reads no file on this thread. The rest are prepared on
    /// worker threads (read, parsed, meshes built, textures decoded), taken in by
    /// [`Self::take_fetched`]: a cell can wait for them instead of stalling the frame it
    /// is drawn in (`nvforever::world`, docs/design/streaming-hitches.md).
    pub fn models_ready<'p>(&mut self, wanted: impl IntoIterator<Item = (&'p str, &'p [AltTexture])>) -> bool {
        let mut ready = true;
        let mut shared = None;
        for (path, swaps) in wanted {
            let path = fnv_vfs::normalize(path);
            let key = model_key(&path, false, false, swaps);
            if self.cache.map.contains_key(&key) {
                continue;
            }
            ready = false;
            if self.cache.fetching.contains_key(&key) || self.cache.fetched.contains_key(&key) {
                continue;
            }
            self.fetch(key, path, false, swaps.to_vec(), &mut shared, ReadPriority::default());
        }
        ready
    }

    /// [`Self::models_ready`] for keys made ahead ([`ReadyKey`]): the same answer and the
    /// same requests in the same order, with nothing built for a model already prepared
    /// or under way.
    pub fn models_ready_keyed<'k>(&mut self, wanted: impl IntoIterator<Item = &'k ReadyKey>) -> bool {
        self.ready_keyed(wanted, None)
    }

    /// [`Self::models_ready_keyed`] asked with `priority` (the streamer's, by how soon the
    /// cell is needed): new requests take their turn on the read pool by it, and one still
    /// waiting for a thread is moved up to it if it comes first.
    pub fn models_ready_keyed_at<'k>(&mut self, wanted: impl IntoIterator<Item = &'k ReadyKey>, priority: ReadPriority) -> bool {
        self.ready_keyed(wanted, Some(priority))
    }

    fn ready_keyed<'k>(&mut self, wanted: impl IntoIterator<Item = &'k ReadyKey>, priority: Option<ReadPriority>) -> bool {
        let mut ready = true;
        let mut shared = None;
        for k in wanted {
            if self.cache.map.contains_key(&k.key) {
                continue;
            }
            ready = false;
            if self.cache.fetching.contains_key(&k.key) {
                // Only a priority before the last one asked goes to the queue: a cell waited
                // on asks every frame.
                if let Some((p, (ticket, last))) = priority.zip(self.cache.tickets.get_mut(&k.key)) {
                    if p.before(*last) {
                        ticket.raise(p);
                        *last = p;
                    }
                }
                continue;
            }
            if self.cache.fetched.contains_key(&k.key) {
                continue;
            }
            self.fetch(k.key.clone(), k.path.clone(), false, k.swaps.clone(), &mut shared, priority.unwrap_or_default());
        }
        ready
    }

    /// Keep a covered interior's prepared models alive until its final spawn slice.
    pub fn reserve_models(&mut self, pending: &mut Vec<ReadyKey>, reserved: &mut Vec<Arc<PreparedModel>>) -> bool {
        self.models_ready_keyed_at(pending.iter(), ReadPriority::NOW);
        pending.retain(|k| {
            let Some(model) = self.cache.map.get(&k.key) else { return true };
            reserved.extend(model.iter().cloned());
            false
        });
        pending.is_empty()
    }

    /// Prepare the model at `path` (normalised) on a worker thread under `key`, taken in
    /// by [`Self::take_fetched`]. `shared`: the texture list and handle providers, made
    /// on the first call and reused for the rest of a batch. `priority`: its turn on the read
    /// pool (`crate::read_pool`).
    fn fetch(&mut self, key: String, path: String, keep_cpu: bool, swaps: Vec<AltTexture>, shared: &mut Option<(Arc<TextureSnapshot>, Providers)>, priority: ReadPriority) {
        if shared.is_none() {
            let providers = Providers {
                meshes: self.meshes.get_handle_provider(),
                materials: self.materials.get_handle_provider(),
                bindposes: self.bindposes.get_handle_provider(),
                images: self.images.get_handle_provider(),
            };
            *shared = Some((self.texture_snapshot(), providers));
        }
        let (cached, providers) = shared.clone().expect("made above");
        let mut sink = self.deferred_with(cached, providers);
        // The meshes of the variants already cached; a variant still under way offers none
        // (`SharedGeometry`).
        let mut share = self.cache.shared_geometry(&path);
        let asked = std::time::Instant::now();
        let (task, ticket) = crate::read_pool::spawn_at(priority, async move {
            let m = prepare_into(&mut sink, &path, Asked { keep_cpu, swaps: &swaps, ..default() }, &mut share);
            crate::read_pool::record_ready(asked);
            (m, sink.out, share.drawn)
        });
        self.cache.tickets.insert(key.clone(), (ticket, priority));
        self.cache.fetching.insert(key, task);
    }

    /// A [`crate::TextureWarmer`] for a read-pool task: decodes textures into the worker
    /// list the main thread's loads take from, skipping those the cache holds now.
    pub fn texture_warmer(&mut self) -> crate::TextureWarmer {
        let cached = self.texture_snapshot();
        let bc = self.formats.as_deref().is_none_or(|f| f.0.contains(CompressedImageFormats::BC));
        crate::TextureWarmer::new((*self.data).clone(), cached, self.textures.workers.clone(), self.images.get_handle_provider(), bc)
    }

    fn deferred_with(&self, cached: Arc<TextureSnapshot>, providers: Providers) -> Deferred {
        Deferred {
            data: (*self.data).clone(),
            providers,
            cached,
            // The producer cache also owns this pool's authored DDS source metadata.
            // A snapshot hit reuses it without decoding or re-reading the DDS.
            workers: self.textures.workers.clone(),
            bc_supported: self.formats.as_deref().is_none_or(|f| f.0.contains(CompressedImageFormats::BC)),
            unmasked: HashMap::new(),
            out: DeferredAssets::default(),
        }
    }

    /// A sink for preparing on a worker thread (an actor part, `actor::ActorCtx::parts_ready`):
    /// handles reserved from these stores, textures from the cache's list or decoded there.
    /// Its assets go in with [`Self::put_in`].
    pub(crate) fn deferred(&mut self) -> Deferred {
        let providers = Providers {
            meshes: self.meshes.get_handle_provider(),
            materials: self.materials.get_handle_provider(),
            bindposes: self.bindposes.get_handle_provider(),
            images: self.images.get_handle_provider(),
        };
        let cached = self.texture_snapshot();
        self.deferred_with(cached, providers)
    }

    /// The main thread's stores as a sink (an actor part prepared here).
    pub(crate) fn stores(&mut self) -> Stores<'_> {
        Stores {
            textures: StoreTextures { textures: &mut self.textures, data: &self.data, images: &mut self.images, formats: self.formats.as_deref() },
            meshes: &mut self.meshes, materials: &mut self.materials,
            bindposes: &mut self.bindposes, morphs: &mut self.cache.morphs,
        }
    }

    /// Put what a worker's sink made into the stores: the textures every worker decoded so
    /// far, then the sink's meshes, materials, skins and morphs under their reserved handles.
    pub(crate) fn put_in(&mut self, out: DeferredAssets, now: f64) {
        self.textures.take_workers(&mut self.images, now);
        self.insert_deferred(out);
    }

    fn insert_deferred(&mut self, out: DeferredAssets) {
        for (h, mesh) in out.meshes {
            let _ = self.meshes.insert(h.id(), mesh);
        }
        for (h, material) in out.materials {
            let _ = self.materials.insert(h.id(), material);
        }
        for (h, binds) in out.bindposes {
            let _ = self.bindposes.insert(h.id(), binds);
        }
        for (id, morph) in out.morphs {
            self.cache.morphs.add(id, morph);
        }
    }

    /// The texture cache's list for workers: the last copy while it is unchanged and a
    /// worker still holds it (its strong handles keep the textures from being released
    /// only as long as workers run).
    fn texture_snapshot(&mut self) -> Arc<TextureSnapshot> {
        let generation = self.textures.generation();
        if let Some(s) = self.cache.snapshot.as_ref().filter(|(g, _)| *g == generation).and_then(|(_, w)| w.upgrade()) {
            return s;
        }
        let s = Arc::new(self.textures.snapshot(&self.images));
        self.cache.snapshot = Some((generation, Arc::downgrade(&s)));
        s
    }

    /// Put what worker threads prepared into the asset stores and the cache: every texture
    /// they decoded, and models for as long as `budget` allows (all of them without one);
    /// the number of models taken in. `now`: real seconds.
    pub fn take_fetched(&mut self, now: f64, budget: Option<std::time::Duration>) -> usize {
        let t0 = std::time::Instant::now();
        let cache = &mut *self.cache;
        let mut done = 0;
        cache.fetching.retain(|key, task| match check_ready(task) {
            Some(f) => {
                cache.tickets.remove(key);
                cache.fetched.insert(key.clone(), f);
                done += 1;
                false
            }
            None => true,
        });
        cache.pool_done += done;
        // After the work done is collected: its textures are all in the shared list.
        self.textures.take_workers(&mut self.images, now);
        let mut n = 0;
        let keys: Vec<String> = self.cache.fetched.keys().cloned().collect();
        for key in keys {
            if budget.is_some_and(|b| t0.elapsed() >= b) {
                break;
            }
            let Some(f) = self.cache.fetched.remove(&key) else { continue };
            self.take_in(key, f);
            n += 1;
        }
        self.cache.pool_done += n as u64;
        n
    }

    /// Put one model prepared on a worker thread into the stores and the cache (unless
    /// it was prepared here meanwhile).
    fn take_in(&mut self, key: String, (m, out, drawn): Fetched) -> Option<Arc<PreparedModel>> {
        if let Some(m) = self.cache.map.get(&key) {
            return m.clone();
        }
        self.insert_deferred(out);
        let m = match m {
            Ok(m) => Some(Arc::new(m)),
            Err(e) => {
                crate::guard::failed(&mut self.cache.failures, "model", format!("{key}: {e}"));
                None
            }
        };
        self.cache_prepared(key, m, drawn)
    }

    fn cache_prepared(&mut self, key: String, m: Option<Arc<PreparedModel>>, drawn: DrawnGeometry) -> Option<Arc<PreparedModel>> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let Some(model) = m.as_ref().filter(|_| crate::texture::terrain_bc1_prototype()) {
            // Only the final shape materials count, after swaps and authored replacements.
            let normals = model.shapes.iter().filter_map(|s| self.materials.get(&s.material))
                .filter_map(|m| m.base.normal_map_texture.as_ref()).map(Handle::id);
            self.textures.record_mesh_normals(normals);
        }
        self.cache.put(key, m.clone(), drawn);
        m
    }

    /// [design, #2685] An ANIO model prepared for the named idle's external tracks.
    /// Its separate cache entry preserves ordinary placed-model preparation.
    pub fn model_for_idle(&mut self, path: &str, idle: u32, clip: &Clip) -> Option<Arc<PreparedModel>> {
        let path = fnv_vfs::normalize(path);
        let key = format!("{path}|actor-idle-{idle:08x}");
        if let Some(model) = self.cache.map.get(&key) {
            return model.clone();
        }
        let mut share = self.cache.shared_geometry(&path);
        let mut stores = Stores {
            textures: StoreTextures { textures: &mut self.textures, data: &self.data, images: &mut self.images, formats: self.formats.as_deref() },
            meshes: &mut self.meshes, materials: &mut self.materials,
            bindposes: &mut self.bindposes, morphs: &mut self.cache.morphs,
        };
        let asked = Asked { external: Some(clip), ..default() };
        let model = crate::guard::guarded(|| prepare_unguarded(&mut stores, &path, asked, &mut share))
            .map(Arc::new).map_err(|e| warn!("anim object: {path}: {e}")).ok();
        self.cache.put(key, model.clone(), share.drawn);
        model
    }

    fn prepare(&mut self, path: &str, asked: Asked<'_>, share: &mut SharedGeometry) -> Result<PreparedModel, String> {
        let mut stores = Stores {
            textures: StoreTextures { textures: &mut self.textures, data: &self.data, images: &mut self.images, formats: self.formats.as_deref() },
            meshes: &mut self.meshes,
            materials: &mut self.materials,
            bindposes: &mut self.bindposes,
            morphs: &mut self.cache.morphs,
        };
        prepare_into(&mut stores, path, asked, share)
    }
}

/// Prepare the model at `path` (normalised) into `sink`'s asset stores: on the main
/// thread ([`Stores`]) or on a worker thread ([`Deferred`]), taking the meshes `share`
/// offers where they are the same ([`SharedGeometry`]).
/// A panic while preparing is that model's failure, not the game's (guard.rs).
fn prepare_into(sink: &mut impl ModelSink, path: &str, asked: Asked<'_>, share: &mut SharedGeometry) -> Result<PreparedModel, String> {
    crate::guard::guarded(|| prepare_unguarded(sink, path, asked, share))
}

/// Which variant of a model [`prepare_unguarded`] makes: the marks of its cache key
/// (`model_key`), with the attachment copy's scene graph and an external idle's clip.
#[derive(Clone, Copy, Default)]
struct Asked<'a> {
    /// Keep a CPU copy of every shape's mesh ([`PreparedShape::cpu`]).
    keep_cpu: bool,
    /// The first-person form of the textures.
    first_person: bool,
    overlay: bool,
    /// A record's alternate textures.
    swaps: &'a [AltTexture],
    /// Capture the scene graph for [`ModelCtx::model_for_attachment`].
    attachments: bool,
    /// An external idle's clip ([`ModelCtx::model_for_idle`]).
    external: Option<&'a Clip>,
    /// The file's bytes, read by the caller instead of from the archives
    /// ([`ModelCtx::model_from_bytes`]).
    bytes: Option<&'a [u8]>,
}

impl Asked<'_> {
    fn cache_key(self, path: &str) -> String {
        let mut key = model_key(path, self.keep_cpu, self.first_person, self.swaps);
        // A world cache hit would bypass the texture requests that pin shared
        // images and queue already-low ones for restoration in stream_census.
        if self.overlay { key.push_str("|overlay"); }
        key
    }

    fn texture_scope(self) -> crate::texture::StreamScope {
        crate::texture::stream_scope(!self.first_person && !self.overlay)
    }
}

fn prepare_unguarded(sink: &mut impl ModelSink, path: &str, asked: Asked<'_>, share: &mut SharedGeometry) -> Result<PreparedModel, String> {
    let Asked { keep_cpu, first_person, swaps, attachments, external, bytes: given, .. } = asked;
    let _streams = asked.texture_scope();

    let game = sink.data().clone();
    // Where this file's time goes, for the exit's summary (#3149).
    let mut timed = crate::load_times::Timed::start(&crate::load_times::DRAWN);
    let read;
    let bytes: &[u8] = match given {
        Some(b) => b,
        None => {
            read = game.read(path).ok_or_else(|| {
                crate::data::note_absent(&game, path);
                "not in any archive"
            })?;
            &read
        }
    };
    timed.read();
    let schema = game.schema.clone();
    let file = NifFile::parse(bytes, Some(&schema)).map_err(|e| e.to_string())?;
    timed.parsed();
    if file.size_table_ignored {
        // Its size table is wrong; the blocks were split by decoding them (#3198).
        bevy::log::info!("model: {path}: its block-size table does not fit its blocks; read block by block");
    }
    let dec = Decoded::new(&file, bytes, &schema);
    timed.decoded();
    // Which textures this mesh names, by its archive (#6069: the reports' missing textures).
    crate::texture_namers::note_mesh(&game, path, &file, &dec);
    let objects = scene_objects(&file, &dec);
    let by_block: HashMap<usize, &SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    // A mesh a particle emitter starts its particles on is not drawn (#8787).
    let emitter_meshes = crate::particles::emitter_mesh_blocks(&dec);
    let shown_emitters = emitter_meshes.iter().filter(|&&b| dec.blocks.get(b).and_then(|s| s.as_ref().ok()).and_then(|s| s.int("flags")).unwrap_or(0) & 1 == 0).count();
    if shown_emitters > 0 {
        bevy::log::info!("model: {path}: {shown_emitters} particle emitter mesh(es) without the hidden flag not drawn");
    }
    let hidden_self = |b: usize| {
        dec.blocks[b].as_ref().ok().and_then(|s| s.int("flags")).unwrap_or(0) & 1 != 0
            || is_editor_marker(by_block.get(&b).and_then(|o| o.name.as_deref()))
            || emitter_meshes.contains(&b)
    };

    let mut out = PreparedModel {
        extra_data: Arc::new(crate::NifExtraData::from_decoded(&file, &dec)),
        ..default()
    };
    let mut shape_objects = HashMap::new();
    let (mut nodes, node_index) = model_nodes(&objects);
    for (block, i) in &node_index {
        if nodes[*i].billboard.is_some() {
            nodes[*i].billboard = Some(dec.blocks[*block].as_ref().ok().and_then(|s| s.int("billboard_mode")).unwrap_or(0) as u16);
        }
        if nodes[*i].addon.is_some() {
            nodes[*i].addon = dec.blocks[*block].as_ref().ok().and_then(|s| s.int("value")).map(|v| v as i32);
        }
        if nodes[*i].damage_stages.is_some() {
            let field = |k: &str| dec.blocks[*block].as_ref().ok().and_then(|s| s.int(k)).map(|v| v as i32);
            // Unread: shown once damaged at all, never on the intact model [design].
            nodes[*i].damage_stages = Some(field("min").zip(field("max")).unwrap_or((1, i32::MAX)));
        }
    }
    out.light_dimmer = model_light_dimmer(&file, &dec).map(Arc::new);
    out.nodes = nodes;
    out.particles = file.blocks.iter().any(|b| matches!(b.type_name.as_str(), "NiParticleSystem" | "BSStripParticleSystem"));
    let root = objects.iter().find(|o| o.parent.is_none()).map(|r| r.block);
    if let Some(r) = root.and_then(|r| by_block.get(&r)) {
        out.root = affine(&r.transform);
    }

    // The embedded sequence played from load: Idle, else SpecialIdle, that moves at
    // least one node of this file.
    let seqs = sequences(&file, &dec);
    let has = |n: &str| objects.iter().any(|o| o.name.as_deref() == Some(n));
    // The file's first named point or spot light (lights are not scene objects).
    let first_light = model_light(&file, &dec);
    let has_light = |n: &str| first_light.as_ref().is_some_and(|l| l.name == n);
    // A clip moves a node of this file, drives the material of one of its shapes, shows
    // and hides one of its nodes, or drives its light.
    let moves = |c: &Clip| {
        c.tracks.iter().any(|(n, _)| has(n)) || c.materials.iter().any(|m| has(&m.shape)) || c.visibility.iter().any(|(n, ..)| has(n)) || c.lights.iter().any(|l| has_light(&l.light))
            // [design, #2685] Morph-only groups also need a rig and a Playing clock.
            || seqs.iter().filter(|s| s.name.as_deref() == Some(&c.name)).any(|s| s.tracks.iter().any(|t| t.controller_type.as_deref() == Some("NiGeomMorpherController") && t.node_name.as_deref().is_some_and(has)))
    };
    let named = |want: &str| {
        seqs.iter().filter(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(want))).map(Clip::from_sequence).find(&moves)
    };
    let mut idle = named("idle").or_else(|| named("specialidle"));
    // What the model plays as an effect (`nvforever::shot_fx`): its idle sequence or a
    // `SpecialIdle…` one (`SpecialIdle_AreaEffect` in the explosion models), with the
    // controllers no sequence drives.
    let special = || seqs.iter().filter(|s| s.name.as_deref().is_some_and(|n| n.to_ascii_lowercase().starts_with("specialidle"))).map(Clip::from_sequence).find(&moves);
    let effect = effect_clip(&file, &dec, idle.clone().or_else(special)).filter(moves);
    // [design, #7223] Sequences that drive only the file's particle systems, kept when a
    // script plays one of them (Point Lookout's collapse dust, `Forward`): the reference
    // is rigged so `PlayGroup` finds them, and its emitters follow the one playing
    // (particles.md §6.7). Its Idle or SpecialIdle of that kind plays from load.
    let systems: HashSet<String> = file
        .blocks
        .iter()
        .zip(&dec.blocks)
        .filter(|(b, _)| matches!(b.type_name.as_str(), "NiParticleSystem" | "BSStripParticleSystem"))
        .filter_map(|(_, d)| d.as_ref().ok().and_then(|s| s.text("name")).map(str::to_string))
        .collect();
    let particle_groups = particle_only_groups(&seqs, &systems, moves);
    if !particle_groups.is_empty() {
        info!("{path}: sequence(s) [{}] drive only its particle systems: rigged so scripts play them", particle_groups.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
        if idle.is_none() {
            idle = particle_idle(&particle_groups);
        }
    }
    // Controllers that run by themselves (scrolling smoke and dust textures) play
    // with the idle clip, each on its own cycle; a model without one gets a clip of
    // its own for them.
    let free: Vec<MaterialTrack> = free_material_tracks(&file, &dec).into_iter().filter(|t| has(&t.shape)).collect();
    let moving: Vec<(String, Arc<TransformTrack>, OwnCycle)> = free_transform_tracks(&file, &dec).into_iter().filter(|t| has(&t.0)).collect();
    let shows: Vec<(String, BoolTrack, OwnCycle)> = free_visibility_tracks(&file, &dec).into_iter().filter(|t| has(&t.0)).collect();
    if !free.is_empty() || !moving.is_empty() {
        info!("{path}: {} material and {} transform track(s) of controllers of their own, played on their own cycles", free.len(), moving.len());
    }
    if !shows.is_empty() {
        info!("{path}: {} visibility track(s) of controllers of their own, played on their own cycles", shows.len());
    }
    if !free.is_empty() || !moving.is_empty() || !shows.is_empty() {
        match idle.as_mut() {
            Some(c) => {
                c.materials.extend(free);
                c.free.extend(moving);
                c.free_visibility.extend(shows);
            }
            None => idle = Some(Clip::from_controllers(free, moving, shows)),
        }
    }
    // A broken file's clips (NaN keys, timing out of range) are dropped, the model
    // standing still instead.
    let mut idle = idle.and_then(|c| playable(path, c));
    let effect = effect.and_then(|c| playable(path, c));
    if let Some(c) = idle.as_ref().filter(|c| !c.visibility.is_empty()) {
        info!("{path}: its {} sequence shows and hides {} node(s)", c.name, c.visibility.len());
    }
    // [design, #2685] Free morphs keep their shared clock; manager morphs use the rig.
    let morph_of = shape_morphs(&file, &dec);
    let managed_morphs: HashMap<_, _> = geom_morphers(&file, &dec).into_iter().filter_map(|g| {
        let target = usize::try_from(g.target).ok()?;
        let name = by_block.get(&target)?.name.as_deref()?;
        let morph = crate::morph::SequenceMorph::bind(&g, &seqs, name)?;
        Some((target, Arc::new(morph)))
    }).collect();
    // A door's Open and Close, when both move nodes of this file.
    let mut door = named("open").zip(named("close")).and_then(|(open, close)| Some(DoorClips { open: playable(path, open)?, close: playable(path, close)? }));
    // Every named sequence that animates this file (scripts' PlayGroup).
    let mut groups: Vec<Clip> = seqs.iter().filter(|s| s.name.is_some()).map(Clip::from_sequence).filter(&moves).filter_map(|c| playable(path, c)).collect();
    groups.extend(particle_groups.into_iter().filter_map(|c| playable(path, c)));
    // [design, #2685] Prepare external idle targets before choosing material features
    // and rig nodes, including models whose own controllers only blend KF values.
    if let Some(clip) = external {
        idle = Some(clip.clone());
        groups.push(clip.clone());
    }
    // Shapes that wear a driven shape's material or texturing property are driven with it
    // (`material_sharers`, `texturing_sharers`).
    let sharers = material_sharers(&file, &dec);
    let texturing = texturing_sharers(&file, &dec);
    let mut effect = effect;
    if !sharers.is_empty() || !texturing.is_empty() {
        let names: HashMap<String, String> = objects.iter().filter_map(|o| o.name.clone()).map(|n| (n.to_ascii_lowercase(), n)).collect();
        let none = HashMap::new();
        let (mut shared, mut scrolled): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for c in idle.iter_mut().chain(effect.iter_mut()).chain(door.iter_mut().flat_map(|d| [&mut d.open, &mut d.close])).chain(groups.iter_mut()) {
            for (out, added) in [(&mut shared, share_material_tracks(c, &sharers, &none, &names)), (&mut scrolled, share_material_tracks(c, &none, &texturing, &names))] {
                for s in added {
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
        }
        if !shared.is_empty() {
            info!("{path}: shapes sharing a driven material are driven with it: {}", shared.join(", "));
        }
        if !scrolled.is_empty() {
            info!("{path}: shapes sharing a driven texturing property move their texture with it: {}", scrolled.join(", "));
        }
    }
    // Shapes whose material a clip of the rig drives.
    let animated_shapes: HashSet<String> = idle
        .iter()
        .chain(door.iter().flat_map(|d| [&d.open, &d.close]))
        .chain(groups.iter())
        .chain(effect.iter())
        .flat_map(|c| c.materials.iter().map(|m| m.shape.clone()))
        .collect();
    let emissive_shapes: HashSet<String> = idle
        .iter()
        .chain(door.iter().flat_map(|d| [&d.open, &d.close]))
        .chain(groups.iter())
        .chain(effect.iter())
        .flat_map(|c| c.materials.iter().filter(|m| matches!(m.target, MaterialTarget::SelfIllum | MaterialTarget::EmissiveMult)).map(|m| m.shape.clone()))
        .collect();
    let alpha_shapes: HashSet<String> = idle
        .iter()
        .chain(door.iter().flat_map(|d| [&d.open, &d.close]))
        .chain(groups.iter())
        .chain(effect.iter())
        .flat_map(|c| c.materials.iter().filter(|m| m.target == MaterialTarget::Alpha).map(|m| m.shape.clone()))
        .collect();
    // Nodes a clip of the rig shows and hides (`NiVisController`): their shapes are
    // built even when the file hides them, and spawn hidden in the rig.
    let vis_nodes: HashSet<String> = idle
        .iter()
        .chain(door.iter().flat_map(|d| [&d.open, &d.close]))
        .chain(groups.iter())
        .chain(effect.iter())
        .flat_map(|c| c.visibility.iter().map(|(n, ..)| n.clone()).chain(c.free_visibility.iter().map(|(n, ..)| n.clone())))
        .collect();
    // Nodes a clip of the rig scales (#8385), by name in lower case: a scale channel that
    // moves (keys, a spline, a path), and the pose scales of the others (`Static`)
    // ([`clip_scales_node`]). A soft shape at or below such a node keeps its model-size
    // fade distance (`Props::scale_animated`). Only the model's own clips and free-running
    // controllers are seen: an animation from a separate file played on the model, or a
    // script's node scale, acts like a reference's scale.
    let mut scale_keyed: HashSet<String> = HashSet::new();
    let mut scale_posed: Vec<(String, f32)> = Vec::new();
    for c in idle.iter().chain(door.iter().flat_map(|d| [&d.open, &d.close])).chain(groups.iter()).chain(effect.iter()) {
        for (n, track) in c.tracks.iter().map(|(n, t)| (n, t)).chain(c.free.iter().map(|(n, t, _)| (n, t))) {
            match &track.scale {
                Channel::Static(None) => {}
                Channel::Static(Some([v])) => scale_posed.push((n.to_ascii_lowercase(), *v)),
                _ => {
                    scale_keyed.insert(n.to_ascii_lowercase());
                }
            }
        }
    }
    let scale_animated = |x: &SceneObject| clip_scales_node(&scale_keyed, &scale_posed, x.name.as_deref(), x.transform.scale, x.parent.is_none());
    // The light a clip of the rig drives.
    out.light = first_light.filter(|l| idle.iter().chain(groups.iter()).any(|c| c.lights.iter().any(|t| t.light == l.name)));
    // Rig nodes: the root first, then every object reachable from it.
    let jointed = file.blocks.iter().any(|b| b.type_name.ends_with("Constraint"));
    out.jointed = jointed;
    out.loose = !jointed && dynamic_bodies(&file, &dec) >= 2;
    let animated = idle.is_some() || door.is_some() || !groups.is_empty() || effect.is_some() || jointed || out.loose;
    let mut rig = animated
        .then(|| {
        let root = root?;
        let mut index: HashMap<usize, usize> = HashMap::from([(root, 0)]);
        let mut order = vec![root];
        let mut i = 0;
        while i < order.len() {
            for &c in &by_block[&order[i]].children {
                if by_block.contains_key(&c) && !index.contains_key(&c) {
                    index.insert(c, order.len());
                    order.push(c);
                }
            }
            i += 1;
        }
        let nodes = order
            .iter()
            .enumerate()
            .map(|(k, b)| {
                let o = by_block[b];
                RigNode {
                    name: o.name.clone(),
                    parent: o.parent.and_then(|p| index.get(&p).copied()),
                    local: if k == 0 { Transform::IDENTITY } else { to_bevy(&o.transform) },
                    hidden: k > 0 && hidden_self(*b),
                    billboard: node_index.get(b).and_then(|&i| out.nodes[i].billboard),
                }
            })
            .collect();
        Some((Rig { nodes, shapes: Vec::new(), idle, door, groups, effect }, index))
        })
        .flatten();
    // Precompute dynamic rig nodes before building shapes so static sibling shapes in rigged
    // or particle-bearing NIFs still populate `static_cpu`/`trans_cpu` for Phase 2 per-node
    // offload while animated/hidden/billboard sub-trees skip CPU geometry retention.
    let rig_node_dynamic = rig.as_ref().map(|(r, _)| r.dynamic_node_mask());

    // Alternate textures: the texture set each shape (by block) takes, entries later in
    // the list winning (texture-swaps.md §2).
    let mut swap_of: HashMap<usize, &[Option<String>; 6]> = HashMap::new();
    if !swaps.is_empty() {
        let order = fnv_nif::scene::geometry_order(&objects);
        let shapes: Vec<(usize, Option<&str>, usize)> =
            objects.iter().filter(|o| !o.is_node).filter_map(|o| Some((o.block, o.name.as_deref(), *order.get(&o.block)?))).collect();
        let named: Vec<(Option<&str>, usize)> = shapes.iter().map(|s| (s.1, s.2)).collect();
        for e in swaps {
            let to = fnv_world::alt_textures::targets(e, &named);
            if to.is_empty() {
                info!("{path}: texture swap: no shape {:?} (index {}) for texture set {:08X}", e.shape, e.index, e.texture_set);
            }
            for i in to {
                swap_of.insert(shapes[i].0, &e.textures);
            }
        }
    }
    let mut swapped: Vec<String> = Vec::new();
    // First person: textures the name rule turned to their 1stperson form, and all the
    // shapes wear in that form after it and the texture swap (first-person-textures.md).
    let mut first_textures = 0;
    let mut first_worn = 0;
    // Shapes without any property beside shaded ones: editor geometry (`Props::is_helper`).
    let shaded = shaded_model(&file, &dec);
    let mut editor_shapes: Vec<String> = Vec::new();
    let mut rejected = NumericRejections::default();
    // Shapes drawn with a window environment map, and how (nif.md §6 "Window glass and
    // environment maps").
    let mut env_shapes: Vec<String> = Vec::new();
    let mut env_how = String::new();
    // Shapes without the window flag drawn with an environment map, each with how
    // (nif.md §6 "Environment maps on other shapes").
    let mut other_env: Vec<String> = Vec::new();
    // The triangles of the shapes taken so far, by plane (`plane_triangles`), and the
    // shapes drawn over an earlier one they lie on (#5798).
    let mut earlier_triangles = CoplanarTriangles::default();
    // The shapes' points below the root, for the handle's place ([`handle_point`]); only
    // for models small enough to be a door.
    let mut handle_points: Vec<Vec3> = Vec::new();
    let mut drawn_over: Vec<String> = Vec::new();
    for o in objects.iter().filter(|o| !o.is_node) {
        // Walk to the root: accumulate the transform below the root's own and look
        // for hidden ancestors.
        let mut t = if o.parent.is_some() { affine(&o.transform) } else { Affine3A::IDENTITY };
        // Hidden in the file, and hidden for good: no visibility track of the rig
        // shows the hidden node.
        let shown_by_track = |b: usize| rig.is_some() && by_block.get(&b).and_then(|x| x.name.as_deref()).is_some_and(|n| vis_nodes.contains(n));
        let mut hidden = hidden_self(o.block);
        let mut for_good = hidden && !shown_by_track(o.block);
        let mut ancestors = Vec::new();
        // Under a billboard node (`ModelNode::billboard`, below the root as `billboard_above`
        // asks; the flag holds on paths that never turn the node, a ragdoll pose, LOD, an
        // attachment), and whether a clip scales the shape or a node above it, the root
        // included (#8385, `nif_spawn::billboard_glow_card`).
        let mut billboard = false;
        let mut scaled = scale_animated(o);
        let mut cur = o.parent;
        let mut depth = 0;
        while let Some(p) = cur {
            let Some(po) = by_block.get(&p) else { break };
            if po.parent.is_some() {
                t = affine(&po.transform) * t;
                ancestors.extend(po.name.clone());
                billboard |= node_index.get(&p).is_some_and(|&i| out.nodes[i].billboard.is_some());
            }
            scaled |= scale_animated(po);
            hidden |= hidden_self(p);
            for_good |= hidden_self(p) && !shown_by_track(p);
            cur = po.parent;
            depth += 1;
            if depth > 512 {
                break;
            }
        }
        if for_good {
            continue;
        }
        let Ok(shape) = &dec.blocks[o.block] else { continue };
        let Some(data) = shape.block_ref("data").and_then(|r| dec.get(r)) else { continue };
        let mut props = shape_props(&file, &dec, o, &by_block);
        let shape_name = o.name.clone().unwrap_or_default();
        // Object LOD (the landscape's LOD chunks and blocks, nvforever lod.rs) takes no
        // authored set (#2981): its atlases are not the textures a pack's sets name.
        props.no_authored = is_lod_model(path);
        props.animated_emissive = emissive_shapes.contains(&shape_name)
            || crate::nif_spawn::material_emissive_controlled(&file, &dec, o.block);
        props.animated_alpha = alpha_shapes.contains(&shape_name);
        props.billboard = billboard;
        props.scale_animated = scaled;
        if props.is_helper(shaded) {
            if props.is_bare() {
                editor_shapes.push(shape_name);
            }
            continue;
        }
        if let Some(set) = swap_of.get(&o.block) {
            if props.use_texture_set(set) > 0 {
                swapped.push(format!("{shape_name} → {}", props.textures.first().map_or("-", String::as_str)));
            }
        }
        if first_person {
            first_textures += props.use_first_person_textures(|p| game.vfs.exists(p));
            first_worn += props.first_person_texture_count();
        }
        let Some(AdmittedShape { mut mesh, triangles: tris, skin, stored }) = rejected.admit(o.block, &dec, shape, data) else { continue };
        // A skinned shape is moved by its joints, which the shader's instance transform does
        // not show: it keeps its model-size fade distance (#8385).
        props.skinned = skin.is_some();
        let managed_morph = managed_morphs.get(&o.block).filter(|m| m.num_vertices() == mesh.count_vertices()).cloned();
        if managed_morph.is_some() {
            // [design, #2685] Keep the source available for private rig mesh copies.
            mesh.asset_usage = RenderAssetUsages::all();
        }
        // A morphing shape: its mesh stays readable in the main world so that
        // `morph::play_vertex_morphs` can rewrite its vertices.
        let morph = morph_of.get(&o.block).filter(|g| g.num_vertices == mesh.count_vertices()).map(|g| {
            mesh.asset_usage = RenderAssetUsages::all();
            let label = format!("{path} {shape_name}");
            info!("{label}: vertex morphs, {} morph(s) over a {:.2} s cycle ({})", g.morphs.len() - 1, g.stop_time - g.start_time, if g.is_free() { "own controller" } else { "idle sequence" });
            Arc::new(crate::morph::ShapeMorph {
                label,
                base: g.morphs[0].vectors.clone(),
                offsets: g.morphs[1..].iter().map(|m| (m.vectors.clone(), m.weight.clone())).collect(),
                cycle: OwnCycle { start: g.start_time, stop: g.stop_time, frequency: g.frequency.max(1e-6), phase: g.phase, cycle_type: (g.flags >> 1) & 3 },
            })
        });
        // The normal map's tangents: those the file stores (crate::tangents).
        let (mut material, missing_diffuse) = shape_material_with(&props, &mut mesh, sink, crate::tangents::Tangents::Stored(&stored, crate::tangents::Shapes::Models));
        // A billboard glow card's scale in its model (from below the root, which a placed
        // reference replaces): its fade then follows the reference's scale (#8385,
        // `nif_material::placed_soft_distance`). Only where a side is stored, so every other
        // shape's material is what it was before #8385.
        if material.extension.soft.y > 0.0 {
            material.extension.soft.z = crate::nif_material::largest_axis_scale(&t);
        }
        if !rejected.accept_mesh(o.block, &mesh) {
            continue;
        }
        // Not on object LOD, which nvforever's lod.rs pushes back with a bias of its own
        // (and whose large blocks would only cost time here).
        if !props.no_authored {
            let planar = plane_triangles(&mesh, t);
            let repeated = planar.iter().filter(|tri| earlier_triangles.overlaps(tri)).count();
            if repeated > 0 && draw_over_earlier(&mut material) {
                drawn_over.push(format!("{shape_name} ({repeated} triangles)"));
            }
            earlier_triangles.extend(planar);
        }
        if material.extension.env.x > 0.0 && material.extension.env_how.z > 0.5 {
            let over = if matches!(material.base.alpha_mode, AlphaMode::Premultiplied) { "over the blend" } else { "added" };
            // Glass (blended) is unscaled by default, #2462's line; a window shape drawn
            // opaque is scaled by the scene light (env_map.rs `EnvAids::light_for`, #6255).
            let light = match material.extension.env_how.y {
                y if y > 1.5 => ", by scene light",
                y if y > 0.5 => ", by received light",
                _ => "",
            };
            env_how = format!("{}, scale {:.2}, {over}{light}", props.textures.get(4).map_or("-", String::as_str), material.extension.env.x);
            env_shapes.push(shape_name.clone());
        } else if material.extension.env.x > 0.0 {
            other_env.push(format!("{shape_name} ({})", crate::env_map::describe(props.textures.get(4).map_or("-", String::as_str), &material)));
        }
        if let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            for v in p {
                let q = (out.root * t).transform_point3(Vec3::from_array(*v));
                out.bounds = Some(match out.bounds {
                    None => (q, q),
                    Some((lo, hi)) => (lo.min(q), hi.max(q)),
                });
                if handle_points.len() < HANDLE_POINTS_MAX {
                    handle_points.push(t.transform_point3(Vec3::from_array(*v)));
                }
            }
        }
        if skin.is_some() {
            out.skinned += 1;
        }
        let shape_on_dynamic_rig_node = match (&rig, &rig_node_dynamic) {
            (Some((r, index)), Some(mask)) => match index.get(&o.block) {
                Some(&node) => r.node_is_dynamic(node, mask),
                // Unreachable from rig root: treat as dynamic so static_batch skips it.
                None => true,
            },
            _ => false,
        };
        let static_eligible_base = !shape_on_dynamic_rig_node
            && skin.is_none()
            && morph.is_none()
            && managed_morph.is_none()
            && !animated_shapes.contains(&shape_name)
            && !props.animated_emissive
            && !props.animated_alpha
            && !hidden
            && !first_person
            && !out.jointed
            && !out.loose
            && !material.extension.refract
            && material.extension.blended_cutout.is_none();
        let static_cpu = if static_eligible_base
            && matches!(material.base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_))
        {
            if props.lod_building {
                StaticShapeCpu::from_mesh_unbounded(&mesh)
            } else {
                StaticShapeCpu::from_mesh(&mesh)
            }
        } else {
            None
        };
        let trans_cpu = if static_eligible_base
            && matches!(material.base.alpha_mode, AlphaMode::Blend)
            && mesh.count_vertices() <= 2_048
        {
            StaticShapeCpu::from_mesh(&mesh)
        } else {
            None
        };
        let material = sink.material(material);
        let cpu = keep_cpu.then(|| Arc::new(mesh.clone()));
        // Ranges into the mesh's triangles: only when `build_mesh` kept every one.
        let drawn = mesh.indices().map_or(0, |i| i.len() / 3);
        let segments = segment_triangles(shape, tris).filter(|_| drawn == tris).unwrap_or_default();
        // The rig's copy of a skinned mesh carries the joint attributes; the static
        // copy draws the bind pose without them.
        let rig_skinned = match (&rig, skin) {
            (Some((_, index)), Some(skin)) => {
                let joints: Option<Vec<usize>> = skin.bones.iter().map(|b| index.get(b).copied()).collect();
                joints.map(|joints| {
                    let mut m = mesh.clone();
                    let binds = skin.insert_into(&mut m);
                    let m = m
                        .with_generated_skinned_mesh_bounds()
                        .unwrap_or_else(|_| Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD));
                    (sink.mesh(m), sink.bindposes(binds.into()), joints)
                })
            }
            _ => None,
        };
        // The finished mesh, or a cached sibling's with the same geometry (`SharedGeometry`);
        // a morphing mesh is always the variant's own.
        let shareable = morph.is_none() && managed_morph.is_none();
        let mesh = share.mesh(&mut *sink, o.block as u32, mesh, shareable);
        if let Some(m) = &morph {
            sink.morph(mesh.id(), m.clone());
            if let Some((skinned, ..)) = &rig_skinned {
                sink.morph(skinned.id(), m.clone());
            }
        }
        if let Some((r, index)) = rig.as_mut() {
            if let Some(&node) = index.get(&o.block) {
                let (mesh, skin) = match rig_skinned {
                    Some((m, binds, joints)) => (m, Some((binds, joints))),
                    None => (mesh.clone(), None),
                };
                let animated = animated_shapes.contains(&shape_name);
                let (e, m) = props.emissive_parts();
                let look = (shape_name.clone(), e, m, props.alpha_part());
                r.shapes.push(RigShape { node, mesh, material: material.clone(), skin, look, refraction: props.refraction_part(), animated, morph: managed_morph, block: o.block as u32 });
            }
        }
        // A shape only a visibility track shows is the rig's alone.
        if hidden {
            continue;
        }
        if attachments { shape_objects.insert(o.block, out.shapes.len()); }
        out.shapes.push(PreparedShape {
            cpu,
            static_cpu,
            trans_cpu,
            segments,
            mesh,
            material,
            transform: t,
            name: o.name.clone(),
            ancestors,
            node: o.parent.and_then(|p| node_index.get(&p).copied()),
            own: if o.parent.is_some() { affine(&o.transform) } else { Affine3A::IDENTITY },
            external_emittance: props.external_emittance(),
            look: {
                let (e, m) = props.emissive_parts();
                crate::material_anim::Look::stored(e, m, props.alpha_part())
            },
            missing_diffuse,
            block: o.block as u32,
        });
        out.triangles += tris;
    }
    if first_person {
        info!("{path}: first person, {first_worn} texture(s) in their 1stperson form ({first_textures} by the name rule, the rest named by its texture swap or the model)");
    }
    if !editor_shapes.is_empty() {
        info!("{path}: {} editor shape(s) without any property left out: {}", editor_shapes.len(), editor_shapes.join(", "));
    }
    if !env_shapes.is_empty() {
        info!("{path}: {} shape(s) with a window environment map ({env_how}): {}", env_shapes.len(), env_shapes.join(", "));
    }
    if !drawn_over.is_empty() {
        info!("{path}: {} shape(s) drawn over an earlier shape they lie on: {}", drawn_over.len(), drawn_over.join("; "));
    }
    if !other_env.is_empty() {
        info!("{path}: {} shape(s) with an environment map, no window flag: {}", other_env.len(), other_env.join("; "));
    }
    if !swaps.is_empty() {
        info!("{path}: texture swap: {} entr(ies), {} shape(s) retextured: {}", swaps.len(), swapped.len(), swapped.join(", "));
    }
    if attachments { out.objects = attachment::objects(&objects, &dec, &shape_objects, rig.as_ref().map(|(_, index)| index)); }
    rejected.report(path);
    out.rig = rig.map(|(r, _)| r);
    if handle_points.len() < HANDLE_POINTS_MAX {
        out.handle = handle_point(&handle_points);
    }
    Ok(out)
}

/// Models with more points than this are not doors: their handle is not looked for.
const HANDLE_POINTS_MAX: usize = 20_000;

/// A door's handle in model space: slice the points across the wider horizontal axis
/// into [`HANDLE_SLICES`] and measure each slice's thickness along the thinner one;
/// the leaf is about as thick everywhere, and a knob or lever makes its slice thicker.
/// The thickest slice is the handle's when it is at least [`HANDLE_THICKER`] units and
/// half again as thick as the median slice, and lies off the middle (a handle sits
/// near an edge). `None` otherwise [design, #8227; the owner, 2026-12-15: a door opened
/// from its handle side; e.g. `nvgoodspringshomeextdoor.nif`'s knob stands 7.1 units
/// out of a leaf 2.8 thick on the other face, its origin at the leaf's middle].
pub fn handle_point(points: &[Vec3]) -> Option<Vec3> {
    let first = *points.first()?;
    let (lo, hi) = points.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let ext = hi - lo;
    let (wide, thin) = if ext.x >= ext.y { (0, 1) } else { (1, 0) };
    let span = ext[wide];
    if span.is_nan() || span <= 1.0 {
        return None;
    }
    let mut slices = [(f32::INFINITY, f32::NEG_INFINITY); HANDLE_SLICES];
    for p in points {
        let i = (((p[wide] - lo[wide]) / span) * HANDLE_SLICES as f32) as usize;
        let s = &mut slices[i.min(HANDLE_SLICES - 1)];
        *s = (s.0.min(p[thin]), s.1.max(p[thin]));
    }
    let thick: Vec<f32> = slices.iter().map(|(a, b)| if b >= a { b - a } else { 0.0 }).collect();
    let mut sorted: Vec<f32> = thick.iter().copied().filter(|t| *t > 0.0).collect();
    sorted.sort_by(f32::total_cmp);
    let median = *sorted.get(sorted.len() / 2)?;
    let (best, &most) = thick.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let off_middle = ((best as f32 + 0.5) / HANDLE_SLICES as f32 - 0.5).abs() > 0.15;
    if most - median < HANDLE_THICKER || most < median * 1.5 || !off_middle {
        return None;
    }
    let mut at = (lo + hi) * 0.5;
    at[wide] = lo[wide] + (best as f32 + 0.5) / HANDLE_SLICES as f32 * span;
    Some(at)
}

/// Slices across a door's width for [`handle_point`].
const HANDLE_SLICES: usize = 16;
/// How much thicker than the median slice the handle's must be, units.
const HANDLE_THICKER: f32 = 2.0;

#[cfg(test)]
mod handle_tests {
    use super::*;

    /// A leaf 90 wide and 3 thick, its origin in the middle, with a knob 6 out of one
    /// face near the +y edge: the handle is found there; a plain leaf has none.
    #[test]
    fn a_knob_off_the_middle_marks_the_handle_and_a_plain_leaf_has_none() {
        let mut leaf = Vec::new();
        for y in -45..=45 {
            for z in [0.0, 140.0] {
                leaf.push(Vec3::new(-1.5, y as f32, z));
                leaf.push(Vec3::new(1.5, y as f32, z));
            }
        }
        assert_eq!(handle_point(&leaf), None, "no knob");
        let mut door = leaf.clone();
        for y in 34..=38 {
            door.push(Vec3::new(-7.5, y as f32, 70.0));
        }
        let h = handle_point(&door).expect("a knob");
        assert!(h.y > 25.0, "the knob's side: {h:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_nif::scene::Transform as NifTransform;

    #[test]
    fn a_clip_scales_a_node_by_keys_a_changed_pose_or_any_root_channel() {
        let keyed: HashSet<String> = HashSet::from(["glow".to_string()]);
        let posed = vec![("card".to_string(), 0.5f32), ("top".to_string(), 0.5f32)];
        // Scale keys, whatever the stored scale.
        assert!(clip_scales_node(&keyed, &posed, Some("Glow"), 1.0, false));
        // A pose that differs from the stored scale, and one that equals it.
        assert!(clip_scales_node(&keyed, &posed, Some("Card"), 1.0, false));
        assert!(!clip_scales_node(&keyed, &posed, Some("Card"), 0.5, false));
        // On the root any scale channel counts, a pose equal to the stored scale included:
        // the reference's transform replaces the root's and the pose replaces that.
        assert!(clip_scales_node(&keyed, &posed, Some("Top"), 0.5, true));
        // No channel: not scaled, root or not; unnamed nodes are never named by a clip.
        assert!(!clip_scales_node(&keyed, &posed, Some("Other"), 0.5, true));
        assert!(!clip_scales_node(&keyed, &posed, None, 0.5, true));
    }

    fn psys_track(system: &str, controller: &str) -> fnv_nif::anim::Track {
        fnv_nif::anim::Track {
            node_name: Some(system.into()),
            controller_type: Some(controller.into()),
            priority: None,
            data: fnv_nif::anim::TrackData::Other("NiFloatInterpolator".into()),
            bools: None,
            controller_id: None,
            values: None,
            interpolator_id: None,
        }
    }

    fn sequence(name: &str, cycle_type: i64, stop: f32, tracks: Vec<fnv_nif::anim::Track>) -> fnv_nif::anim::Sequence {
        fnv_nif::anim::Sequence { block: 0, name: Some(name.into()), start_time: 0.0, stop_time: stop, frequency: 1.0, cycle_type, accum_root_name: None, text_keys: Vec::new(), tracks }
    }

    fn systems(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// #7223: a model whose only sequence, `Forward`, has particle tracks alone (Point
    /// Lookout's ceiling-crash dust: the emitter's birth rate, speed and gravity) gets it
    /// as a group a script can play, played once over the sequence's own time; nothing
    /// plays it from load (no Idle among them).
    #[test]
    fn a_particle_only_forward_is_a_group_scripts_play() {
        let seqs = [sequence("Forward", 2, 4.92, vec![
            psys_track("PCloudRocks", "NiPSysEmitterCtlr"),
            psys_track("PCloudRocks", "NiPSysEmitterSpeedCtlr"),
            psys_track("PCloudSmokeCeiling", "NiPSysGravityStrengthCtlr"),
        ])];
        let groups = particle_only_groups(&seqs, &systems(&["PCloudRocks", "PCloudSmokeCeiling"]), |_: &Clip| false);
        assert_eq!(groups.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Forward"]);
        let forward = &groups[0];
        assert_eq!((forward.start, forward.stop, forward.cycle_type), (0.0, 4.92, 2), "the sequence's own timing, played once");
        assert!(forward.check().is_ok(), "a clip with no transform track still plays");
        assert_eq!(forward.emitters.iter().map(|e| e.system.as_str()).collect::<Vec<_>>(), ["PCloudRocks"]);
        assert!(particle_idle(&groups).is_none(), "silent until a script asks");
        let rig = Rig { nodes: Vec::new(), shapes: Vec::new(), idle: None, door: None, groups, effect: None };
        assert!(rig.has_script_groups(), "the reference is rigged for PlayGroup");
    }

    /// #7223: a model whose particle-only sequence is just its Idle (or SpecialIdle) is
    /// left as it was: no group, so it stays unrigged and its emitters run from load on
    /// their own.
    #[test]
    fn a_particle_only_idle_alone_is_left_unrigged() {
        let set = systems(&["PFire01"]);
        for name in ["Idle", "SpecialIdle", "idle"] {
            let seqs = [sequence(name, 0, 2.0, vec![psys_track("PFire01", "NiPSysEmitterCtlr")])];
            assert!(particle_only_groups(&seqs, &set, |_: &Clip| false).is_empty(), "{name}");
        }
    }

    /// #7223: with a scripted particle-only group beside it, a particle-only Idle comes
    /// along and is what the rig plays from load, so its emitters keep running.
    #[test]
    fn a_particle_only_idle_beside_a_scripted_group_plays_from_load() {
        let set = systems(&["PSmoke", "PDust"]);
        let seqs = [
            sequence("Idle", 0, 3.0, vec![psys_track("PSmoke", "NiPSysEmitterCtlr")]),
            sequence("Forward", 2, 9.9, vec![psys_track("PDust", "NiPSysEmitterCtlr")]),
        ];
        let groups = particle_only_groups(&seqs, &set, |_: &Clip| false);
        assert_eq!(groups.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Idle", "Forward"]);
        assert_eq!(particle_idle(&groups).map(|c| c.name), Some("Idle".to_string()));
        // A SpecialIdle stands in for a missing Idle.
        let seqs = [
            sequence("SpecialIdle", 0, 3.0, vec![psys_track("PSmoke", "NiPSysEmitterCtlr")]),
            sequence("Left", 2, 1.0, vec![psys_track("PDust", "NiPSysEmitterCtlr")]),
        ];
        assert_eq!(particle_idle(&particle_only_groups(&seqs, &set, |_: &Clip| false)).map(|c| c.name), Some("SpecialIdle".to_string()));
    }

    /// #7223: only tracks on a particle system of the file count, and only `NiPSys…`
    /// controllers; a sequence the usual test already counts (it moves something) is
    /// not taken twice.
    #[test]
    fn only_the_files_particle_tracks_make_a_particle_group() {
        let set = systems(&["PCloudDoorDust"]);
        let other_system = [sequence("Forward", 2, 1.0, vec![psys_track("NotInFile", "NiPSysEmitterCtlr")])];
        assert!(particle_only_groups(&other_system, &set, |_: &Clip| false).is_empty(), "a system the file does not have");
        let not_particles = [sequence("Forward", 2, 1.0, vec![psys_track("PCloudDoorDust", "NiFloatExtraDataController")])];
        assert!(particle_only_groups(&not_particles, &set, |_: &Clip| false).is_empty(), "not a particle controller");
        let unnamed = [sequence("", 2, 1.0, vec![psys_track("PCloudDoorDust", "NiPSysEmitterCtlr")])];
        assert!(particle_only_groups(&unnamed, &set, |_: &Clip| false).is_empty(), "no name, nothing a script can ask for");
        let moving = [sequence("Forward", 2, 1.0, vec![psys_track("PCloudDoorDust", "NiPSysEmitterCtlr")])];
        assert!(particle_only_groups(&moving, &set, |c: &Clip| c.name == "Forward").is_empty(), "already a group");
    }

    /// A key made ahead is the key `models_ready` makes for the same path and list, the
    /// path written in any case or separator.
    #[test]
    fn a_key_made_ahead_is_the_key_asked_for() {
        let swap = AltTexture { shape: "Door01".into(), index: 2, texture_set: 0x1234, textures: [Some(r"a\b.dds".into()), None, None, None, None, None] };
        for (path, swaps) in [(r"Meshes/Clutter//Box.NIF", Vec::new()), (r"meshes\clutter\box.nif", vec![swap.clone()]), (r"\Meshes\Clutter\Box.nif", vec![swap])] {
            let made = ReadyKey::new(path, swaps.clone());
            let normal = fnv_vfs::normalize(path);
            assert_eq!(made.key, model_key(&normal, false, false, &swaps), "{path}");
            assert_eq!((made.path.as_str(), made.swaps.as_slice()), (normal.as_str(), swaps.as_slice()), "{path}");
            assert_eq!(made, ReadyKey::new(path, swaps), "made again, the same");
        }
    }

    fn quad(z: f32, flip: bool) -> Mesh {
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        let p = vec![[0.0, 0.0, z], [40.0, 0.0, z], [40.0, 190.0, z], [0.0, 190.0, z]];
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, p);
        // Flipped: each triangle wound the other way (its corners in another order).
        let indices = if flip { vec![2, 1, 0, 3, 2, 0] } else { vec![0, 1, 2, 0, 2, 3] };
        m.insert_indices(bevy::mesh::Indices::U16(indices));
        m
    }

    /// #5798: a shape lying on an earlier one is found whether its triangles are the same,
    /// wound the other way or cut differently; a parallel plane 0.4 units off, or a panel
    /// that only meets the earlier one along an edge, is not; the shape's transform
    /// places it.
    #[test]
    fn a_shape_lying_on_an_earlier_one_is_found() {
        let mut earlier = CoplanarTriangles::default();
        earlier.extend(plane_triangles(&quad(21.6, false), Affine3A::IDENTITY));
        let on = |m: &Mesh, t: Affine3A| plane_triangles(m, t).iter().filter(|tri| earlier.overlaps(tri)).count();
        assert_eq!(on(&quad(21.6, false), Affine3A::IDENTITY), 2, "the same panel");
        assert_eq!(on(&quad(21.6, true), Affine3A::IDENTITY), 2, "wound the other way");
        let mut strip = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        strip.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[10.0, 20.0, 21.6], [30.0, 20.0, 21.6], [30.0, 60.0, 21.6]]);
        strip.insert_indices(bevy::mesh::Indices::U16(vec![0, 1, 2]));
        assert_eq!(on(&strip, Affine3A::IDENTITY), 1, "a strip cut differently, inside the panel");
        assert_eq!(on(&quad(22.0, false), Affine3A::IDENTITY), 0, "a parallel plane 0.4 units off");
        assert_eq!(on(&quad(21.6, false), Affine3A::from_translation(Vec3::new(40.0, 0.0, 0.0))), 0, "beside it, meeting along an edge");
        assert_eq!(on(&quad(0.0, false), Affine3A::from_translation(Vec3::new(0.0, 0.0, 21.6))), 2, "placed by its transform");
        // A triangle over many cells is kept by plane alone, and still found both ways.
        let big = Affine3A::from_scale(Vec3::new(50.0, 50.0, 1.0));
        assert_eq!(on(&quad(21.6, false), big), 2, "a large panel over the small one (both its halves cover it)");
        let mut large_first = CoplanarTriangles::default();
        large_first.extend(plane_triangles(&quad(21.6, false), big));
        assert!(!large_first.large.is_empty());
        assert_eq!(plane_triangles(&quad(21.6, false), Affine3A::IDENTITY).iter().filter(|tri| large_first.overlaps(tri)).count(), 2, "a small panel on a large one");
    }

    /// Only opaque and alpha-tested shapes take the bias (a blended one would move in the
    /// draw order too).
    #[test]
    fn a_repeating_shape_is_drawn_over_unless_it_blends() {
        let mut tested = NifMaterial::default();
        tested.base.alpha_mode = AlphaMode::Mask(120.0 / 255.0);
        assert!(draw_over_earlier(&mut tested));
        assert_eq!(tested.base.depth_bias, COINCIDENT_BIAS);
        let mut blended = NifMaterial::default();
        blended.base.alpha_mode = AlphaMode::Blend;
        assert!(!draw_over_earlier(&mut blended));
        assert_eq!(blended.base.depth_bias, 0.0);
    }

    #[test]
    fn a_clamped_light_pulse_returns_to_zero() {
        use fnv_nif::anim::{Key, KeyKind, Keys};
        let keys = [(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)].map(|(time, value)| Key {
            time, value: [value], forward: [0.0], backward: [0.0], tbc: [0.0; 3],
        });
        let dimmer = ModelLightDimmer::from_track(
            Channel::Keys(Keys { kind: KeyKind::Linear, keys: keys.into() }),
            OwnCycle { start: 0.0, stop: 1.0, frequency: 1.0, phase: 0.0, cycle_type: 2 },
            0.0,
            None,
        ).unwrap();
        assert_eq!(dimmer.at(0.0), 0.0);
        assert_eq!(dimmer.at(0.25), 0.5);
        assert_eq!(dimmer.at(0.5), 1.0);
        assert_eq!(dimmer.at(1.5), 0.0);
    }

    #[test]
    fn shapes_sharing_a_driven_material_get_its_tracks() {
        // vintageradio01.nif: Open names the body; the needle and the glass dial wear
        // the same NiMaterialProperty. A texture scroll is not shared.
        let glow = MaterialTrack { shape: "VintageRadioBody:0".into(), target: MaterialTarget::SelfIllum, values: Arc::new(ValueTrack::Point3(Channel::Static(Some([1.0; 3])))), cycle: None, priority: 0 };
        let scroll = MaterialTrack { target: MaterialTarget::UvOffset(0), values: Arc::new(ValueTrack::Float(Channel::Static(Some([0.5])))), ..glow.clone() };
        let mut clip = Clip::from_controllers(vec![glow, scroll], Vec::new(), Vec::new());
        let names: HashMap<String, String> = ["VintageRadioBody:0", "VintageRadioNeedle01", "VintageRadioGlassDial:0"].iter().map(|n| (n.to_ascii_lowercase(), n.to_string())).collect();
        let sharers = HashMap::from([("vintageradiobody:0".to_string(), vec!["vintageradioneedle01".to_string(), "vintageradioglassdial:0".to_string()])]);
        let added = share_material_tracks(&mut clip, &sharers, &HashMap::new(), &names);
        assert_eq!(added, ["VintageRadioNeedle01", "VintageRadioGlassDial:0"]);
        assert_eq!(clip.materials.len(), 4);
        assert!(clip.materials[2..].iter().all(|t| t.target == MaterialTarget::SelfIllum));
        // Again: nothing more (each already driven).
        assert!(share_material_tracks(&mut clip, &sharers, &HashMap::new(), &names).is_empty());
    }

    #[test]
    fn shapes_sharing_a_driven_texturing_property_scroll_with_it() {
        // nvsandstormnight.nif (#2450): SpecialIdle scrolls NVSandstorm01:0's base texture
        // and holds its alpha; the other dust sheets list the same NiTexturingProperty and
        // NiMaterialProperty, so all of them scroll and none is left standing still.
        let scroll = MaterialTrack { shape: "NVSandstorm01:0".into(), target: MaterialTarget::UvOffset(0), values: Arc::new(ValueTrack::Float(Channel::Static(Some([0.5])))), cycle: None, priority: 0 };
        let alpha = MaterialTrack { target: MaterialTarget::Alpha, values: Arc::new(ValueTrack::Float(Channel::Static(Some([1.0])))), ..scroll.clone() };
        let mut clip = Clip::from_controllers(vec![scroll, alpha], Vec::new(), Vec::new());
        let names: HashMap<String, String> = ["NVSandstorm01:0", "NVSandstorm02:0", "NVSandstorm03:0"].iter().map(|n| (n.to_ascii_lowercase(), n.to_string())).collect();
        let sharers = HashMap::from([("nvsandstorm01:0".to_string(), vec!["nvsandstorm02:0".to_string(), "nvsandstorm03:0".to_string()])]);
        let added = share_material_tracks(&mut clip, &sharers, &sharers, &names);
        assert_eq!(added, ["NVSandstorm02:0", "NVSandstorm03:0"]);
        for shape in ["NVSandstorm02:0", "NVSandstorm03:0"] {
            let of = |t: MaterialTarget| clip.materials.iter().filter(|m| m.shape == shape && m.target == t).count();
            assert_eq!((of(MaterialTarget::UvOffset(0)), of(MaterialTarget::Alpha)), (1, 1), "{shape}");
        }
        // Without a shared texturing property the scroll stays on its own shape.
        let mut clip = Clip::from_controllers(vec![clip.materials[0].clone()], Vec::new(), Vec::new());
        assert!(share_material_tracks(&mut clip, &sharers, &HashMap::new(), &names).is_empty());
    }

    #[test]
    fn dynamic_motion_systems_are_those_fnv_collide_simulates() {
        // carhulk01.nif's bodies are 4 (box inertia); the globe's stand is 2 (sphere
        // inertia); 6 is keyframed and 7 fixed, as `fnv_collide::nif::motion` reads them.
        for m in [1, 2, 3, 4, 5, 8, 9] {
            assert!(is_dynamic_motion(Some(m)), "{m}");
        }
        for m in [Some(0), Some(6), Some(7), Some(10), Some(-1), None] {
            assert!(!is_dynamic_motion(m), "{m:?}");
        }
    }

    #[test]
    fn attach_light_takes_the_nodes_above_it() {
        let node = |name: &str, parent, z| ModelNode {
            name: Some(name.into()),
            parent,
            local: Affine3A::from_translation(Vec3::new(0.0, 0.0, z)),
            billboard: None,
            addon: None,
            damage_stages: None,
        };
        // barrel02firelight.nif: AttachLight 102 units up, beside the add-on node.
        let barrel = [node("AddOnNode14", None, 72.5), node("AttachLight", None, 102.0)];
        assert_eq!(attach_light(&barrel).map(|t| t.translation.z), Some(102.0));
        let nested = [node("Dummy", None, 10.0), node("attachlight01", Some(0), 5.0)];
        assert_eq!(attach_light(&nested).map(|t| t.translation.z), Some(15.0));
        assert_eq!(attach_light(&[node("AttachLightBeam", None, 1.0)]), None);
        assert_eq!(attach_light(&[]), None);
    }

    #[test]
    fn nodes_below_damage_stages_take_their_ranges() {
        let node = |parent, damage_stages| ModelNode { name: None, parent, local: Affine3A::IDENTITY, billboard: None, addon: None, damage_stages };
        // motorcycle01.nif's shape: Motorbike > DamageStage1-3 > AddOnNode2, and a
        // range nested in another.
        let nodes = [node(None, None), node(Some(0), Some((1, 3))), node(Some(1), None), node(Some(1), Some((2, 5))), node(Some(0), None)];
        assert_eq!(damage_stages_of(&nodes, 0), None);
        assert_eq!(damage_stages_of(&nodes, 2), Some((1, 3)));
        assert_eq!(damage_stages_of(&nodes, 3), Some((2, 3)));
        assert_eq!(damage_stages_of(&nodes, 4), None);
    }

    #[test]
    fn a_cached_model_goes_once_nothing_draws_it() {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let shape = PreparedShape {
            mesh: meshes.add(Mesh::from(Cuboid::default())),
            material: materials.add(crate::nif_material::nif_material(StandardMaterial::default())),
            transform: Affine3A::IDENTITY,
            name: None,
            ancestors: Vec::new(),
            node: None,
            own: Affine3A::IDENTITY,
            cpu: None,
            static_cpu: None,
            trans_cpu: None,
            segments: Vec::new(),
            external_emittance: false,
            look: crate::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
            missing_diffuse: None,
            block: 0,
        };
        let mut cache = ModelCache::default();
        cache.map.insert("a.nif".into(), Some(Arc::new(PreparedModel { shapes: vec![shape.clone()], ..default() })));
        cache.map.insert("missing.nif".into(), None);
        let spawned = (shape.mesh.clone(), shape.material.clone());
        drop(shape);
        let (mut sweeps, mut hints) = (crate::release::ModelSweeps::default(), crate::release::ImageHints::default());
        // Drawn: kept however long.
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 0.0, Default::default()), 0);
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 500.0, Default::default()), 0);
        // A rig holding the Arc keeps it too.
        drop(spawned);
        let rig = cache.map["a.nif"].clone();
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 600.0, Default::default()), 0);
        drop(rig);
        // Unused: kept for the grace time, then dropped; the failure stays remembered.
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 700.0, Default::default()), 0);
        assert_eq!(cache.held(), 1);
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 700.0 + crate::release::KEEP_UNUSED_SECS, Default::default()), 1);
        assert_eq!((cache.held(), cache.len()), (0, 1));
    }

    fn shape_of(mesh: &Handle<Mesh>, material: Handle<NifMaterial>, block: u32) -> PreparedShape {
        PreparedShape {
            mesh: mesh.clone(),
            material,
            transform: Affine3A::IDENTITY,
            name: None,
            ancestors: Vec::new(),
            node: None,
            own: Affine3A::IDENTITY,
            cpu: None,
            static_cpu: None,
            trans_cpu: None,
            segments: Vec::new(),
            external_emittance: false,
            look: crate::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
            missing_diffuse: None,
            block,
        }
    }

    /// Two variants of a file that share a mesh (`SharedGeometry`): each counts the other's
    /// copy as the cache's own, so both stay while anything draws the mesh and both go once
    /// nothing does (counted per entry, each would hold the other forever). What they offer
    /// a new variant goes with them.
    #[test]
    fn variants_sharing_a_mesh_go_together_once_nothing_draws_it() {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mesh = meshes.add(Mesh::from(Cuboid::default()));
        let own = meshes.add(Mesh::from(Cuboid::default()));
        let key: GeometryKey = (3, 7);
        let mut cache = ModelCache::default();
        for k in [r"meshes\a.nif", r"meshes\a.nif|swap0000000000000001"] {
            let material = materials.add(crate::nif_material::nif_material(StandardMaterial::default()));
            let model = PreparedModel { shapes: vec![shape_of(&mesh, material, 3)], ..default() };
            cache.put(k.into(), Some(Arc::new(model)), vec![(key, mesh.id())]);
        }
        // Another file's entry is not offered.
        let material = materials.add(crate::nif_material::nif_material(StandardMaterial::default()));
        cache.put(r"meshes\b.nif".into(), Some(Arc::new(PreparedModel { shapes: vec![shape_of(&own, material, 3)], ..default() })), vec![((3, 8), own.id())]);
        let offered = cache.shared_geometry(r"meshes\a.nif").offered;
        assert_eq!(offered.iter().map(|(k, h)| (*k, h.id())).collect::<Vec<_>>(), vec![(key, mesh.id())]);
        drop(offered);
        assert!(cache.shared_geometry(r"meshes\c.nif").offered.is_empty());
        let spawned = mesh.clone();
        drop((mesh, own));
        let (mut sweeps, mut hints) = (crate::release::ModelSweeps::default(), crate::release::ImageHints::default());
        // Drawn: both kept however long; b.nif, drawn by nothing, goes after its grace time.
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, 0.0, Default::default()), 0);
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, crate::release::KEEP_UNUSED_SECS, Default::default()), 1);
        assert_eq!(cache.held(), 2, "the variants sharing a drawn mesh stay");
        drop(spawned);
        let t = 2.0 * crate::release::KEEP_UNUSED_SECS;
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, t, Default::default()), 0);
        assert_eq!(cache.release(&mut sweeps, &mut hints, &materials, t + crate::release::KEEP_UNUSED_SECS, Default::default()), 2, "nothing draws it: both go");
        assert!(cache.geometry.is_empty() && cache.shared_geometry(r"meshes\a.nif").offered.is_empty());
    }

    /// A mesh's geometry key follows its block and its arrays: the same arrays give the same
    /// key, tangents added (a texture swap that brings a normal map) or another index order
    /// another; a mesh with skinned bounds (the rig's skinned copy) has none.
    #[test]
    fn a_meshs_geometry_key_follows_its_arrays() {
        let a = quad(0.0, false);
        let key = geometry_key(4, &a).expect("a key");
        assert_eq!(geometry_key(4, &a.clone()), Some(key));
        assert_eq!(geometry_key(4, &quad(0.0, false)), Some(key), "made again, the same");
        assert_ne!(geometry_key(5, &a), Some(key));
        assert_ne!(geometry_key(4, &quad(0.0, true)), Some(key));
        assert_ne!(geometry_key(4, &quad(1.0, false)), Some(key));
        let mut tangents = a.clone();
        tangents.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0, 0.0, 0.0, 1.0]; 4]);
        assert_ne!(geometry_key(4, &tangents), Some(key));
        let mut usage = a.clone();
        usage.asset_usage = RenderAssetUsages::RENDER_WORLD;
        assert_ne!(geometry_key(4, &usage), Some(key));
    }

    fn object(block: usize, name: &str, parent: Option<usize>, is_node: bool, children: &[usize], x: f32) -> SceneObject {
        SceneObject {
            block,
            type_name: if is_node { "NiNode" } else { "NiTriStrips" }.to_string(),
            name: Some(name.to_string()),
            parent,
            transform: NifTransform { translation: [x, 0.0, 0.0], ..NifTransform::IDENTITY },
            is_node,
            children: children.to_vec(),
        }
    }

    /// A pistol shaped like `10mmpistol.nif`: parts as nodes under the root, each with
    /// its shape, and a part under a part.
    #[test]
    fn nodes_below_the_root_parents_first() {
        let objects = [
            object(0, "Pistol", None, true, &[5, 1, 3], 9.0),
            object(1, "##Slide", Some(0), true, &[2, 6], 5.0),
            object(2, "##Slide:0", Some(1), false, &[], -5.0),
            object(3, "Pistol:0", Some(0), false, &[], 0.0),
            object(5, "##Clip", Some(0), true, &[], 1.0),
            object(6, "##Catch", Some(1), true, &[], 2.0),
        ];
        let (nodes, index) = model_nodes(&objects);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_deref().unwrap()).collect();
        // The root and the shapes are not nodes of the list; children in the root's order.
        assert_eq!(names, ["##Clip", "##Slide", "##Catch"]);
        assert_eq!(nodes.iter().map(|n| n.parent).collect::<Vec<_>>(), [None, None, Some(1)]);
        assert_eq!((index[&5], index[&1], index[&6]), (0, 1, 2));
        assert_eq!(nodes[1].local.translation.x, 5.0);
        assert!(!index.contains_key(&0) && !index.contains_key(&2));
        // The way down to a node, whatever the case of its name.
        assert_eq!(node_path(&nodes, &["##catch"]), Some(vec![1, 2]));
        assert_eq!(node_path(&nodes, &["Clip", "##Clip"]), Some(vec![0]));
        assert_eq!(node_path(&nodes, &["ProjectileNode"]), None);
    }
}


#[cfg(test)]
mod bc5_model_tests {
    use super::*;
    use crate::nif_spawn::shape_material_with;
    use crate::tangents::Tangents;
    use crate::texture::bc5_tests::{OwnedData, triangle};
    use bevy::render::render_resource::TextureFormat;

    #[test]
    fn overlay_pins_new_and_previously_streamed_textures() {
        use crate::texture::{self, TextureUsage, bc5_tests::dds};
        let _streaming = texture::streaming_for_test(true);
        let owned = OwnedData::new();
        let bytes = dds(b"DXT5", 64, 64, 7, &[255; 5488]);
        std::fs::write(owned.root().join("textures/old.dds"), bytes).unwrap();
        let path = r"textures\old.dds";
        for keep_cpu in [false, true] {
            let world = Asked { keep_cpu, ..default() };
            let overlay = Asked { overlay: true, ..world };
            assert_ne!(world.cache_key("a.nif"), overlay.cache_key("a.nif"));
            for shared in [false, true] {
                let mut cache = TextureCache::default();
                let mut images = Assets::default();
                let load = |cache: &mut TextureCache, images: &mut Assets<Image>, asked: Asked<'_>| {
                    let _scope = asked.texture_scope();
                    cache.get(path, true, &owned.data, images, None).unwrap()
                };
                if shared {
                    load(&mut cache, &mut images, world);
                    let r = cache.residency(path, TextureUsage::Color).unwrap();
                    assert!(r.streamed);
                    assert_eq!(r.top_level, r.floor + 2);
                }
                let handle = load(&mut cache, &mut images, overlay);
                let census = cache.stream_census(&images);
                let r = cache.residency(path, TextureUsage::Color).unwrap();
                assert!(!r.streamed);
                assert_eq!(census.restore.len(), usize::from(shared));
                if shared {
                    assert_eq!(census.restore[0].id, handle.id());
                    assert_eq!(census.restore[0].floor, r.floor);
                } else {
                    assert_eq!(r.top_level, r.floor);
                }
            }
        }
    }

    #[test]
    fn deferred_and_store_model_sinks_select_the_same_normal_role() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mut bindposes = Assets::<SkinnedMeshInverseBindposes>::default();
        let mut morphs = crate::morph::MorphMeshes::default();
        let mut deferred = Deferred {
            data: owned.data.clone(),
            providers: Providers {
                meshes: meshes.get_handle_provider(), materials: materials.get_handle_provider(),
                bindposes: bindposes.get_handle_provider(), images: images.get_handle_provider(),
            },
            cached: Arc::new(TextureSnapshot::new()), workers: cache.workers.clone(), bc_supported: true,
            unmasked: HashMap::new(), out: DeferredAssets::default(),
        };
        let mut props = crate::nif_spawn::Props::default();
        props.textures = vec!["old.dds".into(), "signed.dds".into()];
        let worker_material = shape_material_with(&props, &mut triangle(), &mut deferred, Tangents::Generate).0;
        let worker_normal = worker_material.base.normal_map_texture.as_ref().unwrap().clone();
        assert!(deferred.lacks_alpha(&worker_normal));
        let worker_linear = deferred.texture("signed.dds", false).unwrap();
        assert_ne!(worker_normal, worker_linear);
        assert_eq!(cache.take_workers(&mut images, 1.0), 3);
        assert_eq!(images.get(&worker_normal).unwrap().texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(images.get(&worker_linear).unwrap().texture_descriptor.format, TextureFormat::Bc5RgSnorm);
        let main_material = {
            let mut stores = Stores {
                textures: StoreTextures { textures: &mut cache, data: &owned.data, images: &mut images, formats: None },
                meshes: &mut meshes, materials: &mut materials, bindposes: &mut bindposes, morphs: &mut morphs,
            };
            shape_material_with(&props, &mut triangle(), &mut stores, Tangents::Generate).0
        };
        assert_eq!(main_material.base.normal_map_texture.as_ref(), Some(&worker_normal));
        assert_eq!(main_material.base.base_color_texture, worker_material.base.base_color_texture);
        let snapshot = cache.snapshot(&images);
        assert!(snapshot.get(&("textures\\signed.dds".into(), TextureUsage::Normal)).unwrap().2);
        deferred.cached = Arc::new(snapshot);
        deferred.workers = Arc::new(WorkerTextures::default());
        assert_eq!(deferred.normal("signed.dds"), Some((worker_normal, true)));
        assert_eq!(cache.take_workers(&mut images, 2.0), 0);
    }

    /// The worker source finds an authored set (#2981) as the main thread does: the members
    /// by their exact paths in their roles, decoded once, the main thread adopting the
    /// worker's handles, a later snapshot answering without a decode.
    #[test]
    fn deferred_and_store_sources_find_the_same_authored_set() {
        let pack = crate::authored::tests::Pack::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let (meshes, materials, bindposes) = (Assets::<Mesh>::default(), Assets::<NifMaterial>::default(), Assets::<SkinnedMeshInverseBindposes>::default());
        let mut deferred = Deferred {
            data: pack.data.clone(),
            providers: Providers {
                meshes: meshes.get_handle_provider(), materials: materials.get_handle_provider(),
                bindposes: bindposes.get_handle_provider(), images: images.get_handle_provider(),
            },
            cached: Arc::new(TextureSnapshot::new()), workers: cache.workers.clone(), bc_supported: true,
            unmasked: HashMap::new(), out: DeferredAssets::default(),
        };
        use crate::authored::PbrSet;
        let key = deferred.resolve("walls/brick.dds");
        let found = deferred.pbr_set(&key).expect("authored set on the worker");
        let set = found.authored().cloned().expect("authored");
        let normal = set.normal.clone().expect("_n");
        assert!(deferred.lacks_alpha(&normal), "two channels hold no mask");
        assert_eq!(set.scalars.roughness_scale, Some(0.5));
        // A height-only set: its `_p` by its exact path, in the linear role, on the worker.
        let stone_key = deferred.resolve("walls/stone.dds");
        let stone = deferred.pbr_set(&stone_key).expect("height-only set on the worker");
        assert!(matches!(stone, PbrSet::HeightOnly(_)));
        let depth_map = stone.height().and_then(|h| h.depth_map.clone()).expect("_p");
        assert_eq!(cache.take_workers(&mut images, 1.0), 3, "_orm, _n and _p, once each");
        assert_eq!(images.get(&set.orm).unwrap().texture_descriptor.format, TextureFormat::Bc7RgbaUnorm);
        assert_eq!(images.get(&normal).unwrap().texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(images.get(&depth_map).unwrap().texture_descriptor.format, TextureFormat::Bc4RUnorm);
        assert!(deferred.pbr_set(&deferred.resolve("walls/signed.dds")).is_none(), "the worker refuses a signed _p as the main thread does");
        let mut main = StoreTextures { textures: &mut cache, data: &pack.data, images: &mut images, formats: None };
        assert_eq!(main.pbr_set(&key).as_ref(), Some(&found), "the main thread adopts the worker's handles");
        assert_eq!(main.pbr_set(&stone_key).as_ref(), Some(&stone), "the worker's _p too");
        deferred.cached = Arc::new(cache.snapshot(&images));
        deferred.workers = Arc::new(WorkerTextures::default());
        assert_eq!(deferred.pbr_set(&key), Some(found));
        assert_eq!(deferred.pbr_set(&stone_key), Some(stone));
        assert!(deferred.workers.entries_len() == 0, "a snapshot hit decodes nothing");
    }

    #[test]
    fn shared_texture_snapshot_preserves_cpu_decoded_height_validation() {
        use crate::release::{ImageHints, KeepLimits, Unused};

        let pack = crate::authored::tests::Pack::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let mut deferred = Deferred {
            data: pack.data.clone(),
            providers: Providers {
                meshes: Assets::<Mesh>::default().get_handle_provider(),
                materials: Assets::<NifMaterial>::default().get_handle_provider(),
                bindposes: Assets::<SkinnedMeshInverseBindposes>::default().get_handle_provider(),
                images: images.get_handle_provider(),
            },
            cached: Arc::new(TextureSnapshot::new()),
            workers: cache.workers.clone(),
            bc_supported: false,
            unmasked: HashMap::new(),
            out: DeferredAssets::default(),
        };
        let aligned = deferred.resolve("walls/stone.dds");
        let off_grid = deferred.resolve("walls/oddbc4.dds");
        let expected = deferred.pbr_set(&aligned).expect("aligned unsigned BC4 is valid on the CPU path");
        assert!(deferred.pbr_set(&off_grid).is_none(), "off-grid unsigned BC4 is refused");
        // The loose off-grid file is refused by its header before it is decoded (#5132), so
        // only the aligned one reaches a worker.
        assert_eq!(cache.take_workers(&mut images, 1.0), 1);

        let snapshot = cache.snapshot(&images);
        let (_, format, _) = snapshot.get(&(r"textures\pbr\walls\stone_p.dds".to_string(), TextureUsage::Linear)).unwrap();
        assert_eq!(format, TextureFormat::R8Unorm, "the aligned file takes the CPU fallback");
        assert!(!snapshot.contains_key(&(r"textures\pbr\walls\oddbc4_p.dds".to_string(), TextureUsage::Linear)), "the refused file was never decoded");
        deferred.cached = Arc::new(snapshot);

        // Retire the published worker entries, leaving only the snapshot and the shared
        // source metadata: the aligned set comes back from the snapshot, the refused one stays refused.
        cache.release(&mut Unused::default(), &ImageHints::default(), 32.0, KeepLimits::default());
        assert_eq!(deferred.workers.entries_len(), 0);
        assert_eq!(deferred.pbr_set(&aligned), Some(expected));
        assert!(deferred.pbr_set(&off_grid).is_none(), "the cached size still rejects off-grid BC4");
        assert_eq!(deferred.workers.entries_len(), 0, "snapshot hits decode nothing");
    }

    #[test]
    fn rig_animated_shape_blocks_splits_static_siblings_from_animated_subtrees() {
        let track = fnv_nif::anim::TransformTrack {
            translation: fnv_nif::anim::Channel::Static(None),
            rotation: fnv_nif::anim::Channel::Static(None),
            euler: None,
            scale: fnv_nif::anim::Channel::Static(None),
            per_cycle: None,
        };
        let clip = Clip {
            name: "Idle".into(),
            start: 0.0,
            stop: 1.0,
            frequency: 1.0,
            cycle_type: 0,
            tracks: vec![("SpinFan".into(), Arc::new(track))],
            priorities: vec![0],
            skipped: 0,
            accum_root: None,
            text_keys: Vec::new(),
            visibility: Vec::new(),
            emitters: Vec::new(),
            materials: Vec::new(),
            free: Vec::new(),
            free_visibility: Vec::new(),
            lights: Vec::new(),
        };
        let rig = Rig {
            nodes: vec![
                RigNode { name: Some("Root".into()), parent: None, local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("WallNode".into()), parent: Some(0), local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("SpinFan".into()), parent: Some(0), local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("FanBlade".into()), parent: Some(2), local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("HiddenNode".into()), parent: Some(0), local: Transform::IDENTITY, hidden: true, billboard: None },
            ],
            shapes: vec![
                RigShape { node: 1, mesh: Handle::default(), material: Handle::default(), skin: None, look: ("".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: false, morph: None, block: 10 },
                RigShape { node: 3, mesh: Handle::default(), material: Handle::default(), skin: None, look: ("".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: false, morph: None, block: 20 },
                RigShape { node: 1, mesh: Handle::default(), material: Handle::default(), skin: None, look: ("".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: true, morph: None, block: 30 },
                RigShape { node: 4, mesh: Handle::default(), material: Handle::default(), skin: None, look: ("".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: false, morph: None, block: 40 },
            ],
            idle: Some(clip),
            door: None,
            groups: Vec::new(),
            effect: None,
        };
        let mask = rig.dynamic_node_mask();
        assert!(!rig.node_is_dynamic(1, &mask), "WallNode must not be dynamic");
        assert!(rig.node_is_dynamic(2, &mask), "SpinFan must be dynamic");
        assert!(rig.node_is_dynamic(3, &mask), "FanBlade child of SpinFan must be dynamic");
        assert!(rig.node_is_dynamic(4, &mask), "HiddenNode must be dynamic");
        let anim = rig.animated_shape_blocks();
        assert!(!anim.contains(&10), "static wall sibling must stay static");
        assert!(anim.contains(&20), "descendant of animated SpinFan node must be marked animated");
        assert!(anim.contains(&30), "material-animated shape must be marked animated");
        assert!(anim.contains(&40), "hidden node shape must be marked animated");
    }
}
