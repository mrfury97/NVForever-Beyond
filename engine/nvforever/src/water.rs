//! Water surfaces: one plane per "has water" cell (world.rs) drawn with a material built
//! from the water type's WATR record (fnv_world::sky::water). Which record fields mean
//! what is documented (xEdit names); how the engine combines them is a hypothesis
//! (docs/spec-notes/world.md §6), checked against in-game screenshots:
//!
//! - Seen from above, the water body takes its colour by how far below the surface the
//!   opaque surface behind it lies (from the camera's depth prepass; the above fog's
//!   near and far planes are depths below the surface [documented: GECK wiki
//!   WaterType]), shallow to deep colour from the near to the far depth (-80 / 850 for
//!   Lake Mead's NVCleanWater), and its opacity by the length of the view ray inside the
//!   water over the same ramp, opaque beyond the far plane. Placed water (PWAT) only
//!   reaches the above fog's amount (the deep plane's transparency [documented: same
//!   page]); cell and distant water are not capped, as the cap left the lake bed showing
//!   far out in Lake Mead (NVCleanWater, amount 0.75) [design, until a far-out Lake Mead
//!   comparison is made]. So the bed shows at the waterline and fades out as it drops,
//!   and a pool shallower than the far depth keeps its shallow colour, opaque at a
//!   grazing look (the Ultra-Luxe fountain, #1787; before that the colour too followed
//!   the ray, which made small pools the deep colour). Compared with the original:
//!   fogging by the distance from the camera turned the water opaque right at the shore
//!   when seen from a few metres up; the opacity by the depth alone showed the
//!   fountain's floor (world.md §6).
//! - Reflective types reflect the world (reflection.rs: a mirrored camera's image of
//!   the scene above the water nearest the camera; the weather's sky gradient for water
//!   at other heights), others their reflection colour, weighted by
//!   `reflectivity × mix(1, Schlick fresnel, fresnel amount)`; the sun adds a highlight
//!   with the type's shininess as exponent.
//! - The noise texture holds three height layers, one per channel (R, G, B: fine to
//!   coarse) [observed: uncorrelated, tileable channels in WastelandWaterPotomac.dds];
//!   layer i scrolls with its wind direction and speed and is scaled by its amplitude.
//!
//! - Refraction: the water is drawn after the opaque pass with a copy of it (Bevy's view
//!   transmission texture) and composites itself over that copy, sampled with an offset
//!   along the wave normal's screen-space tilt, growing over the first 200 units of
//!   water [tuned by eye]; where the offset sample lands on something in front of the
//!   water, the unshifted one is used.
//! - Under water, the camera's fog becomes the water's (underwater.rs).
//!
//! - Ripples from rain and from things moving through the water (ripples.rs) add to
//!   the wave normal.
//!
//! - Shore fade: seen from above, the whole surface (reflection included) fades in over
//!   the type's depth falloff, from its start to its end in units of water the view ray
//!   crosses (`fnv_world::sky::Water::edge_falloff`), so the reflecting surface meets
//!   the land without a seam ("used for edges of the water, to blend it smoothly with
//!   the land" [documented: GECK wiki WaterType]; the units are a hypothesis).
//!
//! - A script's RemapWaterType (Fallout 3's; `fnv_game::Game::water_type`) draws one
//!   water type as another: [`WaterRemaps`] holds the game's remaps and
//!   [`water_material`] builds the remapped type's material. Water already drawn keeps
//!   its material until its cell is drawn again [design].
//!
//! - Placed water (PWAT) is drawn with its own water type; one whose PWAT does not set
//!   "Reflects" (bit 0) reflects nothing, only its water body shows
//!   (`fnv_world::sky::placeable_water_reflects`; the Ultra-Luxe fountain, #1780).
//!
//! Not done: the ANAM opacity (the GECK wiki names it without a meaning), distortion,
//! light radius and brightness.

use crate::lod::LodState;
use crate::reflection::{Reflection, WATER_LAYER};
use crate::river_flow::{surface_flow, FlowDirection};
use crate::ripples::Ripples;
use crate::sky::SkyState;
use crate::world::{Streamer, WorldData, WorldRoot};
use bevy::asset::{embedded_asset, load_internal_asset, uuid_handle};
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, BufferUsages, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{Shader, ShaderRef};
use bevy::tasks::{futures::check_ready, AsyncComputeTaskPool, Task};
use fnv_world::land::{load_land, LandParts, SIDE};
use fnv_world::sky::{srgb_to_linear, ColorType, Water};
use fnv_world::CELL_SIZE;
use nvf_assets::model::ModelCtx;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// Height of the noise texture's full range in game units: the record's "noise normals
/// scale" [hypothesis] times this factor [tuned by eye against in-game screenshots].
const WAVE_HEIGHT_FACTOR: f32 = 2.0;

/// Live overlay tuning multipliers for Water sky reflection & caustics (`water.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct WaterTuning {
    pub caustic_strength: f32,
    pub sky_reflect_scale: f32,
}

impl Default for WaterTuning {
    fn default() -> Self {
        Self {
            caustic_strength: 1.0,
            sky_reflect_scale: 1.0,
        }
    }
}

pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        const CAUSTICS: Handle<Shader> = uuid_handle!("dcc81bbe-64d4-40df-a75d-ce8d410c5e16");
        load_internal_asset!(app, CAUSTICS, "caustics.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/caustics.wesl"));
        embedded_asset!(app, "water.wesl");
        app.init_resource::<WaterTuning>()
            .add_plugins(MaterialPlugin::<WaterMaterial>::default())
            .init_resource::<WaterCache>()
            .init_resource::<DistantWater>()
            .init_resource::<WaterRemaps>()
            .add_plugins(crate::underwater::UnderwaterFogPlugin)
            .add_systems(PostUpdate, update_shot_rings.run_if(resource_exists::<nvf_play::combat::ShotVisuals>));
        add_update_systems(app);
    }
}

pub(crate) fn add_update_systems(app: &mut App) {
    app.add_systems(
        Update,
        (
            sync_remaps.before(crate::world::stream),
            // After streaming and distant water so newly created materials get the
            // current sky, sun, and water-effects params on their first frame.
            update_water_sky.after(crate::sky::update_sky).after(crate::world::stream).after(distant_water),
            // After the LOD chose its chunks this frame (the water covers them).
            distant_water.after(crate::world::stream).after(crate::lod::update_lod),
        ),
    );
}

#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct WaterParams {
    pub shallow: Vec4,
    pub deep: Vec4,
    pub reflection: Vec4,
    pub sky_upper: Vec4,
    pub sky_horizon: Vec4,
    pub above_fog: Vec4,
    pub under_fog: Vec4,
    pub surface: Vec4,
    pub layers: [Vec4; 3],
    /// Bevy y of the plane the reflection texture shows, and 1 when it is in use.
    pub reflection_plane: Vec4,
    /// Ripple grid: game x, y of its corner, units per cell, height scale (0: none).
    pub ripple: Vec4,
    /// Shore fade: the depth falloff's start and end in units of water crossed, and 1
    /// when the type has one (`fnv_world::sky::Water::edge_falloff`).
    pub edge: Vec4,
    /// Visibility probe: Bevy y of the plane, whether to count it, and the two 16-bit
    /// halves of the probe generation (`crate::reflection`, #1060).
    pub seen_plane: Vec4,
    /// Direction toward the outdoor sun (Bevy axes) and daylight strength.
    pub water_sun: Vec4,
    /// Where the reflection texture holds a point: the clip-from-world matrix the mirror
    /// camera was placed by (the main camera's, without temporal jitter), used for the
    /// lookup in place of the drawing camera's own while `reflection_plane.w` is 1
    /// (`crate::reflection::reflection_lookup`, #5071). Identity while unused.
    pub reflection_clip_from_world: Mat4,
    shot_rings: [ShotRingUniform; MAX_SHOT_RINGS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct ShotRingUniform {
    /// Game x/y, surface height, and wrapped shader start time plus one. Empty slots are zero.
    point_time: Vec4,
    /// Unit projectile direction projected onto the surface, or the axis of a blast's fallout.
    travel: Vec2,
    receiver: u32,
    /// 0 for a bullet, 1 for a heavy projectile crossing, 2 for a blast.
    kind: u32,
    /// Horizontal spread and vertical strength of a blast, relative to the authored column.
    blast_scale: Vec2,
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct WaterMaterial {
    #[uniform(0)]
    pub params: WaterParams,
    /// Original WATR layers and their CPU-baked river counterparts.
    pub wind_layers: [Vec4; 3],
    pub current_layers: [Vec4; 3],
    #[texture(1)]
    #[sampler(2)]
    pub noise: Option<Handle<Image>>,
    #[texture(3)]
    #[sampler(4)]
    pub reflection: Option<Handle<Image>>,
    /// R32Float ripple heights (not filterable: the shader interpolates).
    #[texture(5, sample_type = "float", filterable = false)]
    pub ripples: Option<Handle<Image>>,
    /// Shared visibility packet: an atomic fragment count followed by the probe
    /// generation, source frame and source time written by `crate::reflection`.
    /// It requires storage buffers in the fragment stage (not available in WebGL2).
    /// Omitted from the GPU bind group on Android so water keeps hardware TBDR Early-Z
    /// with zero fragment writable storage buffers (#7983).
    #[cfg_attr(not(target_os = "android"), storage(6, visibility(fragment)))]
    pub seen: Handle<ShaderBuffer>,
}

impl Material for WaterMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://nvforever/water.wesl".into()
    }

    // Opaque, drawn after the opaque pass with a copy of it (the view transmission
    // texture), which the shader refracts and composites the water over.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Opaque
    }

    fn reads_view_transmission_texture(&self) -> bool {
        true
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Visible from below as well.
        descriptor.primitive.cull_mode = None;
        // Not in the depth prepass: the ambient occlusion's texels under the water are the
        // bed's (and within the lighting's distance tolerance of shallow water), so it does
        // not read them (ssao_lighting.rs).
        nvf_assets::ambient_occlusion_opt_out(descriptor);
        nvf_assets::bend_shadows_opt_out(descriptor);
        if water_seen_buffer_enabled() {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(WATER_SEEN_BUFFER_DEF.into());
            }
        }
        // The Physical lighting row's sum is not the display-value one the lamps' share of
        // the bed seen through the water is estimated in (water.wesl `lamps_through_water`).
        if nvf_assets::authored::physical_pbr() {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(WATER_PHYSICAL_DEF.into());
            }
        }
        Ok(())
    }
}

/// Whether `WaterMaterial` binds and increments the fragment `water_seen` GPU visibility
/// counter SSBO (`NVF_WATER_SEEN_BUFFER`). Disabled on Android so water preserves hardware
/// TBDR Early-Z and executes without `OpKill` (#7983).
pub(crate) const fn water_seen_buffer_enabled() -> bool {
    !cfg!(target_os = "android")
}

/// Enables the fragment read-write `water_seen` visibility counter SSBO and software
/// depth-prepass early-discard path on Desktop. Disabled on Android so water preserves
/// hardware TBDR Early-Z and executes without `OpKill` (#7983).
pub const WATER_SEEN_BUFFER_DEF: &str = "NVF_WATER_SEEN_BUFFER";

/// The water fragment's def under the Physical lighting row: the lamps above the surface
/// keep their light on the bed seen through it (water.wesl `lamps_through_water`).
pub const WATER_PHYSICAL_DEF: &str = "NVF_WATER_PHYSICAL";

/// The water's shallow tint on what is seen through it: the length of path over which it
/// comes in, and the share of brightness it keeps at most [design, by eye] (water.wesl
/// `SHALLOW_TINT_LENGTH`, `SHALLOW_TINT_FLOOR`).
#[cfg_attr(not(test), allow(dead_code))]
pub const SHALLOW_TINT_LENGTH: f32 = 90.0;
#[cfg_attr(not(test), allow(dead_code))]
pub const SHALLOW_TINT_FLOOR: f32 = 0.62;

/// Water SSR fade & fog-deficit constants (`water.wesl` `SSR_*`, #8590 slice 2) [design].
#[cfg_attr(not(test), allow(dead_code))]
pub const SSR_EDGE_FADE: f32 = 0.1;
#[cfg_attr(not(test), allow(dead_code))]
pub const SSR_BACK_FADE_START: f32 = 0.35;
#[cfg_attr(not(test), allow(dead_code))]
pub const SSR_BACK_FADE_END: f32 = 0.85;
#[cfg_attr(not(test), allow(dead_code))]
pub const SSR_FOG_DEFICIT_EPS: f32 = 1.0;

/// The part under the surface (at `surface_y`) of a lamp's straight path down to a
/// receiver, Bevy space (y up); 0 for a receiver not under the surface or a lamp not above
/// it (CPU mirror of water.wesl `lamp_path_in_water`, #4829).
#[cfg_attr(not(test), allow(dead_code))]
pub fn lamp_path_in_water(receiver: Vec3, surface_y: f32, lamp: Vec3) -> f32 {
    let depth = surface_y - receiver.y;
    let to_lamp = lamp - receiver;
    if depth <= 0.0 || to_lamp.y <= depth {
        return 0.0;
    }
    depth * to_lamp.length() / to_lamp.y
}

/// The water a lamp's light crosses (#4829): `fog` the above fog's near, far and amount,
/// `cell` whether it is cell water (its opacity ramp gathers, and it tints), `placed`
/// whether placed water (opacity capped at the amount), `hue` the shallow colour over its
/// largest channel.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
pub struct LampWater {
    pub near: f32,
    pub far: f32,
    pub amount: f32,
    pub cell: bool,
    pub placed: bool,
    pub hue: Vec3,
}

/// What the water lets through over `length` of path to a receiver `depth` under the
/// surface: the opacity the view ray takes over the same length, and for cell water the
/// shallow tint (CPU mirror of water.wesl `water_transmission`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn lamp_transmission(w: &LampWater, length: f32, depth: f32) -> Vec3 {
    let ray01 = ((length - w.near) / (w.far - w.near).max(1.0)).clamp(0.0, 1.0);
    let mut opacity = ray01;
    let mut tint = Vec3::ONE;
    if w.cell && w.far > w.near.max(0.0) {
        let x = ((depth - w.near.max(0.0)) / (w.far - w.near.max(0.0))).clamp(0.0, 1.0);
        let column = x * x * (3.0 - 2.0 * x);
        opacity += (1.0 - ray01) * ray01 * column;
        opacity = 1.0 - (1.0 - opacity) * (1.0 - ray01);
        tint = (w.hue * SHALLOW_TINT_FLOOR).lerp(Vec3::ONE, (-length.max(0.0) / SHALLOW_TINT_LENGTH).exp());
    }
    if w.placed {
        opacity *= w.amount.clamp(0.0, 1.0);
    }
    (1.0 - opacity) * tint
}

/// The factor on the light of a receiver seen through the water (#4829): `sum` the
/// display-value lighting sum there (ambient, suns and lamps), `lost` what the lamps above
/// the surface lose in the water on the way down. The display value goes by
/// `(sum - lost) / sum`; the copy's light by that to the 2.2 (CPU mirror of the end of
/// water.wesl `lamps_through_water`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn lamps_kept(sum: Vec3, lost: Vec3) -> Vec3 {
    if lost.cmple(Vec3::ZERO).all() {
        return Vec3::ONE;
    }
    ((sum - lost) / sum.max(Vec3::splat(1e-4))).clamp(Vec3::ZERO, Vec3::ONE).powf(2.2)
}

/// One material per water type FormID, whether it reflects (placed water whose PWAT
/// does not: [`water_material`]) and whether it is placed water (its opacity capped at
/// the above fog's amount), and the shared cell-sized plane.
#[derive(Resource, Default)]
pub struct WaterCache {
    materials: HashMap<(u32, bool, bool, FlowDirection), Handle<WaterMaterial>>,
    plane: Option<Handle<Mesh>>,
    /// The water-pixel counter ([`WaterMaterial::seen`]), made with the first material.
    seen: Option<Handle<ShaderBuffer>>,
}

// Keep the newest crossings under automatic fire. The shader stops at the first empty slot.
const MAX_SHOT_RINGS: usize = 8;
const SHOT_RING_LIFETIME: f64 = 1.2;
const BLAST_RING_LIFETIME: f64 = 3.4;
const BLAST_RING: u32 = 2;

/// Horizontal spread and strength of the surface wave [design].
/// A deeper blast spreads and weakens as it reaches the surface. An airburst
/// loses coupling as its height above the water grows.
fn blast_surface_scale(blast: nvf_play::combat::SurfaceBlast) -> Vec2 {
    // A conventional frag's 900-unit EXPL radius and a missile's 1000 both
    // stay in the scaling range (docs/spec-notes/explosion-effects.md).
    let size = (blast.radius.max(0.0) / 600.0).sqrt().clamp(0.55, 1.8);
    let depth = (blast.depth / blast.reach.max(1.0)).clamp(-1.0, 1.0);
    let width = size * (1.0 + 0.15 * depth.max(0.0));
    let height = size * (1.0 - 0.56 * depth.max(0.0) - 0.75 * (-depth).max(0.0));
    Vec2::new(width, height)
}

#[derive(Default)]
struct ShotRings {
    // Ordered by birth; the first value is its expiry on the unwrapped clock.
    live: VecDeque<(f64, ShotRingUniform)>,
    space: Option<(u32, Option<u32>)>,
}

impl ShotRings {
    fn push(&mut self, entry: nvf_play::combat::ShotWaterEntry, now: f64, shader_time: f32) {
        use nvf_play::combat::WaterImpact;
        let (kind, lifetime, travel, blast_scale) = match entry.kind {
            WaterImpact::Blast(blast) => {
                let axis = Vec2::from_angle((entry.point[0] * 0.013 + entry.point[1] * 0.027 + shader_time).rem_euclid(std::f32::consts::TAU));
                (BLAST_RING, BLAST_RING_LIFETIME, axis, blast_surface_scale(blast))
            }
            WaterImpact::HeavyEntry => (1, SHOT_RING_LIFETIME, Vec3::from_array(entry.direction).truncate(), Vec2::ZERO),
            WaterImpact::Bullet => (0, SHOT_RING_LIFETIME, Vec3::from_array(entry.direction).truncate(), Vec2::ZERO),
        };
        if self.live.len() == MAX_SHOT_RINGS {
            // A burst of pistol fire must not cut off a grenade's receding wave.
            if let Some(index) = self.live.iter().position(|(_, ring)| ring.kind != BLAST_RING) {
                self.live.remove(index);
            } else if kind == BLAST_RING {
                self.live.pop_front();
            } else {
                return;
            }
        }
        self.live.push_back((now + lifetime, ShotRingUniform {
            point_time: Vec3::from_array(entry.point).extend(shader_time + 1.0),
            travel,
            receiver: entry.receiver,
            kind,
            blast_scale,
        }));
    }

    fn expire(&mut self, now: f64) {
        self.live.retain(|(expires, _)| *expires > now);
    }
}

/// Combat places each crossing at the waterline when the shot reaches it. The material
/// only needs its start time: expanding the ring costs no per-frame asset changes.
#[allow(clippy::too_many_arguments)]
fn update_shot_rings(
    time: Res<Time>,
    graphics: Res<crate::graphics::Graphics>,
    world: Res<WorldData>,
    streamer: Res<Streamer>,
    mut shots: ResMut<nvf_play::combat::ShotVisuals>,
    mut rings: Local<ShotRings>,
    cache: Res<WaterCache>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    if rings.live.is_empty() && shots.water_entries.is_empty() {
        return;
    }
    let space = (world.world, streamer.interior);
    if !graphics.water_effects || rings.space != Some(space) {
        rings.live.clear();
        rings.space = Some(space);
    }
    let now = time.elapsed_secs_f64();
    rings.expire(now);
    if !shots.water_entries.is_empty() {
        for entry in shots.water_entries.drain(..) {
            if graphics.water_effects {
                rings.push(entry, now, time.elapsed_secs_wrapped());
                let point = entry.point;
                let name = match entry.kind {
                    nvf_play::combat::WaterImpact::Bullet => "shot ring",
                    nvf_play::combat::WaterImpact::HeavyEntry => "heavy entry ring",
                    nvf_play::combat::WaterImpact::Blast(_) => "blast wave",
                };
                debug!("water: {name} at ({:.0}, {:.0}, {:.0})", point[0], point[1], point[2]);
            }
        }
    }
    let mut packed = [ShotRingUniform::default(); MAX_SHOT_RINGS];
    for (slot, (_, entry)) in packed.iter_mut().zip(&rings.live) {
        *slot = *entry;
    }
    // This also seeds materials streamed in while a ring is still travelling.
    for h in cache.materials.values() {
        if materials.get(h).is_some_and(|m| m.params.shot_rings != packed) {
            if let Some(mut m) = materials.get_mut(h) {
                m.params.shot_rings = packed;
            }
        }
    }
}

impl WaterCache {
    /// Water materials made (the stress census).
    pub fn len(&self) -> usize {
        self.materials.len()
    }

    /// Tell every water material which plane the reflection texture shows, and the
    /// matrix its lookup takes ([`WaterParams::reflection_clip_from_world`]).
    pub fn set_reflection_plane(&self, materials: &mut Assets<WaterMaterial>, plane: Vec4, clip_from_world: Mat4) {
        for h in self.materials.values() {
            if materials.get(h).is_some_and(|m| m.params.reflection_plane != plane || m.params.reflection_clip_from_world != clip_from_world) {
                if let Some(mut m) = materials.get_mut(h) {
                    m.params.reflection_plane = plane;
                    m.params.reflection_clip_from_world = clip_from_world;
                }
            }
        }
    }

    /// Tell every water material which water's drawn pixels to count ([`WaterParams::seen_plane`]).
    pub fn set_seen_plane(&self, materials: &mut Assets<WaterMaterial>, plane: Vec4) {
        for h in self.materials.values() {
            if materials.get(h).is_some_and(|m| m.params.seen_plane != plane) {
                if let Some(mut m) = materials.get_mut(h) {
                    m.params.seen_plane = plane;
                }
            }
        }
    }

    /// The water-pixel counter, once a water material exists.
    pub fn seen_counter(&self) -> Option<&Handle<ShaderBuffer>> {
        self.seen.as_ref()
    }

    /// Mark every water material changed, so that the renderer prepares its bind group
    /// again. Needed after an image a material samples was made anew (the reflection
    /// image at a new window size): the bind groups are not bindless and keep the old
    /// texture until the material itself changes (the ripples.rs module notes saw the
    /// same with the ripple image).
    pub fn rebind(&self, materials: &mut Assets<WaterMaterial>) {
        for h in self.materials.values() {
            if let Some(m) = materials.get_mut(h) {
                // `get_mut` alone queues no change; taking the asset does.
                m.into_inner();
            }
        }
    }

    /// A cache holding `material` alone, for tests outside this module.
    #[cfg(test)]
    pub(crate) fn holding(material: Handle<WaterMaterial>) -> Self {
        let key = (0, true, false, FlowDirection::STILL);
        Self { materials: HashMap::from([(key, material)]), ..Default::default() }
    }

    /// Tell every water material where the ripple grid lies.
    pub fn set_ripples(&self, materials: &mut Assets<WaterMaterial>, ripple: Vec4) {
        for h in self.materials.values() {
            if materials.get(h).is_some_and(|m| m.params.ripple != ripple) {
                if let Some(mut m) = materials.get_mut(h) {
                    m.params.ripple = ripple;
                }
            }
        }
    }
}

/// The game's RemapWaterType remaps (old water type → new), copied each frame they change.
#[derive(Resource, Default, PartialEq)]
pub struct WaterRemaps(HashMap<u32, u32>);

impl WaterRemaps {
    pub fn resolve(&self, wid: u32) -> u32 {
        self.0.get(&wid).copied().unwrap_or(wid)
    }
}

fn sync_remaps(script: Option<Res<nvf_play::script::ScriptState>>, mut remaps: ResMut<WaterRemaps>) {
    let Some(g) = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else { return };
    let now = WaterRemaps(g.forms.water_remaps.iter().map(|(a, b)| (a.0, b.0)).collect());
    if *remaps != now {
        info!("water: {} water type(s) remapped (RemapWaterType)", now.0.len());
        *remaps = now;
    }
}

/// Water materials and the plane mesh, for spawning water.
#[derive(SystemParam)]
pub struct WaterCtx<'w> {
    remaps: Option<Res<'w, WaterRemaps>>,
    materials: ResMut<'w, Assets<WaterMaterial>>,
    cache: ResMut<'w, WaterCache>,
    reflection: Option<Res<'w, Reflection>>,
    ripples: Option<Res<'w, Ripples>>,
    pub buffers: ResMut<'w, Assets<ShaderBuffer>>,
}

impl WaterCtx<'_> {
    /// A cell-sized plane (game space, normal +z) centred on the origin.
    pub fn plane(&mut self, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        self.cache
            .plane
            .get_or_insert_with(|| meshes.add(Mesh::from(Plane3d::new(Vec3::Z, Vec2::splat(CELL_SIZE / 2.0)))))
            .clone()
    }
}

/// The material for water type `wid` (built on first use). `reflects` false (a placed
/// water whose PWAT does not set "Reflects", `fnv_world::sky::placeable_water_reflects`)
/// draws the type without any reflection: no world, sky or reflection colour and no sun
/// highlight, only the water body [hypothesis, world.md §6 "Placed water"]. `placed`
/// (placed water, PWAT) caps the body's opacity seen from above at the above fog's
/// amount (`above_fog.w` = 1); cell and distant water stay opaque beyond the far plane,
/// as the cap left the lake bed showing far out in Lake Mead [design, until a far-out
/// Lake Mead comparison is made, world.md §6].
pub fn water_material(world: &WorldData, wid: u32, reflects: bool, placed: bool, exterior_position: Option<Vec3>, models: &mut ModelCtx, water: &mut WaterCtx) -> Option<Handle<WaterMaterial>> {
    let wid = water.remaps.as_ref().map_or(wid, |r| r.resolve(wid));
    // A worldspace missing from the index (not expected) flows as one without a name.
    let direction = exterior_position.map_or(FlowDirection::STILL, |pos| {
        surface_flow(world.index.worldspaces.get(&world.world).and_then(|ws| ws.edid.as_deref()), pos.truncate(), pos.z)
    });
    let key = (wid, reflects, placed, direction);
    if let Some(m) = water.cache.materials.get(&key) {
        return Some(m.clone());
    }
    let w = fnv_world::sky::water(world.lo, world.schema, wid)?;
    // Linear: the channels are heights, not colours.
    let noise = w.noise_texture.as_deref().and_then(|t| {
        let a = &mut *models;
        a.textures.get(t, false, &a.data, &mut a.images, a.formats.as_deref())
    });
    let reflection = water.reflection.as_ref().map(|r| r.image.clone());
    let ripples = water.ripples.as_ref().map(|r| r.image.clone());
    let buffers = &mut water.buffers;
    let seen = water
        .cache
        .seen
        .get_or_insert_with(|| {
            let mut b = ShaderBuffer::from(vec![0u32; 4]);
            b.buffer_usage |= BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
            buffers.add(b)
        })
        .clone();
    let mut params = water_params(&w);
    if !reflects {
        params.surface.x = 0.0;
    }
    if placed {
        params.above_fog.w = 1.0;
    }
    let wind_layers = params.layers;
    let current_layers = current_layers(wind_layers, direction.velocity());
    let m = water.materials.add(WaterMaterial { params, wind_layers, current_layers, noise, reflection, ripples, seen });
    water.cache.materials.insert(key, m.clone());
    Some(m)
}

/// Distant water cells are merged into `4×4`-cell (`16,384 × 16,384` u) region meshes
/// grouped by `(chunk_xy, water_material, height)` so large water bodies (Lake Mead,
/// Colorado River) collapse from hundreds of individual ECS entities to ~40–60 chunks
/// while single-cell chunks continue reusing the shared `WaterCache::plane` mesh.
const DISTANT_WATER_CHUNK: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct DistantWaterChunkKey {
    rx: i32,
    ry: i32,
    mat: AssetId<WaterMaterial>,
    height_bits: u32,
}

impl DistantWaterChunkKey {
    fn of(c: (i32, i32), mat: AssetId<WaterMaterial>, height: f32) -> Self {
        let canonical_h = if height == 0.0 { 0.0 } else { height };
        Self {
            rx: c.0.div_euclid(DISTANT_WATER_CHUNK),
            ry: c.1.div_euclid(DISTANT_WATER_CHUNK),
            mat,
            height_bits: canonical_h.to_bits(),
        }
    }
}

struct DistantWaterChunk {
    material: Handle<WaterMaterial>,
    height: f32,
    cells: BTreeSet<(i32, i32)>,
    entity: Option<Entity>,
    /// Owned merged mesh when `cells.len() > 1`; `None` for singletons reusing `WaterCache::plane`.
    merged_mesh: Option<Handle<Mesh>>,
}

/// Water planes beyond the loaded cells, over the cells of the distant terrain chunks
/// chosen now ([`LodState::chosen_chunks`]), so the water ends where the terrain does:
/// one per cell whose water surface lies above the lowest point of its landscape (or that
/// has no landscape). Not for a cell or worldspace flagged No LOD Water. Without them a
/// lake ends at the loaded cells and its LOD bed shows.
#[derive(Resource, Default)]
pub struct DistantWater {
    /// Per cell: its visible water surface (height, water type), or `None`, as a loaded
    /// cell draws it ([`DistantWater::near_surface`], No LOD Water included);
    /// [`DistantWater::surface`] is the distant-water rule on top of it.
    surfaces: HashMap<(i32, i32), Option<(f32, u32)>>,
    /// Per cell with a visible surface: the part of it where the water stands above the
    /// land, `[x0, y0, x1, y1]` in game units ([`DistantWater::wet_area`]).
    wet: HashMap<(i32, i32), [f32; 4]>,
    /// Per active distant-water cell: the Entity rendering that cell (either a singleton
    /// plane entity or its `4×4` chunk's merged entity).
    planes: HashMap<(i32, i32), Entity>,
    /// Per active distant-water cell: the chunk group owning it.
    cell_keys: HashMap<(i32, i32), DistantWaterChunkKey>,
    /// Active `4×4`-cell distant water chunk groups.
    chunks: HashMap<DistantWaterChunkKey, DistantWaterChunk>,
    /// Chunk keys whose cell membership changed this frame and need spawn/rebuild.
    dirty_chunks: HashSet<DistantWaterChunkKey>,
    /// The worldspace's cells that can have distant water ([`water_candidates`]), found
    /// once per worldspace (its FormID).
    candidates: Option<(u32, BTreeSet<(i32, i32)>)>,
    /// The candidates under the chosen terrain chunks, loaded or not.
    want: Vec<(i32, i32)>,
    /// Fast membership mirror of `want` for validating async surface read completions.
    want_set: HashSet<(i32, i32)>,
    /// Worldspace, LOD choice ([`LodState::choice`]) and whether distant water is on, that
    /// `want` was found for.
    want_for: Option<WantKey>,
    /// `want_for` the planes were placed for.
    built_for: Option<WantKey>,
    /// Cells of `want` skipped by the read budget ([`SURFACE_READS_PER_FRAME`]), in `want`'s
    /// order: popped in O(reads_a_frame) while neither the choice nor the loaded cells change
    /// (#3879, #5248).
    unread: VecDeque<(i32, i32)>,
    /// Background `load_land` batches queued on `AsyncComputeTaskPool` (#5248).
    pending_reads: Vec<Task<SurfaceReadBatch>>,
    /// Cells currently being read by a task in `pending_reads`.
    in_flight: HashSet<(i32, i32)>,
    /// Cells whose async `load_land` finished and still need a distant-plane pass.
    ready: Vec<(i32, i32)>,
    /// When true, bypass `AsyncComputeTaskPool` and perform budgeted synchronous reads
    /// (for deterministic unit tests regardless of process-global task pool state).
    #[cfg_attr(not(test), allow(dead_code))]
    sync_reads_only: bool,
    /// The loaded cells the planes were placed for, sorted ([`loaded_changed`]), and a
    /// buffer for this frame's.
    loaded_seen: Vec<(i32, i32)>,
    loaded_now: Vec<(i32, i32)>,
    /// Generation of `Streamer::loaded` last observed via [`crate::world::LoadedCellsGen`].
    loaded_gen: Option<u64>,
}

type WantKey = (u32, u64, bool);
type SurfaceReadBatch = (u32, Vec<((i32, i32), Option<(f32, u32, [f32; 4])>)>);

impl DistantWater {
    /// Whether [`DistantWater::near_surface`] of cell `g` is already known (no landscape
    /// read).
    pub fn surface_known(&self, g: (i32, i32)) -> bool {
        self.surfaces.contains_key(&g)
    }

    /// The visible water surface of cell `g` (height, water type) as distant water draws
    /// it, computed on first use: [`DistantWater::near_surface`], none for a cell or
    /// worldspace flagged No LOD Water ([`lod_water`]).
    pub fn surface(&mut self, world: &WorldData, g: (i32, i32)) -> Option<(f32, u32)> {
        let ws = world.index.worldspaces.get(&world.world)?;
        lod_water(world.grid_cell(g)?, ws)?;
        self.near_surface(world, g)
    }

    /// The visible water surface of cell `g` (height, water type) as a loaded cell draws
    /// it, computed on first use: [`near_water_surface`] where some of the cell's
    /// landscape lies under it (planes buried under the land do not count), No LOD Water
    /// cells and worldspaces included, which have no distant water but draw their near
    /// plane all the same [design, review 2026-11-30: rain and wading ripples, reflections
    /// there]. In the masters that is seven Zion Canyon cells, whose 5000 default stands
    /// over a dip of their land; no cell of a world flagged No LOD Water has its water
    /// above its land [observed, 2026-11-30: a read of the masters' CELL and LAND records].
    fn record_surface(&mut self, g: (i32, i32), v: Option<(f32, u32, [f32; 4])>) -> Option<(f32, u32)> {
        if let Some((_, _, wet)) = v {
            self.wet.insert(g, wet);
        }
        let s = v.map(|(h, w, _)| (h, w));
        self.surfaces.insert(g, s);
        s
    }

    pub fn near_surface(&mut self, world: &WorldData, g: (i32, i32)) -> Option<(f32, u32)> {
        if let Some(s) = self.surfaces.get(&g) {
            return *s;
        }
        let v = visible_surface(world, g);
        self.record_surface(g, v)
    }

    /// The part of cell `g` where its visible water stands above the land, `[x0, y0, x1,
    /// y1]` in game units: the box round the landscape's vertices under the surface,
    /// widened by one vertex step (the shore lies between a vertex under it and one
    /// above), or the whole cell without a landscape. `None` without a visible surface
    /// ([`DistantWater::near_surface`], so No LOD Water cells have one).
    pub fn wet_area(&mut self, world: &WorldData, g: (i32, i32)) -> Option<[f32; 4]> {
        self.near_surface(world, g)?;
        self.wet.get(&g).copied()
    }

    /// The cells that have a distant water plane now.
    pub fn plane_cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.planes.keys().copied()
    }

    /// Forget every surface and remove every plane (the worldspace changed).
    pub fn clear(&mut self, commands: &mut Commands) {
        // `try_despawn`: a plane is a child of the `WorldRoot`, which may be gone first.
        for (_, chunk) in self.chunks.drain() {
            if let Some(e) = chunk.entity {
                commands.entity(e).try_despawn();
            }
        }
        self.planes.clear();
        self.cell_keys.clear();
        self.dirty_chunks.clear();
        self.surfaces.clear();
        self.wet.clear();
        self.candidates = None;
        self.want.clear();
        self.want_set.clear();
        self.unread.clear();
        self.pending_reads.clear();
        self.in_flight.clear();
        self.ready.clear();
        self.want_for = None;
        self.built_for = None;
        self.loaded_seen.clear();
        self.loaded_now.clear();
    }

    /// The drawn worldspace's [`water_candidates`], found on first use.
    fn candidates(&mut self, world: &WorldData) -> &BTreeSet<(i32, i32)> {
        if self.candidates.as_ref().is_none_or(|(w, _)| *w != world.world) {
            let set = world.index.worldspaces.get(&world.world).map_or_else(BTreeSet::new, |ws| water_candidates(ws, &world.index.cells));
            self.candidates = Some((world.world, set));
        }
        &self.candidates.as_ref().expect("set above").1
    }
}

/// Cell `c`'s water surface (height, water type) as distant water would draw it in
/// worldspace `ws`, before the landscape is looked at. "No LOD Water" on the cell (CELL
/// DATA bit 3) or the worldspace (WRLD DATA bit 4): no distant water for it [documented:
/// xEdit flag names]. Zion Canyon sets it on its cells (7 of them had a plane at the 5000
/// default over a dip), and five worldspaces (Big MT, the Higgs Village and Lucky 38
/// worlds among them) on the whole world [observed].
fn lod_water(c: &fnv_world::Cell, ws: &fnv_world::Worldspace) -> Option<(f32, u32)> {
    if c.no_lod_water() || ws.data_flags & 0x10 != 0 {
        return None;
    }
    near_water_surface(c, ws)
}

/// Cell `c`'s own water plane in worldspace `ws` (height, water type), as a loaded cell
/// draws it (`world::spawn_water`) and the physics swims in it: the "has water" flag,
/// the cell's surface ([`fnv_world::Cell::water_surface`], XCLW else the worldspace's
/// default), its XCWT else the worldspace's NAM2. Unlike [`lod_water`] it keeps the cells
/// and worldspaces flagged No LOD Water, whose near planes are drawn all the same (Zion
/// Canyon's cells). No landscape is read ([`DistantWater::near_surface`] adds that): for
/// the camera's own cell, where whatever stands below the land is hidden by it [design].
/// The water type is
/// before `WaterRemaps` ([`WaterRemaps::resolve`]).
pub fn near_water_surface(c: &fnv_world::Cell, ws: &fnv_world::Worldspace) -> Option<(f32, u32)> {
    Some((c.water_surface(ws.default_water_height)?, c.water_type.or(ws.water)?))
}

/// The grid cells of worldspace `ws` that can have a distant water plane ([`lod_water`]
/// gives them a surface); whether the water stands above the land is found later, only
/// for the cells under the chosen terrain chunks ([`DistantWater::surface`]).
pub fn water_candidates(ws: &fnv_world::Worldspace, cells: &HashMap<u32, fnv_world::Cell>) -> BTreeSet<(i32, i32)> {
    ws.grid.iter().filter(|(_, id)| cells.get(id).is_some_and(|c| lod_water(c, ws).is_some())).map(|(&g, _)| g).collect()
}

/// The cells of `candidates` under the terrain chunks `chunks` (a level-`l` chunk at
/// `(x, y)` covers cells `x..x + l` by `y..y + l`). The chunks do not overlap
/// ([`crate::lod::select_chunks`]), so no cell comes twice; one range of the set per chunk
/// column, so cells without water cost nothing.
pub fn cells_under(chunks: &[crate::lod::Chunk], candidates: &BTreeSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for &(l, x, y) in chunks {
        for cx in x..x + l {
            out.extend(candidates.range((cx, y)..(cx, y + l)).copied());
        }
    }
    out
}

/// Whether the loaded cells differ from `seen` (the set the planes were last placed for,
/// sorted): `now` is refilled from `loaded` and sorted; when they differ it becomes `seen`.
/// An exact comparison, so a cell unloading in the same frame another finishes loading is
/// seen too (the count alone stays the same) [design, #3055 review]; at most the loaded
/// grid's 25 to 81 cells, in buffers kept between frames.
pub fn loaded_changed(seen: &mut Vec<(i32, i32)>, now: &mut Vec<(i32, i32)>, loaded: impl Iterator<Item = (i32, i32)>) -> bool {
    now.clear();
    now.extend(loaded);
    now.sort_unstable();
    if now == seen {
        return false;
    }
    std::mem::swap(seen, now);
    true
}

/// Cell `g`'s [`near_water_surface`] where some of its landscape lies under it, with its
/// wet part ([`DistantWater::wet_area`]).
fn visible_surface(world: &WorldData, g: (i32, i32)) -> Option<(f32, u32, [f32; 4])> {
    let c = world.grid_cell(g)?;
    let ws = world.index.worldspaces.get(&world.world)?;
    let (height, wid) = near_water_surface(c, ws)?;
    visible_surface_for(world.lo, world.schema, g, height, wid, c.land)
}

fn visible_surface_for(
    lo: &fnv_esm::LoadOrder<'_>,
    schema: &fnv_esm::Schema,
    g: (i32, i32),
    height: f32,
    wid: u32,
    land: Option<u32>,
) -> Option<(f32, u32, [f32; 4])> {
    let (x0, y0) = (g.0 as f32 * CELL_SIZE, g.1 as f32 * CELL_SIZE);
    let mut wet = [x0, y0, x0 + CELL_SIZE, y0 + CELL_SIZE];
    if let Some(land) = land {
        let heights = load_land(lo, schema, land, LandParts::HEIGHTS)?.heights?;
        // A smoothed landscape (#2149) can dip up to its bound below the stored vertices, so a
        // vertex that close above the water may have wet ground beside it [design, #2149].
        let slack = nvf_play::smooth_terrain::spec().bound();
        let [i0, j0, i1, j1] = wet_vertices(&heights, height + slack)?;
        let step = CELL_SIZE / (SIDE - 1) as f32;
        wet = [x0 + i0 as f32 * step, y0 + j0 as f32 * step, x0 + i1 as f32 * step, y0 + j1 as f32 * step];
    }
    Some((height, wid, wet))
}

/// The box `[col0, row0, col1, row1]` round the vertices of a `SIDE` × `SIDE` height grid
/// (row-major, rows south to north) that lie under `surface`, one vertex wider on every
/// side and kept inside the grid; `None` when none lies under it.
fn wet_vertices(heights: &[f32], surface: f32) -> Option<[usize; 4]> {
    let mut b: Option<[usize; 4]> = None;
    for (k, &h) in heights.iter().enumerate() {
        if h >= surface {
            continue;
        }
        let (col, row) = (k % SIDE, k / SIDE);
        b = Some(match b {
            None => [col, row, col, row],
            Some([c0, r0, c1, r1]) => [c0.min(col), r0.min(row), c1.max(col), r1.max(row)],
        });
    }
    b.map(|[c0, r0, c1, r1]| [c0.saturating_sub(1), r0.saturating_sub(1), (c1 + 1).min(SIDE - 1), (r1 + 1).min(SIDE - 1)])
}

/// What [`walk_with_reads`]' visit did with a cell.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walked {
    /// Handled without a surface read.
    Done,
    /// Handled with one read of the budget.
    Read,
    /// It needs a read and none was left: kept for a later frame.
    Later,
}

/// Visits `cells` in order, `visit(cell, may_read)` told whether a surface read is still
/// within the frame's `reads`; returns the cells it put off ([`Walked::Later`]), in order,
/// for the frames after to visit instead of the whole list (#3879).
#[cfg(test)]
pub fn walk_with_reads(cells: &[(i32, i32)], reads: usize, mut visit: impl FnMut((i32, i32), bool) -> Walked) -> Vec<(i32, i32)> {
    let mut used = 0;
    let mut later = Vec::new();
    for &c in cells {
        match visit(c, used < reads) {
            Walked::Done => {}
            Walked::Read => used += 1,
            Walked::Later => later.push(c),
        }
    }
    later
}

/// The distant water's landscape reads in one frame ([`distant_water`]).
const SURFACE_READS_PER_FRAME: usize = 12;
/// Maximum concurrent background `load_land` batches queued on `AsyncComputeTaskPool`
/// (kept small so cell streaming and terrain LOD workers are not starved).
const MAX_PENDING_READ_BATCHES: usize = 2;

fn build_distant_water_chunk_mesh(
    rx: i32,
    ry: i32,
    cells: &BTreeSet<(i32, i32)>,
) -> (Mesh, bevy::camera::primitives::Aabb) {
    let n = cells.len();
    let mut positions = Vec::with_capacity(n * 4);
    let mut normals = Vec::with_capacity(n * 4);
    let mut uvs = Vec::with_capacity(n * 4);
    let mut indices = Vec::with_capacity(n * 6);
    let base_cx = rx * DISTANT_WATER_CHUNK;
    let base_cy = ry * DISTANT_WATER_CHUNK;
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for &(cx, cy) in cells {
        let x0 = (cx - base_cx) as f32 * CELL_SIZE;
        let y0 = (cy - base_cy) as f32 * CELL_SIZE;
        let x1 = x0 + CELL_SIZE;
        let y1 = y0 + CELL_SIZE;
        lo = lo.min(Vec3::new(x0, y0, 0.0));
        hi = hi.max(Vec3::new(x1, y1, 0.0));
        let base = positions.len() as u32;
        positions.push([x0, y0, 0.0]);
        positions.push([x1, y0, 0.0]);
        positions.push([x1, y1, 0.0]);
        positions.push([x0, y1, 0.0]);
        normals.extend_from_slice(&[[0.0, 0.0, 1.0]; 4]);
        uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    (mesh, bevy::camera::primitives::Aabb::from_min_max(lo, hi))
}

fn remove_distant_cell(dw: &mut DistantWater, c: (i32, i32)) {
    dw.planes.remove(&c);
    if let Some(key) = dw.cell_keys.remove(&c) {
        if let Some(chunk) = dw.chunks.get_mut(&key) {
            chunk.cells.remove(&c);
            dw.dirty_chunks.insert(key);
        }
    }
}

fn add_distant_cell(
    world: &WorldData,
    dw: &mut DistantWater,
    models: &mut ModelCtx,
    water: &mut WaterCtx,
    c: (i32, i32),
) {
    let Some((height, wid)) = dw.surface(world, c) else { return };
    let Some(mat) = water_material(world, wid, true, false, Some(cell_water_center(c, height)), models, water) else { return };
    let key = DistantWaterChunkKey::of(c, mat.id(), height);
    let chunk = dw.chunks.entry(key).or_insert_with(|| DistantWaterChunk {
        material: mat,
        height,
        cells: BTreeSet::new(),
        entity: None,
        merged_mesh: None,
    });
    if chunk.cells.insert(c) {
        dw.cell_keys.insert(c, key);
        dw.dirty_chunks.insert(key);
    }
}

fn flush_dirty_chunks(
    commands: &mut Commands,
    root: Entity,
    dw: &mut DistantWater,
    models: &mut ModelCtx,
    water: &mut WaterCtx,
) {
    if dw.dirty_chunks.is_empty() {
        return;
    }
    let dirty: Vec<DistantWaterChunkKey> = dw.dirty_chunks.drain().collect();
    for key in dirty {
        let Some(chunk) = dw.chunks.get_mut(&key) else { continue };
        if let Some(old_e) = chunk.entity.take() {
            commands.entity(old_e).try_despawn();
        }
        if let Some(old_mesh) = chunk.merged_mesh.take() {
            let _ = models.meshes.remove(old_mesh.id());
        }
        if chunk.cells.is_empty() {
            dw.chunks.remove(&key);
            continue;
        }
        let mat = chunk.material.clone();
        let height = chunk.height;
        if chunk.cells.len() == 1 {
            let c = *chunk.cells.iter().next().expect("checked non-empty");
            let mesh = water.plane(&mut models.meshes);
            let s = CELL_SIZE;
            let e = commands
                .spawn((
                    Name::new(format!("Distant water {},{}", c.0, c.1)),
                    Mesh3d(mesh),
                    MeshMaterial3d(mat),
                    Transform::from_xyz(c.0 as f32 * s + s / 2.0, c.1 as f32 * s + s / 2.0, height),
                    RenderLayers::layer(WATER_LAYER),
                    bevy::light::NotShadowCaster,
                ))
                .id();
            commands.entity(root).add_child(e);
            chunk.entity = Some(e);
            dw.planes.insert(c, e);
        } else {
            let (mesh_data, aabb) = build_distant_water_chunk_mesh(key.rx, key.ry, &chunk.cells);
            let mesh = models.meshes.add(mesh_data);
            let ox = (key.rx * DISTANT_WATER_CHUNK) as f32 * CELL_SIZE;
            let oy = (key.ry * DISTANT_WATER_CHUNK) as f32 * CELL_SIZE;
            let e = commands
                .spawn((
                    Name::new(format!("Distant water chunk {},{} ({})", key.rx, key.ry, chunk.cells.len())),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_xyz(ox, oy, height),
                    aabb,
                    RenderLayers::layer(WATER_LAYER),
                    bevy::light::NotShadowCaster,
                ))
                .id();
            commands.entity(root).add_child(e);
            chunk.entity = Some(e);
            chunk.merged_mesh = Some(mesh);
            for &c in &chunk.cells {
                dw.planes.insert(c, e);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn distant_water(
    mut commands: Commands,
    world: Res<WorldData>,
    streamer: Res<Streamer>,
    lod: Res<LodState>,
    root: Query<Entity, With<WorldRoot>>,
    mut dw: ResMut<DistantWater>,
    mut models: ModelCtx,
    mut water: WaterCtx,
    pace: Res<crate::stream_pace::StreamPace>,
    loaded_gen: Option<Res<crate::world::LoadedCellsGen>>,
) {
    let Ok(root) = root.single() else { return };
    let on = lod.enabled && streamer.interior.is_none();
    let want_key = (world.world, lod.choice(), on);
    let dwm = &mut *dw;
    let loaded = match loaded_gen.as_deref() {
        Some(gen) => {
            let changed = dwm.loaded_gen != Some(gen.0);
            if changed {
                dwm.loaded_gen = Some(gen.0);
                // Keep loaded_seen synced when using generation counter.
                loaded_changed(&mut dwm.loaded_seen, &mut dwm.loaded_now, streamer.loaded.keys().copied()) || true
            } else {
                false
            }
        }
        None => loaded_changed(&mut dwm.loaded_seen, &mut dwm.loaded_now, streamer.loaded.keys().copied()),
    };
    // Update the wanted cells before harvesting background reads so `want_set` reflects
    // the current LOD choice.
    let choice_changed = dw.want_for != Some(want_key);
    if choice_changed {
        if dw.want_for.is_some_and(|(w, _, _)| w != world.world) {
            dw.pending_reads.clear();
            dw.in_flight.clear();
        }
        dw.want_for = Some(want_key);
        // No chosen chunk (both reaches 0): no water index is built either.
        dw.want = if on && !lod.chosen_chunks().is_empty() { cells_under(lod.chosen_chunks(), dw.candidates(&world)) } else { Vec::new() };
        let want: HashSet<(i32, i32)> = dw.want.iter().copied().collect();
        let gone: Vec<(i32, i32)> = dw.cell_keys.keys().filter(|c| !want.contains(c)).copied().collect();
        for c in gone {
            remove_distant_cell(&mut dw, c);
        }
        dw.want_set = want;
        dw.ready.clear();
    }
    // Harvest any finished background `load_land` batches (#5248).
    let mut i = 0;
    while i < dw.pending_reads.len() {
        if let Some((task_world, results)) = check_ready(&mut dw.pending_reads[i]) {
            drop(dw.pending_reads.swap_remove(i));
            if task_world == world.world {
                for (c, v) in results {
                    dw.in_flight.remove(&c);
                    dw.record_surface(c, v);
                    if dw.want_set.contains(&c) {
                        dw.ready.push(c);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    // A full pass when the choice or the loaded cells changed; otherwise only the cells
    // whose background reads just finished or the next read-budget slice of `unread` (#3879, #5248).
    let full = dw.built_for != Some(want_key) || loaded;
    let async_pool = (!dw.sync_reads_only).then(AsyncComputeTaskPool::try_get).flatten();
    let can_spawn_batch = dw.pending_reads.len() < MAX_PENDING_READ_BATCHES;
    if !full && dw.ready.is_empty() && dw.dirty_chunks.is_empty() && (dw.unread.is_empty() || (async_pool.is_some() && !can_spawn_batch)) {
        return;
    }
    dw.built_for = Some(want_key);
    let _spending = pace.spending();
    // Above 60 fps a frame gets the same share of itself (stream_pace.rs).
    let reads_a_frame = pace.count(SURFACE_READS_PER_FRAME);
    let ws = world.index.worldspaces.get(&world.world);
    let mut batch: Vec<((i32, i32), u32, f32, u32)> = Vec::new();
    let mut sync_reads: usize = 0;

    if full {
        dw.ready.clear();
        dw.unread.clear();
        let want = std::mem::take(&mut dw.want);
        for &c in &want {
            if streamer.loaded.contains_key(&c) {
                remove_distant_cell(&mut dw, c);
                continue;
            }
            if dw.cell_keys.contains_key(&c) {
                continue;
            }
            if dw.surface_known(c) {
                add_distant_cell(&world, &mut dw, &mut models, &mut water, c);
                continue;
            }
            if async_pool.is_some() {
                if dw.in_flight.contains(&c) {
                    continue;
                }
                if !can_spawn_batch || batch.len() >= reads_a_frame {
                    dw.unread.push_back(c);
                    continue;
                }
                if let Some((land, height, wid)) = ws
                    .and_then(|ws| world.grid_cell(c).and_then(|cell| cell.land.zip(lod_water(cell, ws)).map(|(l, (h, w))| (l, h, w))))
                {
                    dw.in_flight.insert(c);
                    batch.push((c, land, height, wid));
                    continue;
                }
            } else {
                if sync_reads >= reads_a_frame {
                    dw.unread.push_back(c);
                    continue;
                }
                sync_reads += 1;
            }
            add_distant_cell(&world, &mut dw, &mut models, &mut water, c);
        }
        dw.want = want;
    } else {
        // Spawn planes for any cells whose background `load_land` just completed.
        let ready = std::mem::take(&mut dw.ready);
        for c in ready {
            if streamer.loaded.contains_key(&c) || dw.cell_keys.contains_key(&c) {
                continue;
            }
            add_distant_cell(&world, &mut dw, &mut models, &mut water, c);
        }
        // Pop only enough unread cells to fill this frame's read budget — O(reads_a_frame)
        // instead of rescanning the entire unread queue every frame.
        while if async_pool.is_some() { can_spawn_batch && batch.len() < reads_a_frame } else { sync_reads < reads_a_frame } {
            let Some(c) = dw.unread.pop_front() else { break };
            if streamer.loaded.contains_key(&c) || dw.cell_keys.contains_key(&c) {
                continue;
            }
            if dw.surface_known(c) {
                add_distant_cell(&world, &mut dw, &mut models, &mut water, c);
                continue;
            }
            if async_pool.is_some() {
                if dw.in_flight.contains(&c) {
                    continue;
                }
                if let Some((land, height, wid)) = ws
                    .and_then(|ws| world.grid_cell(c).and_then(|cell| cell.land.zip(lod_water(cell, ws)).map(|(l, (h, w))| (l, h, w))))
                {
                    dw.in_flight.insert(c);
                    batch.push((c, land, height, wid));
                    continue;
                }
            } else {
                sync_reads += 1;
            }
            add_distant_cell(&world, &mut dw, &mut models, &mut water, c);
        }
    }

    flush_dirty_chunks(&mut commands, root, &mut dw, &mut models, &mut water);

    if let (Some(pool), false) = (async_pool, batch.is_empty()) {
        let (lo, schema, task_world) = (world.lo, world.schema, world.world);
        dw.pending_reads.push(pool.spawn(async move {
            let results = batch
                .into_iter()
                .map(|(c, land, height, wid)| (c, visible_surface_for(lo, schema, c, height, wid, Some(land))))
                .collect();
            (task_world, results)
        }));
    }
}

fn linear(c: [u8; 3]) -> Vec3 {
    Vec3::from_array(c.map(srgb_to_linear))
}

/// Shader parameters for a water type (sky colours are filled in by [`update_water_sky`]).
pub fn water_params(w: &Water) -> WaterParams {
    let layer = |l: &fnv_world::sky::NoiseLayer| {
        // Layer UV scale in game units per texture repeat; 0 (as in the masters) falls
        // back to the record's noise normals UV scale [hypothesis].
        let scale = if l.uv_scale > 0.0 { l.uv_scale } else { w.noise_normals_uv_scale.max(1.0) };
        // Wind direction in compass degrees, 0 = north (+y) [hypothesis]; speed in texture
        // repeats per second [hypothesis].
        let (sin, cos) = l.wind_direction.to_radians().sin_cos();
        Vec4::new(sin * l.wind_speed, cos * l.wind_speed, 1.0 / scale, l.amplitude)
    };
    WaterParams {
        shallow: linear(w.shallow).extend(1.0),
        deep: linear(w.deep).extend(1.0),
        reflection: linear(w.reflection).extend(if w.reflective { 1.0 } else { 0.0 }),
        sky_upper: Vec4::ONE,
        sky_horizon: Vec4::ONE,
        above_fog: Vec3::from_array(w.above_fog).extend(0.0),
        under_fog: Vec3::from_array(w.under_fog).extend(0.0),
        surface: Vec4::new(w.reflectivity, w.fresnel, w.shininess, w.noise_normals_scale * WAVE_HEIGHT_FACTOR),
        layers: [layer(&w.noise_layers[0]), layer(&w.noise_layers[1]), layer(&w.noise_layers[2])],
        reflection_plane: Vec4::ZERO,
        ripple: Vec4::ZERO,
        edge: w.edge_falloff().map_or(Vec4::ZERO, |(a, b)| Vec4::new(a, b, 1.0, 0.0)),
        seen_plane: Vec4::ZERO,
        water_sun: Vec4::ZERO,
        reflection_clip_from_world: Mat4::IDENTITY,
        shot_rings: [ShotRingUniform::default(); MAX_SHOT_RINGS],
    }
}

/// The share of the current each noise layer travels at [design, by eye].
const LAYER_PACE: [f32; 3] = [1.0, 0.75, 1.3];

/// Bake advection once per material [design]. UVs add velocity over time, so
/// moving a crest downstream requires subtracting the physical current. Bound
/// each layer's wind to 40% of its current in UV units; opposing wind therefore
/// cannot reverse any layer. Scale and amplitude remain exactly as authored.
fn current_layers(wind_layers: [Vec4; 3], current: Vec2) -> [Vec4; 3] {
    let speed = current.length();
    if speed == 0.0 {
        return wind_layers;
    }
    let mut i = 0;
    wind_layers.map(|layer| {
        // Each layer rides the current at its own pace, so the surface changes shape
        // as it travels instead of sliding past as one rigid sheet.
        let current = current * LAYER_PACE[i];
        i += 1;
        let speed = current.length();
        let wind = layer.xy();
        let share = (0.4 * speed * layer.z / wind.length().max(1e-6)).min(1.0);
        let velocity = wind * share - current * layer.z;
        Vec4::new(velocity.x, velocity.y, layer.z, layer.w)
    })
}

pub fn cell_water_center((x, y): (i32, i32), height: f32) -> Vec3 {
    Vec3::new((x as f32 + 0.5) * CELL_SIZE, (y as f32 + 0.5) * CELL_SIZE, height)
}

/// The sky uses a directional light for the moon too. Only the sun can concentrate
/// daylight on a submerged receiver, and dark weather supplies less direct light.
#[cfg(test)]
pub fn caustic_sun(sky: &SkyState) -> Vec4 {
    caustic_sun_scaled(sky, 1.0)
}

/// [`caustic_sun`] scaled by a visual preset's resolved `[lighting] sun` multiplier
/// (bit-identical at `1.0`) [design, #7524].
pub fn caustic_sun_scaled(sky: &SkyState, sun_scale: f32) -> Vec4 {
    if sky.interior.is_some() {
        return Vec4::ZERO;
    }
    let sun = sky.sun_dir();
    if sun.y <= 0.0 {
        return Vec4::ZERO;
    }
    let base = Vec3::from_array(sky.color(ColorType::Sunlight)).max_element().clamp(0.0, 1.0);
    let light = if sun_scale == 1.0 || !sun_scale.is_finite() {
        base
    } else {
        let (lo, hi) = crate::tone_presets::LIGHTING_SCALE_RANGE;
        base * sun_scale.clamp(lo, hi)
    };
    sun.extend(light)
}

/// How far the caustics' sun must move (direction components, daylight) before the water
/// materials are written again: an explorer's running clock moved it every frame, and
/// each write prepares every water material anew.
const SUN_STEP: f32 = 2.0e-3;

/// Keep the reflected sky in step with the sky dome (weather colours at the current hour,
/// graded by the active visual preset's `sky` and `sky_saturation` outdoors; the fog colour
/// indoors) [design, #7524].
#[expect(clippy::too_many_arguments, reason = "Bevy injects each resource and filtered query as a system parameter")]
pub fn update_water_sky(
    sky: Res<SkyState>,
    graphics: Option<Res<crate::graphics::Graphics>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    tuning: Option<Res<WaterTuning>>,
    cache: Res<WaterCache>,
    mut materials: ResMut<Assets<WaterMaterial>>,
    mut last_preset_sun: Local<Option<f32>>,
) {
    let wt = tuning.as_deref().copied().unwrap_or_default();
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let (preset_sun, preset_sky, preset_sat) = match presets.as_deref() {
        Some(t) if sky.interior.is_none() => {
            let v = t.effective_values(in_studio);
            let sun_elev = sky.sun_elevation();
            let l = v.lighting.resolve(false, sun_elev);
            (l.sun, l.sky, v.atmosphere.resolve(false, sun_elev).sky_saturation)
        }
        _ => (1.0, 1.0, 1.0),
    };
    let preset_sun_changed = *last_preset_sun != Some(preset_sun);
    if preset_sun_changed {
        *last_preset_sun = Some(preset_sun);
    }
    let (mut upper, mut horizon) = match sky.interior {
        Some(l) => {
            let f = linear(l.fog_color);
            (f, f)
        }
        // Blended across a weather fade and graded by the active visual preset, in the same lighting space as sky.wesl.
        None => {
            let scale = sky.sky_scale();
            let flash = Vec3::from_array(sky.flash);
            let upper_base = crate::sky::apply_sky_color_preset(sky.color(ColorType::SkyUpper), preset_sky, preset_sat);
            let horizon_base = crate::sky::apply_sky_color_preset(sky.color(ColorType::Horizon), preset_sky, preset_sat);
            if nvf_assets::authored::physical_pbr() {
                let u = Vec3::from_array(sky.physical_dome(upper_base, Vec3::Y)) * scale + flash;
                let h = Vec3::from_array(crate::sky::apply_sky_color_preset(sky.physical_horizon_color(), preset_sky, preset_sat));
                (u.max(Vec3::ZERO), h.max(Vec3::ZERO))
            } else {
                let mut u = (Vec3::from_array(upper_base) * scale + flash).max(Vec3::ZERO);
                let mut h = (Vec3::from_array(horizon_base) * scale + flash).max(Vec3::ZERO);
                if !crate::lights::display_clip() {
                    u = Vec3::from_array(nvf_assets::tone_input::tony_inverse_rgb(u.to_array()));
                    h = Vec3::from_array(nvf_assets::tone_input::tony_inverse_rgb(h.to_array()));
                }
                (u, h)
            }
        }
    };
    upper *= wt.sky_reflect_scale;
    horizon *= wt.sky_reflect_scale;
    let (upper, horizon) = (upper.extend(1.0), horizon.extend(1.0));
    let effects = graphics.is_some_and(|g| g.water_effects);
    let mut sun = if effects { caustic_sun_scaled(&sky, preset_sun) } else { Vec4::ZERO };
    if effects && (wt.caustic_strength - 1.0).abs() > 1e-4 {
        sun.w = (sun.w * wt.caustic_strength).clamp(0.0, 2.0);
    }
    for h in cache.materials.values() {
        let stale = materials.get(h).is_some_and(|m| {
            let layers = if effects { m.current_layers } else { m.wind_layers };
            let sun_stale = if preset_sun_changed {
                m.params.water_sun != sun
            } else {
                !m.params.water_sun.abs_diff_eq(sun, SUN_STEP) || (m.params.water_sun.w == 0.0) != (sun.w == 0.0)
            };
            m.params.sky_upper != upper || m.params.sky_horizon != horizon || sun_stale
                || m.params.layers != layers || m.params.under_fog.w != f32::from(effects)
        });
        if stale {
            if let Some(mut m) = materials.get_mut(h) {
                m.params.sky_upper = upper;
                m.params.sky_horizon = horizon;
                m.params.water_sun = sun;
                m.params.under_fog.w = f32::from(effects);
                m.params.layers = if effects { m.current_layers } else { m.wind_layers };
            }
        }
    }
}

#[cfg(test)]
mod lamp_tests {
    use super::*;
    use crate::mesh_blend_shader_tests::{compose, sources, vendored_modules};
    use bevy::shader::ShaderDefVal;

    fn cell_water() -> LampWater {
        LampWater { near: 0.0, far: 200.0, amount: 1.0, cell: true, placed: false, hue: Vec3::new(0.4, 0.8, 1.0) }
    }

    #[test]
    fn a_lamp_path_counts_only_the_water_under_the_surface() {
        // A lamp straight above a receiver 20 under the surface: 20 of water.
        assert!((lamp_path_in_water(Vec3::new(0.0, -20.0, 0.0), 0.0, Vec3::new(0.0, 60.0, 0.0)) - 20.0).abs() < 1e-4);
        // At 30 degrees above the horizon: twice the depth.
        let lamp = Vec3::new(80.0 * 3f32.sqrt(), 60.0, 0.0);
        assert!((lamp_path_in_water(Vec3::new(0.0, -20.0, 0.0), 0.0, lamp) - 40.0).abs() < 1e-3);
        // A dry receiver, and a lamp under the surface, lose nothing to the water.
        assert_eq!(lamp_path_in_water(Vec3::new(0.0, 5.0, 0.0), 0.0, Vec3::new(0.0, 60.0, 0.0)), 0.0);
        assert_eq!(lamp_path_in_water(Vec3::new(0.0, -20.0, 0.0), 0.0, Vec3::new(0.0, -5.0, 0.0)), 0.0);
    }

    #[test]
    fn the_water_lets_less_through_over_a_longer_path() {
        let w = cell_water();
        let at = |l: f32| lamp_transmission(&w, l, 20.0);
        assert!((at(0.0) - Vec3::ONE).abs().max_element() < 1e-6, "nothing lost at the surface");
        let mut last = at(0.0);
        for l in [10.0, 40.0, 90.0, 150.0, 199.0] {
            let now = at(l);
            assert!(now.cmple(last).all() && now.max_element() < last.max_element(), "{l}: {now} after {last}");
            last = now;
        }
        assert_eq!(at(200.0), Vec3::ZERO, "opaque at the far plane, as the view ray is");
        // The tint follows the water's hue: its strongest channel is kept most.
        let t = at(40.0);
        assert!(t.z > t.x);
        // Placed water: the ramp capped at the amount, and no tint.
        let placed = LampWater { cell: false, placed: true, amount: 0.5, ..w };
        assert!((lamp_transmission(&placed, 1000.0, 20.0) - Vec3::splat(0.5)).abs().max_element() < 1e-6);
    }

    #[test]
    fn only_the_lamps_lost_light_is_taken_from_the_bed() {
        // Nothing lost: the bed as the opaque pass drew it.
        assert_eq!(lamps_kept(Vec3::splat(1.5), Vec3::ZERO), Vec3::ONE);
        // A flash as bright as the rest of the sum, half of it lost in the water: the display
        // value goes from (rest + flash) to (rest + flash / 2), so 3/4 of it is kept.
        let kept = lamps_kept(Vec3::splat(2.0), Vec3::splat(0.5));
        assert!((kept - Vec3::splat(0.75f32.powf(2.2))).abs().max_element() < 1e-6);
        // The bed never ends up darker than the rest of its light alone, nor brighter.
        let all_lost = lamps_kept(Vec3::splat(2.0), Vec3::splat(1.0));
        assert!((all_lost - Vec3::splat(0.5f32.powf(2.2))).abs().max_element() < 1e-6);
        assert_eq!(lamps_kept(Vec3::splat(1.0), Vec3::splat(3.0)), Vec3::ZERO);
    }

    /// The shader's tint and SSR constants are the ones mirrored here.
    #[test]
    fn the_shader_takes_the_mirrored_constants() {
        let wesl = include_str!("water.wesl");
        assert!(wesl.contains(&format!("const SHALLOW_TINT_LENGTH: f32 = {SHALLOW_TINT_LENGTH:?};")));
        assert!(wesl.contains(&format!("const SHALLOW_TINT_FLOOR: f32 = {SHALLOW_TINT_FLOOR:?};")));
        assert!(wesl.contains(&format!("const SSR_EDGE_FADE: f32 = {SSR_EDGE_FADE:?};")));
        assert!(wesl.contains(&format!("const SSR_BACK_FADE_START: f32 = {SSR_BACK_FADE_START:?};")));
        assert!(wesl.contains(&format!("const SSR_BACK_FADE_END: f32 = {SSR_BACK_FADE_END:?};")));
        assert!(wesl.contains(&format!("const SSR_FOG_DEFICIT_EPS: f32 = {SSR_FOG_DEFICIT_EPS:?};")));
        assert!(wesl.contains(&format!("@if(!{WATER_PHYSICAL_DEF}) import bevy_pbr::render::{{")));
    }

    /// The water fragment composes and validates with the lamps' loss and without it (the
    /// Physical lighting row), and only without the def reads the clustered lights.
    #[test]
    fn the_water_fragment_validates_with_and_without_the_lamps_loss() {
        let mut modules = vendored_modules();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for (package, root) in [("nvf_assets", src.join("../nvf-assets/src")), ("nvforever", src.join("src"))] {
            sources(&root, package, &root, &mut modules);
        }
        let mut defs: Vec<ShaderDefVal> = ["VERTEX_POSITIONS", "VERTEX_NORMALS", "VERTEX_UVS", "VERTEX_OUTPUT_INSTANCE_INDEX", "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3", "VIEW_TRANSMISSION_TEXTURE", "DEPTH_PREPASS"].map(ShaderDefVal::from).to_vec();
        defs.extend([("MATERIAL_BIND_GROUP", 3), ("MAX_DIRECTIONAL_LIGHTS", 10), ("MAX_CASCADES_PER_LIGHT", 4), ("MAX_RECT_LIGHTS", 1)].map(|(d, n)| ShaderDefVal::UInt(d.into(), n)));
        // Enhanced SSR is a uniform. Cross the sun, lighting and counter defs
        // with the three depth layouts used by scene_point and hidden_by_scene.
        for sun in [false, true] {
            for physical in [false, true] {
                for seen in [false, true] {
                    let mut variant = defs.clone();
                    for (enabled, name) in [(sun, "NVF_SUN_VISIBILITY"), (physical, WATER_PHYSICAL_DEF), (seen, WATER_SEEN_BUFFER_DEF)] {
                        if enabled {
                            variant.push(name.into());
                        }
                    }
                    for layout in 0..3 {
                        let mut row = variant.clone();
                        if layout == 0 {
                            row.retain(|d| !matches!(d, ShaderDefVal::Bool(name, _) if name == "DEPTH_PREPASS"));
                        } else if layout == 2 {
                            row.push("MULTISAMPLED".into());
                        }
                        let shader = compose(&modules, "embedded://nvforever/water.wesl", &row);
                        assert!(shader.contains("reflection_variance") && shader.contains("shore_noise") && shader.contains("sample_world_reflection"));
                        assert_eq!(shader.contains("water_seen"), seen);
                        assert_eq!(shader.contains("lamps_through_water"), !physical);
                    }
                }
            }
        }
        // Android Early-Z variant (no NVF_WATER_SEEN_BUFFER): zero fragment read_write SSBO and zero discard.
        let android_wgsl = compose(&modules, "embedded://nvforever/water.wesl", &defs);
        assert!(android_wgsl.contains("lamps_through_water"), "the lamps' loss is drawn");
        assert!(!android_wgsl.contains("water_seen"), "Android Early-Z water must omit fragment read_write SSBO");
        assert!(!android_wgsl.contains("discard;"), "Android Early-Z water must emit zero OpKill discards");

        // Desktop variant (with NVF_WATER_SEEN_BUFFER): binds water_seen and keeps early
        // discard before apply_pbr_lighting so occluded desktop fragments skip lighting.
        let mut desktop_defs = defs.clone();
        desktop_defs.push(WATER_SEEN_BUFFER_DEF.into());
        let on = compose(&modules, "embedded://nvforever/water.wesl", &desktop_defs);
        assert!(on.contains("lamps_through_water"), "the lamps' loss is drawn");
        assert!(on.contains("water_seen"), "Desktop water keeps visibility counter SSBO");
        let frag_idx = on.find("fn fragment(").expect("Desktop WGSL defines fn fragment");
        let open_brace = on[frag_idx..].find('{').expect("fn fragment opening brace") + frag_idx;
        let mut depth = 0usize;
        let mut frag_end = on.len();
        for (offset, ch) in on[open_brace..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        frag_end = open_brace + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let frag_body = &on[frag_idx..frag_end];
        let discard_idx = frag_body.find("discard;").expect("Desktop variant emits discard");
        let lighting_idx = frag_body.find("apply_pbr_lighting(").expect("Desktop variant calls apply_pbr_lighting");
        assert!(discard_idx < lighting_idx, "Desktop water must keep early discard before apply_pbr_lighting");
        desktop_defs.push(WATER_PHYSICAL_DEF.into());
        let off = compose(&modules, "embedded://nvforever/water.wesl", &desktop_defs);
        assert!(!off.contains("lamps_through_water"), "the Physical row keeps the bed's lamps");

        // SSR double-fog exclusion (#8590 slice 2): validate HDR + DISTANCE_FOG, non-HDR
        // TONEMAP_IN_SHADER + DISTANCE_FOG, and no-DEPTH_PREPASS fallback.
        let mut hdr_fog_defs = desktop_defs.clone();
        hdr_fog_defs.push("DISTANCE_FOG".into());
        let hdr_fog_wgsl = compose(&modules, "embedded://nvforever/water.wesl", &hdr_fog_defs);
        assert!(hdr_fog_wgsl.contains("pbr_deficit"), "HDR path evaluates deficit fog for foreground SSR hits");

        let mut tonemap_modules = modules.clone();
        let cp_root = src.join("../vendor/bevy_core_pipeline/src");
        tonemap_modules.push((
            "embedded://bevy_core_pipeline/tonemapping.wesl".into(),
            std::fs::read_to_string(cp_root.join("tonemapping.wesl")).unwrap(),
        ));
        tonemap_modules.push((
            "embedded://bevy_core_pipeline/tonemapping/lut_bindings.wesl".into(),
            std::fs::read_to_string(cp_root.join("tonemapping/lut_bindings.wesl")).unwrap(),
        ));
        let mut tonemap_fog_defs = hdr_fog_defs.clone();
        tonemap_fog_defs.push("TONEMAP_IN_SHADER".into());
        tonemap_fog_defs.push("TONEMAP_METHOD_REINHARD".into());
        tonemap_fog_defs.push(ShaderDefVal::UInt("TONEMAPPING_LUT_TEXTURE_BINDING_INDEX".into(), 18));
        tonemap_fog_defs.push(ShaderDefVal::UInt("TONEMAPPING_LUT_SAMPLER_BINDING_INDEX".into(), 19));
        let tonemap_fog_wgsl = compose(&tonemap_modules, "embedded://nvforever/water.wesl", &tonemap_fog_defs);
        assert!(!tonemap_fog_wgsl.contains("pbr_deficit"), "TONEMAP_IN_SHADER never re-fogs already-tonemapped SSR hits");

        let no_prepass_defs: Vec<ShaderDefVal> = defs.iter().filter(|d| !matches!(d, ShaderDefVal::Bool(k, true) if k == "DEPTH_PREPASS")).cloned().collect();
        let no_prepass_wgsl = compose(&modules, "embedded://nvforever/water.wesl", &no_prepass_defs);
        assert!(no_prepass_wgsl.contains("fn ssr("), "no-prepass variant compiles clean fallback ssr()");

        // Source-level check: SSR hit is swapped after main_pass_post_lighting_processing, never
        // mixed into `sky` before it.
        let wesl = include_str!("water.wesl").replace("\r\n", "\n");
        assert!(!wesl.contains("sky = mix(sky, traced"), "SSR hit must not mix into sky before fog");
        assert!(wesl.contains("if traced.trust > 0.0 {"), "unified post-fog SSR swap");
    }

    fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    fn ssr_trust_mirror(uh: Vec2, step: i32, steps: i32, dir_view_z: f32) -> f32 {
        let back_fade = 1.0 - smoothstep(SSR_BACK_FADE_START, SSR_BACK_FADE_END, dir_view_z);
        if back_fade <= 0.0 {
            return 0.0;
        }
        let edge = uh.x.min(1.0 - uh.x).min(uh.y.min(1.0 - uh.y));
        smoothstep(0.0, SSR_EDGE_FADE, edge) * (1.0 - smoothstep(0.6, 1.0, step as f32 / steps as f32)) * back_fade
    }

    fn ssr_fog_deficit_mirror(water_dist: f32, hit_dist: f32) -> f32 {
        let deficit = water_dist - hit_dist;
        if deficit > SSR_FOG_DEFICIT_EPS { deficit } else { 0.0 }
    }

    #[test]
    fn ssr_trust_and_fog_deficit_prevent_double_fog_and_hard_cutoffs() {
        // Center hit going away from camera has full trust at early steps.
        assert_eq!(ssr_trust_mirror(Vec2::splat(0.5), 4, 28, -0.8), 1.0);
        // Screen edges feather smoothly from 0 to 1 across SSR_EDGE_FADE.
        assert_eq!(ssr_trust_mirror(Vec2::new(0.0, 0.5), 4, 28, -0.5), 0.0);
        let mid_edge = ssr_trust_mirror(Vec2::new(0.5 * SSR_EDGE_FADE, 0.5), 4, 28, -0.5);
        assert!((mid_edge - 0.5).abs() < 1e-6, "mid_edge {mid_edge}");
        // Camera-facing reflected rays fade smoothly to 0 instead of popping at the near plane.
        assert_eq!(ssr_trust_mirror(Vec2::splat(0.5), 4, 28, SSR_BACK_FADE_START), 1.0);
        assert_eq!(ssr_trust_mirror(Vec2::splat(0.5), 4, 28, SSR_BACK_FADE_END), 0.0);
        let mid_back = ssr_trust_mirror(Vec2::splat(0.5), 4, 28, 0.5 * (SSR_BACK_FADE_START + SSR_BACK_FADE_END));
        assert!((mid_back - 0.5).abs() < 1e-6, "mid_back {mid_back}");

        // Shoreline (hit_dist == water_dist) and distant hits (hit_dist > water_dist) add zero extra fog.
        assert_eq!(ssr_fog_deficit_mirror(1500.0, 1500.0), 0.0);
        assert_eq!(ssr_fog_deficit_mirror(1500.0, 4200.0), 0.0);
        assert_eq!(ssr_fog_deficit_mirror(1500.0, 1499.5), 0.0);
        // Foreground hit closer than the water receives only the missing distance of fog.
        let deficit = ssr_fog_deficit_mirror(3000.0, 1200.0);
        assert_eq!(deficit, 1800.0);
        // Under Beer-Lambert linear aerial perspective, T(hit_dist) * T(deficit) == T(water_dist).
        let sigma = 0.0002f32;
        let t_hit = (-sigma * 1200.0).exp();
        let t_def = (-sigma * deficit).exp();
        let t_water = (-sigma * 3000.0).exp();
        assert!((t_hit * t_def - t_water).abs() < 1e-6);

        // Linear HDR post-fog swap is algebraically exact, preserving sun specular and body alpha = 0.
        let fog_lin = |c: Vec3, d: f32| {
            let t = (-sigma * d).exp();
            c * t + Vec3::new(0.4, 0.5, 0.65) * (1.0 - t)
        };
        let (sky, lit, sun, refracted) = (Vec3::new(0.3, 0.5, 0.9), Vec3::new(0.08, 0.12, 0.10), Vec3::new(4.0, 3.2, 2.0), Vec3::new(0.2, 0.18, 0.15));
        let hit_already_fogged = fog_lin(Vec3::new(0.7, 0.4, 0.2), 4200.0);
        for (fr, body_alpha, edge, trust) in [(0.6f32, 0.5f32, 1.0f32, 0.8f32), (1.0, 0.0, 1.0, 1.0), (0.35, 0.2, 0.7, 0.0)] {
            let alpha = (fr + (1.0 - fr) * body_alpha) * edge;
            let premult = (fr * (sky + sun) + (1.0 - fr) * body_alpha * lit) * edge;
            let base = fog_lin(premult / alpha.max(1e-4), 1500.0) * alpha + refracted * (1.0 - alpha);
            let swapped = (base + fr * edge * trust * (hit_already_fogged - fog_lin(sky, 1500.0))).max(Vec3::ZERO);
            let t_w = (-sigma * 1500.0).exp();
            let exact = fr * edge * ((1.0 - trust) * fog_lin(sky, 1500.0) + trust * hit_already_fogged + t_w * sun)
                + (1.0 - fr) * body_alpha * edge * fog_lin(lit, 1500.0)
                + (1.0 - alpha) * refracted;
            assert!((swapped - exact).abs().max_element() < 1e-5, "fr={fr} body={body_alpha} trust={trust}: {swapped} vs {exact}");
        }
    }
}

#[cfg(test)]
mod wet_tests {
    use super::*;

    #[test]
    fn caustic_sun_scaled_is_exact_at_one_and_scales_otherwise() {
        let mut sky = crate::sky::authored_session_sky();
        sky.climate.sunrise = (5.0, 7.0);
        sky.climate.sunset = (18.0, 20.0);
        sky.weather.colors = vec![vec![[220, 200, 180]; 4]; 10];
        sky.hour = 12.0;
        let base = caustic_sun(&sky);
        assert!(base.w > 0.0, "midday exterior sun should light caustics");
        assert_eq!(caustic_sun_scaled(&sky, 1.0), base);
        assert_eq!(caustic_sun_scaled(&sky, f32::NAN), base);
        let half = caustic_sun_scaled(&sky, 0.5);
        assert_eq!(half.truncate(), base.truncate());
        assert!((half.w - base.w * 0.5).abs() < 1e-6);
        let clamped = caustic_sun_scaled(&sky, 9.0);
        assert!((clamped.w - base.w * 3.0).abs() < 1e-6);
    }

    #[test]
    fn shot_rings_keep_the_latest_entries_and_expire_across_the_shader_clock_wrap() {
        let mut rings = ShotRings::default();
        for i in 0..=MAX_SHOT_RINGS {
            let now = 3599.0 + i as f64 * 0.1;
            let entry = nvf_play::combat::ShotWaterEntry { point: [i as f32, 1.0, 2600.0], direction: [0.6, 0.0, -0.8], receiver: 0xff01_0000 + i as u32, kind: nvf_play::combat::WaterImpact::Bullet };
            rings.push(entry, now, now as f32);
        }
        assert_eq!(rings.live.len(), MAX_SHOT_RINGS);
        let first = rings.live.front().unwrap().1;
        assert_eq!(first.point_time.xyz(), Vec3::new(1.0, 1.0, 2600.0));
        assert_eq!(first.receiver, 0xff01_0001);
        assert_eq!(first.travel, Vec2::new(0.6, 0.0));
        rings.expire(3600.41);
        assert_eq!(rings.live.front().unwrap().1.point_time.x, 3.0);
        rings.expire(3601.1);
        assert!(rings.live.is_empty());
    }

    #[test]
    fn submerged_blast_is_wider_and_lower_and_airburst_loses_lift() {
        use nvf_play::combat::SurfaceBlast;
        let surface = SurfaceBlast { radius: 600.0, depth: 0.0, reach: 250.0 };
        let on = blast_surface_scale(surface);
        let below = blast_surface_scale(SurfaceBlast { depth: 180.0, ..surface });
        let above = blast_surface_scale(SurfaceBlast { depth: -180.0, ..surface });
        assert_eq!(on, Vec2::ONE);
        assert!(below.x > on.x && below.y < on.y);
        assert!(above.x == on.x && above.y < below.y);
        assert!(blast_surface_scale(SurfaceBlast { radius: 800.0, ..surface }).x > on.x);
    }

    #[test]
    fn blast_wave_survives_following_gunfire_and_uses_its_own_lifetime() {
        use nvf_play::combat::{ShotWaterEntry, SurfaceBlast, WaterImpact};
        let mut rings = ShotRings::default();
        let blast = SurfaceBlast { radius: 200.0, depth: 80.0, reach: 250.0 };
        let entry = ShotWaterEntry { point: [12.0, 34.0, 90.0], direction: [0.0; 3], receiver: 44, kind: WaterImpact::Blast(blast) };
        rings.push(entry, 0.0, 0.0);
        for _ in 0..MAX_SHOT_RINGS {
            rings.push(ShotWaterEntry { kind: WaterImpact::HeavyEntry, ..entry }, 0.1, 0.1);
        }
        assert_eq!(rings.live.len(), MAX_SHOT_RINGS);
        rings.expire(1.4);
        assert_eq!(rings.live.len(), 1);
        let wave = rings.live[0].1;
        assert_eq!(wave.kind, BLAST_RING);
        assert_eq!(wave.receiver, 44);
        assert_eq!(wave.blast_scale, blast_surface_scale(blast));
        rings.expire(BLAST_RING_LIFETIME);
        assert!(rings.live.is_empty());
    }

    #[test]
    fn baked_current_keeps_each_layer_downstream_against_strong_wind() {
        let wind = [
            Vec4::new(0.0, 900.0, 0.01, 0.7),
            Vec4::new(500.0, 500.0, 0.002, 1.2),
            Vec4::new(-300.0, -900.0, 0.0005, 0.3),
        ];
        let current = Vec2::new(0.0, 40.0);
        for ((original, baked), pace) in wind.into_iter().zip(current_layers(wind, current)).zip(LAYER_PACE) {
            assert_eq!(baked.z, original.z);
            assert_eq!(baked.w, original.w);
            let current = current * pace;
            let physical_velocity = -baked.xy() / baked.z;
            assert!(physical_velocity.dot(current.normalize()) >= 0.6 * current.length() - 0.001);
            let wind_contribution = baked.xy() + current * baked.z;
            assert!(wind_contribution.length() <= 0.4 * current.length() * baked.z + 1e-6);
        }
    }

    #[test]
    fn still_current_preserves_original_watr_layers_exactly() {
        let wind = [Vec4::new(1.5, -2.5, 0.001, 0.7), Vec4::ZERO, Vec4::ONE];
        assert_eq!(current_layers(wind, Vec2::ZERO), wind);
        let calm = [Vec4::new(0.0, 0.0, 0.01, 0.7); 3];
        for (layer, pace) in current_layers(calm, Vec2::new(0.0, 40.0)).into_iter().zip(LAYER_PACE) {
            assert!(layer.abs_diff_eq(Vec4::new(0.0, -0.4 * pace, 0.01, 0.7), 1e-6));
        }
    }

    #[test]
    fn wet_box_is_the_dip_one_vertex_wider() {
        let mut h = vec![100.0; SIDE * SIDE];
        // A pond under 50 at columns 10-12, rows 20-21.
        for row in 20..=21 {
            for col in 10..=12 {
                h[row * SIDE + col] = 0.0;
            }
        }
        assert_eq!(wet_vertices(&h, 50.0), Some([9, 19, 13, 22]));
        assert_eq!(wet_vertices(&h, -1.0), None);
        // At the grid's edge it stays inside the grid.
        h[0] = 0.0;
        assert_eq!(wet_vertices(&h, 50.0), Some([0, 0, 13, 22]));
    }
}

#[cfg(test)]
mod distant_tests {
    use super::*;
    use crate::lod::{select_chunks, LodSettings};

    /// A swapped loaded cell is a change though the count stays; the order does not matter;
    /// the same set again is no change.
    #[test]
    fn a_swapped_loaded_cell_is_a_change() {
        let (mut seen, mut now) = (Vec::new(), Vec::new());
        assert!(!loaded_changed(&mut seen, &mut now, std::iter::empty()), "nothing loaded, nothing seen");
        assert!(loaded_changed(&mut seen, &mut now, [(1, 0), (0, 0), (0, 1)].into_iter()));
        assert_eq!(seen, vec![(0, 0), (0, 1), (1, 0)]);
        assert!(!loaded_changed(&mut seen, &mut now, [(0, 1), (1, 0), (0, 0)].into_iter()), "same cells, another order");
        assert!(loaded_changed(&mut seen, &mut now, [(0, 0), (1, 0), (-1, 1)].into_iter()), "one swapped, same count");
        assert!(loaded_changed(&mut seen, &mut now, [(-49, 3), (-49, 7)].into_iter()));
        assert!(loaded_changed(&mut seen, &mut now, [(-47, 3), (-47, 7)].into_iter()), "two swapped for two");
    }

    /// #3879: with 12 reads a frame, 40 cells not read yet take four frames, and each frame
    /// after the first visits only the cells put off, not the whole list again; cells
    /// handled without a read (known, loaded, with a plane) never use the budget.
    #[test]
    fn a_frame_after_the_budget_visits_only_the_cells_put_off() {
        let cells: Vec<(i32, i32)> = (0..50).map(|i| (i, 0)).collect();
        // Every fifth cell's surface is known already; the rest need a read.
        let mut known: std::collections::HashSet<(i32, i32)> = cells.iter().copied().filter(|c| c.0 % 5 == 0).collect();
        let mut visits = Vec::new();
        let mut walk = |list: &[(i32, i32)], known: &mut std::collections::HashSet<(i32, i32)>| {
            let mut visited = 0;
            let later = walk_with_reads(list, 12, |c, may_read| {
                visited += 1;
                if known.contains(&c) {
                    return Walked::Done;
                }
                if !may_read {
                    return Walked::Later;
                }
                known.insert(c);
                Walked::Read
            });
            visits.push(visited);
            later
        };
        let mut left = walk(&cells, &mut known);
        assert_eq!(left.len(), 40 - 12, "the known 10 and 12 read; the rest put off");
        assert_eq!(left, cells.iter().copied().filter(|c| c.0 % 5 != 0).skip(12).collect::<Vec<_>>(), "in the list's order");
        let mut frames = 1;
        while !left.is_empty() {
            left = walk(&left.clone(), &mut known);
            frames += 1;
        }
        assert_eq!(frames, 4, "40 reads at 12 a frame");
        assert_eq!(visits, vec![50, 28, 16, 4], "each later frame visits only what was put off");
        assert_eq!(known.len(), 50);
    }

    /// A chunk's cells are `x..x + l` by `y..y + l`: the range per column takes no
    /// neighbour.
    #[test]
    fn cells_under_a_chunk_are_its_footprint() {
        let candidates: BTreeSet<(i32, i32)> = [(0, 0), (3, 3), (4, 0), (0, 4), (-1, 2), (2, -1)].into_iter().collect();
        assert_eq!(cells_under(&[(4, 0, 0)], &candidates), vec![(0, 0), (3, 3)]);
        assert!(cells_under(&[], &candidates).is_empty());
    }

    /// From the hill above Goodsprings (#3055, WastelandNV's grid from (-64, -64)) the
    /// camera's cell is (-16, 1) (-65,347 / 4,096 = -15.95, 5,770 / 4,096 = 1.41); the old
    /// square of 16 × 4 + 3 = 67 cells round it ended at x = 51, while the chosen level-32
    /// chunk (32, 32, 32) (232,983 away, lod.rs `level_32_from_the_goodsprings_hill`)
    /// covers x and y 32..=63, so lakes at (60, 40) and (63, 63) get their planes. From
    /// (0, 0) the old square held (63, 63), but (32, 32, 32) is nearer than its split
    /// distance (√2 × 131,072 ≈ 185,364 < 196,608) and its quarter (16, 48, 48) starts
    /// √2 × 196,608 ≈ 278,046 away, past the 250,000 reach: no chunk covers (63, 63), so
    /// no plane. (60, 40) lies in (16, 48, 32), √(196,608² + 131,072²) ≈ 236,294 away:
    /// chosen.
    #[test]
    fn water_cells_follow_the_chosen_chunks() {
        let s = LodSettings::default();
        let candidates: BTreeSet<(i32, i32)> = [(60, 40), (63, 63), (-16, 1), (2000, 2000)].into_iter().collect();
        let sorted = |mut v: Vec<(i32, i32)>| {
            v.sort_unstable();
            v
        };
        let hill = select_chunks(Vec2::new(-65_347.0, 5_770.0), &s, (-64, -64));
        assert_eq!(sorted(cells_under(&hill, &candidates)), vec![(-16, 1), (60, 40), (63, 63)]);
        let p = Vec2::ZERO;
        let centre = select_chunks(p, &s, (0, 0));
        assert!(centre.contains(&(16, 48, 32)), "{centre:?}");
        assert!(!centre.iter().any(|&(l, x, y)| (x..x + l).contains(&63) && (y..y + l).contains(&63)), "{centre:?}");
        assert_eq!(sorted(cells_under(&centre, &candidates)), vec![(-16, 1), (60, 40)]);
        // Nothing chosen (both distances 0, or the LOD off): no water cell at all.
        let none = select_chunks(p, &LodSettings { far: 0.0, terrain_far: 0.0, ..s }, (0, 0));
        assert!(none.is_empty());
        assert!(cells_under(&none, &candidates).is_empty());
    }

    fn cell(id: u32, g: (i32, i32), data_flags: u8, water_height: Option<f32>, water_type: Option<u32>) -> fnv_world::Cell {
        fnv_world::Cell { form_id: id, grid: Some(g), data_flags, water_height, water_type, ..Default::default() }
    }

    /// Only cells with the "has water" flag, a surface height (their own or the world's
    /// default), a water type (theirs or the world's) and no No LOD Water flag are
    /// candidates; none in a world flagged No LOD Water.
    #[test]
    fn candidates_are_the_cells_with_lod_water() {
        let cells: HashMap<u32, fnv_world::Cell> = [
            cell(1, (0, 0), 2, Some(100.0), Some(0x18)),
            cell(2, (1, 0), 0, Some(100.0), Some(0x18)),
            cell(3, (2, 0), 2 | 8, Some(100.0), Some(0x18)),
            cell(4, (3, 0), 2, Some(3.4e38), None),
        ]
        .into_iter()
        .map(|c| (c.form_id, c))
        .collect();
        // Grid square (4, 0) names a cell that is not in the index.
        let grid = [((0, 0), 1), ((1, 0), 2), ((2, 0), 3), ((3, 0), 4), ((4, 0), 5)].into_iter().collect();
        let ws = fnv_world::Worldspace { default_water_height: Some(0.0), water: Some(0x18), grid, ..Default::default() };
        assert_eq!(water_candidates(&ws, &cells).into_iter().collect::<Vec<_>>(), vec![(0, 0), (3, 0)]);
        // Without the world's default height and water type, cell 4 has neither.
        let bare = fnv_world::Worldspace { default_water_height: None, water: None, ..ws.clone() };
        assert_eq!(water_candidates(&bare, &cells).into_iter().collect::<Vec<_>>(), vec![(0, 0)]);
        let no_lod_water = fnv_world::Worldspace { data_flags: 0x10, ..ws };
        assert!(water_candidates(&no_lod_water, &cells).is_empty());
    }

    /// A near cell's water is the plane `world::spawn_water` draws: No LOD Water on the
    /// cell or the worldspace takes away its distant plane ([`lod_water`]), not its own.
    #[test]
    fn near_water_keeps_no_lod_water_cells() {
        let ws = fnv_world::Worldspace { default_water_height: Some(-50.0), water: Some(0x18), ..Default::default() };
        // XCLW and XCWT of its own.
        assert_eq!(near_water_surface(&cell(1, (0, 0), 2, Some(100.0), Some(0x20)), &ws), Some((100.0, 0x20)));
        // The 3.4e38 sentinel and no XCWT: the worldspace's default height and water.
        assert_eq!(near_water_surface(&cell(2, (0, 0), 2, Some(3.4e38), None), &ws), Some((-50.0, 0x18)));
        // No "has water" flag: no water, whatever XCLW says.
        assert_eq!(near_water_surface(&cell(3, (0, 0), 0, Some(100.0), Some(0x20)), &ws), None);
        // No LOD Water on the cell (Zion Canyon's): its own plane all the same, no distant one.
        let zion = cell(4, (0, 0), 2 | 8, Some(100.0), None);
        assert_eq!(near_water_surface(&zion, &ws), Some((100.0, 0x18)));
        assert_eq!(lod_water(&zion, &ws), None);
        // No LOD Water on the worldspace (Big MT's): the same.
        let big_mt = fnv_world::Worldspace { data_flags: 0x10, ..ws.clone() };
        let plain = cell(5, (0, 0), 2, Some(100.0), Some(0x20));
        assert_eq!(near_water_surface(&plain, &big_mt), Some((100.0, 0x20)));
        assert_eq!(lod_water(&plain, &big_mt), None);
        assert_eq!(lod_water(&plain, &ws), Some((100.0, 0x20)));
        // Neither a height nor a water type to fall back on.
        let bare = fnv_world::Worldspace { default_water_height: None, water: None, ..ws };
        assert_eq!(near_water_surface(&cell(6, (0, 0), 2, None, Some(0x20)), &bare), None);
        assert_eq!(near_water_surface(&cell(7, (0, 0), 2, Some(100.0), None), &bare), None);
    }

    #[test]
    fn distant_water_chunk_mesh_packs_exact_world_quads_per_cell() {
        let cells: BTreeSet<(i32, i32)> = [(0, 0), (1, 0), (3, 2)].into_iter().collect();
        let (mesh, aabb) = build_distant_water_chunk_mesh(0, 0, &cells);
        assert_eq!(mesh.count_vertices(), 12);
        let bevy::mesh::Indices::U32(idx) = mesh.indices().unwrap() else {
            panic!("expected U32 indices");
        };
        assert_eq!(idx.len(), 18);
        assert!((aabb.min().x - 0.0).abs() < 1e-3);
        assert!((aabb.max().x - 4.0 * CELL_SIZE).abs() < 1e-3);
        assert!((aabb.max().y - 3.0 * CELL_SIZE).abs() < 1e-3);

        // Negative chunk coordinates map cleanly via Euclidean division.
        let neg_key = DistantWaterChunkKey::of((-1, -5), AssetId::default(), -0.0);
        assert_eq!((neg_key.rx, neg_key.ry), (-1, -2));
        assert_eq!(neg_key.height_bits, 0.0f32.to_bits());
    }
}

#[cfg(test)]
#[path = "water_lifecycle_tests.rs"]
mod lifecycle_tests;
