//! What a room draws, read in one pass over one frame (docs/design/rtgi-collect.md "The capture")
//! [design]: which shapes belong to it, their meshes' sources or live arrays, their materials'
//! numbers and textures, their places, the lamps, the light's other parts and the rooms. Plain
//! data out ([`Observed`]): no handle, no file, no record.
//!
//! Called on any frame (slice 7 takes it under the loading screen): it reads `InheritedVisibility`,
//! never `ViewVisibility`, as everything is drawn unculled under the screen (`pipeline_prewarm`
//! puts `NoFrustumCulling` on every mesh). `Last` is the place for it: transforms and visibility
//! are propagated then.

use super::assemble::{LampSeen, MeshSeen, Moves, Observed, PartSeen, Seen, TextureSeen};
use crate::effect_shaders::Overlay;
use crate::emittance::LightEmittance;
use crate::flashlight::PlayerFlashlight;
use crate::light_shadows::{ShadowSource, SourceKind};
use crate::lights::{LightMotion, MovingLight};
use crate::nif_mirror::OnActor;
use crate::player_body::ArmsShade;
use crate::place_layers::{PlaceSlots, Slot};
use crate::limbs::ActorRig;
use crate::rooms::{RoomHidden, Rooms};
use crate::solid_cores::SolidCore;
use crate::world::CellEntity;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::Exposure;
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParam;
use bevy::math::{Affine3A, Vec3A};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use nvf_assets::texture::levels::Drawn;
use nvf_assets::{ModelCache, NifMaterial, TextureCache};
use nvf_play::photo_lights::PhotoLightSource;
use nvf_play::{DrawOnly, RefVisual};
use nvf_rtgi::{Cull, Directional, Material, Room, V3};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::PI;

/// [design] The most that one pass reads, looked at before the work it bounds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CaptureLimits {
    /// Entities with a mesh and a NIF material.
    pub candidates: usize,
    /// Arrays copied from meshes that stay in the main world.
    pub live_bytes: usize,
    /// Lamps and directionals together.
    pub lamps: usize,
    pub rooms: usize,
    /// What may move each shape is read (its rigs, physics): the RT lamp shadows' own structure
    /// alone (their aid's hard arm); else every shape's part says nothing moves it.
    pub parts: bool,
}

impl Default for CaptureLimits {
    fn default() -> CaptureLimits {
        CaptureLimits { candidates: 40_000, live_bytes: 2 << 20, lamps: 4096, rooms: 1024, parts: false }
    }
}

/// Why shapes of the frame were left out, and what was copied: for the aid's line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Census {
    pub candidates: usize,
    pub taken: usize,
    /// Skinned, an actor's rig, an effect, a solid core, first person.
    pub actors_and_effects: usize,
    /// Not in the world's layer, not shown, or of no reference.
    pub unseen: usize,
    /// Drawn only (the full-detail ring) or under another cell.
    pub elsewhere: usize,
    /// Added, multiplied, blended without a cut, refracting.
    pub see_through: usize,
    pub live_bytes: usize,
    /// Lights that follow the player or live a moment: the Pip-Boy's, a shot's, the arms' shade.
    pub transient: usize,
    /// A window's alone ([`Capture::take_box`]): shapes whose box does not meet its box, or that
    /// have no box; and those that meet it but are smaller than its smallest.
    pub outside: usize,
    pub clutter: usize,
    /// A window's alone: solid shapes whose transform is no number, left out (where they are
    /// cannot be told, so neither can whether they are in its box; #8341). An interior's refuses.
    pub unplaced: usize,
}

/// A box of Bevy's world space (game units, y up), its faces in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    /// Grown by `by` on every side.
    pub(crate) fn grown(&self, by: f32) -> Bounds {
        Bounds { min: self.min - Vec3::splat(by), max: self.max + Vec3::splat(by) }
    }

    /// Whether the two share a point (a face or a corner is enough); never where one is no number.
    pub(crate) fn meets(&self, other: &Bounds) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// The box in the world of a box `lo`..`hi` of a shape's own space placed by `place`: its
    /// centre carried, its half extents through the matrix's absolute values (the least box that
    /// holds the eight corners carried).
    pub(crate) fn placed(lo: Vec3, hi: Vec3, place: Affine3A) -> Bounds {
        let (centre, half) = (Vec3A::from((lo + hi) * 0.5), Vec3A::from((hi - lo) * 0.5));
        let m = place.matrix3;
        let abs = bevy::math::Mat3A::from_cols(m.x_axis.abs(), m.y_axis.abs(), m.z_axis.abs());
        let (c, h) = (Vec3::from(place.transform_point3a(centre)), Vec3::from(abs * half));
        Bounds { min: c - h, max: c + h }
    }
}

/// Which shapes a window takes ([`Capture::take_box`]) [design]: those under one of `cells` (the
/// loaded exterior cells' entities) whose box in the world meets `bounds`, of a box diagonal of at
/// least `smallest` units.
#[derive(Clone, Debug)]
pub(crate) struct WindowScope {
    pub cells: HashSet<Entity>,
    pub bounds: Bounds,
    pub smallest: f32,
}

/// What a window makes of one shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Judged {
    In,
    /// Its box does not meet the window's, or it has none.
    Out,
    /// Its box meets the window's, but its diagonal is shorter than the smallest kept (or no number).
    Small,
}

impl WindowScope {
    /// A shape whose own box is `local` (least and greatest corner; none: no box), placed by
    /// `place`. Its size is the length of its own box's diagonal carried into the world, which a
    /// turn does not change and a scale does.
    pub(crate) fn judge(&self, local: Option<(Vec3, Vec3)>, place: Affine3A) -> Judged {
        let Some((lo, hi)) = local else { return Judged::Out };
        if !self.bounds.meets(&Bounds::placed(lo, hi, place)) {
            return Judged::Out;
        }
        let diagonal = (place.matrix3 * Vec3A::from(hi - lo)).length();
        // A diagonal that is no number is small.
        if diagonal.is_nan() || diagonal < self.smallest {
            return Judged::Small;
        }
        Judged::In
    }
}

/// What a shape whose transform is no number does to a pass ([`unplaced`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unplaced {
    /// A source sampled alone: passed over, as ever.
    Skip,
    /// A window's solid shape: left out and counted. One such shape anywhere in the loaded cells
    /// (two cells off, out of the box) would else refuse the whole window for its retry (#8341).
    LeftOut,
    /// An interior's solid shape: the scene refused, as its room is all in.
    Refuse,
}

/// [`Unplaced`] of a shape whose transform is no number, by its pass (a window's or not) and
/// whether it is a source sampled alone.
pub(crate) fn unplaced(window: bool, sample_only: bool) -> Unplaced {
    match (sample_only, window) {
        (true, _) => Unplaced::Skip,
        (false, true) => Unplaced::LeftOut,
        (false, false) => Unplaced::Refuse,
    }
}

/// A placed blend as drawn in this frame. Its mesh and image IDs resolve the source-only pack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TranslucentWatch {
    pub entity: Entity,
    pub reference: u32,
    pub scale: f32,
    pub active: bool,
    pub clip: Option<usize>,
    pub mesh: AssetId<Mesh>,
    pub transform: [[f32; 4]; 3],
    pub material: Material,
    pub images: [Option<AssetId<Image>>; 2],
}

pub(crate) const MAX_WATCHED_BLENDS: usize = 1024;

/// Which shapes a pass takes: an interior's, or a window's.
#[derive(Clone, Copy)]
enum Scope<'a> {
    Interior(Entity),
    Window(&'a WindowScope),
}

type ShapeParts<'a> = (
    Entity,
    &'a Mesh3d,
    &'a MeshMaterial3d<NifMaterial>,
    &'a GlobalTransform,
    &'a InheritedVisibility,
    Option<&'a RenderLayers>,
    (Has<SkinnedMesh>, Has<RoomHidden>, Has<Overlay>, Has<SolidCore>, Has<crate::light_shadows::LightFixture>),
);
type UpParts<'a> = (Option<&'a ChildOf>, Option<&'a RefVisual>, Has<ActorRig>, Has<DrawOnly>, Has<CellEntity>);
/// The rigs whose nodes are posed while the game runs: a door that opens in place, then the others
/// (an activator's sequences, a swing trap, a wreck's loose parts, a group a script plays, an idle).
/// Used for RT effects parts and for the active sequence of a watched emissive blend.
type Rigs<'w, 's> = Query<'w, 's, RigParts>;
type RigParts = (Has<crate::doors::DoorRig>, Has<crate::activators::ActivatorRig>, Has<crate::swing_traps::TrapRig>, Has<crate::wrecks::WreckRig>, Option<&'static crate::object_anims::GroupRig>, Has<nvf_assets::anim_play::Playing>);
type LampParts<'a> = (
    Entity,
    &'a GlobalTransform,
    &'a InheritedVisibility,
    Option<&'a PointLight>,
    Option<&'a SpotLight>,
    Option<&'a MovingLight>,
    Option<&'a RenderLayers>,
    (Has<PlayerFlashlight>, Has<PhotoLightSource>, Has<OnActor>, Option<&'a ShadowSource>, Option<&'a LightEmittance>),
);
type Lamps<'w, 's> = Query<'w, 's, LampParts<'static>, Or<(With<PointLight>, With<SpotLight>)>>;
type SunParts<'a> = (&'a DirectionalLight, &'a GlobalTransform, &'a InheritedVisibility, Option<&'a RenderLayers>, Has<ArmsShade>);

/// What the one pass reads.
#[derive(SystemParam)]
pub(crate) struct Capture<'w, 's> {
    shapes: Query<'w, 's, ShapeParts<'static>>,
    children: Query<'w, 's, &'static Children>,
    light: Lighting<'w, 's>,
    rooms: Option<Res<'w, Rooms>>,
    /// The current place's layer slot (seamless doors, #5771): an interior's shapes are drawn there.
    slots: Option<Res<'w, PlaceSlots>>,
    meshes: Res<'w, Assets<Mesh>>,
    materials: Res<'w, Assets<NifMaterial>>,
    images: Res<'w, Assets<Image>>,
    models: Res<'w, ModelCache>,
    textures: Res<'w, TextureCache>,
    /// What physics moves, and the rigs above a shape: the RT effects' parts alone (read only when
    /// they are asked for, `CaptureLimits::parts`).
    phys: Option<Res<'w, nvf_play::phys::PhysState>>,
    rigs: Rigs<'w, 's>,
    /// A shape's box where its mesh has none of its own yet (a window's box test alone).
    bounds: Query<'w, 's, &'static bevy::camera::primitives::Aabb>,
}

/// The light of a frame as a room has it (docs/design/rtgi-live.md "The light"): what the capture
/// reads of it, and what the live updates read again every frame, alike.
#[derive(SystemParam)]
pub(crate) struct Lighting<'w, 's> {
    up: Query<'w, 's, UpParts<'static>>,
    lamps: Lamps<'w, 's>,
    suns: Query<'w, 's, SunParts<'static>>,
    camera: Query<'w, 's, (Option<&'static Exposure>, Option<&'static RenderLayers>), crate::fly::WorldCamera>,
    ambient: Res<'w, GlobalAmbientLight>,
    emittance: Option<Res<'w, crate::emittance::EmittanceState>>,
}

/// A lamp of the room, with its entity, and the part of its colour that follows the clock where it
/// has one (an emittance source's, emittance.rs `LightEmittance`, recoloured as the game's minutes
/// pass).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LampRow {
    pub entity: Entity,
    pub lamp: LampSeen,
    pub emitted: Option<Emitted>,
}

/// A lamp driven by a region's weather (an emittance source that follows the clock), its colour in
/// two parts: its display values with its own colour alone (its power, visibility and the exposure
/// in them, and its own colour as the game's light record and scripts leave it), and the factor the
/// weather puts on each channel, the one the last `update_emittance` put on the light (emittance.rs
/// `weather_factor`). Its display is the one times the other. A lamp driven
/// by a light-backed source has none: its colour is taken as it is, every frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Emitted {
    pub plain: [f32; 3],
    pub factor: [f32; 3],
}

impl Emitted {
    pub(crate) fn display(&self, factor: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| self.plain[k] * factor[k])
    }
}

/// The light of the room in one frame, in display values: the ambient, the lamps that shine (by
/// entity, in the order they were met) and the directionals.
#[derive(Clone, Debug, Default)]
pub(crate) struct LightSeen {
    pub ambient: [f32; 3],
    pub lamps: Vec<LampRow>,
    pub directionals: Vec<Directional>,
    /// Lights left out as following the player or living a moment.
    pub transient: usize,
}

/// What an entity is under: the nearest reference, an actor's rig, the full-detail ring, a cell.
#[derive(Clone, Copy, Debug, Default)]
struct Up {
    reference: Option<u32>,
    /// An actor's rig, or the player's reference, is above it (or it is one).
    actor: bool,
    draw_only: bool,
    cell: Option<Entity>,
    /// A rig above it (or it) whose nodes are posed while the game runs: a door's, or another's.
    moves: Moves,
    /// The nearest scripted rig's currently selected sequence, when rigs are queried.
    clip: Option<usize>,
    /// How many entities are above it.
    depth: usize,
}

/// The most entities above a shape or a lamp; one with more refuses the visit, whichever of
/// them was climbed first.
const DEEPEST: usize = 64;

/// The player's placed reference [documented: fnv_sim `FormId::PLAYER_REF`].
const PLAYER: u32 = fnv_sim::FormId::PLAYER_REF.0;

/// A lamp's intensity: a flickering or pulsing one's at the middle of its motion.
pub(crate) fn held_intensity(now: f32, moving: Option<&MovingLight>) -> f32 {
    moving.map_or(now, |m| m.full * LightMotion::mean(m.motion))
}

fn rgb(c: Color, scale: f32) -> [f32; 3] {
    let l = c.to_linear();
    [l.red * scale, l.green * scale, l.blue * scale]
}

/// An affine transform as three rows of four.
fn rows(a: Affine3A) -> [[f32; 4]; 3] {
    let m = a.matrix3;
    std::array::from_fn(|r| [m.x_axis[r], m.y_axis[r], m.z_axis[r], a.translation[r]])
}

/// Whether a mesh stays in the main world (a morph rewrites it there, a private copy): what is
/// drawn of it is its arrays of this frame. Any other is gone to the GPU, or will be once it is
/// extracted, whatever can still be read of it now: it is had from its file.
fn stays(mesh: &Mesh) -> bool {
    mesh.asset_usage.contains(bevy::asset::RenderAssetUsages::MAIN_WORLD)
}

/// What [`live`] copies of a mesh, in bytes, without copying it; `None` where it has no positions.
fn live_size(mesh: &Mesh) -> Option<usize> {
    let count = |a| mesh.try_attribute(a).map_or(0, VertexAttributeValues::len);
    let Ok(VertexAttributeValues::Float32x3(positions)) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let indices = mesh.try_indices().map_or(positions.len(), Indices::len);
    Some(12 * positions.len() + 12 * count(Mesh::ATTRIBUTE_NORMAL) + 8 * count(Mesh::ATTRIBUTE_UV_0) + 16 * count(Mesh::ATTRIBUTE_COLOR) + 4 * indices)
}

/// The arrays of a mesh the main world still has; `None` where it has no positions.
fn live(mesh: &Mesh) -> Option<Result<nvf_rtgi::Mesh, String>> {
    let Ok(VertexAttributeValues::Float32x3(positions)) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return Some(Err(format!("a mesh of {:?}", mesh.primitive_topology())));
    }
    let indices: Vec<u32> = match mesh.try_indices() {
        Ok(Indices::U32(i)) => i.clone(),
        Ok(Indices::U16(i)) => i.iter().map(|i| u32::from(*i)).collect(),
        Err(_) => (0..positions.len() as u32).collect(),
    };
    let mut out = nvf_rtgi::Mesh { positions: positions.clone(), indices, ..default() };
    if let Ok(VertexAttributeValues::Float32x3(v)) = mesh.try_attribute(Mesh::ATTRIBUTE_NORMAL) {
        out.normals = v.clone();
    }
    if let Ok(VertexAttributeValues::Float32x2(v)) = mesh.try_attribute(Mesh::ATTRIBUTE_UV_0) {
        out.uv0 = v.clone();
    }
    if let Ok(VertexAttributeValues::Float32x4(v)) = mesh.try_attribute(Mesh::ATTRIBUTE_COLOR) {
        out.colors = v.clone();
    }
    Some(Ok(out))
}

/// A NIF material's numbers as the solver takes them (the shader's two alpha tests,
/// nif_material.wesl: `alpha_cut`, then the mask's cutoff), and whether a ray stops at it at all:
/// added, multiplied, plainly blended and refracting shapes it goes through.
fn material(m: &NifMaterial) -> Option<Material> {
    let (b, x) = (&m.base, &m.extension);
    let solid = match b.alpha_mode {
        AlphaMode::Add | AlphaMode::Multiply => false,
        AlphaMode::Blend | AlphaMode::Premultiplied => x.alpha_cut > 0.0 && !x.depth_write,
        _ => true,
    };
    if !solid || x.refract {
        return None;
    }
    Some(material_numbers(m))
}

/// A blend can be recorded even before an animation turns its emission on.
fn source_over_material(m: &NifMaterial) -> bool {
    let (b, x) = (&m.base, &m.extension);
    matches!(b.alpha_mode, AlphaMode::Blend) && !x.refract && !x.decal && !x.depth_write && x.alpha_cut <= 0.0
}

fn positive_emission(m: &NifMaterial) -> bool {
    let b = &m.base;
    let alpha = b.base_color.alpha();
    let e = [b.emissive.red, b.emissive.green, b.emissive.blue];
    alpha.is_finite() && alpha > 0.0 && e.iter().all(|v| v.is_finite() && *v >= 0.0) && e.iter().any(|v| *v > 0.0)
}

/// Continuous authored emission on a surface that stays out of ordinary ray geometry.
fn translucent_material(m: &NifMaterial) -> Option<Material> {
    (source_over_material(m) && positive_emission(m)).then(|| material_numbers(m))
}

fn material_numbers(m: &NifMaterial) -> Material {
    let (b, x) = (&m.base, &m.extension);
    let cutoff = match b.alpha_mode {
        AlphaMode::Mask(c) => c.max(x.alpha_cut),
        _ => x.alpha_cut,
    };
    let cull = match b.cull_mode {
        Some(bevy::render::render_resource::Face::Back) => Cull::Back,
        Some(bevy::render::render_resource::Face::Front) => Cull::Front,
        None => Cull::None,
    };
    let (c, uv) = (b.base_color.to_linear(), b.uv_transform);
    Material {
        base: [c.red, c.green, c.blue, c.alpha],
        texture: None,
        emission: [b.emissive.red, b.emissive.green, b.emissive.blue],
        glow: None,
        cutoff,
        cull,
        double_sided: b.double_sided,
        unlit: b.unlit,
        display_colors: x.emissive_rule.z > 0.5,
        uv: [[uv.matrix2.x_axis.x, uv.matrix2.y_axis.x, uv.translation.x], [uv.matrix2.x_axis.y, uv.matrix2.y_axis.y, uv.translation.y]],
    }
}

impl Lighting<'_, '_> {
    /// What `e` is under, climbed once for all that share its ancestors, each kept with how many
    /// entities are above it. More than [`DEEPEST`] above `e` is an error, found the same way
    /// whichever entity was climbed first: a kept answer's depth adds to the climb's. `rigs`: the rigs
    /// above are read too, through their own query, only where it is given (one `known` is climbed
    /// with one value of it).
    fn up(&self, e: Entity, known: &mut HashMap<Entity, Up>, rigs: Option<&Rigs<'_, '_>>) -> Result<Up, String> {
        let too_deep = || Err(format!("a shape or lamp more than {DEEPEST} entities below its root"));
        // Asked again (a shape that is a lamp too): as it was.
        if let Some(k) = known.get(&e) {
            return if k.depth > DEEPEST { too_deep() } else { Ok(*k) };
        }
        let mut chain = Vec::new();
        let mut at = Some(e);
        let mut above = None;
        while let Some(x) = at {
            if let Some(k) = known.get(&x) {
                above = Some(*k);
                break;
            }
            // `e` has more than DEEPEST above it already: nothing is kept of a climb not whole.
            if chain.len() > DEEPEST {
                return too_deep();
            }
            chain.push(x);
            at = self.up.get(x).ok().and_then(|(parent, ..)| parent.map(ChildOf::parent));
        }
        // From the top down: what is nearer wins.
        let mut found = above.map_or_else(Up::default, |k| Up { depth: k.depth + 1, ..k });
        for (i, x) in chain.into_iter().rev().enumerate() {
            if i > 0 {
                found.depth += 1;
            }
            // The nearest rig wins, as the nearest reference does.
            if let Some(Ok((door, activator, trap, wreck, group, playing))) = rigs.map(|q| q.get(x)) {
                if let Some(rig) = group {
                    found.clip = rig.selected_clip();
                }
                if door {
                    found.moves = Moves::Door;
                } else if activator || trap || wreck || group.is_some() || playing {
                    found.moves = Moves::Rig;
                }
            }
            if let Ok((_, r, actor, draw_only, cell)) = self.up.get(x) {
                found.reference = r.map(|r| r.0).or(found.reference);
                found.actor |= actor || r.is_some_and(|r| r.0 == PLAYER);
                found.draw_only |= draw_only;
                found.cell = if cell { Some(x) } else { found.cell };
            }
            known.insert(x, found);
        }
        if found.depth > DEEPEST {
            return too_deep();
        }
        Ok(found)
    }

    /// The light of the interior whose cell entity is `interior`, as it shines in this frame, at
    /// most `most` lamps and directionals. Refused: no world camera, an ambient light without the
    /// display sum's mark, a lamp too deep below its root, and the limit. A lamp under another cell
    /// than the interior (one left from the cell before, for a frame) is none of it.
    pub(crate) fn seen(&self, interior: Entity, most: usize) -> Result<LightSeen, String> {
        self.seen_where(|cell| cell.is_none_or(|c| c == interior), |_| true, most, usize::MAX)
    }

    /// The light of a window of the exterior (#3009, the exterior window's sun) [design], as it
    /// shines in this frame, at most `most` lamps and directionals: the ambient and the directionals
    /// as [`Lighting::seen`] reads them, and the lamps under the window's loaded exterior cells
    /// (those of no cell, a script's, are not: as the window's shapes) whose sphere meets the
    /// scope's box. Refused as `seen` refuses, or if the scan visits more than `candidates` lamps.
    pub(crate) fn seen_window(&self, scope: &WindowScope, most: usize, candidates: usize) -> Result<LightSeen, String> {
        let b = scope.bounds;
        let meets = |l: &LampSeen| {
            let p = Vec3::from(l.position);
            let d = p.clamp(b.min, b.max) - p;
            d.length_squared() <= l.range * l.range
        };
        self.seen_where(|cell| cell.is_some_and(|c| scope.cells.contains(&c)), meets, most, candidates)
    }

    /// The ambient and the directionals alone, as [`Lighting::seen`] reads them, in this frame: what
    /// the exterior window's light takes again as the sun moves and the weather changes (#3009)
    /// [design], a few reads a frame. Refused as `seen` refuses, for the light's other parts.
    pub(crate) fn sky(&self, most: usize) -> Result<LightSeen, String> {
        let (e, cam_layers, mut out) = self.base()?;
        self.suns(&cam_layers, e, most, &mut out)?;
        Ok(out)
    }

    /// The world camera's exposure and layers, and the ambient light as a display value.
    fn base(&self) -> Result<(f32, RenderLayers, LightSeen), String> {
        let (exposure, layers) = self.camera.single().map_err(|e| format!("the world camera: {e}"))?;
        let e = exposure.copied().unwrap_or_default().exposure();
        let cam_layers = layers.cloned().unwrap_or_default();
        if self.ambient.color.to_linear().alpha >= 0.0 {
            return Err("the ambient light does not carry the display sum's mark".into());
        }
        Ok((e, cam_layers, LightSeen { ambient: rgb(self.ambient.color, self.ambient.brightness * e), ..default() }))
    }

    /// [`Lighting::seen`] of the lamps whose cell `under` takes and that `near` takes.
    fn seen_where(&self, under: impl Fn(Option<Entity>) -> bool, near: impl Fn(&LampSeen) -> bool, most: usize, candidates: usize) -> Result<LightSeen, String> {
        let mut known = HashMap::new();
        let (e, cam_layers, mut out) = self.base()?;
        let world = RenderLayers::layer(0);
        // The light: lamps that shine in the camera's layers, in display values
        // (lights/display_shader.rs: Bevy's uniform holds colour x intensity / 4 pi, the shader
        // takes it x exposure / pi; a directional colour x illuminance x exposure / pi). Lights
        // that follow the player or live a moment are no part of the room [design]: the Pip-Boy's
        // (flashlight.rs), a muzzle flash's or an explosion's (shot_fx.rs), and the arms' shade
        // light (player_body.rs, a thousandth of the sun while first-person arms are drawn), photo
        // mode's (photo_lights.rs), and a script's attached to an actor or the player
        // (nif_mirror.rs).
        // Fixtures that flicker or pulse are, at their mean.
        for (index, (lamp, at, shown, point, spot, moving, layers, (pip_boy, photo, on_actor, source, emittance))) in self.lamps.iter().enumerate() {
            if index >= candidates {
                return Err(format!("more than {candidates} candidate lamps"));
            }
            if !shown.get() || !layers.unwrap_or(&world).intersects(&cam_layers) {
                continue;
            }
            let up = self.up(lamp, &mut known, None)?;
            if !under(up.cell) {
                continue;
            }
            // A light a script hangs on an actor or the player goes with them (marked when it is
            // attached, nif_mirror.rs `OnActor`, or under an actor's rig); on a placed object of the
            // room it stays, and is in.
            let on_actor = on_actor || source.is_some_and(|s| s.0 == SourceKind::Attached) && up.actor;
            if pip_boy || photo || on_actor || source.is_some_and(|s| s.0.transient()) {
                out.transient += 1;
                continue;
            }
            let (color, intensity, range) = match (point, spot) {
                (Some(p), _) => (p.color, p.intensity, p.range),
                (None, Some(s)) => (s.color, s.intensity, s.range),
                (None, None) => continue,
            };
            let scale = held_intensity(intensity, moving) * e / (4.0 * PI * PI);
            let display = rgb(color, scale);
            let weather = |em: &LightEmittance| self.emittance.as_deref().and_then(|state| state.weather_factor(em.source));
            let emitted = emittance.and_then(|em| Some(Emitted { plain: rgb(Color::LinearRgba(em.color), scale), factor: weather(em)? }));
            let cone = spot.filter(|_| point.is_none()).map(|s| (Vec3::from(at.forward()).to_array(), s.inner_angle, s.outer_angle));
            let seen = LampSeen { position: at.translation().to_array(), display, range, cone };
            if !near(&seen) {
                continue;
            }
            out.lamps.push(LampRow { entity: lamp, lamp: seen, emitted });
            if out.lamps.len() > most {
                return Err(format!("more than {most} lamps and directionals"));
            }
        }
        self.suns(&cam_layers, e, most, &mut out)?;
        Ok(out)
    }

    /// The directionals of the world's layers into `out`, as display values: a terminal's or a
    /// menu's private key and fill are not, nor the arms' shade (counted as transient).
    fn suns(&self, cam_layers: &RenderLayers, e: f32, most: usize, out: &mut LightSeen) -> Result<(), String> {
        let world = RenderLayers::layer(0);
        for (d, at, shown, layers, arms_shade) in &self.suns {
            if !shown.get() || !layers.unwrap_or(&world).intersects(cam_layers) {
                continue;
            }
            if arms_shade {
                out.transient += 1;
                continue;
            }
            out.directionals.push(Directional { display: V3(rgb(d.color, d.illuminance * e / PI)), to_source: V3(Vec3::from(at.back()).to_array()) });
            if out.lamps.len() + out.directionals.len() > most {
                return Err(format!("more than {most} lamps and directionals"));
            }
        }
        Ok(())
    }
}

impl Lighting<'_, '_> {
    /// The Pip-Boy light as it shines in this frame (8L's transient lane, live updates alone; the
    /// entry's capture and [`Lighting::seen`] leave it out): converted as `seen` converts a lamp,
    /// with how many such lights shine (more than one for a frame where one is despawned as another
    /// is spawned: the first is taken). None while it is off or out of the camera's layers.
    pub(crate) fn torch(&self) -> Result<(Option<LampSeen>, usize), String> {
        let (exposure, layers) = self.camera.single().map_err(|e| format!("the world camera: {e}"))?;
        let e = exposure.copied().unwrap_or_default().exposure();
        let cam_layers = layers.cloned().unwrap_or_default();
        let world = RenderLayers::layer(0);
        let mut found = None;
        let mut count = 0;
        for (_, at, shown, point, spot, moving, layers, (pip_boy, ..)) in &self.lamps {
            if !pip_boy || !shown.get() || !layers.unwrap_or(&world).intersects(&cam_layers) {
                continue;
            }
            let (color, intensity, range) = match (point, spot) {
                (Some(p), _) => (p.color, p.intensity, p.range),
                (None, Some(s)) => (s.color, s.intensity, s.range),
                (None, None) => continue,
            };
            count += 1;
            if found.is_some() {
                continue;
            }
            let display = rgb(color, held_intensity(intensity, moving) * e / (4.0 * PI * PI));
            let cone = spot.filter(|_| point.is_none()).map(|s| (Vec3::from(at.forward()).to_array(), s.inner_angle, s.outer_angle));
            found = Some(LampSeen { position: at.translation().to_array(), display, range, cone });
        }
        Ok((found, count))
    }
}

impl Capture<'_, '_> {
    /// The light alone, as [`Capture::take`] reads it.
    pub(crate) fn lighting(&self) -> &Lighting<'_, '_> {
        &self.light
    }

    /// The room of the interior whose cell entity is `interior` (and FormID `cell`), as drawn in
    /// this frame. Refused: no world camera, an ambient light without the display sum's mark, a
    /// transform that is no number, live arrays that cannot be had, a shape too deep below its
    /// root, and any limit.
    pub(crate) fn take(&self, interior: Entity, cell: u32, limits: &CaptureLimits) -> Result<(Observed, Census), String> {
        let light = self.light.seen(interior, limits.lamps)?;
        let mut out = Observed { ambient: light.ambient, directionals: light.directionals, lamps: light.lamps.iter().map(|l| l.lamp).collect(), ..default() };
        let mut census = Census { transient: light.transient, ..default() };
        self.shapes(Scope::Interior(interior), true, limits, &mut out, &mut census)?;

        if let Some(rooms) = self.rooms.as_deref().filter(|r| r.cell == Some(cell)) {
            if rooms.rooms.len() > limits.rooms {
                return Err(format!("more than {} rooms", limits.rooms));
            }
            let to_world = crate::world::game_to_bevy();
            let world_of = |v: Vec3| V3(to_world.transform_point(v).to_array());
            out.rooms = rooms.rooms.iter().map(|r| Room { center: world_of(r.center), axes: [world_of(r.rot.x_axis), world_of(r.rot.y_axis), world_of(r.rot.z_axis)], half: r.half.to_array() }).collect();
        }
        Ok((out, census))
    }

    /// The shapes of a window of the exterior as drawn in this frame (#3009, the exterior bounce
    /// light) [design]: those of the loaded exterior cells that `scope` names, not drawn only (the
    /// full-detail ring) and of no other cell (an interior's, distant objects'), whose box in the
    /// world meets the scope's box, small clutter left out; shared meshes once, each placement an
    /// instance, as [`Capture::take`] has them. Its light ([`Lighting::seen_window`]): the ambient
    /// and the directionals of this frame (the window's driver takes them again as they change) and
    /// the lamps of those cells whose sphere meets the box. No rooms. Refused as `take` refuses.
    pub(crate) fn take_box(&self, scope: &WindowScope, limits: &CaptureLimits, include_sources: bool) -> Result<(Observed, Census), String> {
        let light = self.light.seen_window(scope, limits.lamps, usize::MAX)?;
        let mut out = Observed { ambient: light.ambient, directionals: light.directionals, lamps: light.lamps.iter().map(|l| l.lamp).collect(), ..Observed::default() };
        let mut census = Census { transient: light.transient, ..Census::default() };
        self.shapes(Scope::Window(scope), include_sources, limits, &mut out, &mut census)?;
        Ok((out, census))
    }

    fn shape_box(&self, entity: Entity, mesh: &Mesh3d) -> Option<(Vec3, Vec3)> {
        self.meshes.get(&mesh.0).and_then(|m| m.final_aabb)
            .map(|b| (Vec3::from(b.min), Vec3::from(b.max)))
            .or_else(|| self.bounds.get(entity).ok().map(|b| (Vec3::from(b.center - b.half_extents), Vec3::from(b.center + b.half_extents))))
    }

    /// Read the current state of a bounded set of blends without copying any geometry or images.
    /// Passing no entity list also discovers new or streamed-in blends. A hidden or dark blend is
    /// kept as an inactive row so switching on in place can relight the installed scene.
    pub(crate) fn translucent_watch(&self, scope: &WindowScope, entities: Option<&[Entity]>, candidates: usize) -> Result<Vec<TranslucentWatch>, String> {
        let mut known = HashMap::new();
        let mut kept = BTreeMap::new();
        let mut static_sources = Vec::new();
        let world = RenderLayers::layer(0);
        let mut inspect = |(entity, mesh, mat, at, shown, layers, (skinned, room_hidden, overlay, core, _)): ROQueryItem<'_, '_, ShapeParts<'static>>| -> Result<(), String> {
            if skinned || overlay || core { return Ok(()); }
            let Some(m) = self.materials.get(&mat.0).filter(|m| !m.extension.first_person && source_over_material(m)) else { return Ok(()); };
            let place = at.affine();
            if !place.is_finite() || matches!(scope.judge(self.shape_box(entity, mesh), place), Judged::Out) { return Ok(()); }
            let up = self.light.up(entity, &mut known, Some(&self.rigs))?;
            if up.draw_only || up.actor || !up.cell.is_some_and(|cell| scope.cells.contains(&cell)) { return Ok(()); }
            let Some(reference) = up.reference else { return Ok(()); };
            let scale = place.matrix3.x_axis.length().max(place.matrix3.y_axis.length()).max(place.matrix3.z_axis.length());
            if !scale.is_finite() { return Ok(()); }
            let visible = shown.get() && (room_hidden || layers.is_none_or(|l| l.intersects(&world)));
            let active = visible && scale > 0.0 && positive_emission(m);
            kept.insert((!active, entity.to_bits()), TranslucentWatch { entity, reference, scale, active, clip: up.clip, mesh: mesh.0.id(), transform: rows(place),
                material: material_numbers(m), images: [m.base.base_color_texture.as_ref().map(Handle::id), m.base.emissive_texture.as_ref().map(Handle::id)] });
            if kept.len() > MAX_WATCHED_BLENDS {
                if let Some((_, row)) = kept.pop_last().filter(|(_, row)| row.active) {
                    static_sources.push(row);
                }
            }
            Ok(())
        };
        if let Some(entities) = entities {
            if entities.len() > candidates { return Err(format!("more than {candidates} translucent watch candidates")); }
            for shape in entities.iter().filter_map(|entity| self.shapes.get(*entity).ok()) { inspect(shape)?; }
        } else {
            for (index, shape) in self.shapes.iter().enumerate() {
                if index >= candidates { return Err(format!("more than {candidates} translucent watch candidates")); }
                inspect(shape)?;
            }
        }
        // The first rows are polled. Extra emitting shapes still participate in the ordinary
        // scene-wide source allocation and retain their captured light between scene takes.
        Ok(kept.into_values().chain(static_sources).collect())
    }

    /// Advance a depth-first walk of loaded cell descendants. Each step follows one child or
    /// pops one finished node, even for a cell with thousands of direct children.
    pub(crate) fn discovery_page(&self, stack: &mut Vec<(Entity, usize)>, steps: usize) -> Vec<Entity> {
        let mut page = Vec::new();
        for _ in 0..steps {
            let Some((parent, index)) = stack.last_mut() else { break };
            if let Some(child) = self.children.get(*parent).ok().and_then(|kids| kids.get(*index)).copied() {
                *index += 1;
                page.push(child);
                stack.push((child, 0));
            } else {
                stack.pop();
            }
        }
        page
    }

    /// Resolve only the meshes and images used by the chosen source phases. The source pass
    /// on the worker applies the dwell weights to radiance after texture sampling and clamping.
    pub(crate) fn window_sources(&self, poses: &[(TranslucentWatch, f32)], out: &mut Observed) {
        let mut averaged = HashMap::new();
        let mut meshes = HashMap::new();
        let mut images = HashMap::new();
        let mut wanted_meshes = Vec::new();
        let mut wanted_images = Vec::new();
        let mut live_bytes = 0;
        let mesh_start = out.meshes.len();
        let image_start = out.textures.len();
        for &(row, weight) in poses {
            let mesh = *meshes.entry(row.mesh).or_insert_with(|| {
                wanted_meshes.push(row.mesh);
                let arrays = self.meshes.get(row.mesh).filter(|m| stays(m)).and_then(|m| {
                    let bytes = live_size(m)?;
                    if bytes > (2 << 20) - live_bytes { return None; }
                    let arrays = live(m)?.ok()?;
                    live_bytes += bytes;
                    Some(arrays)
                });
                out.meshes.push(arrays.map_or(MeshSeen::Lost, MeshSeen::Live));
                out.meshes.len() - 1
            });
            let [texture, glow] = row.images.map(|image| image.map(|id| *images.entry(id).or_insert_with(|| {
                wanted_images.push(id);
                out.textures.push(TextureSeen::Lost(String::new()));
                out.textures.len() - 1
            })));
            let material = out.materials.len();
            out.materials.push(Material { texture, glow, ..row.material });
            if weight != 1.0 {
                let pose = (row.entity, mesh, row.transform.map(|r| r.map(f32::to_bits)), row.material.cull as u8, row.material.double_sided);
                let first = *averaged.entry(pose).or_insert(material);
                out.source_phases.entry(first).or_default().push((material, weight));
                if first != material { continue; }
            }
            out.emissive_blends.push(Seen { reference: row.reference, mesh, material, world_from_local: row.transform, part: PartSeen::default() });
        }
        self.resolve_assets(&wanted_meshes, &mut out.meshes[mesh_start..], &wanted_images, &mut out.textures[image_start..]);
    }

    /// The shapes of one pass, with their meshes', materials' and textures' sources, into `out`.
    fn shapes(&self, scope: Scope<'_>, include_sources: bool, limits: &CaptureLimits, out: &mut Observed, census: &mut Census) -> Result<(), String> {
        let mut known = HashMap::new();
        let (mut mesh_ids, mut material_ids, mut image_ids) = (HashMap::new(), HashMap::new(), HashMap::new());
        let (mut wanted_meshes, mut wanted_images) = (Vec::new(), Vec::new());
        // Extra live arrays for translucent emission must not exhaust the ordinary capture allowance.
        let mut blend_live_bytes = 0usize;
        let mut ordinary_live = HashSet::new();
        // An interior's shapes are drawn on its place's layer slot: after a seamless door (#5771)
        // that is B or C, never A (place_layers.rs). A window is the exterior's: always slot A.
        let slot = match scope {
            Scope::Interior(_) => self.slots.as_deref().map_or(Slot::A, |s| s.current),
            Scope::Window(_) => Slot::A,
        };
        let world = RenderLayers::layer(slot.place());
        // A shape with no layers of its own is drawn on layer 0 alone (slot A's place layer).
        let unlayered = RenderLayers::default();
        for (entity, mesh, mat, at, shown, layers, (skinned, room_hidden, overlay, core, fixture)) in &self.shapes {
            census.candidates += 1;
            if census.candidates > limits.candidates {
                return Err(format!("more than {} shapes with a NIF material", limits.candidates));
            }
            let Some(m) = self.materials.get(&mat.0) else { continue };
            if skinned || overlay || core || m.extension.first_person {
                census.actors_and_effects += 1;
                continue;
            }
            // A room-culled shape is moved to another layer by the view: it is the room's all the same.
            if !(room_hidden || layers.unwrap_or(&unlayered).intersects(&world)) || !shown.get() {
                census.unseen += 1;
                continue;
            }
            let up = self.light.up(entity, &mut known, limits.parts.then_some(&self.rigs))?;
            if up.actor {
                census.actors_and_effects += 1;
                continue;
            }
            let Some(reference) = up.reference else {
                census.unseen += 1;
                continue;
            };
            // An interior's: references under no cell are made by scripts, and in. A window's: only
            // those under a loaded exterior cell (a dropped item is drawn under its cell's entity).
            let elsewhere = up.draw_only
                || match scope {
                    Scope::Interior(interior) => up.cell.is_some_and(|c| c != interior),
                    Scope::Window(w) => !up.cell.is_some_and(|c| w.cells.contains(&c)),
                };
            if elsewhere {
                census.elsewhere += 1;
                continue;
            }
            let (mut numbers, sample_only) = if let Some(numbers) = material(m) {
                (numbers, false)
            } else {
                census.see_through += 1;
                if !include_sources { continue; }
                let Some(numbers) = translucent_material(m) else { continue };
                (numbers, true)
            };
            let place = at.affine();
            if !place.is_finite() {
                match unplaced(matches!(scope, Scope::Window(_)), sample_only) {
                    Unplaced::Skip => continue,
                    Unplaced::LeftOut => {
                        census.unplaced += 1;
                        continue;
                    }
                    Unplaced::Refuse => return Err(format!("reference {reference:#010x}: a transform that is no number")),
                }
            }
            // A window's box and clutter, before anything of the shape is kept: its mesh's own box
            // (kept once it is gone to the GPU), else the entity's.
            if let Scope::Window(w) = scope {
                match w.judge(self.shape_box(entity, mesh), place) {
                    Judged::In => {}
                    Judged::Small if sample_only => {}
                    Judged::Out => {
                        census.outside += 1;
                        continue;
                    }
                    Judged::Small => {
                        census.clutter += 1;
                        continue;
                    }
                }
            }
            let mesh_id = mesh.0.id();
            let new_mesh = !mesh_ids.contains_key(&mesh_id);
            let held = self.meshes.get(&mesh.0).filter(|m| stays(m));
            let mut copied = None;
            if let Some(held) = held {
                if sample_only && new_mesh {
                    let Some(bytes) = live_size(held) else { continue };
                    if blend_live_bytes.saturating_add(bytes) > 2 << 20 {
                        continue;
                    }
                    let Some(Ok(arrays)) = live(held) else { continue };
                    blend_live_bytes += bytes;
                    copied = Some(arrays);
                } else if !sample_only && ordinary_live.insert(mesh_id) {
                    if let Some(bytes) = live_size(held) {
                        census.live_bytes += bytes;
                        if census.live_bytes > limits.live_bytes {
                            return Err(format!("more than {} bytes of arrays still on the CPU", limits.live_bytes));
                        }
                        // A previously sampled blend may already have copied these arrays. The
                        // first solid use still pays its own budget, irrespective of query order.
                        if new_mesh {
                            copied = Some(live(held).expect("it has positions").map_err(|e| format!("reference {reference:#010x}: {e}"))?);
                        }
                    }
                }
            }
            let next = out.meshes.len();
            let mesh_at = *mesh_ids.entry(mesh_id).or_insert_with(|| {
                out.meshes.push(MeshSeen::Lost);
                wanted_meshes.push(mesh_id);
                next
            });
            if let Some(arrays) = copied {
                out.meshes[mesh_at] = MeshSeen::Live(arrays);
            }
            let next = out.materials.len();
            let material_at = *material_ids.entry(mat.0.id()).or_insert_with(|| {
                let mut image_index = |image: &Handle<Image>| {
                    *image_ids.entry(image.id()).or_insert_with(|| {
                        let index = out.textures.len();
                        out.textures.push(TextureSeen::Lost(String::new()));
                        wanted_images.push(image.id());
                        index
                    })
                };
                numbers.texture = m.base.base_color_texture.as_ref().map(&mut image_index);
                numbers.glow = m.base.emissive_texture.as_ref().map(image_index);
                out.materials.push(numbers);
                next
            });
            if sample_only {
                out.emissive_blends.push(Seen { reference, mesh: mesh_at, material: material_at, world_from_local: rows(place), part: PartSeen::default() });
                continue;
            }
            // What may move it (the RT effects' parts; nothing of the bounce light's scene): a rig above
            // it, else physics (one dynamic body: placed clutter, a dropped item); an item by its
            // record is told on the worker.
            let part = if limits.parts {
                let physics = self.phys.as_deref().is_some_and(|p| p.placed_dynamic.contains_key(&reference) || p.created.get(&reference).is_some_and(|c| c.dynamic));
                PartSeen { entity, reference, fixture, moves: super::assemble::moves_of(up.moves, physics, reference), door: false }
            } else {
                PartSeen { entity, reference, fixture, ..PartSeen::default() }
            };
            out.instances.push(Seen { reference, mesh: mesh_at, material: material_at, world_from_local: rows(place), part });
        }
        census.taken = out.instances.len();

        self.resolve_assets(&wanted_meshes, &mut out.meshes, &wanted_images, &mut out.textures);
        Ok(())
    }

    fn resolve_assets(&self, wanted_meshes: &[AssetId<Mesh>], meshes: &mut [MeshSeen], wanted_images: &[AssetId<Image>], textures: &mut [TextureSeen]) {
        // Where the meshes and textures came from: one pass over each cache.
        let wanted: HashSet<AssetId<Mesh>> = wanted_meshes.iter().copied().collect();
        let sources = self.models.sources(&wanted);
        for (i, id) in wanted_meshes.iter().enumerate() {
            if !matches!(meshes[i], MeshSeen::Lost) {
                continue;
            }
            if let (Some(Some(source)), Some(drawn)) = (sources.get(id), self.meshes.get(*id).filter(|m| !stays(m))) {
                meshes[i] = MeshSeen::Block { source: source.clone(), drawn: drawn.final_aabb };
            }
        }
        let wanted: HashSet<AssetId<Image>> = wanted_images.iter().copied().collect();
        let sources = self.textures.sources(&wanted);
        for (i, id) in wanted_images.iter().enumerate() {
            textures[i] = match (sources.get(id), self.images.get(*id)) {
                (Some(Some(source)), Some(image)) => match Drawn::of(image) {
                    Ok(drawn) => TextureSeen::File(source.clone(), drawn),
                    Err(why) => TextureSeen::Lost(format!("{}: {why:?}", source.path)),
                },
                (Some(None), _) => TextureSeen::Lost("a cube map, or two files".into()),
                _ => TextureSeen::Lost("not in the texture caches".into()),
            };
        }
    }
}

#[cfg(test)]
mod material_tests {
    use super::*;

    #[test]
    fn only_authored_source_over_emission_is_sampled() {
        let mut drawn = NifMaterial { base: StandardMaterial::default(), extension: default() };
        drawn.base.alpha_mode = AlphaMode::Blend;
        drawn.base.unlit = true;
        assert!(translucent_material(&drawn).is_none(), "unlit by itself is not authored emission");
        drawn.base.emissive = LinearRgba::rgb(0.25, 2.0, 0.75);
        assert!(material(&drawn).is_none(), "translucent light stays out of shadow geometry");
        assert_eq!(translucent_material(&drawn).unwrap().emission, [0.25, 2.0, 0.75]);
        drawn.extension.decal = true;
        assert!(translucent_material(&drawn).is_none());
        drawn.extension.decal = false;
        for mode in [AlphaMode::Add, AlphaMode::Multiply, AlphaMode::Mask(0.5)] {
            drawn.base.alpha_mode = mode;
            assert!(translucent_material(&drawn).is_none());
        }
    }

    #[test]
    fn current_linear_emission_and_solid_shapes() {
        let mut drawn = NifMaterial { base: StandardMaterial::default(), extension: default() };
        assert!(!material(&drawn).unwrap().emits());
        drawn.base.unlit = true;
        assert!(material(&drawn).unwrap().emits());
        drawn.base.unlit = false;
        drawn.base.emissive = LinearRgba::rgb(0.25, 2.0, 0.75);
        assert_eq!(material(&drawn).unwrap().emission, [0.25, 2.0, 0.75]);
        for mode in [AlphaMode::Add, AlphaMode::Blend, AlphaMode::Multiply] {
            drawn.base.alpha_mode = mode;
            assert!(material(&drawn).is_none());
        }
        drawn.base.alpha_mode = AlphaMode::Mask(0.5);
        assert!(material(&drawn).unwrap().emits());
        drawn.extension.refract = true;
        assert!(material(&drawn).is_none());
    }
}
