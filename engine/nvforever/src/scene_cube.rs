//! The scene cube (#6035; docs/spec-notes/pbr-materials.md "The captured scene"): the world
//! camera's reflection cube captured from the scene around it instead of the synthetic sky
//! and room of Reflections on authored materials [design]. NVForever's own rendering: the
//! original draws no ambient reflection.
//!
//! - **Switch** ([`run_mode`]): the Scene choice of the settings row Reflections on authored
//!   materials (`authored-reflections`, a list Off / Sky and room / Scene; Sky and room in
//!   both looks; the roadmap's decision, docs/design/graphics-enhanced.md §8.9: one row,
//!   since one cube fits a view), read once at the start (main.rs); main.rs adds
//!   [`SceneCubePlugin`] only for Scene with Authored materials on, in either lighting, so
//!   otherwise there is no camera, texture or render system, and a start that asked for it
//!   logs one line saying why not ([`off_reason`]). In a build with the developer aids
//!   `NVF_PLAY_DEBUG_SCENE_CUBE` overrides the row: `always` captures back to back (for
//!   measuring the cost), `0` or `off` turns it off, any other value on.
//! - **Where it acts** [design]: only once the world camera (`FlyCam`) shows its synthetic
//!   cube's specular (nvf_assets `reflection_cube.rs`): its `ReflectionCube` filled and on the
//!   GPU and its `EnvironmentMapLight`'s specular that cube's (environment_light.rs, the
//!   light's one writer, which also binds the capture this module publishes, [`publish`]).
//!   That is the case only with Reflections on authored materials and Authored materials on,
//!   a mount with an `_orm` set and the reflection gate installed (reflection_sky.rs
//!   `decide`). With the display-value lighting the world camera's light is then the
//!   synthetic pair (black diffuse, the cube's specular) and a bound capture takes the cube's
//!   place; under Physical lighting it is the sky's diffuse image-based light beside the
//!   synthetic cube's specular (#5367, #6124), and a bound capture takes only the specular's
//!   place, beside the sky's diffuse (#6467 slice 3a; environment_light.rs `table`, which
//!   asks the gate for it too). Until a full capture is filtered the synthetic cube stays
//!   bound, so a view never draws with an empty cube.
//! - **Capture** [design]: one extra `Camera3d` ([`SceneCubeCamera`], order
//!   [`CAPTURE_ORDER`], before the water mirror and the main camera) draws one face per frame
//!   into a 2D [`SIDE`] x [`SIDE`] `Rgba16Float` image (HDR, no tone mapping, no dither, no
//!   MSAA, no post effects); a render-world system recorded right after the camera driver
//!   copies that image into layer `face` of a raw cube texture ([`copy_face`]). Six frames
//!   make a full capture. The camera sees layer 0 and the flat cloud layer only: not the
//!   player's body or first-person arms, not water (whose pixel probe drives the water
//!   mirror, reflection.rs), not decals, not the volumetric clouds' layer. It opts out of the
//!   sun's shadow cascades (`NoDirectionalLightCascades`, minimap_render.rs's precedent), so
//!   the reflected world is sunlit without sun shadows and the main camera's held-cascade
//!   schedule (shadow_rate.rs) is not disturbed [design; the maintainer's decision,
//!   graphics-enhanced.md §8.9 item 2: left out in the first pull request, the main camera's
//!   cascades shared only if a picture pair shows the difference matters; kept so under
//!   Physical lighting too]. Its light (environment_light.rs `table`): with the display-value
//!   lighting it has no `EnvironmentMapLight`, so authored materials it draws read no cube
//!   (their metallic is held at 0 there, as in any view without a cube); under Physical
//!   lighting it holds the sky's diffuse and specular cubes at `light_unit()`, so the scene
//!   it draws takes the sky's light as the main view does, and authored metals in it reflect
//!   the sky's specular cube [design]. In neither does it hold the synthetic cube or a capture
//!   (no feedback). Under Physical lighting no face is drawn until the camera holds its
//!   light (`drive`; without it the scene would be drawn with the flat-ambient fallback of
//!   Bevy's PBR functions, not the sky's light). World streaming does not count it as another
//!   camera beside the main view (world.rs `note_other_cameras`).
//! - **When** ([`refresh_reason`]): after a room is loaded (the first, an interior, a door's
//!   travel; indoors also once the synthetic cube was filled for it), [`SETTLE_SECS`] after
//!   that, and then, at most every [`MIN_GAP_SECS`]: outdoors when the eye has moved
//!   [`MOVE_REFRESH`] since the last capture; indoors when the room's box is another
//!   ([`room_moved`]: the player walked into the next room of the cell), never for a move;
//!   and indoors or out when the synthetic cube's light (reflection_sky.rs `LightKey`, from
//!   the inputs of its last fill, apart from the eye) moved past [`LIGHT_STEP`] or
//!   [`LIGHT_DEGREES`] since the last capture, no sooner than [`LIGHT_INTERVAL_SECS`] after
//!   it. Once more, as soon as no pipeline is compiling, after a capture drawn while any was
//!   ([`Reason::Ready`], [`retake_due`]): Bevy skips a draw whose pipeline is not ready
//!   [documented: pipeline_gate.rs module notes], and the capture view's own pipelines (no
//!   MSAA, no tone mapping, no prepass, no cascades) are first asked for during its first
//!   capture, the start's prewarm drawing only for the main and shadow views
//!   [documented: pipeline_prewarm.rs]. In a home with no pipeline cache the first and the
//!   settle capture could both be drawn while they compiled, the skipped draws leaving the
//!   clear colour, and a player standing still kept that flat cube: metals reflected one
//!   flat colour until a move of [`MOVE_REFRESH`] [observed: first starts after an update,
//!   2026-12-17, a door handle in the Prospector Saloon grey; a second start in the same
//!   home and `always` were right]. A capture is marked when the pipeline gate
//!   (pipeline_gate.rs, every pipeline in the cache, as the render world last counted them,
//!   so a frame or two old) counted any still compiling (`PipelineGate::busy`) on a frame it
//!   drew its faces or waited for its filter, or when the count of pipelines ever asked for
//!   (`PipelineGate::asked`, which only grows) grew between its start and its filter's end
//!   [design]. The second catches a pipeline asked for and ready between two counts the
//!   main world read: `busy` keeps only the newest count, and rendering runs alongside the
//!   next main frame. Both read the count in the main world, so a pipeline asked for in the
//!   render frame just before the capture's first face can mark it too. One asked for in the
//!   last face's render frame is in the count once that frame is drawn; the filter is seen
//!   done two or more main frames after the last face, so it is in by then as the frames
//!   usually run, not by a guarantee [design]. The fade's frames are left
//!   out: the faces are drawn by then, and the fade's own pipeline (the run's first fade)
//!   would mark every run's first capture. So are the frames the light guard holds before a
//!   capture's first face (module notes, "Capture"; no face of it drawn yet), and the count of
//!   pipelines asked for starts again from the last of them; held frames after a face are
//!   read, their count being of the frames that drew faces [design].
//!   A retake that again met a compiling or new
//!   pipeline is marked again; one with none ends it, so a camera standing still in a room
//!   whose pipelines are all built gets one clean retake and then nothing; no timer and no
//!   cap [design]. On a warm cache, a capture made while walking that meets meshes asking
//!   for new pipelines is taken once more: intended, and a walk's captures come no faster
//!   for it, as a retake waits for the capture's fade, which lasts [`MIN_GAP_SECS`]
//!   [design]. So every start, warm cache or cold, costs one extra capture in its first room
//!   (unless the settle capture comes first and stands for it): the capture view's own
//!   pipelines are first asked for during the first capture's faces, so the count of
//!   pipelines asked for grows and the first capture is always marked, and it logs
//!   `scene cube: refresh <n> was drawn while <k> pipelines were still compiling (or first
//!   asked for); ...` at info level [design: the vendored bevy_render `pipeline_cache.rs`
//!   adds an entry for each pipeline a view asks for (`queue_render_pipeline`); its pipeline
//!   list is built on the driver's side and adds none]. Without the gate (tests) nothing is
//!   marked. A refill of the synthetic cube
//!   alone starts nothing (it refills on steps of 1/128,
//!   up to four times a second: 111 captures in a standing session before, #6035). A
//!   capture under way, and its fade, are finished before the next starts; only a change of
//!   room drops them (they show the place left). Worst case while moving outdoors, at 60
//!   frames a second: a capture's 6 frames, 2 or 3 frames with the filter on (it stays on
//!   until the main world sees it ran), then the 30 frames of the fade; the gap is over by
//!   then, so a cycle is about 39 frames, about 1.5 captures a second, 4 to 5 filtered frames
//!   a second and a blend in 30 frames of 39.
//! - **Where from** [design]: outdoors the eye. Indoors the room the synthetic fill measured
//!   (reflection_sky.rs `ShownFill`: the box from the room marker the eye is in, else from
//!   the physics rays; the default box follows the eye and anchors nothing): [`room_point`],
//!   its centre at a standing eye's height, pulled back toward the eye if the line of sight
//!   to it hits something ([`pull_in`]). Without such a box, the eye where the room's first
//!   capture was made. So indoors the reflection does not change as the player walks about
//!   the room. Read without a box projection it is placed as if far away, as the synthetic
//!   room's is: projecting the cube onto the box is a later step.
//! - **Filter** [design]: Bevy's runtime filter (`GeneratedEnvironmentMapLight`, bevy_pbr
//!   `light_probe/generate.rs`) on two plain entities ([`SceneCubeFilter`], no camera, no
//!   light probe, so their generated `EnvironmentMapLight`s light nothing themselves), one
//!   filtered cube each: a capture is filtered into the one not shown ([`Shown::spare`]). The
//!   component is put on only after the six faces are in and taken off once the render world
//!   has seen the filter run ([`observe_filter`]): Bevy filters such an entity every frame it
//!   is on. The filtered cubes have radiance levels from roughness 0 to 1, [`SIDE`] down to 1.
//! - **Fade** [design; the popping it replaces observed in play, 2026-12-05]: the world camera
//!   is bound to a third cube of the same shape (the shown cube), written by a small compute
//!   pass ([`blend_cubes`], scene_cube_blend.wesl) as `mix(shown capture, new capture, t)`
//!   over every level, `t` from 0 to 1 over [`FADE_SECS`]. The filter is linear (a copy, a
//!   downsampling and convolutions with fixed weights), so the mix of two filtered cubes is
//!   the filtered mix of the two captures: the filter still runs once a capture, and a fade
//!   costs one dispatch a level a frame (about 131,000 texels in all). A room's first capture
//!   switches at once (nothing of the room to fade from; the synthetic cube is another
//!   shape), and so does every capture in `always` mode, which measures the capture's cost.
//!   A new capture starts only once the fade is over, so none lands during one; a fade runs
//!   only between two captures, never from or to the synthetic cube (those switches are
//!   instant, in either lighting [design]).
//! - **Units** [design]: the shown cube is bound at the synthetic cube's intensity
//!   (`light_unit()`), beside the synthetic pair's black diffuse cube with the display-value
//!   lighting (the ambient stays the game's flat colour) and beside the sky's diffuse cube
//!   under Physical lighting. A texel is what the main view writes before tone mapping, in
//!   either lighting (environment_light.rs module notes, "Units of a bound capture"), term
//!   by term. With the display-value lighting those are the synthetic cube's units too;
//!   under Physical lighting the synthetic cube holds display values with the directional
//!   light's gain divided out (reflection_sky.rs `directional`), so the instant switches
//!   between it and a capture can show as a step [hypothesis on its size: not measured].
//!   Known differences of the capture from the main view under Physical lighting
//!   [hypothesis: from the code; no capture under Physical lighting has been looked at
//!   yet]: per-view parts the world camera's view has and the capture camera's has not, so
//!   the same surface can come out otherwise in the reflection: no aerial perspective table
//!   (physical_aerial.rs binds it to the world camera's view only; the capture compiles the
//!   older fog), no ambient occlusion (ssao.rs), no RTGI volume (rtgi_volume), no sun
//!   visibility bits (sun_visibility.rs) and no sun shadow cascades (above). Outdoors that
//!   makes distant terrain fogged otherwise in the reflection, and shaded places sunlit.
//! - **Room probes** [design]: while the capture is bound, the room marker it is anchored to
//!   ([`Shown::room`], the old capture's until a fade completes) is published
//!   ([`publish`]); that room alone gets no room probe (reflection_sky.rs
//!   `wanted_probes`), so the capture is seen there and every other room keeps its own
//!   (under Physical lighting no room has one: reflection_sky.rs `produce`).
//! - **Log** (grep `scene cube:`): one info line at the start and one when the capture
//!   starts (mechanism and face size); one debug line per finished refresh; an info line for
//!   each fall-back to the synthetic cube and why; an info line for each capture drawn while
//!   pipelines compiled (`scene cube: refresh <n> was drawn while <k> pipelines were still
//!   compiling (or first asked for); ...`) and for each retake (`scene cube: pipelines ready: refresh <n> takes
//!   the view again`); one info line when a lit capture camera has waited 600 frames for its
//!   light; the exit summary `scene cube summary: ...`, which says how many captures were
//!   drawn while pipelines compiled and whether the last was.

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::camera::{Hdr, RenderTarget};
use bevy::core_pipeline::schedule::camera_driver;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::cascade::NoDirectionalLightCascades;
use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight, SimulationLightSystems};
use bevy::pbr::generate::{GeneratorBindGroups, GeneratorPipelines, RenderEnvironmentMap};
use bevy::pbr::DistanceFog;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{texture_2d_array, texture_storage_2d_array, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId, CachedPipelineState, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, PipelineCache, ShaderStages, StorageTextureAccess, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureViewDescriptor, TextureViewDimension, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::shader::Shader;
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::GpuImage;
use bevy::render::view::{DebandDither, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::transform::TransformSystems;
use nvf_assets::reflection_cube::{self, ReflectionCube};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

use crate::environment_light::{CapturedLight, EnvironmentLightRun, EnvironmentLightSystems};
use crate::fly::FlyCam;
use crate::reflection_sky::{BoxSource, LightKey};
use nvf_assets::reflection_room::RoomBox;

/// The developer aid's variable (module notes, "Switch").
pub const ENV: &str = "NVF_PLAY_DEBUG_SCENE_CUBE";
/// A face's side in texels (a power of two: Bevy's filter asks it, generate.rs).
pub const SIDE: u32 = 128;
/// The capture camera's order: before the water mirror (-1), the minimap (-2) and the
/// scope's lens cameras (-4, -5), after the extra cameras (-10 and below) [design].
pub const CAPTURE_ORDER: isize = -7;
/// Distance the world camera moves from the last capture's eye before the next capture,
/// game units (Bevy's are the same, world.rs `game_to_bevy`) [design: about a room's width;
/// a constant by the roadmap's decision, graphics-enhanced.md §8.9 item 3: a quality step
/// only if a measurement on an integrated GPU shows the capture's cost matters].
pub const MOVE_REFRESH: f32 = 256.0;
/// Real seconds after a room's first capture starts before it is captured once more: models
/// and actors that came in after the first capture are then in it [design]. Pipelines need
/// not be: on a cold pipeline cache the settle capture too was drawn while the capture view's
/// pipelines compiled [observed: first starts after an update, 2026-12-17]; a capture drawn
/// so is taken again once none is ([`Reason::Ready`], module notes "When").
pub const SETTLE_SECS: f64 = 2.0;
/// Real seconds from the start of one capture to the earliest start of a capture for a move
/// or a refill: at most two a second [design: a capture is six frames and the filter one or
/// two more, so at 60 frames a second this keeps the camera drawing in at most about a
/// quarter of the frames while the eye keeps moving or the hour turns the light; the main
/// session's runs of 2026-12-05 measured back-to-back capture at about 5 % of the frames in
/// a Goodsprings view (2105 against 2002 frames in 15 s), so this caps it near half that].
pub const MIN_GAP_SECS: f64 = 0.5;
/// Real seconds a new capture takes to replace the shown one (module notes, "Fade")
/// [design: as long as [`MIN_GAP_SECS`], so while the eye keeps moving the reflection keeps
/// gliding toward the newest capture instead of resting and then stepping; at 60 frames a
/// second the difference is spread over 30 frames, at 30 over 15, steps too small to see in
/// a reflection already blurred by roughness; longer would leave the reflection further
/// behind the eye, a capture being some frames old when it starts to show. The popping it
/// replaces: observed in play, 2026-12-05, 19 moved and 25 light refreshes in one session,
/// each a step].
pub const FADE_SECS: f64 = 0.5;
/// The shown cube's levels: [`SIDE`] down to 1, as Bevy's filter makes them (generate.rs
/// `compute_mip_count`).
pub const LEVELS: u32 = SIDE.trailing_zeros() + 1;
/// scene_cube_blend.wesl.
const BLEND_SHADER: Handle<Shader> = uuid_handle!("3c9e5a1f-7b2d-4e8a-9f61-0d4b7c2e8a53");
/// Frames to wait for a scheduled face's copy before it is drawn again [design].
const RETRY_FRAMES: u64 = 4;
/// Real seconds without an attached synthetic cube before the waiting is logged once.
const WAIT_LOG_SECS: f64 = 30.0;
/// Frames a due capture waits for a lit capture camera's light before the waiting is logged
/// once (`drive`; as long as the filter's wait).
const LIGHT_WAIT_FRAMES: u64 = 600;
const FULL: u64 = 0b11_1111;

/// How captures are started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// By [`refresh_reason`]'s rules (the row's).
    Moved,
    /// Back to back, for measuring the cost.
    Always,
}

impl Mode {
    /// The developer aid's value: none for unset, empty, `0` or `off`.
    pub fn parse(value: Option<&str>) -> Option<Mode> {
        match value.map(str::trim) {
            None | Some("") | Some("0") => None,
            Some(v) if v.eq_ignore_ascii_case("off") => None,
            Some(v) if v.eq_ignore_ascii_case("always") => Some(Mode::Always),
            Some(_) => Some(Mode::Moved),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Moved => "room load, settle, move, light change",
            Mode::Always => "always: back to back",
        }
    }
}

/// Whether the run captures the scene, and how, in either lighting (under Physical lighting
/// the bound capture sits beside the sky's diffuse light, #6467 slice 3a; module notes, "Where
/// it acts"): the developer aid's value if this build reads it (`dev_aids::var`; `aid` is that
/// value), else `row` (the run's Reflections on authored materials is Scene), which needs
/// `reflections` (that row not Off) and `authored` (its Authored materials) [design]. With the
/// aid on, the rows below are not asked: the run still waits for the synthetic cube, which
/// needs them.
pub fn run_mode(row: bool, reflections: bool, authored: bool, aid: Option<&str>) -> Option<Mode> {
    match aid {
        Some(v) => Mode::parse(Some(v)),
        None => (row && reflections && authored).then_some(Mode::Moved),
    }
}

/// Why a run that asked for the capture (the row's Scene, or the developer aid on) has none
/// ([`run_mode`]), for the start's one line `scene cube: off (...)`; `None` when it captures or
/// did not ask [design]. The one case left is the row's Scene with Authored materials off
/// (the aid, when on, always captures); the lighting is none since slice 3a of #6467.
pub fn off_reason(row: bool, reflections: bool, authored: bool, aid: Option<&str>) -> Option<&'static str> {
    let asked = match aid {
        Some(v) => Mode::parse(Some(v)).is_some(),
        None => row && reflections,
    };
    if asked && run_mode(row, reflections, authored, aid).is_none() {
        Some(OFF_NEEDS_AUTHORED)
    } else {
        None
    }
}

/// [`off_reason`] for the row's Scene with Authored materials off.
pub const OFF_NEEDS_AUTHORED: &str = "the Scene choice of Reflections on authored materials needs Authored materials";

/// Add the plugin when `mode` is some (main.rs; [`run_mode`]); `source` says what turned it
/// on, for the start's log line. With none nothing is registered.
pub fn install(app: &mut App, mode: Option<Mode>, source: &str) {
    if let Some(mode) = mode {
        app.add_plugins(SceneCubePlugin { mode, source: source.to_string() });
    }
}

/// The orientation of the camera that draws cube layer `face` (+X, -X, +Y, -Y, +Z, -Z, as
/// `reflection_cube::cube_direction` orders them): its picture's texel at (s, t) (t down the
/// rows) looks along `reflection_cube::world_direction(face, s, t)`, the world direction
/// Bevy reads that texel for. The camera looks along -Z with +Y up and +X right, and a 90
/// degree square view sees (s, -t, -1) at that texel; so the columns are right, up and back
/// (= -forward). Every one is a proper rotation: no mirrored culling is needed.
pub fn face_rotation(face: usize) -> Quat {
    let (right, up, forward) = match face {
        0 => (Vec3::Z, Vec3::Y, Vec3::X),
        1 => (Vec3::NEG_Z, Vec3::Y, Vec3::NEG_X),
        2 => (Vec3::X, Vec3::Z, Vec3::Y),
        3 => (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
        4 => (Vec3::X, Vec3::Y, Vec3::NEG_Z),
        _ => (Vec3::NEG_X, Vec3::Y, Vec3::Z),
    };
    Quat::from_mat3(&Mat3::from_cols(right, up, -forward))
}

/// Real seconds from the start of one capture to the earliest start of a capture for a change
/// of light [design: the light of the hour and the weather drifts slowly (a game hour is two
/// real minutes at the default time scale of 30), so a capture for it is worth having only
/// after a while; ten seconds keeps a passing hour to a dozen captures at most, each faded,
/// and a player standing still pays nothing in between].
pub const LIGHT_INTERVAL_SECS: f64 = 10.0;
/// A change of light counts once a colour of the synthetic cube's light (reflection_sky.rs
/// `LightKey`, display values) moved this far since the last capture started [design: about
/// six of reflection_sky.rs's refill steps of 1/128, a change a reflection shows; the
/// refills themselves come four times a second at most and are not captures].
pub const LIGHT_STEP: f32 = 0.05;
/// Or the directional light turned this far, degrees [design: the sun turns 15 degrees a game
/// hour, so a few captures an hour for it].
pub const LIGHT_DEGREES: f32 = 10.0;
/// Indoors a room's box counts as another once its centre moved more than this share of its
/// smaller horizontal half extent (and at least [`ROOM_MOVE_MIN`] game units), or a full
/// size changed by more than [`ROOM_SIZE_SHARE`], or its source is another room marker or
/// kind [design: the rays' box is measured again from the eye as it moves
/// (reflection_sky.rs `CENTRE_STEP`) and wobbles with what the rays hit (a bar, a table);
/// walking into the next room of the cell moves it by about a room's width].
pub const ROOM_MOVE_SHARE: f32 = 0.5;
pub const ROOM_MOVE_MIN: f32 = 128.0;
pub const ROOM_SIZE_SHARE: f32 = 0.4;
/// The capture point keeps this far inside the room's box and back from what the line of sight
/// from the eye hits, game units [design].
pub const POINT_MARGIN: f32 = 16.0;

/// Why a refresh started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The first capture of the run.
    First,
    /// A room (interior, door travel) was loaded.
    Room,
    /// [`SETTLE_SECS`] after a first or room capture.
    Settle,
    /// Outdoors, the eye moved [`MOVE_REFRESH`].
    Moved,
    /// Indoors, the room's box is another ([`room_moved`]).
    Box,
    /// The synthetic cube's light changed past [`LIGHT_STEP`] or [`LIGHT_DEGREES`].
    Light,
    /// `always`.
    Always,
    /// The last capture was drawn while pipelines compiled and none is compiling now
    /// ([`retake_due`]). Last in [`Reason::ALL`], so the summary's earlier counts keep their
    /// places.
    Ready,
}

impl Reason {
    const ALL: [Reason; 8] = [Reason::First, Reason::Room, Reason::Settle, Reason::Moved, Reason::Box, Reason::Light, Reason::Always, Reason::Ready];
    fn name(self) -> &'static str {
        match self {
            Reason::First => "first",
            Reason::Room => "room",
            Reason::Settle => "settle",
            Reason::Moved => "moved",
            Reason::Box => "box",
            Reason::Light => "light",
            Reason::Always => "always",
            Reason::Ready => "pipelines ready",
        }
    }
}

/// Whether the retake of a capture drawn while pipelines compiled (`marked`) is due: once the
/// pipeline gate counts none still to be ready (`busy`, pipeline_gate.rs
/// `PipelineGate::busy`) [design].
pub fn retake_due(marked: bool, busy: u32) -> bool {
    marked && busy == 0
}

/// What [`refresh_reason`] weighs, with no capture running.
#[derive(Clone, Copy, Debug, Default)]
pub struct Due {
    /// A room load not yet captured.
    pub room_pending: bool,
    /// Its cells are in (and indoors the synthetic cube was filled for it).
    pub loaded: bool,
    /// No capture yet this run.
    pub first: bool,
    /// The settle time passed.
    pub settle_due: bool,
    /// The last capture was drawn while pipelines compiled and none is now ([`retake_due`]).
    pub retake: bool,
    /// Indoors: captures are anchored to the room and never made for a move.
    pub indoors: bool,
    /// The eye's distance from the last capture's (outdoors).
    pub moved: f32,
    /// Indoors, the room's box is another than at the last capture ([`room_moved`]).
    pub box_moved: bool,
    /// The synthetic cube's light changed past the steps since the last capture ([`light_moved`]).
    pub light_moved: bool,
    /// Real seconds since the last capture started (infinite before the first).
    pub since_last: f64,
}

/// Whether to start a capture now (module notes, "When"): a room first, then the settle, then
/// the retake of a capture drawn while pipelines compiled, then back to back under `always`;
/// then, [`MIN_GAP_SECS`] after the last capture started, a new room box indoors or a move
/// outdoors; a change of light only [`LIGHT_INTERVAL_SECS`] after it.
pub fn refresh_reason(mode: Mode, due: Due) -> Option<Reason> {
    if due.room_pending {
        return due.loaded.then_some(if due.first { Reason::First } else { Reason::Room });
    }
    if due.settle_due {
        return Some(Reason::Settle);
    }
    if due.retake {
        return Some(Reason::Ready);
    }
    if mode == Mode::Always {
        return Some(Reason::Always);
    }
    if due.since_last < MIN_GAP_SECS {
        return None;
    }
    if due.indoors && due.box_moved {
        return Some(Reason::Box);
    }
    if !due.indoors && due.moved > MOVE_REFRESH {
        return Some(Reason::Moved);
    }
    (due.light_moved && due.since_last >= LIGHT_INTERVAL_SECS).then_some(Reason::Light)
}

/// Whether the light `now` differs from the light at the last capture past [`LIGHT_STEP`] or
/// [`LIGHT_DEGREES`].
pub fn light_moved(now: &LightKey, last: &LightKey) -> bool {
    let (colour, angle) = now.change(last);
    colour > LIGHT_STEP || angle > LIGHT_DEGREES
}

/// The room a capture can be anchored to: the synthetic fill's box from a room marker or the
/// rays. The default box is drawn around the eye and follows it, so it anchors nothing.
pub fn anchor_room(room: Option<(BoxSource, RoomBox)>) -> Option<(BoxSource, RoomBox)> {
    room.filter(|(source, _)| *source != BoxSource::Default)
}

/// Whether the anchor room `now` is another than `last` (both from [`anchor_room`]): one there
/// and not the other, another room marker or kind of source, or the box moved or resized
/// past [`ROOM_MOVE_SHARE`], [`ROOM_MOVE_MIN`] and [`ROOM_SIZE_SHARE`].
pub fn room_moved(now: Option<&(BoxSource, RoomBox)>, last: Option<&(BoxSource, RoomBox)>) -> bool {
    match (now, last) {
        (None, None) => false,
        (Some((s, a)), Some((t, b))) => {
            let reach = (ROOM_MOVE_SHARE * b.half.x.min(b.half.y)).max(ROOM_MOVE_MIN);
            let resized = (0..3).any(|k| (a.half[k] - b.half[k]).abs() > ROOM_SIZE_SHARE * b.half[k].max(1.0));
            s != t || a.centre.distance(b.centre) > reach || resized
        }
        _ => true,
    }
}

/// While the eye is inside the anchored room's box grown by this, game units, the room is the
/// same whatever the rays measure now [design: [observed: a walk round the Prospector Saloon,
/// 2026-12-05] the rays' box moved its centre by up to 300 units and more between
/// measurements from different spots of one room, past [`ROOM_MOVE_SHARE`], and made 20
/// captures in 20 s; the box a capture was anchored to still holds the eye there].
pub const ROOM_STAY_MARGIN: f32 = 64.0;

/// Whether the eye has left the room the last capture was anchored to: never while it is
/// inside that room's box grown by [`ROOM_STAY_MARGIN`]; outside it, when the room measured
/// now is another ([`room_moved`]).
pub fn room_left(eye: Vec3, now: Option<&(BoxSource, RoomBox)>, last: Option<&(BoxSource, RoomBox)>) -> bool {
    match last {
        Some((_, b)) if b.contains(eye, ROOM_STAY_MARGIN) => false,
        _ => room_moved(now, last),
    }
}

/// The capture point in a room's box: its centre across, at a standing eye's height over its
/// floor (reflection_sky.rs `EYE_HEIGHT`) but no higher than its middle, and at least
/// [`POINT_MARGIN`] inside its floor and ceiling [design: reflections are seen from about
/// where the player's eyes are, so counters and tables reflect at their own height; the
/// box's axes keep the game's order, the third its height (reflection_sky.rs
/// `box_from_game`)].
pub fn room_point(b: &RoomBox) -> Vec3 {
    let h = b.half.z;
    let margin = POINT_MARGIN.min(h);
    let up = (crate::reflection_sky::EYE_HEIGHT - h).min(0.0).clamp(-h + margin, h - margin);
    b.centre + b.axes.col(2) * up
}

/// The point pulled back toward the eye when the line of sight from `eye` to `point` hits
/// something at `hit` (game units from the eye): [`POINT_MARGIN`] short of it. The rays' box
/// is empty space only along its six rays, and a room marker's box holds walls, pillars and
/// furniture: so the point is kept where the eye can see. Something with no collision (a
/// hanging sign, glass) can still stand between.
pub fn pull_in(eye: Vec3, point: Vec3, hit: Option<f32>) -> Vec3 {
    let d = point - eye;
    match hit {
        Some(h) if h < d.length() => eye + d.normalize_or_zero() * (h - POINT_MARGIN).max(0.0),
        _ => point,
    }
}

/// Where a capture was drawn from (the per-refresh line and the summary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// Outdoors: the eye.
    Eye,
    /// Indoors without a room box: the eye where the room's first capture was made.
    RoomEye,
    /// Indoors: the room's box (its source).
    Room(BoxSource),
}

impl std::fmt::Display for Anchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Anchor::Eye => write!(f, "the eye"),
            Anchor::RoomEye => write!(f, "the eye at the room's first capture (no room box)"),
            Anchor::Room(source) => write!(f, "the room (box from {source})"),
        }
    }
}

/// A fade from one filtered capture to the next (module notes, "Fade"): the shown cube is
/// written as `mix(from, to, t)` each frame, `t` going from 0 to 1 over `secs`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    /// The filtered cube shown so far (none: nothing of this room yet, an instant switch).
    pub from: Option<usize>,
    /// The filtered cube the new capture went into.
    pub to: usize,
    /// Real time it started.
    pub start: f64,
    /// Its length: [`FADE_SECS`], or 0 for an instant switch.
    pub secs: f64,
    /// The refresh it shows, which the render world reports once it wrote `t` = 1.
    pub id: u64,
    /// Where the capture it shows was drawn from.
    pub anchor: Anchor,
}

impl Fade {
    /// How far it is at `now`, 0 to 1.
    pub fn t(&self, now: f64) -> f32 {
        if self.secs <= 0.0 { 1.0 } else { ((now - self.start) / self.secs).clamp(0.0, 1.0) as f32 }
    }
}

/// Which of the two filtered cubes the shown cube holds, and the fade toward the other.
/// The rule for a capture that would finish during a fade [design]: none can, since a new
/// capture starts only once the fade is over ([`Shown::can_capture`]), and so its filter never
/// writes into a cube a fade reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    /// The filtered cube the shown cube equals; none before this room's first capture.
    pub cur: Option<usize>,
    pub fade: Option<Fade>,
    /// Where the capture `cur` holds was drawn from: during a fade still the old one's.
    pub anchor: Option<Anchor>,
}

impl Shown {
    /// The filtered cube the next capture goes into: the one not shown.
    pub fn spare(&self) -> usize {
        self.cur.map_or(0, |c| 1 - c)
    }

    /// A capture may start: no fade is running.
    pub fn can_capture(&self) -> bool {
        self.fade.is_none()
    }

    /// Start showing the capture just filtered into [`spare`](Self::spare): a fade from the
    /// shown cube, or an instant switch when there is none (this room's first capture) or
    /// `instant` (the cost-measuring mode); `anchor`: where it was drawn from. None while a
    /// fade runs.
    pub fn start(&mut self, now: f64, id: u64, instant: bool, anchor: Anchor) -> Option<usize> {
        if self.fade.is_some() {
            return None;
        }
        let to = self.spare();
        let secs = if self.cur.is_none() || instant { 0.0 } else { FADE_SECS };
        self.fade = Some(Fade { from: self.cur, to, start: now, secs, id, anchor });
        Some(to)
    }

    /// The room marker the capture the shown cube holds is anchored to: the room whose probe
    /// that capture stands in for (reflection_sky.rs `wanted_probes`). None for a capture
    /// anchored by the rays, the eye or outdoors, and before the first. During a fade it is
    /// the old capture's until the fade completes [design: the new room keeps its synthetic
    /// probe through the fade, so it never shows the mix, which starts as the old room's
    /// capture; the old room, seen back through the portal, shows the mix until then].
    pub fn room(&self) -> Option<u32> {
        match self.anchor {
            Some(Anchor::Room(BoxSource::Marker(id))) => Some(id),
            _ => None,
        }
    }

    /// The blend to write now: (from, to, t); an instant switch writes `to` into both.
    pub fn order(&self, now: f64) -> Option<(usize, usize, f32)> {
        self.fade.map(|f| (f.from.unwrap_or(f.to), f.to, f.t(now)))
    }

    /// Done once `t` is 1 and the render world wrote it (`blended`, the last fade id it wrote
    /// at 1): the shown cube is then the new capture. Returns the finished fade.
    pub fn finish(&mut self, now: f64, blended: u64) -> Option<Fade> {
        let f = self.fade.filter(|f| f.t(now) >= 1.0 && blended >= f.id)?;
        self.cur = Some(f.to);
        self.anchor = Some(f.anchor);
        self.fade = None;
        Some(f)
    }

    /// A change of room: the shown cube holds another place; nothing of it is kept.
    pub fn room_changed(&mut self) {
        *self = Shown::default();
    }
}

/// The faces copied for `refresh`, from the render world's packed word (refresh << 8 | mask).
pub fn copied_mask(word: u64, refresh: u64) -> u64 {
    if word >> 8 == refresh { word & FULL } else { 0 }
}

/// The capture camera.
#[derive(Component)]
pub struct SceneCubeCamera;

/// The entity Bevy's filter runs on.
#[derive(Component)]
pub struct SceneCubeFilter;

/// What the render world reports back.
#[derive(Default)]
struct Shared {
    /// refresh << 8 | the faces copied for it.
    copied: AtomicU64,
    /// The last refresh whose filter the render world saw run.
    filtered: AtomicU64,
    /// Bevy's filter: 0 not known yet, 1 ready, 2 unavailable (no compute), 3 a pipeline
    /// failed.
    filter: AtomicU8,
    /// The last fade the render world wrote at `t` = 1.
    blended: AtomicU64,
    /// The blend pipeline failed (not a shader still loading).
    blend_failed: AtomicBool,
}

/// The main world's order for this frame, extracted ([`extract_order`]).
#[derive(Resource, Clone, Default)]
struct Order {
    refresh: u64,
    face: Option<u8>,
    filter_refresh: Option<u64>,
    camera: Option<Entity>,
    target: Option<AssetId<Image>>,
    raw: Option<AssetId<Image>>,
    blend: Option<Blend>,
}

/// One frame of a fade for the render world ([`blend_cubes`]).
#[derive(Clone, Copy, Debug)]
struct Blend {
    from: AssetId<Image>,
    to: AssetId<Image>,
    shown: AssetId<Image>,
    t: f32,
    id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    /// Faces asked for (a mask) and the frame the last was asked in.
    Capturing { scheduled: u64, last: u64 },
    /// Filtering into filtered cube `into`.
    Filtering { since: u64, into: usize },
    Fading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Waiting,
    Off(&'static str),
    On,
}

#[derive(Resource)]
struct SceneCube {
    mode: Mode,
    phase: Phase,
    stage: Stage,
    shared: Arc<Shared>,
    raw: Handle<Image>,
    target: Handle<Image>,
    camera: Option<Entity>,
    /// The two entities Bevy's filter runs on, one filtered cube each.
    filters: Option<[Entity; 2]>,
    /// The cube bound on the world camera, written by the fades.
    shown_cube: Handle<Image>,
    shown: Shown,
    /// The frame the last filter was seen.
    filtered_frame: u64,
    refresh: u64,
    reason: Option<Reason>,
    started_frame: u64,
    /// Real time the last capture started.
    started_at: Option<f64>,
    /// The synthetic cube's light when the last capture started.
    light_at: Option<LightKey>,
    /// The anchor room at the last capture (indoors).
    room_at: Option<(BoxSource, RoomBox)>,
    /// Where the last capture is drawn from, and why there.
    point: Vec3,
    anchor: Anchor,
    eye: Vec3,
    room: Option<(Option<u32>, u64)>,
    room_pending: bool,
    settle_at: Option<f64>,
    /// A filtered capture of the current room exists.
    has_result: bool,
    /// The world camera our cube is bound on.
    bound: Option<Entity>,
    frame: u64,
    waiting_since: Option<f64>,
    told_waiting: bool,
    told_filter_wait: bool,
    /// Frames a due capture was held for the capture camera's light (`drive`).
    light_waits: u64,
    told_light_wait: bool,
    /// The most pipelines the gate counted still compiling while the capture under way drew
    /// its faces or waited for its filter (0: none; module notes, "When").
    pending_seen: u32,
    /// The gate's count of pipelines ever asked for when the capture under way started (none
    /// without the gate, or once a room change or a fall-back dropped the capture).
    asked_at: Option<u32>,
    /// How many more had been asked for by the time its filter was seen done.
    asked_new: u32,
    /// The last capture finished was drawn while pipelines compiled: it is taken again once
    /// none is ([`retake_due`]).
    retake: bool,
    // The summary's counts.
    refreshes: [u64; 8],
    /// Captures finished that were drawn while pipelines compiled.
    stale: u64,
    /// Whether the last capture finished was drawn with no pipeline compiling; none before
    /// the first, or without the pipeline gate.
    last_clean: Option<bool>,
    faces: u64,
    retries: u64,
    fallbacks: u64,
    fades: u64,
    room_anchored: u64,
}

impl SceneCube {
    fn new(mode: Mode, shared: Arc<Shared>) -> Self {
        SceneCube {
            mode,
            phase: Phase::Waiting,
            stage: Stage::Idle,
            shared,
            raw: Handle::default(),
            target: Handle::default(),
            camera: None,
            filters: None,
            shown_cube: Handle::default(),
            shown: Shown::default(),
            filtered_frame: 0,
            refresh: 0,
            reason: None,
            started_frame: 0,
            started_at: None,
            light_at: None,
            room_at: None,
            point: Vec3::ZERO,
            anchor: Anchor::Eye,
            eye: Vec3::ZERO,
            room: None,
            room_pending: true,
            settle_at: None,
            has_result: false,
            bound: None,
            frame: 0,
            waiting_since: None,
            told_waiting: false,
            told_filter_wait: false,
            light_waits: 0,
            told_light_wait: false,
            pending_seen: 0,
            asked_at: None,
            asked_new: 0,
            retake: false,
            refreshes: [0; 8],
            stale: 0,
            last_clean: None,
            faces: 0,
            retries: 0,
            fallbacks: 0,
            fades: 0,
            room_anchored: 0,
        }
    }

    fn line(&self) -> String {
        match self.phase {
            Phase::Off(reason) => format!("off ({reason})"),
            Phase::Waiting => "never started (no synthetic cube attached to the world camera)".to_string(),
            Phase::On => {
                let reasons: Vec<String> = Reason::ALL.iter().zip(self.refreshes).map(|(r, n)| format!("{n} {}", r.name())).collect();
                let last = match self.last_clean {
                    Some(true) => "the last drawn with no pipeline compiling",
                    Some(false) => "the last drawn while pipelines compiled",
                    None => "none checked against the pipeline count",
                };
                format!(
                    "{} refreshes finished ({}), {} room-anchored, {} faded in, {} faces drawn, {} faces drawn again, {} fall-backs to the synthetic cube, {} drawn while pipelines compiled, {last}; captures on {}",
                    self.refreshes.iter().sum::<u64>(),
                    reasons.join(", "),
                    self.room_anchored,
                    self.fades,
                    self.faces,
                    self.retries,
                    self.fallbacks,
                    self.stale,
                    self.mode.name()
                )
            }
        }
    }
}

/// The raw cube (six layers, one level; the filter's source), the face picture, and the shown
/// cube (six layers, [`LEVELS`] levels, written by the fades, read by the world camera).
fn images(images: &mut Assets<Image>) -> (Handle<Image>, Handle<Image>, Handle<Image>) {
    let mut raw = Image::new_uninit(Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 6 }, TextureDimension::D2, TextureFormat::Rgba16Float, default());
    raw.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    raw.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), ..default() });
    let mut face = Image::new_uninit(Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba16Float, default());
    face.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let mut shown = Image::new_uninit(Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 6 }, TextureDimension::D2, TextureFormat::Rgba16Float, default());
    shown.texture_descriptor.mip_level_count = LEVELS;
    shown.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    shown.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), mip_level_count: Some(LEVELS), ..default() });
    (images.add(raw), images.add(face), images.add(shown))
}

type World3d<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static GlobalTransform, Option<&'static ReflectionCube>, Option<&'static EnvironmentMapLight>, &'static Projection, Option<&'static DistanceFog>),
    (With<FlyCam>, With<Camera3d>, Without<SceneCubeCamera>),
>;
/// The capture camera; the last part: whether environment_light.rs has given it a light.
type Capture<'w, 's> = Query<'w, 's, (&'static mut Camera, &'static mut Transform, &'static mut GlobalTransform, &'static mut Projection, &'static mut DistanceFog, Has<EnvironmentMapLight>), (With<SceneCubeCamera>, Without<FlyCam>)>;

/// Take `GeneratedEnvironmentMapLight` off the active filter entity and return to
/// [`Stage::Idle`] when a filter pass is in flight, so Bevy does not keep filtering every
/// frame after an early exit or room change.
fn stop_filtering(state: &mut SceneCube, commands: &mut Commands) {
    if let Stage::Filtering { into, .. } = state.stage {
        if let Some(filters) = state.filters {
            commands.entity(filters[into]).remove::<GeneratedEnvironmentMapLight>();
        }
        state.stage = Stage::Idle;
    }
}

/// Abort an in-flight capture or filter on a recoverable early return (`FlyCam` or its
/// synthetic cube temporarily missing): drop any active filter light, return to
/// [`Stage::Idle`] so partial faces are never resumed later, and re-arm `room_pending` so a
/// capture of the current room starts once the camera or synthetic cube returns.
fn abort_in_flight(state: &mut SceneCube, commands: &mut Commands) {
    match state.stage {
        Stage::Capturing { .. } | Stage::Filtering { .. } => {
            stop_filtering(state, commands);
            state.stage = Stage::Idle;
            // Its start consumed what made it due (`room_at`, `eye`, `light_at`, `settle_at`),
            // so a capture of the room is due again, result or not: a Room capture.
            state.room_pending = true;
            state.asked_at = None;
        }
        Stage::Idle | Stage::Fading => {}
    }
}

/// The main world's part (module notes): wait for the synthetic cube, then schedule faces
/// (under a lighting that lights the capture camera, only once it holds its light), start
/// the filter and bind its result.
#[allow(clippy::too_many_arguments)]
fn drive(
    mut commands: Commands,
    mut state: ResMut<SceneCube>,
    mut order: ResMut<SceneCubeOrder>,
    mut assets: ResMut<Assets<Image>>,
    world: World3d,
    mut capture: Capture,
    filters: Query<Option<&EnvironmentMapLight>, (With<SceneCubeFilter>, Without<FlyCam>)>,
    streamer: Option<Res<crate::world::Streamer>>,
    time: Res<Time<Real>>,
    sky: Option<Res<crate::reflection_sky::ReflectionSky>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    slots: Option<Res<crate::place_layers::PlaceSlots>>,
    run: Option<Res<EnvironmentLightRun>>,
    gate: Option<Res<crate::pipeline_gate::PipelineGate>>,
) {
    state.frame += 1;
    let frame = state.frame;
    order.0.face = None;
    order.0.filter_refresh = None;
    order.0.blend = None;
    if let Phase::Off(_) = state.phase {
        return;
    }
    // Whether the run gives the capture camera a light (Physical lighting: the sky's pair).
    let capture_lit = run.as_deref().is_some_and(EnvironmentLightRun::capture_lit);
    let now = time.elapsed_secs_f64();
    // Pipelines still to be ready, by the render world's last count; none without the gate.
    let busy = gate.as_deref().map(crate::pipeline_gate::PipelineGate::busy);
    // And how many were ever asked for (it only grows).
    let asked = gate.as_deref().map(crate::pipeline_gate::PipelineGate::asked);
    let fly = world.single().ok();
    // The world camera's synthetic cube and whether its light is the one bound. Not asked to
    // be `ready`: a refill of the synthetic cube makes it not ready for a frame, which must
    // not unbind the capture (the start below asks it).
    let synthetic = fly.and_then(|(_, _, cube, env, ..)| {
        let cube = cube?;
        Some((cube, env.is_some_and(|l| l.specular_map.id() == cube.specular.id())))
    });
    if state.phase == Phase::Waiting {
        if frame % 120 == 1 {
            debug!("scene cube: waiting: {} world camera(s) match, cube {:?}, filter state {}", world.iter().count(), synthetic.map(|(c, attached)| (c.ready(), c.generation(), attached)), state.shared.filter.load(Ordering::Acquire));
        }
        match state.shared.filter.load(Ordering::Acquire) {
            2 => {
                state.phase = Phase::Off("Bevy's environment map filter is unavailable on this GPU (no compute)");
                info!("scene cube: falls back to the synthetic cube (Bevy's environment map filter is unavailable: no compute support); nothing is captured");
                return;
            }
            3 => {
                state.phase = Phase::Off("a filter pipeline failed");
                info!("scene cube: falls back to the synthetic cube (a pipeline of Bevy's environment map filter failed); nothing is captured");
                return;
            }
            0 => return,
            _ => {}
        }
        let Some((_, gt, _, _, projection, fog)) = fly.filter(|_| synthetic.is_some_and(|(cube, attached)| attached && cube.ready())) else {
            let since = *state.waiting_since.get_or_insert(now);
            if !state.told_waiting && now - since > WAIT_LOG_SECS {
                state.told_waiting = true;
                info!("scene cube: still waiting after {WAIT_LOG_SECS:.0} s: the world camera has no attached synthetic cube (Reflections on authored materials or Authored materials off, no `_orm` set in the mount, or the gate not installed); nothing is captured");
            }
            return;
        };
        let (raw, target, shown_cube) = images(&mut assets);
        let (near, far) = match projection {
            Projection::Perspective(p) => (p.near, p.far),
            _ => (5.0, crate::sky::OUTDOOR_FAR),
        };
        let slot = slots.as_deref().map_or(crate::place_layers::Slot::A, |s| s.current);
        let layers = crate::place_layers::twin(slot, &RenderLayers::from_layers(&[0, crate::volumetric_clouds::FLAT_CLOUD_LAYER]));
        let camera = commands
            .spawn((
                Name::new("Scene cube camera"),
                SceneCubeCamera,
                Camera3d::default(),
                Camera { order: CAPTURE_ORDER, is_active: false, ..default() },
                RenderTarget::Image(target.clone().into()),
                Hdr,
                Tonemapping::None,
                // Bevy dithers only in its tone mapping pass, which this camera skips (and warns
                // about the pair otherwise).
                DebandDither::Disabled,
                Msaa::Off,
                NoDirectionalLightCascades,
                Projection::Perspective(PerspectiveProjection { fov: std::f32::consts::FRAC_PI_2, aspect_ratio: 1.0, near, far, ..default() }),
                fog.cloned().unwrap_or_else(crate::sky::initial_fog),
                // The world and the weather's flat clouds (when the volumetric clouds take
                // their place in the main view, as for the water mirror): not the water, the
                // player's body or arms, decals, the camera overlays or the volume. On the
                // current seamless doors place's slot (place_layers.rs).
                (layers, crate::place_layers::SlotAware),
                Transform::from_translation(gt.translation()),
            ))
            .id();
        let filters = [0, 1].map(|i| commands.spawn((Name::new(format!("Scene cube filter {i}")), SceneCubeFilter, bevy::render::sync_world::SyncToRenderWorld::default())).id());
        order.0.camera = Some(camera);
        order.0.target = Some(target.id());
        order.0.raw = Some(raw.id());
        state.raw = raw;
        state.target = target;
        state.camera = Some(camera);
        state.filters = Some(filters);
        state.shown_cube = shown_cube;
        state.phase = Phase::On;
        info!(
            "scene cube: on ({}): one camera (order {CAPTURE_ORDER}) turned to one face per frame, drawing a {SIDE}x{SIDE} Rgba16Float HDR picture copied into that layer of a {SIDE}x{SIDE} cube after the camera driver; six frames a capture; filtered by Bevy's GeneratedEnvironmentMapLight into {} radiance levels, faded in over {FADE_SECS} s (the first of a room at once) on a cube bound on the world camera in place of the synthetic cube's specular; no sun shadow cascades, no water, body, arms or decals in it",
            state.mode.name(),
            SIDE.trailing_zeros() + 1
        );
        return;
    }
    let Ok((mut camera, mut transform, mut global, mut projection, mut capture_fog, capture_has_light)) = capture.single_mut() else { return };
    if state.shared.blend_failed.load(Ordering::Acquire) {
        camera.is_active = false;
        stop_filtering(&mut state, &mut commands);
        state.phase = Phase::Off("the blend pipeline failed");
        // environment_light.rs shows the synthetic cube again once nothing is bound (under
        // Physical lighting its specular, beside the sky's diffuse light).
        if fly.is_some() && synthetic.is_some() && state.bound.is_some() {
            state.fallbacks += 1;
        }
        state.bound = None;
        info!("scene cube: falls back to the synthetic cube (the blend pipeline failed)");
        return;
    }
    let Some((fly_entity, gt, _, _, fly_projection, fly_fog)) = fly else {
        camera.is_active = false;
        abort_in_flight(&mut state, &mut commands);
        return;
    };
    let Some((_, attached)) = synthetic else {
        // The world camera lost its synthetic cube (replaced, or a new camera): drop ours too
        // until the synthetic one is back (environment_light.rs then gives the camera no light
        // with the display-value lighting, the sky's own pair under Physical lighting).
        camera.is_active = false;
        abort_in_flight(&mut state, &mut commands);
        if state.bound.is_some() {
            state.bound = None;
            state.fallbacks += 1;
            info!("scene cube: falls back to the synthetic cube (the world camera's synthetic cube is gone or not yet filled)");
        }
        return;
    };
    let eye = gt.translation();
    // A room change (interior, door travel) shows the synthetic cube until the new room is
    // captured: the old capture shows another place.
    let room = streamer.as_ref().map(|s| (s.interior, s.travels));
    if room != state.room {
        let first = state.room.is_none();
        state.room = room;
        state.room_pending = true;
        state.has_result = false;
        state.settle_at = None;
        // A capture under way is dropped (its faces show the place left); a filter left on
        // would run every frame.
        stop_filtering(&mut state, &mut commands);
        // A fade under way stops; the shown cube is no longer bound below and is written
        // whole by the new room's first capture.
        state.shown.room_changed();
        state.stage = Stage::Idle;
        // A retake would show the place left: the new room's first capture is marked for
        // itself. Redundant as `refresh_reason` stands (a pending room comes first and the
        // new room's capture start clears all four), kept so the mark cannot outlive its room
        // if that order changes; the test is of the behaviour.
        state.retake = false;
        state.pending_seen = 0;
        state.asked_at = None;
        state.asked_new = 0;
        // environment_light.rs shows the synthetic cube again once nothing is bound, written
        // or not (under Physical lighting its specular, beside the sky's diffuse light).
        if !first && state.bound.is_some() {
            state.bound = None;
            state.fallbacks += 1;
            info!("scene cube: falls back to the synthetic cube (the room changed) until the new room's capture is filtered");
        }
    }
    let loaded = streamer.as_ref().is_none_or(|s| s.settled && s.spawning.is_empty());
    let cell = streamer.as_ref().and_then(|s| s.interior);
    match state.stage {
        Stage::Idle if state.shown.can_capture() => {
            // The synthetic cube's last fill, if it is of this place: indoors it gives the room's
            // box and both give the light (reflection_sky.rs `ShownFill`).
            let indoors = cell.is_some();
            let fill = sky.as_ref().and_then(|s| s.shown().copied()).filter(|f| f.indoors == indoors && (!indoors || f.cell == cell));
            let room_now = if indoors { fill.and_then(|f| anchor_room(f.room)) } else { None };
            let due = Due {
                room_pending: state.room_pending,
                loaded: loaded && fill.is_some(),
                first: state.refresh == 0,
                settle_due: state.settle_at.is_some_and(|t| now >= t),
                retake: busy.is_some_and(|busy| retake_due(state.retake, busy)),
                indoors,
                moved: if state.has_result { eye.distance(state.eye) } else { 0.0 },
                box_moved: state.has_result && room_left(eye, room_now.as_ref(), state.room_at.as_ref()),
                light_moved: state.has_result && fill.zip(state.light_at).is_some_and(|(f, l)| light_moved(&f.light, &l)),
                since_last: state.started_at.map_or(f64::INFINITY, |t| now - t),
            };
            if let Some(reason) = refresh_reason(state.mode, due) {
                state.refresh += 1;
                state.reason = Some(reason);
                if reason == Reason::Ready {
                    info!("scene cube: pipelines ready: refresh {} takes the view again", state.refresh);
                }
                // Whatever its reason, this capture stands for the marked one, and is marked
                // for itself (module notes, "When").
                state.retake = false;
                state.pending_seen = 0;
                state.asked_at = asked;
                state.asked_new = 0;
                state.started_frame = frame;
                state.started_at = Some(now);
                state.light_at = fill.map(|f| f.light);
                state.eye = eye;
                let fresh_room = matches!(reason, Reason::First | Reason::Room);
                // A settle or light capture of the room a capture is anchored to is drawn from
                // the same point: only a new room (first, room, box) moves it.
                let stays = indoors && !fresh_room && reason != Reason::Box && matches!(state.anchor, Anchor::Room(_)) && state.room_at.is_some();
                if !stays {
                    state.room_at = room_now;
                }
                let (point, anchor) = match (indoors, room_now) {
                    (false, _) => (eye, Anchor::Eye),
                    (true, _) if stays => (state.point, state.anchor),
                    (true, Some((source, b))) => {
                        let point = room_point(&b);
                        let hit = phys.as_deref_mut().and_then(|p| sight(p, eye, point));
                        (pull_in(eye, point, hit), Anchor::Room(source))
                    }
                    (true, None) if fresh_room || state.anchor != Anchor::RoomEye => (eye, Anchor::RoomEye),
                    (true, None) => (state.point, Anchor::RoomEye),
                };
                state.point = point;
                state.anchor = anchor;
                state.room_pending = false;
                state.settle_at = match reason {
                    Reason::First | Reason::Room => Some(now + SETTLE_SECS),
                    Reason::Settle => None,
                    _ => state.settle_at,
                };
                state.stage = Stage::Capturing { scheduled: 0, last: frame };
                state.told_filter_wait = false;
            }
        }
        Stage::Idle | Stage::Capturing { .. } | Stage::Filtering { .. } | Stage::Fading => {}
    }
    // The faces of this refresh copied so far (read once, for the light guard and below).
    let copied = copied_mask(state.shared.copied.load(Ordering::Acquire), state.refresh);
    // The light guard (#6467 slice 3a, `Stage::Capturing` below): a lit capture camera without
    // its light draws no face this frame; a retake is a capture like any other and waits for
    // the light too.
    let light_held = capture_lit && !capture_has_light && matches!(state.stage, Stage::Capturing { .. }) && copied != FULL;
    // A held frame before the capture's first face is not read for pipelines compiling: no
    // face of it has been drawn, so the wait for the light never marks a capture by itself.
    // `scheduled` is 0 only then: every frame of `Stage::Capturing` that is not held either
    // schedules a face or returns with all six scheduled, and the retry below (`scheduled =
    // copied`, never `FULL` there) schedules a face in the same frame. A held frame after a
    // face is read: its count, a frame or two old, is of the frames that drew faces.
    let held_before_face = light_held && matches!(state.stage, Stage::Capturing { scheduled: 0, .. });
    // Pipelines compiling while the faces are drawn and while the filter is waited for, the
    // count being a frame or two old; not during the fade (module notes, "When"), nor on a
    // frame held before the first face.
    if let (Some(busy), Stage::Capturing { .. } | Stage::Filtering { .. }, false) = (busy, state.stage, held_before_face) {
        state.pending_seen = state.pending_seen.max(busy);
    }
    order.0.refresh = state.refresh;
    match state.stage {
        Stage::Idle => {
            camera.is_active = false;
            // A finished capture not yet on this world camera (a new camera entity): bind it.
            if state.has_result && state.bound != Some(fly_entity) && attached {
                bind(&mut state, fly_entity);
            }
        }
        Stage::Capturing { mut scheduled, mut last } => {
            if copied == FULL {
                camera.is_active = false;
                let into = state.shown.spare();
                if let Some(filters) = state.filters {
                    commands.entity(filters[into]).insert(GeneratedEnvironmentMapLight {
                        environment_map: state.raw.clone(),
                        intensity: reflection_cube::light_unit(),
                        ..default()
                    });
                }
                state.stage = Stage::Filtering { since: frame, into };
                return;
            }
            // A lit capture camera draws no face before its light is on it (module notes,
            // "Capture"); a defensive guard [design]. In the game the sky's cubes come first:
            // physical_ibl.rs `update_physical_ibl` runs in Update with no run condition, its
            // first frame always rebuilds (`needs_rebuild(None)`) and publishes `SkyLight`'s
            // cubes, and `write_lights` runs later, in PostUpdate, so the world camera's first
            // light already holds the sky's diffuse and the capture camera is lit in the frame
            // it is spawned in [documented: physical_ibl.rs]. Only the table would allow the
            // other order: the wait for the synthetic cube compares the specular alone, which
            // its last pair, black diffuse beside the synthetic specular, also has (the tests
            // start there).
            if light_held {
                camera.is_active = false;
                // Before the first face, the count of pipelines first asked for starts again
                // from this frame, so pipelines the main view asks for while the capture waits
                // do not mark it. The reading kept is the last held frame's, one frame earlier
                // than #8600's own (read on the frame that draws the first face, its start):
                // the extra frame can only add pipelines to the count, so it can add a mark,
                // never hide one.
                if scheduled == 0 {
                    state.asked_at = asked;
                }
                state.light_waits += 1;
                if !state.told_light_wait && state.light_waits > LIGHT_WAIT_FRAMES {
                    state.told_light_wait = true;
                    info!("scene cube: still waiting for the capture camera's environment light (the sky's cubes not published) after {LIGHT_WAIT_FRAMES} frames; no face is drawn");
                }
                return;
            }
            if scheduled == FULL && frame - last >= RETRY_FRAMES {
                state.retries += u64::from((FULL & !copied).count_ones());
                scheduled = copied;
            }
            let Some(face) = (0..6u8).find(|f| scheduled & (1 << f) == 0) else {
                camera.is_active = false;
                return;
            };
            scheduled |= 1 << face;
            last = frame;
            state.faces += 1;
            state.stage = Stage::Capturing { scheduled, last };
            camera.is_active = true;
            *transform = Transform { translation: state.point, rotation: face_rotation(face as usize), scale: Vec3::ONE };
            *global = GlobalTransform::from(*transform);
            if let (Projection::Perspective(p), Projection::Perspective(main)) = (&mut *projection, fly_projection) {
                if p.near != main.near || p.far != main.far {
                    p.near = main.near;
                    p.far = main.far;
                }
            }
            if let Some(f) = fly_fog {
                *capture_fog = f.clone();
            }
            order.0.face = Some(face);
        }
        Stage::Filtering { since, into } => {
            camera.is_active = false;
            order.0.filter_refresh = Some(state.refresh);
            if state.shared.filtered.load(Ordering::Acquire) >= state.refresh {
                // Pipelines first asked for since the capture started (module notes, "When"):
                // read before this frame's blend order can ask for the fade's own.
                if let (Some(at), Some(now_asked)) = (state.asked_at, asked) {
                    state.asked_new = now_asked.saturating_sub(at);
                }
                if let Some(filters) = state.filters {
                    commands.entity(filters[into]).remove::<GeneratedEnvironmentMapLight>();
                }
                state.filtered_frame = frame;
                // `always` measures the capture's cost: its captures switch at once.
                let instant = state.mode == Mode::Always;
                let (refresh, anchor) = (state.refresh, state.anchor);
                let started = state.shown.start(now, refresh, instant, anchor);
                debug_assert_eq!(started, Some(into), "the filter went into the spare cube");
                state.stage = Stage::Fading;
                write_blend(&mut order.0, &state, &filters, now);
            } else if !state.told_filter_wait && frame - since > 600 {
                state.told_filter_wait = true;
                info!("scene cube: still on the synthetic cube: the filter of refresh {} has not run after 600 frames (pipelines or the blue-noise texture not ready)", state.refresh);
            }
        }
        Stage::Fading => {
            camera.is_active = false;
            let blended = state.shared.blended.load(Ordering::Acquire);
            if let Some(fade) = state.shown.finish(now, blended) {
                state.stage = Stage::Idle;
                state.has_result = true;
                if let Some(reason) = state.reason {
                    if let Some(i) = Reason::ALL.iter().position(|r| *r == reason) {
                        state.refreshes[i] += 1;
                    }
                }
                state.fades += u64::from(fade.secs > 0.0);
                state.room_anchored += u64::from(matches!(state.anchor, Anchor::Room(_)));
                if busy.is_some() {
                    let compiling = state.pending_seen.max(state.asked_new);
                    state.retake = compiling > 0;
                    state.last_clean = Some(compiling == 0);
                    state.asked_at = None;
                    if compiling > 0 {
                        state.stale += 1;
                        info!("scene cube: refresh {} was drawn while {compiling} pipelines were still compiling (or first asked for); it is taken again once none is", state.refresh);
                    }
                }
                debug!(
                    "scene cube: refresh {} done ({}; {} frames from the first face to the filter, {}, drawn from {:.0?}, {})",
                    state.refresh,
                    state.reason.map_or("?", Reason::name),
                    state.filtered_frame - state.started_frame,
                    if fade.secs > 0.0 { format!("faded in over {:.2} s ({} frames)", now - fade.start, frame - state.filtered_frame) } else { "shown at once".to_string() },
                    crate::world::bevy_to_game(state.point).to_array(),
                    state.anchor
                );
                if attached || state.bound == Some(fly_entity) {
                    bind(&mut state, fly_entity);
                }
            } else {
                write_blend(&mut order.0, &state, &filters, now);
            }
        }
    }
}

/// The distance along the line of sight from `eye` to `point` (Bevy space) at which the physics
/// world is hit, game units, with reflection_sky.rs `ray_box`'s filter (no actors, no dynamic
/// bodies, nothing a character passes through).
fn sight(phys: &mut nvf_play::phys::PhysState, eye: Vec3, point: Vec3) -> Option<f32> {
    let (from, to) = (crate::world::bevy_to_game(eye), crate::world::bevy_to_game(point));
    let length = from.distance(to);
    if length < 1.0 {
        return None;
    }
    let filter = fnv_phys::Filter { no_actors: true, no_dynamic: true, exclude_layers: fnv_phys::layers::object_ignores(), ..Default::default() };
    phys.ray(from.to_array(), ((to - from) / length).to_array(), length, filter).map(|h| h.distance)
}

/// This frame's blend for the render world: the fade's two filtered cubes (the generated
/// specular cubes of the two filter entities) into the shown cube at the fade's `t`.
fn write_blend(order: &mut Order, state: &SceneCube, filters: &Query<Option<&EnvironmentMapLight>, (With<SceneCubeFilter>, Without<FlyCam>)>, now: f64) {
    let (Some((from, to, t)), Some(entities), Some(fade)) = (state.shown.order(now), state.filters, state.shown.fade) else { return };
    let cube = |i: usize| filters.get(entities[i]).ok().flatten().map(|l| l.specular_map.id());
    if let (Some(from), Some(to)) = (cube(from), cube(to)) {
        order.blend = Some(Blend { from, to, shown: state.shown_cube.id(), t, id: fade.id });
    }
}

/// Bind the shown cube on the world camera: [`publish`] hands it to environment_light.rs, which
/// puts it in the synthetic cube's specular place at the synthetic cube's intensity, beside
/// the synthetic pair's black diffuse cube with the display-value lighting and beside the
/// sky's diffuse cube under Physical lighting (module notes, "Units").
fn bind(state: &mut SceneCube, fly: Entity) {
    if state.bound != Some(fly) {
        info!("scene cube: bound on the world camera {fly} (refresh {}), in place of the synthetic cube's specular", state.refresh);
    }
    state.bound = Some(fly);
}

/// After [`drive`]: the room marker of the capture bound on the world camera
/// ([`Shown::room`]), none while the synthetic cube is bound, for the room probes
/// (reflection_sky.rs `ShownCaptureRoom`, read by its `produce` in the next frame's Update);
/// and the bound capture itself for environment_light.rs, which writes the camera's light
/// later in the same PostUpdate (`CapturedLight`).
fn publish(state: Res<SceneCube>, room: Option<ResMut<crate::reflection_sky::ShownCaptureRoom>>, captured: Option<ResMut<CapturedLight>>) {
    if let Some(mut room) = room {
        room.set_if_neq(crate::reflection_sky::ShownCaptureRoom(state.bound.and(state.shown.room())));
    }
    if let Some(mut captured) = captured {
        captured.set_if_neq(CapturedLight { bound: state.bound.map(|e| (e, state.shown_cube.clone())), refresh: state.refreshes.iter().sum() });
    }
}

/// The exit summary.
fn report(mut exit: MessageReader<AppExit>, state: Res<SceneCube>) {
    if exit.read().last().is_none() {
        return;
    }
    info!("scene cube summary: {}", state.line());
}

/// The main world's order (render world copy: [`Order`]).
#[derive(Resource, Default)]
struct SceneCubeOrder(Order);

#[derive(Resource)]
struct RenderShared(Arc<Shared>);

fn extract_order(source: Extract<Res<SceneCubeOrder>>, cameras: Extract<Query<RenderEntity, With<SceneCubeCamera>>>, mut order: ResMut<Order>) {
    *order = source.0.clone();
    order.camera = source.0.camera.and_then(|c| cameras.get(c).ok());
}

/// Copy this frame's face picture into its layer of the raw cube, after the camera driver
/// recorded the capture camera's passes (the copy is recorded behind them and submitted in
/// the same order), and record which faces of the refresh are in. Only when the camera was
/// drawn this frame (its extracted camera and view target are there).
fn copy_face(order: Res<Order>, shared: Res<RenderShared>, images: Res<RenderAssets<GpuImage>>, drawn: Query<(), (With<ExtractedCamera>, With<ViewTarget>)>, mut ctx: RenderContext) {
    let (Some(face), Some(camera), Some(target), Some(raw)) = (order.face, order.camera, order.target, order.raw) else { return };
    if drawn.get(camera).is_err() {
        return;
    }
    let (Some(src), Some(dst)) = (images.get(target), images.get(raw)) else { return };
    let size = Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 };
    if src.texture_descriptor.size != size || dst.texture_descriptor.size.width != SIDE || src.texture_descriptor.format != dst.texture_descriptor.format {
        return;
    }
    let mut to = dst.texture.as_image_copy();
    to.origin.z = u32::from(face);
    ctx.command_encoder().copy_texture_to_texture(src.texture.as_image_copy(), to, size);
    let word = shared.0.copied.load(Ordering::Acquire);
    let mask = copied_mask(word, order.refresh) | (1 << face);
    shared.0.copied.store(order.refresh << 8 | mask, Ordering::Release);
}

/// Whether Bevy's filter ran this frame on the raw cube: its render-world component and
/// bind groups are there and all five pipelines are compiled (generate.rs runs its passes
/// only then, between the bind groups and the camera passes). Also reports whether the
/// filter is there at all.
fn observe_filter(order: Res<Order>, shared: Res<RenderShared>, images: Res<RenderAssets<GpuImage>>, maps: Query<(&RenderEnvironmentMap, Has<GeneratorBindGroups>)>, pipelines: Option<Res<GeneratorPipelines>>, cache: Res<PipelineCache>) {
    let Some(pipelines) = pipelines else {
        shared.0.filter.store(2, Ordering::Release);
        return;
    };
    let ids = [pipelines.downsample_first, pipelines.downsample_second, pipelines.copy, pipelines.radiance, pipelines.irradiance];
    // Not yet loaded shaders are a passing state (found in the first run), not a failure.
    let failed = |id: &_| match cache.get_compute_pipeline_state(*id) {
        CachedPipelineState::Err(bevy::shader::ShaderCacheError::ShaderNotLoaded(_) | bevy::shader::ShaderCacheError::ShaderImportNotYetAvailable) => false,
        CachedPipelineState::Err(e) => {
            error!("scene cube: a filter pipeline failed: {e}");
            true
        }
        _ => false,
    };
    if ids.iter().any(failed) {
        shared.0.filter.store(3, Ordering::Release);
        return;
    }
    shared.0.filter.store(1, Ordering::Release);
    let (Some(refresh), Some(raw)) = (order.filter_refresh, order.raw) else { return };
    let Some(raw) = images.get(raw) else { return };
    let ran = ids.iter().all(|id| cache.get_compute_pipeline(*id).is_some())
        && maps.iter().any(|(map, bound)| bound && map.environment_map.texture.id() == raw.texture.id());
    if ran {
        shared.0.filtered.fetch_max(refresh, Ordering::AcqRel);
    }
}

/// The blend pipeline, queued at the first fade.
#[derive(Resource, Default)]
struct BlendPipeline {
    id: Option<CachedComputePipelineId>,
    told: bool,
}

/// scene_cube_blend.wesl's group: the two filtered cubes' level as 2D arrays, the shown
/// cube's level as a write-only storage array, and `t`.
fn blend_layout() -> BindGroupLayoutDescriptor {
    let level = TextureSampleType::Float { filterable: true };
    BindGroupLayoutDescriptor::new(
        "scene_cube_blend",
        &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (texture_2d_array(level), texture_2d_array(level), texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly), uniform_buffer::<Vec4>(false))),
    )
}

/// A view of one level of a cube texture as a 2D array of its six faces.
fn level_view(texture: &bevy::render::render_resource::Texture, level: u32) -> bevy::render::render_resource::TextureView {
    texture.create_view(&TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), base_mip_level: level, mip_level_count: Some(1), ..default() })
}

/// Write `mix(from, to, t)` into every level of the shown cube (module notes, "Fade"): one
/// compute dispatch a level, 8 x 8 texels a group, the six faces as the third dimension,
/// recorded before the cameras' passes (in `Render`, ahead of `RenderSystems::Render`, as
/// Bevy's own filter is) so the world camera reads this frame's mix. The filter is linear, so
/// mixing its results is the filter of the mixed captures and the filter itself runs once a
/// capture. Reports the fade's id once it wrote `t` = 1.
#[allow(clippy::too_many_arguments)]
fn blend_cubes(order: Res<Order>, shared: Res<RenderShared>, images: Res<RenderAssets<GpuImage>>, cache: Res<PipelineCache>, device: Res<RenderDevice>, queue: Res<RenderQueue>, mut pipeline: ResMut<BlendPipeline>, mut ctx: RenderContext) {
    let Some(blend) = order.blend else { return };
    let layout = blend_layout();
    let id = *pipeline.id.get_or_insert_with(|| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor { label: Some("scene_cube_blend".into()), layout: vec![layout.clone()], shader: BLEND_SHADER, entry_point: Some("blend".into()), ..default() })
    });
    if let CachedPipelineState::Err(e) = cache.get_compute_pipeline_state(id) {
        if !crate::pipeline_gate::retried(e) {
            if !pipeline.told {
                pipeline.told = true;
                error!("scene cube: the blend pipeline failed: {e}");
            }
            shared.0.blend_failed.store(true, Ordering::Release);
        }
        return;
    }
    let Some(compute) = cache.get_compute_pipeline(id) else { return };
    let (Some(from), Some(to), Some(shown)) = (images.get(blend.from), images.get(blend.to), images.get(blend.shown)) else { return };
    let levels = shown.texture_descriptor.mip_level_count;
    let same = |g: &GpuImage| g.texture_descriptor.size == shown.texture_descriptor.size && g.texture_descriptor.mip_level_count >= levels && g.texture_descriptor.format == shown.texture_descriptor.format;
    if !same(from) || !same(to) || shown.texture_descriptor.size.width != SIDE {
        return;
    }
    let mut t = UniformBuffer::from(Vec4::new(blend.t, 0.0, 0.0, 0.0));
    t.write_buffer(&device, &queue);
    let layout = cache.get_bind_group_layout(&layout);
    let groups: Vec<_> = (0..levels)
        .map(|level| {
            let (a, b, out) = (level_view(&from.texture, level), level_view(&to.texture, level), level_view(&shown.texture, level));
            device.create_bind_group("scene_cube_blend", &layout, &BindGroupEntries::sequential((&a, &b, &out, &t)))
        })
        .collect();
    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("scene_cube_blend"), timestamp_writes: None });
        pass.set_pipeline(compute);
        for (level, group) in groups.iter().enumerate() {
            let side = (SIDE >> level).max(1);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(side.div_ceil(8), side.div_ceil(8), 6);
        }
    }
    if blend.t >= 1.0 {
        shared.0.blended.fetch_max(blend.id, Ordering::AcqRel);
    }
}

/// The captured scene (module notes); added only by [`install`].
pub struct SceneCubePlugin {
    pub mode: Mode,
    /// What turned it on (the row, or the developer aid's value), for the start's line.
    pub source: String,
}

impl Plugin for SceneCubePlugin {
    fn build(&self, app: &mut App) {
        let shared = Arc::new(Shared::default());
        let (mode, source) = (self.mode, self.source.clone());
        app.insert_resource(SceneCube::new(mode, shared))
            .init_resource::<SceneCubeOrder>()
            .add_systems(Startup, move || info!("scene cube: switched on by {source} (captures on {}); acts once the world camera's synthetic reflection cube is attached", mode.name()))
            .add_systems(
                PostUpdate,
                drive
                    .after(TransformSystems::Propagate)
                    .before(VisibilitySystems::UpdateFrusta)
                    .before(SimulationLightSystems::UpdateDirectionalLightCascades),
            )
            .add_systems(PostUpdate, publish.after(drive).in_set(EnvironmentLightSystems::Publish))
            .add_systems(Last, report);
    }

    // In `finish`: main.rs adds this plugin before DefaultPlugins, so the render app does
    // not exist yet in `build` (found in the first run: the render systems were never added).
    fn finish(&self, app: &mut App) {
        // Here, not in `build`: the shader assets exist once the render plugins are in.
        load_internal_asset!(app, BLEND_SHADER, "scene_cube_blend.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/scene_cube_blend.wesl"));
        let shared = app.world().resource::<SceneCube>().shared.clone();
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .insert_resource(RenderShared(shared))
                .init_resource::<Order>()
                .add_systems(ExtractSchedule, extract_order)
                .init_resource::<BlendPipeline>()
                .add_systems(Render, (observe_filter, blend_cubes).after(RenderSystems::PrepareBindGroups).before(RenderSystems::Render))
                .add_systems(RenderGraph, copy_face.in_set(RenderGraphSystems::Render).after(camera_driver));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_assets::reflection_cube::world_direction;

    #[test]
    fn each_face_camera_looks_where_bevy_reads_its_texels() {
        for face in 0..6 {
            let r = face_rotation(face);
            for (s, t) in [(0.0, 0.0), (0.5, -0.25), (-0.75, 0.6), (0.9, 0.9)] {
                let seen = (r * Vec3::new(s, -t, -1.0)).normalize();
                let read = world_direction(face, s, t);
                assert!(seen.distance(read) < 1e-5, "face {face} at ({s}, {t}): camera {seen:?}, cube {read:?}");
            }
        }
    }

    #[test]
    fn face_rotations_are_proper() {
        for face in 0..6 {
            let m = Mat3::from_quat(face_rotation(face));
            assert!((m.determinant() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn the_switch_reads_off_moved_and_always() {
        assert_eq!(Mode::parse(None), None);
        assert_eq!(Mode::parse(Some("")), None);
        assert_eq!(Mode::parse(Some("0")), None);
        assert_eq!(Mode::parse(Some("OFF")), None);
        assert_eq!(Mode::parse(Some("1")), Some(Mode::Moved));
        assert_eq!(Mode::parse(Some("always")), Some(Mode::Always));
    }

    /// Idle and long after the last capture, nothing else due.
    fn idle() -> Due {
        Due { loaded: true, since_last: 10.0, ..Due::default() }
    }

    #[test]
    fn refreshes_wait_for_the_room_then_settle_move_or_always() {
        let m = Mode::Moved;
        assert_eq!(refresh_reason(m, Due { room_pending: true, loaded: false, first: true, ..idle() }), None, "the room's cells first");
        assert_eq!(refresh_reason(m, Due { room_pending: true, first: true, ..idle() }), Some(Reason::First));
        assert_eq!(refresh_reason(m, Due { room_pending: true, ..idle() }), Some(Reason::Room));
        assert_eq!(refresh_reason(m, Due { settle_due: true, ..idle() }), Some(Reason::Settle));
        assert_eq!(refresh_reason(m, Due { moved: MOVE_REFRESH, ..idle() }), None);
        assert_eq!(refresh_reason(m, Due { moved: MOVE_REFRESH + 1.0, ..idle() }), Some(Reason::Moved));
        assert_eq!(refresh_reason(m, idle()), None, "nothing due");
        assert_eq!(refresh_reason(Mode::Always, idle()), Some(Reason::Always));
    }

    #[test]
    fn a_change_of_light_captures_only_past_its_steps_and_its_interval() {
        let m = Mode::Moved;
        assert_eq!(refresh_reason(m, Due { light_moved: true, since_last: LIGHT_INTERVAL_SECS, ..idle() }), Some(Reason::Light));
        assert_eq!(refresh_reason(m, Due { light_moved: true, since_last: LIGHT_INTERVAL_SECS - 0.1, ..idle() }), None, "no more than one a LIGHT_INTERVAL_SECS");
        assert_eq!(refresh_reason(m, Due { light_moved: true, indoors: true, since_last: LIGHT_INTERVAL_SECS, ..idle() }), Some(Reason::Light), "indoors too");
        assert_eq!(refresh_reason(m, Due { light_moved: true, room_pending: true, loaded: false, ..idle() }), None, "a room load waits for its cells");
        const { assert!(LIGHT_INTERVAL_SECS >= 5.0, "several seconds") };
        // The threshold, on the synthetic cube's light (refills come in steps of 1/128).
        let noon = LightKey { colours: [Vec3::splat(0.5); 5], dir: Vec3::Y, lit: true };
        let step = |dc: f32, turn: f32| LightKey { colours: [Vec3::splat(0.5 + dc); 5], dir: Vec3::new(turn.to_radians().sin(), turn.to_radians().cos(), 0.0), lit: true };
        assert!(!light_moved(&step(3.0 / 128.0, 0.0), &noon), "a few refill steps are no capture");
        assert!(light_moved(&step(LIGHT_STEP + 0.01, 0.0), &noon));
        assert!(!light_moved(&step(0.0, LIGHT_DEGREES - 1.0), &noon), "the sun's few degrees are no capture");
        assert!(light_moved(&step(0.0, LIGHT_DEGREES + 1.0), &noon));
        let night = LightKey { lit: false, ..noon };
        assert!(!light_moved(&LightKey { dir: Vec3::X, ..night }, &night), "the direction of no light does not count");
    }

    #[test]
    fn indoors_there_are_no_move_captures_and_a_new_box_captures() {
        let m = Mode::Moved;
        assert_eq!(refresh_reason(m, Due { indoors: true, moved: 10.0 * MOVE_REFRESH, ..idle() }), None, "walking around a room captures nothing");
        assert_eq!(refresh_reason(m, Due { indoors: true, box_moved: true, ..idle() }), Some(Reason::Box));
        assert_eq!(refresh_reason(m, Due { indoors: true, box_moved: true, since_last: MIN_GAP_SECS - 0.01, ..idle() }), None, "the gap holds for it too");
        assert_eq!(refresh_reason(m, Due { box_moved: true, ..idle() }), None, "outdoors there is no box");
    }

    #[test]
    fn outdoors_the_rules_are_as_before() {
        let m = Mode::Moved;
        assert_eq!(refresh_reason(m, Due { moved: MOVE_REFRESH + 1.0, ..idle() }), Some(Reason::Moved));
        assert_eq!(refresh_reason(m, Due { moved: MOVE_REFRESH + 1.0, light_moved: true, since_last: LIGHT_INTERVAL_SECS, ..idle() }), Some(Reason::Moved), "one capture for both, as a move");
        assert_eq!(refresh_reason(m, Due { room_pending: true, first: true, ..idle() }), Some(Reason::First));
    }

    #[test]
    fn a_retake_comes_after_the_room_and_the_settle_and_only_once_no_pipeline_compiles() {
        let m = Mode::Moved;
        assert_eq!(refresh_reason(m, Due { retake: true, ..idle() }), Some(Reason::Ready));
        assert_eq!(refresh_reason(m, Due { retake: true, since_last: 0.0, ..idle() }), Some(Reason::Ready), "the flat cube is not kept for the gap");
        assert_eq!(refresh_reason(m, Due { retake: true, indoors: true, ..idle() }), Some(Reason::Ready), "indoors too");
        assert_eq!(refresh_reason(m, Due { retake: true, room_pending: true, ..idle() }), Some(Reason::Room), "a pending room comes first");
        assert_eq!(refresh_reason(m, Due { retake: true, room_pending: true, loaded: false, ..idle() }), None, "and waits for its cells");
        assert_eq!(refresh_reason(m, Due { retake: true, settle_due: true, ..idle() }), Some(Reason::Settle), "the settle takes the view again anyway");
        assert_eq!(refresh_reason(m, Due { retake: true, moved: MOVE_REFRESH + 1.0, ..idle() }), Some(Reason::Ready), "one capture for both");
        // Due only once the gate counts no pipeline still to be ready.
        assert!(retake_due(true, 0));
        assert!(!retake_due(true, 3), "not while pipelines compile");
        assert!(!retake_due(false, 0), "nothing marked");
        assert_eq!(Reason::ALL.last(), Some(&Reason::Ready), "last, so the summary's earlier counts keep their places");
    }

    fn room(source: BoxSource, centre: Vec3, half: Vec3) -> (BoxSource, RoomBox) {
        (source, RoomBox { centre, axes: Mat3::IDENTITY, half })
    }

    #[test]
    fn a_box_counts_as_another_only_materially() {
        let saloon = room(BoxSource::Rays, Vec3::ZERO, Vec3::new(500.0, 600.0, 128.0));
        let wobble = room(BoxSource::Rays, Vec3::new(120.0, 0.0, 0.0), Vec3::new(520.0, 560.0, 128.0));
        assert!(!room_moved(Some(&wobble), Some(&saloon)), "the rays hitting a table: the same room");
        let next = room(BoxSource::Rays, Vec3::new(700.0, 0.0, 0.0), Vec3::new(300.0, 300.0, 128.0));
        assert!(room_moved(Some(&next), Some(&saloon)), "the next room of the cell");
        let resized = room(BoxSource::Rays, Vec3::ZERO, Vec3::new(500.0, 200.0, 128.0));
        assert!(room_moved(Some(&resized), Some(&saloon)), "a size changed by more than ROOM_SIZE_SHARE");
        let marker = room(BoxSource::Marker(7), Vec3::ZERO, Vec3::new(500.0, 600.0, 128.0));
        assert!(room_moved(Some(&marker), Some(&saloon)), "another source");
        assert!(room_moved(Some(&room(BoxSource::Marker(8), Vec3::ZERO, Vec3::new(500.0, 600.0, 128.0))), Some(&marker)), "another marker");
        assert!(room_moved(Some(&saloon), None) && room_moved(None, Some(&saloon)) && !room_moved(None, None));
        let small = room(BoxSource::Rays, Vec3::ZERO, Vec3::new(100.0, 100.0, 128.0));
        assert!(!room_moved(Some(&room(BoxSource::Rays, Vec3::new(ROOM_MOVE_MIN - 1.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 128.0))), Some(&small)), "at least ROOM_MOVE_MIN even in a small room");
        assert_eq!(anchor_room(Some(room(BoxSource::Default, Vec3::ZERO, Vec3::ONE))), None, "the default box follows the eye and anchors nothing");
        // Inside the anchored box the room is the same, whatever is measured now.
        assert!(!room_left(Vec3::new(400.0, -500.0, 0.0), Some(&next), Some(&saloon)), "another box measured, the eye still in the anchored one");
        assert!(!room_left(Vec3::new(500.0 + ROOM_STAY_MARGIN - 1.0, 0.0, 0.0), Some(&next), Some(&saloon)), "within the margin");
        assert!(room_left(Vec3::new(700.0, 0.0, 0.0), Some(&next), Some(&saloon)), "outside it, in another room");
        assert!(!room_left(Vec3::new(700.0, 0.0, 0.0), Some(&wobble), Some(&saloon)), "outside it, but the room measured is the same");
        assert!(room_left(Vec3::ZERO, Some(&saloon), None), "no anchor yet");
        assert!(anchor_room(Some(saloon)).is_some());
    }

    #[test]
    fn the_capture_point_sits_at_eye_height_inside_the_room() {
        let eye_height = crate::reflection_sky::EYE_HEIGHT;
        // The saloon of the logs: 995 x 1208 x 257 game units, here in Bevy axes (height on Y).
        let r = crate::reflection_sky::box_from_game(Vec3::new(100.0, 200.0, 128.5), Mat3::IDENTITY, Vec3::new(497.5, 604.0, 128.5));
        let p = room_point(&r);
        let floor = r.centre - r.axes.col(2) * r.half.z;
        assert!(((p - floor).dot(r.axes.col(2)) - eye_height).abs() < 1e-3, "a standing eye's height over the floor");
        assert!(((p - r.centre) - r.axes.col(2) * (p - r.centre).dot(r.axes.col(2))).length() < 1e-3, "the centre across");
        assert!(r.contains(p, 0.0));
        // A low box: no higher than its middle, inside floor and ceiling.
        let low = crate::reflection_sky::box_from_game(Vec3::ZERO, Mat3::IDENTITY, Vec3::new(200.0, 200.0, 40.0));
        assert!((room_point(&low) - low.centre).length() < 1e-3, "a box lower than two eye heights: its middle");
        let flat = crate::reflection_sky::box_from_game(Vec3::ZERO, Mat3::IDENTITY, Vec3::new(200.0, 200.0, 4.0));
        assert!(flat.contains(room_point(&flat), 0.0));
    }

    #[test]
    fn the_capture_point_stays_where_the_eye_can_see() {
        let (eye, point) = (Vec3::ZERO, Vec3::new(300.0, 0.0, 0.0));
        assert_eq!(pull_in(eye, point, None), point, "nothing in the way");
        assert_eq!(pull_in(eye, point, Some(400.0)), point, "a hit beyond the point");
        assert!((pull_in(eye, point, Some(100.0)) - Vec3::new(100.0 - POINT_MARGIN, 0.0, 0.0)).length() < 1e-3, "short of a pillar");
        assert_eq!(pull_in(eye, point, Some(4.0)), eye, "never behind the eye");
    }

    #[test]
    fn scene_is_not_chosen_by_default_and_needs_the_reflections_row() {
        use crate::graphics::{Graphics, Preset, Reflections};
        assert_eq!(Graphics::preset(Preset::Vanilla).reflections(), Reflections::SkyAndRoom);
        assert_eq!(Graphics::preset(Preset::Enhanced).reflections(), Reflections::SkyAndRoom);
        assert_eq!(run_mode(false, true, true, None), None, "off by default");
        assert_eq!(run_mode(true, true, true, None), Some(Mode::Moved));
        assert_eq!(run_mode(true, false, true, None), None, "needs Reflections on authored materials");
        assert_eq!(run_mode(true, true, false, None), None, "and Authored materials");
        // The developer aid overrides the row both ways.
        assert_eq!(run_mode(false, true, true, Some("always")), Some(Mode::Always));
        assert_eq!(run_mode(false, false, false, Some("1")), Some(Mode::Moved));
        assert_eq!(run_mode(true, true, true, Some("off")), None);
    }

    /// #6467 slice 3a (replaces `physical_lighting_adds_no_capture`): the lighting is no longer
    /// an input, so the row's Scene and the developer aid install the capture under Physical
    /// lighting as they do with the display-value lighting; the rows alone decide.
    #[test]
    fn the_rows_alone_decide_the_capture() {
        assert_eq!(run_mode(true, true, true, None), Some(Mode::Moved), "the row's Scene");
        assert_eq!(run_mode(false, true, true, Some("always")), Some(Mode::Always), "the developer aid");
        assert_eq!(run_mode(false, true, true, Some("1")), Some(Mode::Moved));
        assert_eq!(run_mode(true, true, false, None), None, "Authored materials off");
        assert_eq!(run_mode(true, true, true, Some("off")), None, "the aid turned it off");
    }

    /// One start line says why a run that asked for the capture has none, and only then. Since
    /// #6467 slice 3a the only reason left is Authored materials off; Physical lighting is no
    /// reason (its line is gone).
    #[test]
    fn a_start_that_asked_for_the_capture_says_why_it_has_none() {
        // Captures, or did not ask: no line.
        assert_eq!(off_reason(true, true, true, None), None, "Scene captures, in either lighting");
        assert_eq!(off_reason(false, true, true, None), None, "Sky and room did not ask");
        assert_eq!(off_reason(false, false, false, None), None, "Off did not ask");
        assert_eq!(off_reason(true, true, true, Some("off")), None, "the aid turned it off");
        assert_eq!(off_reason(false, true, true, Some("1")), None, "the aid captures");
        assert_eq!(off_reason(false, true, true, Some("always")), None, "the aid captures, in either lighting");
        // Asked and not captured.
        assert_eq!(off_reason(true, true, false, None), Some(OFF_NEEDS_AUTHORED), "without Authored materials nothing reflects");
    }

    #[test]
    fn off_nothing_is_registered() {
        let mut app = App::new();
        install(&mut app, None, "the row");
        assert!(!app.world().contains_resource::<SceneCube>());
        assert!(!app.world().contains_resource::<SceneCubeOrder>());
        assert!(!app.is_plugin_added::<SceneCubePlugin>());
        let mut on = App::new();
        install(&mut on, Some(Mode::Moved), "the row");
        assert!(on.is_plugin_added::<SceneCubePlugin>() && on.world().contains_resource::<SceneCube>());
    }

    /// The shown capture's room is left without a room probe (reflection_sky.rs `wanted_probes`)
    /// only when the capture is installed, as main.rs sets the reflection sky's plugin from
    /// `run_mode`: not without Authored materials or with Sky and room, where the synthetic cube
    /// and every near room's probe stay as they were. Since #6467 slice 3a the lighting is no
    /// input: Scene under Physical lighting is installed as Scene is (it was not before).
    #[test]
    fn the_shown_captures_room_is_left_to_it_only_when_it_is_installed() {
        use crate::reflection_sky::{ReflectionSky, ReflectionSkyPlugin};
        for (row, authored, aid, installed, what) in [
            (true, true, None, true, "Scene, in either lighting"),
            (true, false, None, false, "Scene without Authored materials"),
            (false, true, None, false, "Sky and room"),
            (true, true, Some("off"), false, "the aid turned it off"),
            (false, true, Some("1"), true, "the aid over Sky and room"),
        ] {
            let mut app = App::new();
            app.add_plugins(ReflectionSkyPlugin { row: true, authored, scene: run_mode(row, true, authored, aid).is_some() });
            assert_eq!(app.world().resource::<ReflectionSky>().scene, installed, "{what}");
        }
    }

    /// A room's first capture, shown: the shown cube holds filtered cube 0.
    fn shown_once() -> Shown {
        let mut s = Shown::default();
        assert_eq!(s.start(0.0, 1, false, Anchor::Eye), Some(0));
        assert!(s.finish(0.0, 1).is_some());
        s
    }

    /// The room a capture leaves without a probe (reflection_sky.rs `wanted_probes`): the shown
    /// capture's room marker, the old one's through a fade, the new one's once it completes;
    /// none for a capture anchored by the rays, the eye or outdoors.
    #[test]
    fn the_shown_captures_room_is_the_old_one_until_the_fade_completes() {
        let (a, b) = (Anchor::Room(BoxSource::Marker(0x000E_3498)), Anchor::Room(BoxSource::Marker(0x000E_3499)));
        let mut s = Shown::default();
        assert_eq!(s.room(), None, "nothing shown yet");
        s.start(0.0, 1, false, a);
        assert_eq!(s.room(), None, "the first capture is shown only once the render world wrote it");
        s.finish(0.0, 1).expect("shown at once");
        assert_eq!(s.room(), Some(0x000E_3498));
        s.start(10.0, 2, false, b);
        assert_eq!(s.room(), Some(0x000E_3498), "through the fade the old capture's room");
        assert_eq!(s.finish(10.0 + FADE_SECS / 2.0, 2), None);
        assert_eq!(s.room(), Some(0x000E_3498), "half way still");
        s.finish(10.0 + FADE_SECS, 2).expect("done");
        assert_eq!(s.room(), Some(0x000E_3499), "the new capture's room once it completes");
        s.start(20.0, 3, false, Anchor::Room(BoxSource::Rays));
        s.finish(20.0 + FADE_SECS, 3).expect("done");
        assert_eq!(s.room(), None, "a capture anchored by the rays: no room left out");
        for anchor in [Anchor::RoomEye, Anchor::Eye] {
            s.start(30.0, 4, true, anchor);
            s.finish(30.0, 4).expect("done");
            assert_eq!(s.room(), None, "{anchor}");
        }
        s.room_changed();
        assert_eq!(s.room(), None, "a change of room keeps nothing");
    }

    /// What is published for the room probes: the shown capture's room only while it is bound.
    #[test]
    fn only_a_bound_capture_leaves_its_room_without_a_probe() {
        use crate::reflection_sky::ShownCaptureRoom;
        let mut app = App::new();
        let mut state = SceneCube::new(Mode::Moved, Arc::new(Shared::default()));
        state.shown.start(0.0, 1, false, Anchor::Room(BoxSource::Marker(7)));
        state.shown.finish(0.0, 1).expect("shown");
        let shown_cube = Assets::<Image>::default().add(Image::default());
        state.shown_cube = shown_cube.clone();
        // Three captures started, two finished: the finished ones are published, as the scene
        // cube's summary counts them.
        state.refresh = 3;
        state.refreshes[0] = 2;
        app.insert_resource(state).init_resource::<ShownCaptureRoom>().init_resource::<CapturedLight>().add_systems(Update, publish);
        app.update();
        assert_eq!(*app.world().resource::<ShownCaptureRoom>(), ShownCaptureRoom(None), "not bound: the synthetic cube, nobody left out");
        assert_eq!(app.world().resource::<CapturedLight>().bound, None);
        app.world_mut().resource_mut::<SceneCube>().bound = Some(Entity::PLACEHOLDER);
        app.update();
        assert_eq!(*app.world().resource::<ShownCaptureRoom>(), ShownCaptureRoom(Some(7)));
        assert_eq!(app.world().resource::<CapturedLight>().bound, Some((Entity::PLACEHOLDER, shown_cube)), "the bound capture, for environment_light.rs");
        assert_eq!(app.world().resource::<CapturedLight>().refresh, 2, "the finished refreshes, not the started ones");
        app.world_mut().resource_mut::<SceneCube>().bound = None;
        app.update();
        assert_eq!(*app.world().resource::<ShownCaptureRoom>(), ShownCaptureRoom(None), "a fall-back to the synthetic cube");
        assert_eq!(app.world().resource::<CapturedLight>().bound, None, "a fall-back: environment_light.rs shows the synthetic cube");
    }

    #[test]
    fn a_rooms_first_capture_switches_at_once() {
        let mut s = Shown::default();
        assert_eq!(s.spare(), 0);
        assert_eq!(s.start(10.0, 1, false, Anchor::Eye), Some(0));
        assert_eq!(s.order(10.0), Some((0, 0, 1.0)), "nothing to fade from: the new capture whole");
        assert_eq!(s.finish(10.0, 0), None, "not before the render world wrote it");
        assert_eq!(s.finish(10.0, 1).map(|f| f.secs), Some(0.0));
        assert_eq!((s.cur, s.fade), (Some(0), None));
        assert_eq!(s.spare(), 1, "the next capture goes into the other cube");
    }

    #[test]
    fn a_fade_starts_progresses_and_completes() {
        let mut s = shown_once();
        assert_eq!(s.start(100.0, 2, false, Anchor::Eye), Some(1));
        assert_eq!(s.order(100.0), Some((0, 1, 0.0)), "starts on the shown capture");
        let (_, _, half) = s.order(100.0 + FADE_SECS / 2.0).unwrap();
        assert!((half - 0.5).abs() < 1e-6);
        assert_eq!(s.finish(100.0 + FADE_SECS / 2.0, 2), None, "half way");
        assert_eq!(s.order(100.0 + 2.0 * FADE_SECS), Some((0, 1, 1.0)), "held at 1 past its end");
        assert_eq!(s.finish(100.0 + FADE_SECS, 1), None, "the render world has not written t = 1 for this fade yet");
        let done = s.finish(100.0 + FADE_SECS, 2).expect("done");
        assert_eq!((done.from, done.to, done.secs), (Some(0), 1, FADE_SECS));
        assert_eq!((s.cur, s.fade, s.spare()), (Some(1), None, 0));
    }

    #[test]
    fn no_capture_starts_or_lands_while_a_fade_runs() {
        let mut s = shown_once();
        s.start(5.0, 2, false, Anchor::Eye);
        assert!(!s.can_capture(), "the next capture waits for the fade's end");
        assert_eq!(s.start(5.1, 3, false, Anchor::Eye), None, "and a finished one could not start a second fade");
        assert_eq!(s.order(5.1).map(|(a, b, _)| (a, b)), Some((0, 1)), "the running fade is untouched");
        s.finish(5.0 + FADE_SECS, 2).expect("done");
        assert!(s.can_capture());
        assert_eq!(s.start(6.0, 3, false, Anchor::Eye), Some(0), "then from the new capture to the next");
        assert_eq!(s.order(6.0), Some((1, 0, 0.0)));
    }

    #[test]
    fn a_room_change_during_a_fade_drops_it() {
        let mut s = shown_once();
        s.start(5.0, 2, false, Anchor::Eye);
        s.room_changed();
        assert_eq!(s, Shown::default(), "nothing of the place left is kept");
        assert!(s.can_capture());
        assert_eq!(s.start(9.0, 3, false, Anchor::Eye).and(s.fade).map(|f| f.secs), Some(0.0), "the new room's first capture switches at once");
    }

    #[test]
    fn the_cost_mode_switches_at_once() {
        let mut s = shown_once();
        s.start(5.0, 2, true, Anchor::Eye);
        assert_eq!(s.order(5.0), Some((0, 1, 1.0)));
        assert!(s.finish(5.0, 2).is_some());
    }

    #[test]
    fn the_fade_is_as_long_as_the_gap_and_the_cube_has_its_levels() {
        assert!((FADE_SECS - MIN_GAP_SECS).abs() < 1e-9, "while moving the reflection keeps gliding, never rests then steps");
        assert_eq!(LEVELS, 8, "128 down to 1, as Bevy's filter makes them");
    }

    #[test]
    fn copied_faces_belong_to_their_refresh() {
        assert_eq!(copied_mask(3 << 8 | 0b101, 3), 0b101);
        assert_eq!(copied_mask(3 << 8 | 0b101, 4), 0);
    }

    /// Spawn a world camera holding a ready synthetic reflection cube and its light, written at
    /// once by environment_light.rs (the light's one writer; [`drive_app`] adds it).
    fn spawn_fly_cam(world: &mut World) -> Entity {
        use bevy::ecs::system::RunSystemOnce;
        let mut cube = ReflectionCube::new(&mut world.resource_mut::<Assets<Image>>());
        cube.set_levels(Vec::new());
        reflection_cube::test_support::mark_uploaded(&cube);
        let fly = world
            .spawn((
                FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 },
                Camera3d::default(),
                GlobalTransform::IDENTITY,
                Projection::Perspective(PerspectiveProjection::default()),
                cube,
            ))
            .id();
        world.run_system_once(crate::environment_light::write_lights).expect("the environment light writer runs");
        let light = world.get::<EnvironmentMapLight>(fly).expect("the synthetic cube's light on the world camera");
        let cube = world.get::<ReflectionCube>(fly).expect("the synthetic cube");
        assert_eq!(light.specular_map.id(), cube.specular.id(), "the synthetic cube's light");
        fly
    }

    /// A minimal app running [`drive`] with a world camera holding a ready synthetic cube, with
    /// the display-value lighting.
    fn drive_app(initial_slot: crate::place_layers::Slot) -> (App, Entity) {
        drive_app_lit(initial_slot, crate::environment_light::Lighting::Display)
    }

    /// [`drive_app`] under `lighting`. Under Physical lighting the sky's cubes are not
    /// published ([`publish_sky`] does it), so the world camera holds the synthetic pair
    /// (black diffuse, the cube's specular), the Physical row's last pair.
    fn drive_app_lit(initial_slot: crate::place_layers::Slot, lighting: crate::environment_light::Lighting) -> (App, Entity) {
        let mut app = App::new();
        let shared = Arc::new(Shared::default());
        shared.filter.store(1, Ordering::Release);
        app.insert_resource(SceneCube::new(Mode::Moved, shared))
            .init_resource::<SceneCubeOrder>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Time<Real>>()
            .insert_resource(crate::place_layers::PlaceSlots { current: initial_slot, staged: None })
            .add_systems(Update, drive);
        // The world camera's light, written as in the game (main.rs): the given lighting, both
        // rows and the scene cube on, a reflecting set, the reflection gate installed.
        use crate::environment_light::{EnvironmentLightPlugin, EnvironmentLightRun, Rows};
        app.add_plugins(EnvironmentLightPlugin(EnvironmentLightRun {
            lighting,
            rows: Rows { reflections: true, authored: true, scene: true },
            reflecting_sets: true,
            gate: || reflection_cube::GateState::Installed,
        }));
        let fly = spawn_fly_cam(app.world_mut());
        (app, fly)
    }

    /// [`drive_app`] with a filled outdoor `ReflectionSky`, run once: the capture camera is
    /// made (`Phase::On`) and nothing captured yet.
    fn sky_app() -> (App, Entity) {
        let (mut app, fly) = drive_app(crate::place_layers::Slot::A);
        let mut sky = crate::reflection_sky::ReflectionSky::default();
        sky.set_shown_for_test(crate::reflection_sky::ShownFill {
            fills: 1,
            indoors: false,
            cell: None,
            room: None,
            light: LightKey { colours: [Vec3::splat(0.5); 5], dir: Vec3::Y, lit: true },
        });
        app.insert_resource(sky);
        app.update();
        (app, fly)
    }

    /// Start a capture app with a filled outdoor `ReflectionSky` and place it in `stage`
    /// (`!has_result`, `settle_at = None`, `room_pending = false`, `refresh = 1`). When
    /// `stage` is `Stage::Filtering { into, .. }`, installs `GeneratedEnvironmentMapLight` on
    /// `filters[into]` and returns that filter entity.
    fn in_flight_app(stage: Stage) -> (App, Entity, Option<Entity>) {
        let (mut app, fly) = sky_app();
        let filter_and_raw = {
            let mut state = app.world_mut().resource_mut::<SceneCube>();
            assert_eq!(state.phase, Phase::On);
            state.room_pending = false;
            state.has_result = false;
            state.settle_at = None;
            state.refresh = 1;
            state.stage = stage;
            match stage {
                Stage::Filtering { into, .. } => Some((state.filters.expect("filter entities")[into], state.raw.clone())),
                _ => None,
            }
        };
        let filter = filter_and_raw.map(|(entity, raw)| {
            app.world_mut().entity_mut(entity).insert(GeneratedEnvironmentMapLight {
                environment_map: raw,
                intensity: reflection_cube::light_unit(),
                ..default()
            });
            assert!(app.world().get::<GeneratedEnvironmentMapLight>(entity).is_some());
            entity
        });
        (app, fly, filter)
    }

    /// `SceneCubeCamera` carries `SlotAware`, starts on the active slot on its spawn frame,
    /// and remaps across slots A, B and C while keeping `FLAT_CLOUD_LAYER` (#8334).
    #[test]
    fn scene_cube_camera_follows_place_slots_and_keeps_flat_clouds() {
        use crate::place_layers::{follow, PlaceSlots, Slot, SlotAware};
        let clouds = crate::volumetric_clouds::FLAT_CLOUD_LAYER;

        for initial in [Slot::A, Slot::B, Slot::C] {
            let (mut app, _) = drive_app(initial);
            app.update();
            let cam = app.world().resource::<SceneCube>().camera.expect("capture camera spawned");
            assert!(app.world().get::<SlotAware>(cam).is_some(), "carries SlotAware in {initial:?}");
            assert!(app.world().get::<EnvironmentMapLight>(cam).is_none(), "no light with the display-value lighting (#6467 slice 3a)");
            assert_eq!(
                app.world().get::<RenderLayers>(cam),
                Some(&RenderLayers::from_layers(&[initial.place(), clouds])),
                "initialized directly on {initial:?} on spawn frame"
            );
        }

        let (mut app, _) = drive_app(Slot::A);
        app.update();
        let cam = app.world().resource::<SceneCube>().camera.expect("capture camera spawned");
        let mut follow_schedule = Schedule::default();
        follow_schedule.add_systems(follow);
        for slot in [Slot::A, Slot::B, Slot::C, Slot::A] {
            app.world_mut().insert_resource(PlaceSlots { current: slot, staged: None });
            follow_schedule.run(app.world_mut());
            assert_eq!(
                app.world().get::<RenderLayers>(cam),
                Some(&RenderLayers::from_layers(&[slot.place(), clouds])),
                "remapped to {slot:?}"
            );
        }
    }

    /// The sky's cubes published as physical_ibl.rs publishes them (environment_light.rs
    /// `SkyLight`), at the default preset.
    fn publish_sky(app: &mut App) -> (Handle<Image>, Handle<Image>) {
        let cubes = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            (images.add(Image::default()), images.add(Image::default()))
        };
        *app.world_mut().resource_mut::<crate::environment_light::SkyLight>() = crate::environment_light::SkyLight { cubes: Some(cubes.clone()), rebuilds: 1, scale: 1.0 };
        cubes
    }

    /// The synthetic cube's last fill, outdoors (reflection_sky.rs `ShownFill`): what makes the
    /// room's first capture due.
    fn outdoor_fill(app: &mut App) {
        let mut sky = crate::reflection_sky::ReflectionSky::default();
        sky.set_shown_for_test(crate::reflection_sky::ShownFill {
            fills: 1,
            indoors: false,
            cell: None,
            room: None,
            light: LightKey { colours: [Vec3::splat(0.5); 5], dir: Vec3::Y, lit: true },
        });
        app.insert_resource(sky);
    }

    fn capture_light(app: &App) -> Option<EnvironmentMapLight> {
        let cam = app.world().resource::<SceneCube>().camera.expect("capture camera spawned");
        app.world().get::<EnvironmentMapLight>(cam).cloned()
    }

    fn capture_active(app: &App) -> bool {
        let cam = app.world().resource::<SceneCube>().camera.expect("capture camera spawned");
        app.world().get::<Camera>(cam).expect("a camera").is_active
    }

    /// #6467 slice 3a: under Physical lighting the capture camera holds the published sky's
    /// cubes at `light_unit()` from the frame it is spawned in (the writer runs after `drive`),
    /// and the room's first capture draws its first face on the next frame.
    #[test]
    fn under_physical_lighting_the_capture_camera_is_lit_by_the_sky() {
        let (mut app, fly) = drive_app_lit(crate::place_layers::Slot::A, crate::environment_light::Lighting::Physical);
        let (sky_d, sky_s) = publish_sky(&mut app);
        outdoor_fill(&mut app);
        app.update();
        assert_eq!(app.world().resource::<SceneCube>().phase, Phase::On);
        let world = app.world().get::<EnvironmentMapLight>(fly).expect("the world camera's light");
        let cube = app.world().get::<ReflectionCube>(fly).expect("the synthetic cube");
        assert_eq!((world.diffuse_map.clone(), world.specular_map.id()), (sky_d.clone(), cube.specular.id()), "the synthetic specular beside the sky's diffuse");
        let env = capture_light(&app).expect("the capture camera's light, in its spawn frame");
        assert_eq!((env.diffuse_map, env.specular_map, env.intensity), (sky_d, sky_s, reflection_cube::light_unit()));
        app.update();
        let state = app.world().resource::<SceneCube>();
        assert!(matches!(state.stage, Stage::Capturing { scheduled: 1, .. }), "{:?}", state.stage);
        assert_eq!(state.faces, 1);
        assert!(capture_active(&app));
    }

    /// #6467 slice 3a: under Physical lighting the capture passes the wait on the synthetic pair
    /// (black diffuse; `attached` compares the specular only), which needs no sky; the light
    /// guard then holds every face
    /// (camera inactive, none drawn) until the sky's cubes are published and the capture camera
    /// holds them, and the waiting is told once after `LIGHT_WAIT_FRAMES`.
    #[test]
    fn under_physical_lighting_no_face_is_drawn_before_the_capture_camera_holds_its_light() {
        let (mut app, fly) = drive_app_lit(crate::place_layers::Slot::A, crate::environment_light::Lighting::Physical);
        outdoor_fill(&mut app);
        app.update();
        assert_eq!(app.world().resource::<SceneCube>().phase, Phase::On, "the wait passed without the sky");
        let world = app.world().get::<EnvironmentMapLight>(fly).expect("the world camera's light");
        let cube = app.world().get::<ReflectionCube>(fly).expect("the synthetic cube");
        assert_eq!((world.diffuse_map.id(), world.specular_map.id()), (cube.diffuse.id(), cube.specular.id()), "the synthetic pair");
        assert!(capture_light(&app).is_none(), "no sky, no light on the capture camera");
        for _ in 0..LIGHT_WAIT_FRAMES + 1 {
            app.update();
        }
        {
            let state = app.world().resource::<SceneCube>();
            assert!(matches!(state.stage, Stage::Capturing { scheduled: 0, .. }), "the capture is due and held: {:?}", state.stage);
            assert_eq!(state.faces, 0, "no face drawn");
            assert!(state.told_light_wait, "told once after {LIGHT_WAIT_FRAMES} frames");
        }
        assert!(!capture_active(&app));
        publish_sky(&mut app);
        app.update();
        assert!(capture_light(&app).is_some(), "the writer lit it after drive");
        assert_eq!(app.world().resource::<SceneCube>().faces, 0, "drive ran before the writer");
        app.update();
        assert_eq!(app.world().resource::<SceneCube>().faces, 1, "the first face once the light is on");
        assert!(capture_active(&app));
    }

    /// Early returns during `Stage::Filtering` (`blend_failed`) and during `Stage::Capturing`
    /// or `Stage::Filtering` (missing `FlyCam`, missing synthetic cube) remove
    /// `GeneratedEnvironmentMapLight`, reset to `Stage::Idle` without resuming stale partial
    /// faces, and re-arm `room_pending` when `!has_result` so capture resumes once the camera
    /// or synthetic cube returns (#8334).
    #[test]
    fn early_returns_during_capture_or_filtering_clean_up_and_rearm_room_pending() {
        // Blend pipeline failure during filtering enters Phase::Off and drops the filter.
        let (mut app, _, filter) = in_flight_app(Stage::Filtering { since: 1, into: 0 });
        let filter = filter.expect("filter entity");
        app.world().resource::<SceneCube>().shared.blend_failed.store(true, Ordering::Release);
        app.update();
        assert!(app.world().get::<GeneratedEnvironmentMapLight>(filter).is_none(), "blend failure drops the filter");
        assert_eq!(app.world().resource::<SceneCube>().stage, Stage::Idle);
        assert!(matches!(app.world().resource::<SceneCube>().phase, Phase::Off(_)));

        // Recoverable interruptions, with no result yet and with one shown (an aborted settle
        // capture drawn from elsewhere, whose start consumed `settle_at`): both
        // Stage::Capturing and Stage::Filtering reset to Idle, clear any active filter light,
        // re-arm room_pending, and resume a fresh capture of the current room, from the eye,
        // when FlyCam / synthetic cube returns.
        let cases = [false, true].into_iter().flat_map(|has_result| {
            [
                ("capturing", Stage::Capturing { scheduled: 0b00_0111, last: 1 }, has_result),
                ("filtering", Stage::Filtering { since: 1, into: 1 }, has_result),
            ]
        });
        let in_flight = |stage: Stage, has_result: bool| {
            let (mut app, fly, filter) = in_flight_app(stage);
            if has_result {
                let mut state = app.world_mut().resource_mut::<SceneCube>();
                state.has_result = true;
                state.reason = Some(Reason::Settle);
                state.point = Vec3::splat(1000.0);
            }
            (app, fly, filter)
        };
        let resumed_for_this_room = |app: &App, label: &str, has_result: bool| {
            let state = app.world().resource::<SceneCube>();
            assert_eq!(state.reason, Some(Reason::Room), "{label} (result {has_result}): a capture of the current room");
            assert_eq!(state.point, Vec3::ZERO, "{label} (result {has_result}): drawn from the eye");
        };
        for (label, stage, has_result) in cases {
            // Missing FlyCam.
            let (mut app, fly, filter) = in_flight(stage, has_result);
            app.world_mut().despawn(fly);
            app.update();
            if let Some(f) = filter {
                assert!(app.world().get::<GeneratedEnvironmentMapLight>(f).is_none(), "{label}: missing FlyCam drops filter");
            }
            {
                let state = app.world().resource::<SceneCube>();
                assert_eq!(state.stage, Stage::Idle, "{label}: missing FlyCam resets to Idle");
                assert!(state.room_pending, "{label}: missing FlyCam re-arms room_pending");
            }
            spawn_fly_cam(app.world_mut());
            app.update();
            {
                let state = app.world().resource::<SceneCube>();
                assert!(matches!(state.stage, Stage::Capturing { scheduled: 1, .. }), "{label}: fresh capture resumes after FlyCam returns, got {:?}", state.stage);
                assert_eq!(state.refresh, 2, "{label}: new refresh started");
                assert!(!state.room_pending, "{label}: room_pending consumed on resume");
            }
            resumed_for_this_room(&app, label, has_result);

            // Missing synthetic cube on FlyCam.
            let (mut app, fly, filter) = in_flight(stage, has_result);
            let saved_cube = app.world().get::<ReflectionCube>(fly).expect("synthetic cube").clone();
            app.world_mut().entity_mut(fly).remove::<ReflectionCube>();
            app.update();
            if let Some(f) = filter {
                assert!(app.world().get::<GeneratedEnvironmentMapLight>(f).is_none(), "{label}: missing synthetic cube drops filter");
            }
            {
                let state = app.world().resource::<SceneCube>();
                assert_eq!(state.stage, Stage::Idle, "{label}: missing synthetic cube resets to Idle");
                assert!(state.room_pending, "{label}: missing synthetic cube re-arms room_pending");
            }
            app.world_mut().entity_mut(fly).insert(saved_cube);
            app.update();
            {
                let state = app.world().resource::<SceneCube>();
                assert!(matches!(state.stage, Stage::Capturing { scheduled: 1, .. }), "{label}: fresh capture resumes after synthetic cube returns, got {:?}", state.stage);
                assert_eq!(state.refresh, 2, "{label}: new refresh started");
                assert!(!state.room_pending, "{label}: room_pending consumed on resume");
            }
            resumed_for_this_room(&app, label, has_result);
        }
    }

    /// Advance real time by `secs` and run one frame.
    fn step(app: &mut App, secs: f64) {
        app.world_mut().resource_mut::<Time<Real>>().update_with_duration(std::time::Duration::from_secs_f64(secs));
        app.update();
    }

    /// Play the render world's part for the capture under way (every face copied, the filter
    /// run, the fade written at 1) until it is finished (`Stage::Idle`).
    fn finish_capture(app: &mut App) {
        for _ in 0..40 {
            let (refresh, shared) = {
                let state = app.world().resource::<SceneCube>();
                (state.refresh, state.shared.clone())
            };
            shared.copied.store(refresh << 8 | FULL, Ordering::Release);
            shared.filtered.store(refresh, Ordering::Release);
            shared.blended.store(refresh, Ordering::Release);
            step(app, 0.1);
            if app.world().resource::<SceneCube>().stage == Stage::Idle {
                return;
            }
        }
        panic!("the capture did not finish");
    }

    /// The first capture of a run: started, with its settle capture left out so a retake is
    /// seen alone.
    fn first_capture_started(app: &mut App) {
        step(app, 0.1);
        let mut state = app.world_mut().resource_mut::<SceneCube>();
        assert_eq!(state.reason, Some(Reason::First));
        assert!(matches!(state.stage, Stage::Capturing { .. }), "{:?}", state.stage);
        state.settle_at = None;
    }

    /// A capture drawn while pipelines compiled is taken again once none is, once: a camera
    /// standing still gets one clean retake and then nothing.
    #[test]
    fn a_capture_drawn_while_pipelines_compiled_is_taken_again_once_none_is() {
        let (mut app, _) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(3);
        first_capture_started(&mut app);
        finish_capture(&mut app);
        {
            let state = app.world().resource::<SceneCube>();
            assert!(state.retake, "drawn while 3 pipelines compiled");
            assert_eq!((state.stale, state.last_clean), (1, Some(false)));
        }
        for _ in 0..30 {
            step(&mut app, 0.1);
        }
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!((state.refresh, state.stage), (1, Stage::Idle), "nothing starts while pipelines compile");
            assert!(state.retake, "still marked");
        }
        gate.set_busy_for_test(0);
        step(&mut app, 0.1);
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!((state.refresh, state.reason), (2, Some(Reason::Ready)), "taken again once none is");
            assert!(matches!(state.stage, Stage::Capturing { .. }), "{:?}", state.stage);
            assert!(!state.retake, "the retake stands for the marked capture");
        }
        finish_capture(&mut app);
        {
            let state = app.world().resource::<SceneCube>();
            assert!(!state.retake, "drawn with no pipeline compiling");
            assert_eq!((state.stale, state.last_clean), (1, Some(true)));
            assert_eq!(state.refreshes[Reason::ALL.len() - 1], 1, "counted as pipelines ready");
        }
        for _ in 0..50 {
            step(&mut app, 0.1);
        }
        let state = app.world().resource::<SceneCube>();
        assert_eq!((state.refresh, state.stage), (2, Stage::Idle), "a still camera: no third capture");
        let line = state.line();
        assert!(line.starts_with("2 refreshes finished (1 first, "), "{line}");
        assert!(line.contains(", 1 pipelines ready), "), "{line}");
        assert!(line.contains(" fall-backs to the synthetic cube, 1 drawn while pipelines compiled, the last drawn with no pipeline compiling; captures on "), "{line}");
    }

    /// A pipeline asked for and ready between two of the gate's counts (`busy` 0 on every frame
    /// read) still marks the capture, through the count of pipelines ever asked for; the
    /// retake, which asks for none, is not marked.
    #[test]
    fn a_pipeline_asked_for_during_a_capture_marks_it_even_if_never_seen_compiling() {
        let (mut app, _) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(0);
        gate.set_asked_for_test(100);
        first_capture_started(&mut app);
        assert_eq!(app.world().resource::<SceneCube>().asked_at, Some(100));
        // Asked for and compiled within one render frame: never counted busy.
        gate.set_asked_for_test(104);
        finish_capture(&mut app);
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!(state.pending_seen, 0, "never seen compiling");
            assert!(state.retake, "4 pipelines first asked for during it");
            assert_eq!((state.stale, state.last_clean), (1, Some(false)));
        }
        step(&mut app, 0.1);
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!((state.refresh, state.reason), (2, Some(Reason::Ready)), "taken again at once: none is compiling");
            assert_eq!(state.asked_at, Some(104), "counted from the retake's start");
        }
        finish_capture(&mut app);
        {
            let state = app.world().resource::<SceneCube>();
            assert!(!state.retake, "the retake asked for no new pipeline");
            assert_eq!((state.stale, state.last_clean), (1, Some(true)));
        }
        for _ in 0..50 {
            step(&mut app, 0.1);
        }
        let state = app.world().resource::<SceneCube>();
        assert_eq!((state.refresh, state.stage), (2, Stage::Idle), "a still camera: no third capture");
    }

    /// An aborted capture and a room change drop the recorded count with the capture: the next
    /// capture counts from its own start.
    #[test]
    fn a_room_change_or_an_aborted_capture_drops_the_recorded_count() {
        let (mut app, fly) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_asked_for_test(10);
        first_capture_started(&mut app);
        assert_eq!(app.world().resource::<SceneCube>().asked_at, Some(10));
        // The world camera lost: the capture is aborted.
        app.world_mut().despawn(fly);
        step(&mut app, 0.1);
        assert_eq!(app.world().resource::<SceneCube>().asked_at, None, "an aborted capture");
        spawn_fly_cam(app.world_mut());
        gate.set_asked_for_test(20);
        step(&mut app, 0.1);
        assert_eq!(app.world().resource::<SceneCube>().asked_at, Some(20), "the resumed capture counts from its own start");
    }

    /// A marked capture's retake never shows the place left: after a room change, while the
    /// new room waits for its cells, nothing starts even with no pipeline compiling, and the
    /// new room's first capture, drawn clean, is followed by nothing; the counts are a fresh
    /// room's.
    #[test]
    fn a_room_change_drops_a_pending_retake() {
        let (mut app, _) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(3);
        first_capture_started(&mut app);
        finish_capture(&mut app);
        assert!(app.world().resource::<SceneCube>().retake, "marked");
        // A door's travel while pipelines still compile; the new room's cells not in yet (no
        // synthetic fill of it).
        let sky = app.world_mut().remove_resource::<crate::reflection_sky::ReflectionSky>().expect("sky");
        app.world_mut().resource_mut::<SceneCube>().room = Some((Some(7), 0));
        step(&mut app, 0.1);
        {
            let state = app.world().resource::<SceneCube>();
            assert!(state.room_pending && !state.retake, "the room change drops the mark");
            assert_eq!((state.refresh, state.stage), (1, Stage::Idle));
        }
        gate.set_busy_for_test(0);
        for _ in 0..10 {
            step(&mut app, 0.1);
        }
        assert_eq!(app.world().resource::<SceneCube>().refresh, 1, "no retake of the place left while the new room waits");
        app.world_mut().insert_resource(sky);
        step(&mut app, 0.1);
        {
            let mut state = app.world_mut().resource_mut::<SceneCube>();
            assert_eq!((state.refresh, state.reason), (2, Some(Reason::Room)), "the new room's first capture");
            state.settle_at = None;
        }
        finish_capture(&mut app);
        for _ in 0..50 {
            step(&mut app, 0.1);
        }
        let state = app.world().resource::<SceneCube>();
        assert_eq!((state.refresh, state.stage, state.retake), (2, Stage::Idle, false), "drawn clean: nothing follows");
        assert_eq!((state.stale, state.last_clean, state.refreshes[Reason::ALL.len() - 1]), (1, Some(true), 0), "no Ready retake");
    }

    /// Play the render world's part as [`finish_capture`] does, publishing `busy(stage)` as the
    /// gate's count before each frame.
    fn finish_capture_busy(app: &mut App, gate: &crate::pipeline_gate::PipelineGate, busy: impl Fn(Stage) -> u32) {
        for _ in 0..40 {
            let (refresh, shared, stage) = {
                let state = app.world().resource::<SceneCube>();
                (state.refresh, state.shared.clone(), state.stage)
            };
            gate.set_busy_for_test(busy(stage));
            shared.copied.store(refresh << 8 | FULL, Ordering::Release);
            shared.filtered.store(refresh, Ordering::Release);
            shared.blended.store(refresh, Ordering::Release);
            step(app, 0.1);
            if app.world().resource::<SceneCube>().stage == Stage::Idle {
                return;
            }
        }
        panic!("the capture did not finish");
    }

    /// The most pipelines seen compiling is kept: a capture that met some on its first frame
    /// and none after is still marked.
    #[test]
    fn a_pipeline_seen_compiling_on_an_early_frame_only_still_marks_the_capture() {
        let (mut app, _) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(2);
        first_capture_started(&mut app);
        finish_capture_busy(&mut app, &gate, |_| 0);
        let state = app.world().resource::<SceneCube>();
        assert!(state.retake, "2 compiling on its first face's frame");
        assert_eq!((state.stale, state.last_clean), (1, Some(false)));
    }

    /// The fade's frames are not read: pipelines compiling only while the capture fades in (the
    /// fade's own, say) do not mark it.
    #[test]
    fn pipelines_compiling_only_during_the_fade_do_not_mark_the_capture() {
        let (mut app, _) = sky_app();
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(0);
        first_capture_started(&mut app);
        let faded = std::cell::Cell::new(false);
        finish_capture_busy(&mut app, &gate, |stage| {
            let fading = stage == Stage::Fading;
            faded.set(faded.get() || fading);
            if fading { 5 } else { 0 }
        });
        assert!(faded.get(), "a frame ran in the fade with 5 compiling");
        let state = app.world().resource::<SceneCube>();
        assert!(!state.retake, "5 compiling only during the fade");
        assert_eq!((state.stale, state.last_clean), (0, Some(true)));
    }

    /// With no pipeline compiling, or without the gate, a capture is not taken again: the
    /// rules are as before.
    #[test]
    fn a_capture_drawn_with_no_pipeline_compiling_is_not_taken_again() {
        for with_gate in [true, false] {
            let (mut app, _) = sky_app();
            if with_gate {
                let gate = crate::pipeline_gate::PipelineGate::default();
                gate.set_busy_for_test(0);
                app.insert_resource(gate);
            }
            first_capture_started(&mut app);
            finish_capture(&mut app);
            for _ in 0..50 {
                step(&mut app, 0.1);
            }
            let state = app.world().resource::<SceneCube>();
            assert!(!state.retake, "gate {with_gate}");
            assert_eq!((state.refresh, state.stage, state.stale), (1, Stage::Idle, 0), "gate {with_gate}: one capture");
            assert_eq!(state.last_clean, with_gate.then_some(true));
            let last = if with_gate { "the last drawn with no pipeline compiling" } else { "none checked against the pipeline count" };
            assert!(state.line().contains(&format!(", 0 drawn while pipelines compiled, {last}; ")), "{}", state.line());
        }
    }

    /// The light guard (#6467 slice 3a) with the retake rule (#8600): frames held for the
    /// capture camera's light draw no face, so pipelines compiling or first asked for on them
    /// do not mark the capture; once the light is on, a capture drawn with none compiling is
    /// not taken again.
    #[test]
    fn frames_held_for_the_light_do_not_mark_a_capture_for_a_retake() {
        let (mut app, _) = drive_app_lit(crate::place_layers::Slot::A, crate::environment_light::Lighting::Physical);
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(3);
        gate.set_asked_for_test(10);
        outdoor_fill(&mut app);
        app.update();
        assert_eq!(app.world().resource::<SceneCube>().phase, Phase::On);
        first_capture_started(&mut app);
        // Held: no sky, so no light on the capture camera, while pipelines compile and new
        // ones are asked for.
        gate.set_asked_for_test(15);
        for _ in 0..3 {
            step(&mut app, 0.1);
        }
        {
            let state = app.world().resource::<SceneCube>();
            assert!(matches!(state.stage, Stage::Capturing { scheduled: 0, .. }), "{:?}", state.stage);
            assert_eq!((state.faces, state.pending_seen, state.asked_at), (0, 0, Some(15)), "held frames are not read");
        }
        gate.set_busy_for_test(0);
        publish_sky(&mut app);
        step(&mut app, 0.1);
        step(&mut app, 0.1);
        assert_eq!(app.world().resource::<SceneCube>().faces, 1, "the first face once the light is on");
        finish_capture(&mut app);
        let state = app.world().resource::<SceneCube>();
        assert!(!state.retake, "drawn with no pipeline compiling");
        assert_eq!((state.stale, state.last_clean), (0, Some(true)));
    }

    /// The held frames do not swallow a mark: once the light is on after a few held frames, a
    /// face drawn while pipelines compile marks the capture for a retake.
    #[test]
    fn a_face_drawn_while_pipelines_compile_after_the_light_wait_marks_the_capture() {
        let (mut app, _) = drive_app_lit(crate::place_layers::Slot::A, crate::environment_light::Lighting::Physical);
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(0);
        gate.set_asked_for_test(10);
        outdoor_fill(&mut app);
        app.update();
        first_capture_started(&mut app);
        for _ in 0..2 {
            step(&mut app, 0.1);
        }
        gate.set_busy_for_test(4);
        publish_sky(&mut app);
        step(&mut app, 0.1);
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!((state.faces, state.pending_seen), (0, 0), "still held in this frame (drive runs before the writer): not read");
        }
        step(&mut app, 0.1);
        {
            let state = app.world().resource::<SceneCube>();
            assert_eq!((state.faces, state.pending_seen), (1, 4), "the first face, drawn with 4 compiling, is read");
        }
        gate.set_busy_for_test(0);
        finish_capture(&mut app);
        let state = app.world().resource::<SceneCube>();
        assert!(state.retake, "marked for a retake");
        assert_eq!((state.stale, state.last_clean), (1, Some(false)));
    }

    /// Held frames after a face is scheduled are read: the light lost mid-capture for two
    /// frames whose count is above zero (the count being of the frames that drew faces) marks
    /// the capture.
    #[test]
    fn frames_held_after_a_face_still_count_pipelines_compiling() {
        let (mut app, _) = drive_app_lit(crate::place_layers::Slot::A, crate::environment_light::Lighting::Physical);
        let gate = crate::pipeline_gate::PipelineGate::default();
        app.insert_resource(gate.clone());
        gate.set_busy_for_test(0);
        gate.set_asked_for_test(10);
        publish_sky(&mut app);
        outdoor_fill(&mut app);
        app.update();
        assert!(capture_light(&app).is_some(), "lit in its spawn frame");
        first_capture_started(&mut app);
        assert_eq!(app.world().resource::<SceneCube>().faces, 1, "the first face at the capture's start");
        // The sky's cubes withdrawn: the writer takes the capture camera's light off after this
        // frame's drive, which still draws a face.
        app.world_mut().resource_mut::<crate::environment_light::SkyLight>().cubes = None;
        step(&mut app, 0.1);
        assert_eq!(app.world().resource::<SceneCube>().faces, 2);
        assert!(capture_light(&app).is_none(), "the light is off");
        gate.set_busy_for_test(5);
        for _ in 0..2 {
            step(&mut app, 0.1);
        }
        {
            let state = app.world().resource::<SceneCube>();
            assert!(matches!(state.stage, Stage::Capturing { .. }), "{:?}", state.stage);
            assert_eq!((state.faces, state.pending_seen), (2, 5), "two held frames after a face, read");
        }
        assert!(!capture_active(&app));
        gate.set_busy_for_test(0);
        publish_sky(&mut app);
        step(&mut app, 0.1);
        step(&mut app, 0.1);
        assert_eq!(app.world().resource::<SceneCube>().faces, 3, "drawing again once the light is back");
        finish_capture(&mut app);
        let state = app.world().resource::<SceneCube>();
        assert!(state.retake, "marked by the held frames' count");
        assert_eq!((state.stale, state.last_clean), (1, Some(false)));
    }
}
