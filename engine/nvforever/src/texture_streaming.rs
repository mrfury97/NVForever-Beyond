//! Texture streaming, the Graphics row Texture streaming (on by default, #8266; nothing while
//! off):
//! world textures load a little blurrier than the Texture size setting allows and are
//! reloaded sharper where the player sees them big, so the video memory goes to what is on
//! screen.
//!
//! **Start low.** With streaming on, a texture a world model asks for (nvf-assets `model.rs`
//! holds a `stream_scope` while it prepares one) first loads at file level
//! `min(floor + 2, file_levels - 3)`, where the floor is the levels the Texture size setting
//! leaves out (`nvf_assets::texture::stream_start_level`): never sharper than the setting
//! allows, never with fewer than three levels, and a sixteenth of the memory at Full. What is
//! not streamed loads as before: cube maps, clamped copies, files too short for the rule,
//! first-person twins and the Pip-Boy's, landscape and interface folders
//! (`streams_by_path`), and every texture something other than a world model asks for (the
//! landscape, water, decals, a first-person model's arms and weapon, ...). Such a request
//! pins the texture: if a world model had loaded it low before, it is put back at its floor
//! once (a restore) and never streamed again (`TextureCache::stream_census`).
//!
//! **Targets.** Each frame [`stream`] looks at [`ENTITIES_PER_FRAME`] (behind a loading screen:
//! all, **Behind the loading screen**) of the drawn shapes
//! with a NIF material (`MeshMaterial3d<NifMaterial>`, and the ground-blend variant through its
//! source material, `BlendShape`), round-robin; a pass over all of them is a sweep, and a
//! sweep starts no sooner than [`SWEEP_EVERY_SECS`] after the one before started. For a
//! shape some view drew last frame (`ViewVisibility`), its bounding sphere's size in pixels
//! is the largest over the 3D views that draw it ([`Views::size`], #9019) [design]: the
//! primary view, the play camera ([`primary_camera`]: the player's, else the active 3D
//! camera drawn last), counts every such shape, as before; any other active 3D camera (a
//! game table's, Caravan's, a terminal's or lock's, the 3D scope lens's world view) counts
//! a shape only when their render layers meet and the shape's sphere is in its frustum. The
//! water mirror's and the scene cube's cameras are left out: they draw the main view's world
//! for it (as world.rs `note_other_cameras`). A perspective view's size is [`projected_px`],
//! an orthographic one's [`ortho_px`]; a view whose eye is inside the sphere makes it the
//! floor. Without a primary view (no active play camera, a viewport of no height such as a
//! minimised window's, or not a perspective view) no shape is looked at and the sweep
//! stands still, as before; the other views alone never size a shape. Each texture of the
//! shape's material then wants the level
//! whose largest side is about [`TEXELS_PER_PIXEL`] texels per pixel of that size
//! ([`wanted_level`]), clamped to the texture's own range. [design: a deliberately crude first
//! rule: a texture usually wraps its object about once, so the object's size on screen stands
//! for the texture's; tiling and UV density are not read] A texture keeps the sharpest level
//! any shape wanted over a sweep; when the sweep ends, that is its target. A texture no seen
//! shape used over a sweep gets its blurriest level as target, which matters only for
//! demotion. First-person, Pip-Boy screen and landscape-layer shapes are left out.
//!
//! **Promotion and demotion** ([`Tracker::choose`], pure, over a small state):
//! - promote, straight to the target, once the target has been sharper than the level loaded
//!   for [`PROMOTE_AFTER_SECS`];
//! - demote one level only while memory is tight (the memory budget says the caches are
//!   pressed, or the texture cache's unused bytes on the GPU ledger are over the texture byte
//!   bound, which is a bound on unused textures: [`memory_tight`])
//!   and the target has been blurrier than the level loaded for [`DEMOTE_AFTER_SECS`].
//!   Otherwise a texture stays as sharp as it got: unused memory is not a goal;
//! - at most [`MAX_IN_FLIGHT`] reloads at once, [`MAX_STARTS_PER_FRAME`] started a frame, none
//!   while the world streamer has not settled or a loading screen still waits for the world,
//!   and [`MIN_GAP_SECS`] between two reloads of one texture; a failed one waits
//!   [`FAILED_BACKOFF_SECS`]. Restores go first, then promotions by levels missing, then by
//!   size on screen, then demotions.
//!
//! **Behind the loading screen** (#9020) [design]: textures start low, so after a start, a
//! door, a fast travel or a save load the first view was soft and sharpened over the next
//! seconds. Now the sharpening happens behind the screen, and the screen waits for it
//! ([`Hold`]): its last wait. A screen (`Loading::active`, a seamless door's black too) is
//! ready once the place has settled, it is the textures' turn (`Loading::textures_turn`: the
//! screen, its travel gone out, waits for nothing else, its caps applied) and there is a
//! primary view to size from. [observed: a Goodsprings start of this branch, 2026-12-19,
//! with the hold begun before the turn: no swept shape was shown until about 20 frames
//! before the screen came down, and the hold sized nothing and ended at once; cells are
//! spawned hidden and shown when their last reference has spawned, world.rs `finish_cell`,
//! which does not explain the whole wait] [design: so the textures' wait is the screen's
//! last; the turn also covers the cells, the actors in view, the start's residents and
//! scripts]. The hold
//! begins on the first ready frame and ends when a sweep made wholly on ready frames, sizing
//! at least one shape, ends with no reload in flight and nothing left below its target
//! ([`clean_sweep`]), or [`TEXTURES_HOLD_SECS`] after it began, however many frames in
//! between were not ready; then not again for that screen
//! (one hold per screen and per travel gone out under it). On the ready frames of the hold
//! the screen waits (`Loading::textures_busy`, "textures to sharpen" in its phases line) and
//! the streamer works without the limits that exist for smoothness, since no frame there is
//! seen (`Loading::unseen_frames`; [`Gate::behind`]): a sweep looks at all its shapes in one
//! frame and the next begins the frame after, with no quarter-second wait; every shape shown
//! (`InheritedVisibility`) counts as seen, since nothing has been drawn yet and the player may
//! turn at once (the primary view still sizes it by distance), but while memory is tight
//! only what some view drew, as in play ([`counts_as_seen`]); a promotion does not wait
//! [`PROMOTE_AFTER_SECS`]; up to [`BEHIND_MAX_IN_FLIGHT`] reloads run and
//! [`BEHIND_STARTS_PER_FRAME`] start a frame; no demotion starts; a reload that sharpens does
//! not wait [`MIN_GAP_SECS`] after the texture's last one. The failed back-off and the gap
//! after a refused ask stay. Behind a screen no reload starts before the hold begins; after it is
//! over, while the screen stays for other waits, the streamer runs as in play. The hold logs
//! as it ends, `texture streaming: N textures sharpened behind the loading screen in M ms, B
//! still below target (S shapes sized)` (N: promotions landed during the hold), or a warning
//! at the cap; the exit says how many promotions landed behind loading screens and how many
//! in play. A seamless door's staged place has no screen: its textures sharpen in play, as
//! before.
//!
//! Reloads go through `TextureCache::reload_at` (read on the read pool, the image replaced
//! under the same handle, materials pointed at it by nvf-assets `texture/view_swap.rs`).
//! A debug line every [`DEBUG_EVERY_SECS`] and a summary at exit (`texture streaming: N
//! promoted, M demoted, ...`) say what it did; both also say how many sweeps ended and what
//! their ends cost ([`SweepEnds`], #9021), and the exit how many promotions a view other than
//! the primary wanted (`Counters::promoted_by_other`, #9019), when any did.
//!
//! **The run's state is fixed at the start** ([`wanted`]), as the Texture size row's: the test
//! aid `NVF_TEXTURE_STREAMING` (`1` on, `0` off) when set, else the row's saved value in
//! `NVForever.ini` (only for a `--play` run), else the default, on [design: the owner,
//! 2026-12-15, #8266; off by default from #7502 until then], but off in a benchmark. A saved
//! `0` stays (the page writes every row when any changes, so an INI from before #8266 can
//! hold the old default; it is kept as a choice, as Weapon Inertia's was). Textures start
//! low as they load and the cache keeps them, so the row keeps the next start's choice ([`TextureStreamingRow`]).
//! The start's info line says which decided. It stays off, with a warning, on a GPU that
//! draws the world's materials without bindless resources: a reloaded texture reaches the
//! materials only through the bindless slabs, so there it would never be seen while both
//! copies are held; the row is greyed there ([`NO_BINDLESS`]). It stays off while `NVF_PLAY_TEST_TEXTURE_SWAP`
//! is set: both take the cache's finished reloads. [design: a benchmark never reads the row
//! (settings.rs `BENCHMARK_ABSENT`) and does not take its default: it measures fixed
//! settings, and streaming changes what is loaded while it measures; the test aid still
//! works there]

use crate::memory_budget::MemoryBudget;
use bevy::camera::primitives::{Aabb, Frustum, Sphere as BoundingSphere};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, ViewVisibility, DEFAULT_LAYERS};
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use nvf_assets::nif_surface_blend::{source_material, BlendShape};
use nvf_assets::release::{GpuLedger, TextureByteBound};
use nvf_assets::texture::{StreamedTexture, TextureCache, TextureUsage};
use nvf_assets::NifMaterial;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::OnceLock;

/// The settings key of the Texture streaming row.
pub const KEY: &str = "texture-streaming";

/// The row's label.
pub const LABEL: &str = "Texture streaming";

/// The row's note (at most 200 characters, settings-page.md §0 rule 7).
pub const NOTE: &str = "On: world textures load small and sharpen as you get close, which lowers video memory use. Textures may be seen sharpening. Takes effect at the next start.";

/// The test aid that overrides the saved row for a run (`1` on, `0` off).
pub const ENV: &str = "NVF_TEXTURE_STREAMING";

/// The texture swap test aid, which takes the same finished reloads (texture_swap_aid.rs).
const SWAP_AID_ENV: &str = "NVF_PLAY_TEST_TEXTURE_SWAP";

/// Shapes looked at per frame. [design: a few hundred microseconds of lookups; a place of
/// 40,000 shapes is swept in 20 frames, a third of a second at 60 fps]
pub const ENTITIES_PER_FRAME: usize = 2_000;

/// Texels of a texture's largest side wanted per pixel of its object's size on screen.
/// [design: 2, a texture usually wraps its object about once; module notes]
pub const TEXELS_PER_PIXEL: f32 = 2.0;

/// Seconds a target must stay sharper than the level loaded before a promotion. [design: long
/// enough that a glance across a room does not start reloads, short against the reload's own
/// 150-850 ms]
#[allow(dead_code)]
pub const PROMOTE_AFTER_SECS: f64 = 0.5;

/// Seconds a target must stay blurrier than the level loaded before a demotion, while memory
/// is tight. [design: turning around and back within this keeps the texture]
#[allow(dead_code)]
pub const DEMOTE_AFTER_SECS: f64 = 10.0;

/// Reloads in flight at most. [design: the cache lands the reloads asked together in one frame;
/// 8 largest textures cost 6-17 ms over about five frames when measured, so 4 keeps a landing
/// under that]
#[allow(dead_code)]
pub const MAX_IN_FLIGHT: usize = 4;

/// Seconds from one sweep's start to the next one's at least, whatever the number of shapes
/// (#9021: a place of fewer than [`ENTITIES_PER_FRAME`] shapes ended a sweep, and took the
/// cache's census, every frame). [design: a target a quarter second old changes nothing
/// against the half second a promotion waits ([`PROMOTE_AFTER_SECS`]); with no shapes (a
/// loading screen, the main menu) a quarter second still notices the world's first shapes
/// soon enough]
pub const SWEEP_EVERY_SECS: f64 = 0.25;

/// Whether a new sweep starts this frame: the one under way has looked at all `len` of its
/// shapes (`cursor` is the next) and began, at `swept_at`, at least [`SWEEP_EVERY_SECS`]
/// before `now`.
pub fn sweep_due(cursor: usize, len: usize, now: f64, swept_at: f64) -> bool {
    cursor >= len && now - swept_at >= SWEEP_EVERY_SECS
}

/// Reloads started per frame at most. [design: spreads the read pool's work and the frame's
/// cost of asking]
#[allow(dead_code)]
pub const MAX_STARTS_PER_FRAME: usize = 2;

/// Reloads in flight at most behind a loading screen ([`Gate::behind`]). [design: no frame is
/// seen there, so the landings' cost does not matter; the reads queue on the read pool
/// (`nvf_assets::read_pool`), which reads as many at once as it has threads, 1 to 4, so the
/// pool bounds them anyway; the GPU uploads' limit is lifted behind a screen too (world.rs
/// `take_cell_work`)]
pub const BEHIND_MAX_IN_FLIGHT: usize = 16;

/// Reloads started per frame at most behind a loading screen. [design: as many as may be in
/// flight, the read pool bounds them (see [`BEHIND_MAX_IN_FLIGHT`])]
pub const BEHIND_STARTS_PER_FRAME: usize = 16;

/// Seconds a loading screen waits at most for its textures to sharpen ([`Hold`]), from the
/// hold's first frame. [design: a screen must never hang on textures; a reload
/// reads for 150-850 ms, so a few rounds of [`BEHIND_MAX_IN_FLIGHT`] fit, and those left
/// sharpen after the screen, as in play]
pub const TEXTURES_HOLD_SECS: f64 = 3.0;

/// Seconds between two reloads of the same texture at least. [design: no texture flickers
/// between levels] While held behind a loading screen a reload that sharpens does not wait
/// it (a texture reloaded just before the hold would idle the screen); one the cache refused
/// still does.
pub const MIN_GAP_SECS: f64 = 2.0;

/// Seconds a texture whose reload failed waits before it is tried again. [design]
pub const FAILED_BACKOFF_SECS: f64 = 30.0;

/// Seconds between two debug lines. [design]
pub const DEBUG_EVERY_SECS: f64 = 10.0;

/// The fewest levels a reloaded texture keeps (as nvf-assets texture.rs `RELOAD_MIN_LEVELS`).
const MIN_LEVELS: u32 = 3;

/// The test aid's value: on (`1`, `on`, `true`, any case), off (`0`, `off`, `false`), `None`
/// for anything else, which leaves the row's.
pub fn aid_value(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" => Some(true),
        "0" | "off" | "false" => Some(false),
        _ => None,
    }
}

/// The row's default: what a start with no saved row takes and Defaults puts back (on, the
/// owner 2026-12-15, #8266).
pub const DEFAULT: bool = true;

/// What decided the run's state (the start's info line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The row's saved value.
    Setting,
    /// No saved row: the row's default ([`DEFAULT`]).
    Default,
    /// A benchmark, which neither reads the row nor takes its default: off.
    Benchmark,
    /// The test aid [`ENV`].
    TestAid,
}

impl Source {
    /// The start's words for it, the state being `on`.
    fn describe(self, on: bool) -> String {
        match self {
            Source::Setting => "setting".to_string(),
            Source::Default => "default".to_string(),
            Source::Benchmark => "a benchmark measures fixed settings".to_string(),
            Source::TestAid => format!("test aid {ENV}={}", u8::from(on)),
        }
    }
}

/// The run's state (module notes), decided once.
static RUN: OnceLock<(bool, Source)> = OnceLock::new();

/// [`wanted`]'s rule: the test aid's value first, then off in a benchmark, then the saved
/// row, then the default ([`DEFAULT`]).
fn decide(aid: Option<&str>, benchmark: bool, stored: Option<bool>) -> (bool, Source) {
    match (aid.and_then(aid_value), stored) {
        (Some(on), _) => (on, Source::TestAid),
        _ if benchmark => (false, Source::Benchmark),
        (None, Some(on)) => (on, Source::Setting),
        (None, None) => (DEFAULT, Source::Default),
    }
}

/// Whether this run streams textures, and what decided it: the test aid when set, else off in
/// a benchmark, else the saved row (only for a `--play` run, `read_ini`, as for Occlusion
/// culling), else the default. Decided at the first call.
pub fn wanted(read_ini: bool, benchmark: bool) -> (bool, Source) {
    *RUN.get_or_init(|| {
        let stored = if read_ini { crate::settings::stored_at_start(KEY).and_then(|v| nvf_play::settings::parse_switch(&v)) } else { None };
        decide(std::env::var(ENV).ok().as_deref(), benchmark, stored)
    })
}

/// The row's value: the next start's choice (module notes).
#[derive(Resource, Default)]
pub struct TextureStreamingRow(pub bool);

/// Registers the Texture streaming row (Graphics › Detail and Distance; nvf-settings-layout
/// places it after Texture size). [design: an On/Off switch, as Occlusion culling, the other
/// row of that category read once at the start; the launcher keeps it as `1` or `0`] Its value
/// before the INI is read is the default (on, or the test aid's): what Defaults puts back.
/// The INI's saved value replaces it at PostStartup.
pub fn add_row(app: &mut App, group: &'static str) {
    app.insert_resource(TextureStreamingRow(decide(std::env::var(ENV).ok().as_deref(), false, None).0));
    nvf_play::settings::add_setting(
        app,
        nvf_play::settings::Setting {
            key: KEY,
            group,
            label: LABEL,
            note: NOTE,
            switches: "",
            get: |w| w.resource::<TextureStreamingRow>().0,
            set: |w, on| w.resource_mut::<TextureStreamingRow>().0 = on,
            slider: None,
        },
    );
    // Read once at the start ([`wanted`]): the row keeps the next start's choice.
    nvf_play::settings::set_applies_at_start(app, KEY);
}

/// The size on screen, in pixels, of a bounding sphere of `radius` whose centre is `distance`
/// from a camera of vertical field of view `fov_y` (radians) over `viewport_h` pixels:
/// `radius * 2 * viewport_h / (2 * distance * tan(fov_y / 2))`. `None` when the camera is
/// inside the sphere (or touching it): the object fills the view, its target is the floor.
pub fn projected_px(radius: f32, distance: f32, fov_y: f32, viewport_h: f32) -> Option<f32> {
    if distance <= radius {
        return None;
    }
    let tan = (fov_y * 0.5).tan();
    Some(radius * 2.0 * viewport_h / (2.0 * distance * tan.max(f32::EPSILON)))
}

/// The size on screen, in pixels, of a bounding sphere of `radius` in an orthographic view
/// whose view area is `view_h` world units tall over `viewport_h` pixels:
/// `radius * 2 * viewport_h / view_h`, whatever its distance.
pub fn ortho_px(radius: f32, view_h: f32, viewport_h: f32) -> f32 {
    radius * 2.0 * viewport_h / view_h.max(f32::EPSILON)
}

/// How a view projects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lens {
    /// Perspective, by its vertical field of view (radians).
    Perspective(f32),
    /// Orthographic, by the height of its view area (world units).
    Orthographic(f32),
}

/// A 3D view the shapes' sizes are measured in, as one frame reads its camera (module notes,
/// **Targets**).
#[derive(Clone, Debug)]
pub struct View {
    /// The eye's position in the world.
    pub eye: Vec3,
    pub lens: Lens,
    /// The height of what it draws into, in pixels.
    pub viewport_h: f32,
    /// The layers it draws (the default layer when its camera has none).
    pub layers: RenderLayers,
    /// Its frustum, when its camera has one.
    pub frustum: Option<Frustum>,
}

impl View {
    /// The size in pixels of a bounding sphere at `centre` of `radius` in this view (`None`:
    /// the eye is inside it, [`projected_px`]).
    pub fn px(&self, centre: Vec3, radius: f32) -> Option<f32> {
        match self.lens {
            Lens::Perspective(fov_y) => projected_px(radius, centre.distance(self.eye), fov_y, self.viewport_h),
            Lens::Orthographic(view_h) => Some(ortho_px(radius, view_h, self.viewport_h)),
        }
    }

    /// Whether this view, not the primary one, draws a shape on `layers` whose bounding
    /// sphere is at `centre` of `radius`: their layers meet and the sphere is in its frustum
    /// (no frustum: not counted). [design: the primary view counts without this test, as
    /// before #9019]
    pub fn draws(&self, layers: &RenderLayers, centre: Vec3, radius: f32) -> bool {
        self.layers.intersects(layers) && self.frustum.as_ref().is_some_and(|f| f.intersects_sphere(&BoundingSphere { center: centre.into(), radius }, true))
    }
}

/// A shape's size over the views that draw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeSize {
    /// The largest size in pixels; `None`: some view's eye is inside its sphere (the floor).
    pub px: Option<f32>,
    /// The primary view's size alone (`None`: its eye is inside the sphere).
    pub primary: Option<f32>,
}

/// One frame's views: the primary (the play camera) and the others that draw shapes.
#[derive(Debug, Default)]
pub struct Views {
    pub primary: Option<View>,
    pub others: Vec<View>,
}

impl Views {
    /// The size of a shape on `layers` whose bounding sphere is at `centre` of `radius`: the
    /// largest over the primary view (always counted) and the other views that draw it, an
    /// eye inside the sphere in any of them winning. `None` without a primary view, whatever
    /// the others: then nothing is sized and the sweep stands still, as before #9019 [design:
    /// with the window minimised, a camera drawing into an image (a game table's, the scope
    /// lens's, a mod's) would otherwise leave the main view's shapes unsized, their targets
    /// at the blurriest level and, memory being tight, demoted].
    pub fn size(&self, centre: Vec3, radius: f32, layers: &RenderLayers) -> Option<ShapeSize> {
        let primary = self.primary.as_ref()?.px(centre, radius);
        let mut px = primary;
        for view in self.others.iter().filter(|v| v.draws(layers, centre, radius)) {
            px = match (px, view.px(centre, radius)) {
                (Some(a), Some(b)) => Some(a.max(b)),
                _ => None,
            };
        }
        Some(ShapeSize { px, primary })
    }
}

/// The height in world units of an orthographic view whose clip-from-view matrix is
/// `clip_from_view` (its `y_axis.y` is `2 / height`); `None` when it is not an orthographic
/// matrix (`z_axis.w` is 0 there, -1 in a perspective one: a projection switched to
/// orthographic this frame still holds its old perspective matrix) or that is not a finite
/// height above zero. [design: the identity passes, being an orthographic matrix of height 2;
/// the camera's target size, which the identity default comes without, guards the first
/// frame ([`view_of`])]
pub fn ortho_view_height(clip_from_view: Mat4) -> Option<f32> {
    if clip_from_view.z_axis.w != 0.0 {
        return None;
    }
    let h = 2.0 / clip_from_view.y_axis.y;
    (h.is_finite() && h > 0.0).then_some(h)
}

/// The blurriest level a texture of `file_levels` levels with floor `floor` may be at.
fn blurriest(floor: u32, file_levels: u32) -> u32 {
    file_levels.saturating_sub(MIN_LEVELS).max(floor)
}

/// The level a texture whose file's largest side is `file_side` texels wants when the GPU
/// fragment shader reports `needed_side` texels required (`max(dims) / rho` from UV derivatives).
pub fn wanted_level_from_side(needed_side: f32, file_side: u32, floor: u32, file_levels: u32) -> u32 {
    let most = blurriest(floor, file_levels);
    if !needed_side.is_finite() || needed_side <= 0.0 {
        return most;
    }
    let level = (file_side as f32 / needed_side).log2().floor();
    if level <= floor as f32 {
        floor
    } else {
        (level as u32).min(most)
    }
}

/// The level a texture whose file's largest side is `file_side` texels wants for an object of
/// `px` pixels on screen (`None`: the camera is inside it, [`projected_px`]): the wanted side
/// is [`TEXELS_PER_PIXEL`] × `px`, the level `floor(log2(file_side / wanted_side))`, clamped to
/// `[floor ..= file_levels - 3]`.
pub fn wanted_level(px: Option<f32>, file_side: u32, floor: u32, file_levels: u32) -> u32 {
    let Some(px) = px else { return floor };
    wanted_level_from_side(TEXELS_PER_PIXEL * px, file_side, floor, file_levels)
}

/// What the cache says of a streamed texture ([`StreamedTexture`] without its image).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub path: String,
    pub usage: TextureUsage,
    pub top_level: u32,
    pub floor: u32,
    pub file_levels: u32,
    pub file_side: u32,
}

impl From<&StreamedTexture> for Info {
    fn from(t: &StreamedTexture) -> Self {
        Info { path: t.path.clone(), usage: t.usage, top_level: t.top_level, floor: t.floor, file_levels: t.file_levels, file_side: t.file_side }
    }
}

/// One texture the streamer follows.
#[derive(Clone, Debug)]
struct Tracked {
    info: Info,
    /// The level loaded now (the cache's, then each landed reload's).
    loaded: u32,
    /// The last whole sweep's target; `None` before the first.
    target: Option<u32>,
    /// The sharpest level wanted in the sweep under way, and the largest size on screen seen.
    sweep: Option<u32>,
    sweep_px: f32,
    /// The sharpest level the primary view alone wanted in the sweep under way.
    sweep_primary: Option<u32>,
    /// The last whole sweep's largest size on screen (orders promotions).
    px: f32,
    /// The last whole sweep's target came from a view other than the primary: sharper than
    /// the primary alone wanted.
    by_other: bool,
    /// Since when the target has been sharper, or blurrier, than the level loaded.
    sharper_since: Option<f64>,
    blurrier_since: Option<f64>,
    /// When a reload of it was last asked (or refused), when the cache last refused one, and
    /// when one last failed.
    last_reload: Option<f64>,
    refused_at: Option<f64>,
    failed_at: Option<f64>,
    /// Pinned after a low start: to be put back at its floor.
    restore: bool,
}

impl Tracked {
    fn new(info: Info, restore: bool) -> Self {
        Tracked {
            loaded: info.top_level,
            info,
            target: None,
            sweep: None,
            sweep_px: 0.0,
            sweep_primary: None,
            px: 0.0,
            by_other: false,
            sharper_since: None,
            blurrier_since: None,
            last_reload: None,
            refused_at: None,
            failed_at: None,
            restore,
        }
    }

    /// Start or stop the two timers from the target and the level loaded.
    fn observe(&mut self, now: f64) {
        match self.target {
            Some(t) if t < self.loaded => {
                self.sharper_since.get_or_insert(now);
                self.blurrier_since = None;
            }
            Some(t) if t > self.loaded => {
                self.blurrier_since.get_or_insert(now);
                self.sharper_since = None;
            }
            _ => (self.sharper_since, self.blurrier_since) = (None, None),
        }
    }
}

/// Why a reload is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Put back at its floor after it was pinned.
    Restore,
    /// Sharper, straight to the target.
    Promote,
    /// One level blurrier, memory being tight.
    Demote,
}

/// A reload to ask: the texture, the file level, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick<K> {
    pub key: K,
    pub level: u32,
    pub kind: Kind,
}

/// A reload asked and not landed.
#[derive(Clone, Copy, Debug)]
struct InFlight {
    kind: Kind,
    /// When its target first became sharper than the level loaded (promotions).
    wanted_since: Option<f64>,
    /// A promotion a view other than the primary wanted ([`Tracked::by_other`]).
    by_other: bool,
}

/// What may be started this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// The place settled, and no loading screen up or one whose hold has begun (held or over:
    /// [`Hold::begun`]).
    pub open: bool,
    /// Memory tight (module notes): demotions allowed.
    pub tight: bool,
    /// Held behind a loading screen ([`Hold::busy`]; module notes, **Behind the loading
    /// screen**): a promotion does not wait, the larger limits
    /// ([`BEHIND_MAX_IN_FLIGHT`], [`BEHIND_STARTS_PER_FRAME`]), no demotion.
    pub behind: bool,
}

/// Phase 4 streaming responsiveness & hard domain-budget ceiling policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamPolicy {
    pub promote_after_secs: f64,
    pub demote_after_secs: f64,
    pub max_in_flight: usize,
    pub max_starts_per_frame: usize,
    /// When false (texture pool >= `VramDomainBudget::PROMOTE_CEILING_SHARE`), new promotions
    /// pause while restores and demotions continue freeing headroom.
    pub can_promote: bool,
}

impl StreamPolicy {
    #[allow(dead_code)]
    pub const LEGACY: Self = Self {
        promote_after_secs: PROMOTE_AFTER_SECS,
        demote_after_secs: DEMOTE_AFTER_SECS,
        max_in_flight: MAX_IN_FLIGHT,
        max_starts_per_frame: MAX_STARTS_PER_FRAME,
        can_promote: true,
    };

    pub const fn phase4_fast(can_promote: bool) -> Self {
        Self {
            promote_after_secs: 0.10,
            demote_after_secs: 4.0,
            max_in_flight: 10,
            max_starts_per_frame: 5,
            can_promote,
        }
    }
}

/// Live snapshot exposed to `deep_probe` Section 7.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextureStreamingTelemetry {
    pub tracked: usize,
    pub in_flight: usize,
    pub below_target: usize,
    pub promoted: u64,
    pub demoted: u64,
    pub restored: u64,
    pub failed: u64,
    pub mean_wait_ms: f64,
    pub gpu_feedback_slots: usize,
    pub gpu_feedback_readbacks: u64,
    pub budget_tight: bool,
    pub can_promote: bool,
}

/// What streaming did over the run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub promoted: u64,
    pub demoted: u64,
    pub restored: u64,
    pub failed: u64,
    /// Promotions' waits from wanted to drawn, added up (seconds), and how many.
    pub wait_secs: f64,
    pub waits: u64,
    /// Promotions a view other than the primary wanted (#9019).
    pub promoted_by_other: u64,
}

/// The streamer's decisions, as pure functions of time and this state (the Bevy system
/// [`stream`] is a shell around it). `K` names a texture: its image's id in the game.
#[derive(Debug)]
pub struct Tracker<K> {
    tracked: HashMap<K, Tracked>,
    in_flight: HashMap<K, InFlight>,
    pub counters: Counters,
}

impl<K> Default for Tracker<K> {
    fn default() -> Self {
        Tracker { tracked: HashMap::new(), in_flight: HashMap::new(), counters: Counters::default() }
    }
}

impl<K: Copy + Eq + Hash> Tracker<K> {
    /// Take the cache's census: the streamed textures (`streamed`) and those to put back at
    /// their floor (`restore`). A texture tracked already keeps its target and timers; one the
    /// census no longer has is dropped unless a reload of it is in flight.
    pub fn refresh(&mut self, streamed: impl IntoIterator<Item = (K, Info)>, restore: impl IntoIterator<Item = (K, Info)>, now: f64) {
        let mut seen: HashMap<K, (Info, bool)> = streamed.into_iter().map(|(k, i)| (k, (i, false))).collect();
        seen.extend(restore.into_iter().map(|(k, i)| (k, (i, true))));
        let in_flight = &self.in_flight;
        self.tracked.retain(|k, _| seen.contains_key(k) || in_flight.contains_key(k));
        for (k, (info, restore)) in seen {
            let t = self.tracked.entry(k).or_insert_with(|| Tracked::new(info.clone(), restore));
            if !self.in_flight.contains_key(&k) {
                t.loaded = info.top_level;
            }
            t.info = info;
            t.restore = restore;
            t.observe(now);
        }
    }

    /// A shape seen in the sweep under way uses texture `key` at `px` pixels on screen in the
    /// primary view alone ([`projected_px`]; `None`: the camera is inside it). Textures not
    /// followed are ignored. (The tests' shorthand for [`Self::see_sized`].)
    #[cfg(test)]
    pub fn see(&mut self, key: K, px: Option<f32>) {
        self.see_sized(key, ShapeSize { px, primary: px });
    }

    /// A shape seen in the sweep under way uses texture `key` at `size` over the views that
    /// draw it ([`Views::size`]). Textures not followed are ignored.
    pub fn see_sized(&mut self, key: K, size: ShapeSize) {
        let Some(t) = self.tracked.get_mut(&key) else { return };
        let (side, floor, levels) = (t.info.file_side, t.info.floor, t.info.file_levels);
        let want = |px: Option<f32>| wanted_level(px, side, floor, levels);
        let level = want(size.px);
        let primary = want(size.primary);
        t.sweep = Some(t.sweep.map_or(level, |l| l.min(level)));
        t.sweep_primary = Some(t.sweep_primary.map_or(primary, |l| l.min(primary)));
        t.sweep_px = t.sweep_px.max(size.px.unwrap_or(f32::INFINITY));
    }

    /// Phase 4 GPU Mip-Feedback: a visible bindless fragment reported exact `needed_side` texels
    /// (from screen-space UV derivatives after Early-Z & alpha discard).
    pub fn see_needed_side(&mut self, key: K, needed_side: f32) {
        let Some(t) = self.tracked.get_mut(&key) else { return };
        let level = wanted_level_from_side(needed_side, t.info.file_side, t.info.floor, t.info.file_levels);
        t.sweep = Some(t.sweep.map_or(level, |l| l.min(level)));
        t.sweep_px = t.sweep_px.max((needed_side / TEXELS_PER_PIXEL).max(0.0));
    }

    /// A sweep ended: each texture's sharpest wanted level becomes its target (its blurriest
    /// level when no seen shape used it), and the next sweep starts empty.
    pub fn end_sweep(&mut self, now: f64) {
        for t in self.tracked.values_mut() {
            let primary = t.sweep_primary.take();
            // Every shape seen has the primary's size too, so both are set or neither is.
            t.by_other = matches!((t.sweep, primary), (Some(s), Some(p)) if s < p);
            t.target = Some(t.sweep.take().unwrap_or_else(|| blurriest(t.info.floor, t.info.file_levels)));
            t.px = std::mem::take(&mut t.sweep_px);
            t.observe(now);
        }
    }

    /// The reloads to start now (module notes, "Promotion and demotion"), at most
    /// [`MAX_STARTS_PER_FRAME`] and no more than leave [`MAX_IN_FLIGHT`] in flight; behind a
    /// loading screen ([`Gate::behind`]) [`BEHIND_STARTS_PER_FRAME`] and
    /// [`BEHIND_MAX_IN_FLIGHT`], promotions at once and no demotion.
    #[allow(dead_code)]
    pub fn choose(&self, now: f64, gate: Gate) -> Vec<Pick<K>> {
        self.choose_with_policy(now, gate, StreamPolicy::LEGACY)
    }

    /// Whether any tracked texture currently wants a restore, promotion, or (when tight) demotion.
    #[allow(dead_code)]
    pub fn has_actionable(&self, tight: bool, can_promote: bool) -> bool {
        self.tracked.values().any(|t| {
            if t.restore {
                return t.loaded > t.info.floor;
            }
            let Some(target) = t.target else { return false };
            (can_promote && target < t.loaded) || (tight && target > t.loaded)
        })
    }

    /// Budget-governed reload selection using an explicit [`StreamPolicy`] (Phase 4),
    /// honoring behind-the-loading-screen fast promotions when `gate.behind` is set.
    pub fn choose_with_policy(&self, now: f64, gate: Gate, policy: StreamPolicy) -> Vec<Pick<K>> {
        let (most, per_frame) = if gate.behind {
            (BEHIND_MAX_IN_FLIGHT, BEHIND_STARTS_PER_FRAME)
        } else {
            (policy.max_in_flight, policy.max_starts_per_frame)
        };
        let slots = most.saturating_sub(self.in_flight.len()).min(per_frame);
        if !gate.open || slots == 0 {
            return Vec::new();
        }
        let since = |t: Option<f64>, secs: f64| t.is_some_and(|t| now - t >= secs);
        // (rank, levels missing, size on screen): restores, then promotions, then demotions.
        let mut picks: Vec<(u8, u32, f32, Pick<K>)> = self
            .tracked
            .iter()
            .filter(|&(k, t)| {
                !self.in_flight.contains_key(k)
                    && t.failed_at.is_none_or(|f| now - f >= FAILED_BACKOFF_SECS)
                    && t.refused_at.is_none_or(|r| now - r >= MIN_GAP_SECS)
                    && (gate.behind || t.last_reload.is_none_or(|l| now - l >= MIN_GAP_SECS))
            })
            .filter_map(|(&key, t)| {
                if t.restore {
                    return (t.loaded > t.info.floor).then_some((0, 0, 0.0, Pick { key, level: t.info.floor, kind: Kind::Restore }));
                }
                let target = t.target?;
                if target < t.loaded && (gate.behind || (policy.can_promote && since(t.sharper_since, policy.promote_after_secs))) {
                    Some((1, t.loaded - target, t.px, Pick { key, level: target, kind: Kind::Promote }))
                } else if gate.tight && !gate.behind && target > t.loaded && since(t.blurrier_since, policy.demote_after_secs) {
                    Some((2, 0, -t.px, Pick { key, level: t.loaded + 1, kind: Kind::Demote }))
                } else {
                    None
                }
            })
            .collect();
        if picks.is_empty() {
            return Vec::new();
        }
        picks.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(b.2.total_cmp(&a.2)));
        picks.into_iter().take(slots).map(|(.., p)| p).collect()
    }

    /// The texture's path and role, for asking its reload.
    pub fn key_of(&self, key: K) -> Option<(&str, TextureUsage)> {
        self.tracked.get(&key).map(|t| (t.info.path.as_str(), t.info.usage))
    }

    /// A pick's reload was asked at `now`.
    pub fn started(&mut self, pick: &Pick<K>, now: f64) {
        let Some(t) = self.tracked.get_mut(&pick.key) else { return };
        t.last_reload = Some(now);
        self.in_flight.insert(pick.key, InFlight { kind: pick.kind, wanted_since: t.sharper_since, by_other: pick.kind == Kind::Promote && t.by_other });
    }

    /// The cache refused a pick's reload at `now`: it waits [`MIN_GAP_SECS`], behind a loading
    /// screen too (the next census sets its level right or drops it).
    pub fn refused(&mut self, key: K, now: f64) {
        if let Some(t) = self.tracked.get_mut(&key) {
            (t.last_reload, t.refused_at) = (Some(now), Some(now));
        }
    }

    /// A reload of texture `key` landed at `now`, at file level `Ok(level)` or failed. Reloads
    /// this tracker did not ask are ignored. What it was, for a reload it asked.
    pub fn landed(&mut self, key: K, result: Result<u32, &str>, now: f64) -> Option<Kind> {
        let flight = self.in_flight.remove(&key)?;
        let c = &mut self.counters;
        match result {
            Ok(level) => {
                match flight.kind {
                    Kind::Restore => c.restored += 1,
                    Kind::Promote => {
                        c.promoted += 1;
                        c.promoted_by_other += u64::from(flight.by_other);
                        if let Some(since) = flight.wanted_since {
                            c.wait_secs += (now - since).max(0.0);
                            c.waits += 1;
                        }
                    }
                    Kind::Demote => c.demoted += 1,
                }
                if flight.kind == Kind::Restore {
                    // Back at its floor, and no more streaming's.
                    self.tracked.remove(&key);
                } else if let Some(t) = self.tracked.get_mut(&key) {
                    t.loaded = level;
                    t.observe(now);
                }
            }
            Err(_) => {
                c.failed += 1;
                if let Some(t) = self.tracked.get_mut(&key) {
                    t.failed_at = Some(now);
                }
            }
        }
        Some(flight.kind)
    }

    /// Textures followed, reloads in flight, and textures whose target is sharper than their
    /// level loaded.
    pub fn tally(&self) -> (usize, usize, usize) {
        let below = self.tracked.values().filter(|t| t.target.is_some_and(|x| x < t.loaded)).count();
        (self.tracked.len(), self.in_flight.len(), below)
    }

    /// Whether nothing is left for a loading screen to wait for ([`Hold`]): no reload in
    /// flight, and no texture whose target is sharper than its level loaded, or that is to be
    /// put back at its floor, but those waiting out a failed reload's back-off
    /// ([`FAILED_BACKOFF_SECS`]). [design: such a texture cannot change within
    /// [`TEXTURES_HOLD_SECS`]; counted, it would hold every screen near it for the whole cap]
    pub fn sharpened(&self, now: f64) -> bool {
        self.in_flight.is_empty() && self.left(now).0 == 0
    }

    /// The textures left for a loading screen ([`Self::sharpened`]): those whose target is
    /// sharper than their level loaded, or that are to be put back at their floor, apart from
    /// those waiting out a failed reload's back-off; and those.
    pub fn left(&self, now: f64) -> (usize, usize) {
        let mut out = (0, 0);
        for t in self.tracked.values() {
            if t.target.is_some_and(|x| x < t.loaded) || (t.restore && t.loaded > t.info.floor) {
                if t.failed_at.is_none_or(|f| now - f >= FAILED_BACKOFF_SECS) {
                    out.0 += 1;
                } else {
                    out.1 += 1;
                }
            }
        }
        out
    }

    /// The mean wait from wanted to drawn of the promotions, in milliseconds (0 without any).
    pub fn mean_wait_ms(&self) -> f64 {
        if self.counters.waits == 0 {
            0.0
        } else {
            self.counters.wait_secs * 1000.0 / self.counters.waits as f64
        }
    }
}

/// What the sweeps' ends cost (#9021): each end takes the targets, the cache's census and the
/// next list of shapes, so it is the streamer's dearest step; measured to say how often it
/// runs and how long it takes. The ends behind a loading screen while its [`Hold`] is held
/// are not counted: they come every frame by design, unseen, and would swell play's figures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SweepEnds {
    /// Sweeps ended.
    pub count: u64,
    /// Their ends' time added up, and the longest (seconds).
    pub total_secs: f64,
    pub max_secs: f64,
}

impl SweepEnds {
    /// One end that took `secs`.
    pub fn add(&mut self, secs: f64) {
        self.count += 1;
        self.total_secs += secs;
        self.max_secs = self.max_secs.max(secs);
    }

    /// The mean end in microseconds (0 without any).
    pub fn mean_us(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.total_secs * 1e6 / self.count as f64
        }
    }

    /// The longest end in microseconds.
    pub fn max_us(&self) -> f64 {
        self.max_secs * 1e6
    }
}

/// Where a loading screen's wait for its textures is ([`Hold`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum HoldPhase {
    /// Not begun for this screen: the world's own waits have not been over yet.
    #[default]
    Waiting,
    /// Begun at `since` (real seconds), not over; `pure`: the sweep under way began on a ready
    /// frame, and every frame since has been ready.
    Holding { since: f64, pure: bool },
    /// Over for this screen.
    Over,
}

/// What a frame did to the [`Hold`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoldStep {
    /// Not held this frame.
    Idle,
    /// The hold began this frame.
    Began,
    /// Held.
    Holding,
    /// Ended this frame, `secs` after it began, by a sweep that left nothing below its target.
    Clean { secs: f64 },
    /// Ended this frame at [`TEXTURES_HOLD_SECS`] after it began, something still left.
    Capped,
}

/// The loading screen's wait for the textures in view to sharpen (module notes, **Behind the
/// loading screen**), as a pure state machine of the frames, each in two steps:
/// [`Hold::begin_frame`] before the sweep, [`Hold::after_sweep`] after it. It begins on the
/// first frame a screen is `ready` (the textures' turn, its last wait; a primary view to size
/// from) and ends when a sweep made wholly on ready frames ends with nothing left
/// ([`clean_sweep`]), or [`TEXTURES_HOLD_SECS`] after it began; then it is over until
/// the next screen or travel gone out under it. Frames not ready in between are not held (the
/// screen's other waits hold it) and break the sweep under way, but the clock goes on
/// [design: the cap bounds the whole hold, however often the other waits come back].
#[derive(Debug, Default)]
pub struct Hold {
    /// The screen it is for: (screens shown, travels gone out), `None` with none up.
    screen: Option<(u32, u32)>,
    phase: HoldPhase,
    /// Held this frame: begun, not over, and ready.
    live: bool,
}

impl Hold {
    /// The frame's first step, at `now`, before the sweep: the screen up (`None`: none) and
    /// whether it is ready. Begins the hold, ends it at its cap, and says whether it is held
    /// this frame ([`Hold::busy`]), which the sweep and the reloads follow.
    pub fn begin_frame(&mut self, screen: Option<(u32, u32)>, ready: bool, now: f64) -> HoldStep {
        if screen != self.screen {
            (self.screen, self.phase) = (screen, HoldPhase::Waiting);
        }
        self.live = false;
        if screen.is_none() {
            return HoldStep::Idle;
        }
        match self.phase {
            HoldPhase::Over => HoldStep::Idle,
            HoldPhase::Waiting if !ready => HoldStep::Idle,
            HoldPhase::Waiting => {
                // A sweep ending this frame began before: only the one beginning now counts.
                (self.phase, self.live) = (HoldPhase::Holding { since: now, pure: false }, true);
                HoldStep::Began
            }
            HoldPhase::Holding { since, .. } if now - since >= TEXTURES_HOLD_SECS => {
                self.phase = HoldPhase::Over;
                HoldStep::Capped
            }
            HoldPhase::Holding { since, .. } if !ready => {
                self.phase = HoldPhase::Holding { since, pure: false };
                HoldStep::Idle
            }
            HoldPhase::Holding { .. } => {
                self.live = true;
                HoldStep::Holding
            }
        }
    }

    /// The frame's second step, after the sweep: whether a sweep ended this frame, another
    /// beginning, with nothing left (`Some(true)`) or not (`Some(false)`); `None` when none
    /// ended. Ends the hold on a clean sweep made wholly on ready frames.
    pub fn after_sweep(&mut self, swept: Option<bool>, now: f64) -> HoldStep {
        let HoldPhase::Holding { since, pure } = self.phase else { return HoldStep::Idle };
        if !self.live {
            return HoldStep::Idle;
        }
        match swept {
            Some(true) if pure => {
                (self.phase, self.live) = (HoldPhase::Over, false);
                HoldStep::Clean { secs: now - since }
            }
            Some(_) => {
                self.phase = HoldPhase::Holding { since, pure: true };
                HoldStep::Holding
            }
            None => HoldStep::Holding,
        }
    }

    /// Whether the screen waits for the textures this frame (`Loading::textures_busy`), and
    /// the streamer works as behind the screen.
    pub fn busy(&self) -> bool {
        self.live
    }

    /// Whether the hold has begun for the screen up (held, or over): behind the screen the
    /// gate opens from then on.
    pub fn begun(&self) -> bool {
        self.phase != HoldPhase::Waiting
    }
}

/// The streamer's state: the decisions, and where the sweep is.
#[derive(Resource, Default)]
pub struct Streaming {
    tracker: Tracker<AssetId<Image>>,
    /// The shapes of the sweep under way, and the next to look at.
    list: Vec<Entity>,
    cursor: usize,
    /// When the sweep under way began (real seconds).
    swept_at: f64,
    /// When the last debug line was written (real seconds).
    last_debug: f64,
    /// Phase 4 GPU mip-feedback & domain budget diagnostics.
    last_gpu_feedback_slots: usize,
    last_gpu_feedback_readbacks: u64,
    last_budget_tight: bool,
    last_can_promote: bool,
    /// The sweeps' ends over the run, and their count at the last debug line.
    ends: SweepEnds,
    ends_at_debug: u64,
    /// This frame's views (kept to reuse the list's memory).
    views: Views,
    /// The loading screen's wait for its textures, and the promotions landed when it began.
    hold: Hold,
    hold_promoted: u64,
    /// Shapes sized in the sweep under way ([`clean_sweep`]), and in the last one ended.
    sized: usize,
    last_sized: usize,
    /// Promotions landed while a loading screen was up (the exit's line; the rest landed in
    /// play).
    promoted_behind: u64,
}

impl Streaming {
    pub fn telemetry(&self) -> TextureStreamingTelemetry {
        let (tracked, in_flight, below_target) = self.tracker.tally();
        let c = self.tracker.counters;
        TextureStreamingTelemetry {
            tracked,
            in_flight,
            below_target,
            promoted: c.promoted,
            demoted: c.demoted,
            restored: c.restored,
            failed: c.failed,
            mean_wait_ms: self.tracker.mean_wait_ms(),
            gpu_feedback_slots: self.last_gpu_feedback_slots,
            gpu_feedback_readbacks: self.last_gpu_feedback_readbacks,
            budget_tight: self.last_budget_tight,
            can_promote: self.last_can_promote,
        }
    }
}

/// The plugin; `read_ini`: a `--play` run, whose saved row counts; `benchmark`: a benchmark
/// run, off unless the test aid asks ([`wanted`]).
pub struct TextureStreamingPlugin {
    pub read_ini: bool,
    pub benchmark: bool,
}

/// Why the Texture streaming row is greyed on this machine: its GPU draws the world's
/// materials without bindless resources ([`NoBindless`]).
pub const NO_BINDLESS: &str = "Needs a GPU with bindless textures.";

/// Present when the world's materials are drawn without bindless resources: a reloaded
/// texture would never reach them (module notes), so streaming stays off and the row is greyed.
#[derive(Resource)]
pub struct NoBindless;

impl Plugin for TextureStreamingPlugin {
    fn build(&self, app: &mut App) {
        if let Ok(v) = std::env::var(ENV) {
            if aid_value(&v).is_none() {
                warn!("{ENV}={v}: expected 1 (on) or 0 (off); the Texture streaming setting decides");
            }
        }
        nvf_play::settings::set_disabled_status(app, KEY, |w| w.contains_resource::<NoBindless>().then_some(NO_BINDLESS));
    }

    /// Streaming is decided here, once the render plugin has made the device (plugins finish
    /// after every plugin is built) and before any texture loads (startup systems come after).
    fn finish(&self, app: &mut App) {
        let (on, source) = wanted(self.read_ini, self.benchmark);
        let from = source.describe(on);
        // A reloaded texture reaches the materials only through the bindless slabs
        // (nvf-assets texture/view_swap.rs): without bindless they would keep the low level
        // they first loaded at, while both copies are held.
        let bindless = app.world().get_resource::<bevy::render::renderer::RenderDevice>().map(bevy::render::material_bind_groups::material_uses_bindless_resources::<NifMaterial>);
        if bindless == Some(false) {
            app.insert_resource(NoBindless);
        }
        if !on {
            app.add_systems(Startup, move || info!("texture streaming: off ({from})"));
            return;
        }
        if bindless != Some(true) {
            let why = if bindless.is_none() { "no render device" } else { "this GPU draws the world's materials without bindless textures, which a reloaded texture needs to reach them" };
            app.add_systems(Startup, move || warn!("texture streaming: off: asked on ({from}), but {why}"));
            return;
        }
        if std::env::var(SWAP_AID_ENV).is_ok() {
            warn!("texture streaming on ({from}) with {SWAP_AID_ENV} set: both take the cache's finished reloads; texture streaming stays off");
            return;
        }
        // Before any texture loads (startup systems run after the plugins finish).
        nvf_assets::texture::set_streaming(true);
        app.init_resource::<Streaming>()
            .add_systems(Startup, move || {
                info!(
                    "texture streaming: on ({from}): world textures first load at file level min(floor + {}, levels - 3), the floor being the Texture size setting's, and reload sharper where seen big",
                    nvf_assets::texture::STREAM_START_EXTRA_LEVELS
                );
            })
            // After the world says what the loading screen still waits for, this frame's (and
            // so after `world::travel`, which unsettles the place the frame a travel goes out:
            // the hold never begins on the place left).
            .add_systems(Update, stream.after(crate::world::loading_gate))
            .add_systems(Last, report);
    }
}

/// The shapes a sweep looks at: those drawn with a NIF material, or its ground-blend variant.
type SweptShapes = Or<(With<MeshMaterial3d<NifMaterial>>, With<BlendShape>)>;

/// What [`stream`] reads of a shape.
type ShapeItem = (
    (&'static ViewVisibility, &'static InheritedVisibility),
    &'static GlobalTransform,
    &'static Aabb,
    Option<&'static MeshMaterial3d<NifMaterial>>,
    Option<&'static BlendShape>,
    Option<&'static RenderLayers>,
);

/// What [`collect_views`] reads of a 3D camera: whether it is the player's, and whether it
/// is the water mirror's or the scene cube's (left out: module notes, **Targets**).
type CameraItem = (
    Entity,
    &'static Camera,
    &'static GlobalTransform,
    &'static Projection,
    Option<&'static RenderLayers>,
    Option<&'static Frustum>,
    (Has<nvf_play::PlayerCamera>, Has<crate::reflection::ReflectionCamera>, Has<crate::scene_cube::SceneCubeCamera>),
);

/// The 3D cameras.
type PlayCameras<'w, 's> = Query<'w, 's, CameraItem, With<Camera3d>>;

/// What tells whether memory is tight (module notes).
type MemoryState<'w> = (Option<Res<'w, MemoryBudget>>, Option<Res<'w, GpuLedger>>, Option<Res<'w, TextureByteBound>>);

/// The primary view's camera, the play camera: the active player camera; without one
/// (explorer mode has none), the active 3D camera drawn last (the window's view, drawn after
/// any view into a texture).
fn primary_camera(cameras: &PlayCameras) -> Option<Entity> {
    let active = || cameras.iter().filter(|(_, c, ..)| c.is_active);
    let (e, ..) = active().find(|(.., (player, _, _))| *player).or_else(|| active().max_by_key(|(_, c, ..)| c.order))?;
    Some(e)
}

/// A camera's view: perspective or orthographic, drawing into a target of some height. An
/// orthographic view's height is read from the projection the camera computed and draws with
/// ([`ortho_view_height`]), not from `OrthographicProjection::area`, which only Bevy's camera
/// system refreshes: a projection written each frame after it (minimap_render.rs) would leave
/// the default area there. [design] An orthographic camera gives a view only once the camera
/// system has run for it (its target size is known, `physical_target_size`): until then its
/// matrix is the identity, which reads as a height of 2, and an explicit `viewport` would
/// still give it a viewport height.
fn view_of(camera: &Camera, at: &GlobalTransform, projection: &Projection, layers: Option<&RenderLayers>, frustum: Option<&Frustum>) -> Option<View> {
    let lens = match projection {
        Projection::Perspective(p) => Lens::Perspective(p.fov),
        Projection::Orthographic(_) => {
            camera.physical_target_size()?;
            Lens::Orthographic(ortho_view_height(camera.clip_from_view())?)
        }
        _ => return None,
    };
    let viewport_h = camera.physical_viewport_size()?.y as f32;
    (viewport_h > 0.0).then(|| View { eye: at.translation(), lens, viewport_h, layers: layers.unwrap_or(DEFAULT_LAYERS).clone(), frustum: frustum.copied() })
}

/// This frame's views into `views` (module notes, **Targets**): the primary, the play camera
/// ([`primary_camera`]) when it is a perspective view with a viewport, as before #9019 (else
/// none, and nothing is sized: [`Views::size`]); and every other active 3D camera but the
/// water mirror's and the scene cube's.
fn collect_views(cameras: &PlayCameras, views: &mut Views) {
    let primary = primary_camera(cameras);
    views.primary = None;
    views.others.clear();
    for (e, camera, at, projection, layers, frustum, (_, mirror, cube)) in cameras.iter() {
        if !camera.is_active {
            continue;
        }
        if Some(e) == primary {
            views.primary = view_of(camera, at, projection, layers, frustum).filter(|v| matches!(v.lens, Lens::Perspective(_)));
        } else if !mirror && !cube {
            views.others.extend(view_of(camera, at, projection, layers, frustum));
        }
    }
}

/// Whether memory is tight (module notes): the memory budget says the caches are pressed, or
/// the texture cache's unused bytes on the GPU ledger are over the texture byte bound. The
/// bound is the one on unused textures (memory_budget.rs `TEXTURE_IDLE_SHARE` of the budget),
/// so it is compared with the idle bytes, not with all the cache holds: textures in use
/// within the budget are not memory to give back.
fn memory_tight(pressed: bool, ledger: Option<&GpuLedger>, bound: Option<&TextureByteBound>) -> bool {
    let over = match (ledger, bound) {
        (Some(l), Some(TextureByteBound(Some(b)))) => l.textures_idle > *b,
        _ => false,
    };
    pressed || over
}

/// A bounding box's centre and bounding-sphere radius in the world.
fn sphere(t: &GlobalTransform, aabb: &Aabb) -> (Vec3, f32) {
    let m = t.affine().matrix3;
    let scale = m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
    (t.transform_point(Vec3::from(aabb.center)), Vec3::from(aabb.half_extents).length() * scale)
}

/// The streamer's frame (module notes): look at the next shapes of the sweep, end the sweep
/// when they are all looked at (targets, then the cache's census), take the landed reloads,
/// and start the reloads [`Tracker::choose`] picks.
#[allow(clippy::too_many_arguments)]
fn stream(
    real: Res<Time<Real>>,
    mut state: ResMut<Streaming>,
    cache: Option<ResMut<TextureCache>>,
    (images, materials): (Res<Assets<Image>>, Res<Assets<NifMaterial>>),
    (data, formats): (Option<Res<nvf_assets::GameData>>, Option<Res<CompressedImageFormatSupport>>),
    (streamer, mut loading): (Option<Res<crate::world::Streamer>>, Option<ResMut<nvf_play::loading::Loading>>),
    (budget, ledger, bound): MemoryState,
    outer_feedback: Option<Res<crate::outer_world_gpu::OuterMipFeedbackBridge>>,
    cameras: PlayCameras,
    swept: Query<Entity, SweptShapes>,
    shapes: Query<ShapeItem>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::tex_streaming");
    let (Some(mut cache), Some(data)) = (cache, data) else {
        set_textures_busy(&mut loading, false);
        return;
    };
    let now = real.elapsed_secs_f64();
    let state = &mut *state;

    // Behind a loading screen (module notes, **Behind the loading screen**): ready once the
    // place has settled, it is the textures' turn (`Loading::textures_turn`: the screen waits
    // for nothing else, its last wait) and there is a primary view to size from; the hold
    // ([`Hold`]) decides whether this frame works as behind the screen. The turn covers what
    // the world's own waits were: a travel not gone out yet (the screen waits for it to go
    // out, no wait list), the cells (cells to draw, cells in physics), the actors in view
    // (actors to draw) and the start's residents (actors to place, until its cap).
    let settled = streamer.as_deref().is_some_and(|s| s.settled);
    let screen = loading.as_deref().filter(|l| l.active()).map(|l| (l.shown, l.travels_sent));
    let turn = loading.as_deref().is_some_and(|l| l.textures_turn);
    collect_views(&cameras, &mut state.views);
    let ready = hold_ready(screen.is_some(), settled, turn, state.views.primary.is_some());
    let step = state.hold.begin_frame(screen, ready, now);
    match step {
        HoldStep::Began => state.hold_promoted = state.tracker.counters.promoted,
        HoldStep::Capped => {
            let (below, failed) = state.tracker.left(now);
            let failed = failed_suffix(failed);
            warn!("texture streaming: {below} textures still below target after {TEXTURES_HOLD_SECS:.0} s behind the loading screen; going on (they sharpen after it){failed}");
        }
        _ => {}
    }
    let held = state.hold.busy();
    // Phase 3+4: Hard domain VRAM budget governs proactive demotion (>78% texture pool)
    // and promotion ceiling (<86% texture pool), well ahead of 85%/95% global VRAM pressure.
    let pressed = budget.as_deref().is_some_and(|b| b.pressed);
    let domain_budget = budget.as_deref().and_then(|b| b.domains.budget);
    let tight = memory_tight(pressed, ledger.as_deref(), bound.as_deref())
        || domain_budget.is_some_and(|b| b.should_demote());
    let can_promote = domain_budget.is_none_or(|b| b.can_promote());
    state.last_budget_tight = tight;
    state.last_can_promote = can_promote;

    // The sweep: its end, then this frame's shapes. In play a sweep that looked at all its
    // shapes (none, on a loading screen or the main menu, or fewer than a frame's) waits until
    // [`SWEEP_EVERY_SECS`] after its start before the next begins, rather than ending a sweep
    // and taking the cache's census every frame ([`sweep_due`]); while held behind the screen
    // one begins each frame its shapes are all looked at, and its end is not counted in the
    // sweeps' figures ([`SweepEnds`]).
    let due = if held { state.cursor >= state.list.len() } else { sweep_due(state.cursor, state.list.len(), now, state.swept_at) };
    let mut ended = None;
    if due {
        let started = std::time::Instant::now();
        state.swept_at = now;
        if let Some(ref bridge) = outer_feedback {
            if let Ok(fb) = bridge.0.lock() {
                state.last_gpu_feedback_slots = fb.last_nonzero_slots;
                state.last_gpu_feedback_readbacks = fb.readbacks_completed;
                for (&img_id, &needed_side) in &fb.demands {
                    state.tracker.see_needed_side(img_id, needed_side);
                }
            }
        }
        state.tracker.end_sweep(now);
        let census = cache.stream_census(&images);
        let pairs = |list: &[StreamedTexture]| list.iter().map(|t| (t.id, Info::from(t))).collect::<Vec<_>>();
        state.tracker.refresh(pairs(&census.streamed), pairs(&census.restore), now);
        state.list = swept.iter().collect();
        state.cursor = 0;
        state.last_sized = std::mem::take(&mut state.sized);
        if held {
            ended = Some(clean_sweep(state.tracker.sharpened(now), state.last_sized));
        } else {
            state.ends.add(started.elapsed().as_secs_f64());
        }
    }
    // Without a primary view nothing is looked at and the sweep stands still ([`Views::size`]).
    // While held behind the screen all its shapes are looked at in one frame, and which count
    // as seen is [`counts_as_seen`]'s.
    let seeing = Seeing { held, tight, began: step == HoldStep::Began };
    if state.views.primary.is_some() {
        let end = if held { state.list.len() } else { (state.cursor + ENTITIES_PER_FRAME).min(state.list.len()) };
        for &e in &state.list[state.cursor..end] {
            let Ok(((viewed, shown), at, aabb, ordinary, blend, layers)) = shapes.get(e) else { continue };
            if !counts_as_seen(viewed.get(), shown.get(), seeing) {
                continue;
            }
            let Some(material) = source_material(ordinary, blend).and_then(|h| materials.get(h)) else { continue };
            let s = &material.extension;
            if s.first_person || s.pipboy_screen || nvf_assets::terrain_sampling::repeat_valid(s.terrain_repeat) {
                continue;
            }
            let (centre, radius) = sphere(at, aabb);
            let Some(size) = state.views.size(centre, radius, layers.unwrap_or(DEFAULT_LAYERS)) else { continue };
            state.sized += 1;
            for image in nvf_assets::release::material_images(material) {
                state.tracker.see_sized(image.id(), size);
            }
        }
        state.cursor = end;
    }

    // The reloads landed (this streamer is the cache's only asker: plugin notes), the
    // promotions among them counted apart while a screen is up.
    let promoted = state.tracker.counters.promoted;
    for r in cache.take_reloaded() {
        let result = r.result.as_ref().map(|_| r.level).map_err(String::as_str);
        if let (Some(kind), Err(why)) = (state.tracker.landed(r.id, result, now), &r.result) {
            debug!("texture streaming: {} not reloaded ({kind:?}): {why}", r.path);
        }
    }
    if screen.is_some() {
        state.promoted_behind += state.tracker.counters.promoted - promoted;
    }

    // The hold's end on a clean sweep: one line, `n` the promotions landed during the hold.
    if let HoldStep::Clean { secs } = state.hold.after_sweep(ended, now) {
        // The count the hold's own test uses ([`Tracker::left`]); those waiting out a failed
        // reload's back-off said apart, after the shapes (the start of the line is matched).
        let (below, failed) = state.tracker.left(now);
        let n = state.tracker.counters.promoted - state.hold_promoted;
        let failed = failed_suffix(failed);
        info!("texture streaming: {n} textures sharpened behind the loading screen in {:.0} ms, {below} still below target ({} shapes sized){failed}", secs * 1000.0, state.last_sized);
    }
    set_textures_busy(&mut loading, state.hold.busy());

    // The reloads to start: none while the place settles; behind a screen none before its
    // hold begins [design: until then the world's own reads (cells, actors, the start's
    // residents) go first on the read pool, and the place may still be the one left], the
    // behind-the-screen rules while it is held, play's after it.
    let gate = gate_for(settled, screen.is_some(), state.hold.begun(), tight, held);
    let policy = StreamPolicy::phase4_fast(can_promote);
    for pick in state.tracker.choose_with_policy(now, gate, policy) {
        let Some((path, usage)) = state.tracker.key_of(pick.key).map(|(p, u)| (p.to_string(), u)) else { continue };
        match cache.reload_at(&path, usage, pick.level, &data, &images, formats.as_deref()) {
            Ok(_) => state.tracker.started(&pick, now),
            Err(why) => {
                debug!("texture streaming: {path} not asked at level {} ({:?}): {why}", pick.level, pick.kind);
                state.tracker.refused(pick.key, now);
            }
        }
    }

    if now - state.last_debug >= DEBUG_EVERY_SECS {
        state.last_debug = now;
        let (followed, flying, below) = state.tracker.tally();
        let c = state.tracker.counters;
        let ends = state.ends;
        debug!(
            "texture streaming: {followed} textures followed, {below} below target, {flying} reloads in flight; {} promoted, {} demoted, {} restored, {} failed; memory tight: {}; {} sweeps ended since the last line ({} in all, each end {:.0} µs on average, {:.0} µs at most)",
            c.promoted,
            c.demoted,
            c.restored,
            c.failed,
            if gate.tight { "yes" } else { "no" },
            ends.count - state.ends_at_debug,
            ends.count,
            ends.mean_us(),
            ends.max_us()
        );
        state.ends_at_debug = ends.count;
    }
}

/// Whether a sweep that ended while held leaves the hold nothing to wait for: nothing in
/// flight or below its target ([`Tracker::sharpened`]), and it sized at least one shape
/// (`sized`) [design: a sweep that sized nothing, every shape hidden, says nothing of what
/// the player will see; the hold goes on, to its cap if need be].
fn clean_sweep(sharpened: bool, sized: usize) -> bool {
    sharpened && sized > 0
}

/// What the hold's end lines add for the textures waiting out a failed reload's back-off
/// (nothing without any).
fn failed_suffix(failed: usize) -> String {
    if failed > 0 {
        format!(", {failed} waiting after a failed reload")
    } else {
        String::new()
    }
}

/// Whether a frame is ready for the hold (module notes, **Behind the loading screen**): a
/// screen up, the place settled, the textures' turn (`Loading::textures_turn`) and a primary
/// view to size from.
fn hold_ready(screen_up: bool, settled: bool, turn: bool, primary: bool) -> bool {
    screen_up && settled && turn && primary
}

/// The frame's gate: open once the place has settled, and behind a screen only once its hold
/// has begun (held or over); the behind-the-screen rules while held. With no screen up it is
/// the gate of play, as before #9020: open when the place has settled.
fn gate_for(settled: bool, screen_up: bool, begun: bool, tight: bool, held: bool) -> Gate {
    Gate { open: settled && (!screen_up || begun), tight, behind: held }
}

/// How a sweep's frame sees: held behind a loading screen, memory tight, and whether the hold
/// began this frame.
#[derive(Clone, Copy, Debug)]
struct Seeing {
    held: bool,
    tight: bool,
    began: bool,
}

/// Whether a shape counts as seen in a sweep: in play, and while memory is tight, one some
/// view drew last frame (`viewed`, `ViewVisibility`); while held behind a loading screen with
/// memory to spare, every shape shown (`shown`, `InheritedVisibility`) [design: nothing has
/// been drawn behind the screen and the player may turn at once; on a card already short no
/// wider than play, so nothing is promoted there that play would not]. With memory tight none
/// on the frame the hold began: the view drawn the frame before was the pipeline prewarm's,
/// unculled (pipeline_prewarm.rs takes its marks off in the PostUpdate after the screen began
/// settling, which is the turn's frame, so the culled view is first read the frame after).
fn counts_as_seen(viewed: bool, shown: bool, seeing: Seeing) -> bool {
    match seeing {
        Seeing { held: true, tight: false, .. } => shown,
        Seeing { held: true, tight: true, began: true } => false,
        _ => viewed,
    }
}

/// Tell the loading screen whether it waits for the textures, written only when it changes.
fn set_textures_busy(loading: &mut Option<ResMut<nvf_play::loading::Loading>>, busy: bool) {
    if let Some(l) = loading.as_mut().filter(|l| l.textures_busy != busy) {
        l.textures_busy = busy;
    }
}

/// The exit's summary line.
fn report(mut exit: MessageReader<AppExit>, state: Res<Streaming>) {
    if exit.read().next().is_some() {
        let c = state.tracker.counters;
        let (_, _, below) = state.tracker.tally();
        info!(
            "texture streaming: {} promoted, {} demoted, {} failed, {below} still below target, mean wait from wanted to drawn {:.0} ms",
            c.promoted,
            c.demoted,
            c.failed,
            state.tracker.mean_wait_ms()
        );
        info!("texture streaming: {} promotions landed behind loading screens, {} in play", state.promoted_behind, c.promoted - state.promoted_behind);
        if c.restored > 0 {
            info!("texture streaming: {} textures put back at their floor after something other than a world model asked for them", c.restored);
        }
        if c.promoted_by_other > 0 {
            info!("texture streaming: {} of the promoted were wanted by a view other than the player's", c.promoted_by_other);
        }
        let ends = state.ends;
        if ends.count > 0 {
            info!("texture streaming: {} sweeps ended, each end {:.0} µs on average, {:.0} µs at most", ends.count, ends.mean_us(), ends.max_us());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_assets::texture::stream_start_level;

    /// A texture of a 2048-texel file with 12 levels, floor 0, loaded at `loaded`.
    fn info(loaded: u32) -> Info {
        Info { path: format!("textures\\t{loaded}.dds"), usage: TextureUsage::Color, top_level: loaded, floor: 0, file_levels: 12, file_side: 2048 }
    }

    /// Memory is tight when the budget is pressed or the unused texture bytes pass the bound;
    /// textures in use, however many, do not make it tight.
    #[test]
    fn memory_is_tight_on_pressure_or_unused_bytes_over_the_bound() {
        const GB: u64 = 1 << 30;
        let bound = TextureByteBound(Some(4 * GB));
        // A busy place within budget: 4.3 GB in use, 0.5 GB idle, bound 4 GB.
        let busy = GpuLedger { textures_in_use: 4 * GB + GB / 4, textures_idle: GB / 2, ..Default::default() };
        assert!(!memory_tight(false, Some(&busy), Some(&bound)), "in-use bytes are not idle bytes");
        assert!(memory_tight(true, Some(&busy), Some(&bound)), "the budget's pressure decides alone");
        let idle = GpuLedger { textures_in_use: GB, textures_idle: 5 * GB, ..Default::default() };
        assert!(memory_tight(false, Some(&idle), Some(&bound)));
        // No bound (no budget known) or no ledger: only the pressure.
        assert!(!memory_tight(false, Some(&idle), Some(&TextureByteBound(None))));
        assert!(!memory_tight(false, None, Some(&bound)));
    }

    /// No textures, for a census list.
    fn none() -> Vec<(u32, Info)> {
        Vec::new()
    }

    /// A tracker following `keys`, each loaded at level 2, after one sweep at `now` in which
    /// each was seen at `px` pixels.
    fn swept(keys: &[(u32, Option<f32>)], now: f64) -> Tracker<u32> {
        let mut t = Tracker::default();
        t.refresh(keys.iter().map(|&(k, _)| (k, info(2))), none(), now);
        for &(k, px) in keys {
            t.see(k, px);
        }
        t.end_sweep(now);
        t
    }

    const OPEN: Gate = Gate { open: true, tight: false, behind: false };
    const TIGHT: Gate = Gate { open: true, tight: true, behind: false };
    /// Held behind a loading screen, memory tight or not.
    const BEHIND: Gate = Gate { open: true, tight: false, behind: true };
    const BEHIND_TIGHT: Gate = Gate { open: true, tight: true, behind: true };

    #[test]
    fn the_start_level_is_two_past_the_floor_and_keeps_three_levels() {
        assert_eq!(stream_start_level(0, 12), Some(2), "Full");
        assert_eq!(stream_start_level(1, 12), Some(3), "Half");
        assert_eq!(stream_start_level(2, 12), Some(4), "Quarter");
        assert_eq!(stream_start_level(0, 4), Some(1), "a short chain keeps three levels");
        assert_eq!(stream_start_level(0, 3), Some(0), "three levels: at its floor");
        assert_eq!(stream_start_level(2, 5), Some(2), "never sharper than the floor");
        assert_eq!(stream_start_level(0, 2), None, "too short to stream");
        assert_eq!(stream_start_level(1, 3), None, "no level at or past the floor keeps three");
        assert_eq!(stream_start_level(0, 0), None);
    }

    #[test]
    fn the_size_on_screen_follows_distance_and_the_camera_inside_is_none() {
        let fov = 90f32.to_radians();
        let near = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-3);
        assert!(near(projected_px(50.0, 1000.0, fov, 1000.0), 50.0));
        assert!(near(projected_px(50.0, 2000.0, fov, 1000.0), 25.0), "twice as far, half the size");
        assert!(near(projected_px(50.0, 1000.0, fov, 2000.0), 100.0), "a taller viewport, more pixels");
        assert_eq!(projected_px(50.0, 40.0, fov, 1000.0), None, "inside the sphere");
        assert_eq!(projected_px(50.0, 50.0, fov, 1000.0), None, "touching it");
    }

    /// A perspective view at `eye` looking down -z, 60° tall, over 1000 pixels, drawing
    /// `layers`, its frustum from 1 to 10,000 units out.
    fn perspective_view(eye: Vec3, layers: RenderLayers) -> View {
        let fov = 60f32.to_radians();
        let projection = Projection::Perspective(PerspectiveProjection { fov, aspect_ratio: 1.0, near: 1.0, far: 10_000.0, ..default() });
        let frustum = projection.compute_frustum(&GlobalTransform::from(Transform::from_translation(eye)));
        View { eye, lens: Lens::Perspective(fov), viewport_h: 1000.0, layers, frustum: Some(frustum) }
    }

    fn near(a: Option<f32>, b: f32) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-3)
    }

    /// With the primary view alone, a shape's size is the primary's, as before #9019, whatever
    /// its layers or where it is (no frustum test).
    #[test]
    fn the_primary_view_alone_sizes_as_before() {
        // Hidden from the compiler: it may work out one side's tangent itself and leave the
        // other to run time, and the two differ in the last bit.
        let fov = std::hint::black_box(60f32.to_radians());
        let primary = View { lens: Lens::Perspective(fov), ..perspective_view(Vec3::ZERO, RenderLayers::default()) };
        let views = Views { primary: Some(primary), others: Vec::new() };
        for (centre, layers) in [(Vec3::new(0.0, 0.0, -2000.0), RenderLayers::default()), (Vec3::new(0.0, 0.0, 2000.0), RenderLayers::layer(9))] {
            let today = projected_px(50.0, centre.length(), fov, 1000.0);
            assert_eq!(views.size(centre, 50.0, &layers), Some(ShapeSize { px: today, primary: today }), "{centre}");
        }
        let inside = views.size(Vec3::new(0.0, 0.0, -10.0), 50.0, &RenderLayers::default());
        assert_eq!(inside, Some(ShapeSize { px: None, primary: None }), "the eye inside: the floor");
        assert_eq!(Views::default().size(Vec3::ZERO, 50.0, &RenderLayers::default()), None, "no view");
    }

    /// Without a primary view nothing is sized, whatever the other views draw: the sweep
    /// stands still, as before #9019.
    #[test]
    fn without_a_primary_view_the_others_size_nothing() {
        let stage = RenderLayers::layer(7);
        let views = Views { primary: None, others: vec![perspective_view(Vec3::new(0.0, 0.0, -5000.0), stage.clone())] };
        assert_eq!(views.size(Vec3::new(0.0, 0.0, -6000.0), 50.0, &stage), None);
        assert_eq!(views.size(Vec3::new(0.0, 0.0, -5000.0), 50.0, &stage), None, "not even the floor of an eye inside");
    }

    /// A shape far from the primary view but near another view that draws it takes that
    /// view's size; only views whose layers meet the shape's and whose frustum holds it count.
    #[test]
    fn another_view_that_draws_a_shape_can_size_it_bigger() {
        let stage = RenderLayers::layer(7);
        let primary = perspective_view(Vec3::ZERO, RenderLayers::default());
        let other = perspective_view(Vec3::new(0.0, 0.0, -5000.0), RenderLayers::from_layers(&[0, 7]));
        let views = Views { primary: Some(primary.clone()), others: vec![other] };
        let fov = 60f32.to_radians();
        // 6,000 units from the primary's eye, 1,000 ahead of the other's.
        let centre = Vec3::new(0.0, 0.0, -6000.0);
        let size = views.size(centre, 50.0, &stage).expect("counted");
        assert!(near(size.px, projected_px(50.0, 1000.0, fov, 1000.0).unwrap()), "the other view's size, {size:?}");
        assert!(near(size.primary, projected_px(50.0, 6000.0, fov, 1000.0).unwrap()), "the primary's kept apart");
        // On a layer the other view does not draw: the primary's size alone.
        let apart = views.size(centre, 50.0, &RenderLayers::layer(3)).unwrap();
        assert_eq!(apart.px, apart.primary);
        // Behind the other view's eye (outside its frustum): the primary's alone.
        let behind = views.size(Vec3::new(0.0, 0.0, -4000.0), 50.0, &stage).unwrap();
        assert_eq!(behind.px, behind.primary);
        // A view with no frustum does not count.
        let blind = Views { primary: Some(primary), others: vec![View { frustum: None, ..perspective_view(Vec3::new(0.0, 0.0, -5000.0), stage.clone()) }] };
        let unseen = blind.size(centre, 50.0, &stage).unwrap();
        assert_eq!(unseen.px, unseen.primary);
    }

    /// An orthographic view's size depends on its view area, not on distance.
    #[test]
    fn an_orthographic_views_size_is_the_sphere_over_its_view_area() {
        assert!((ortho_px(50.0, 960.0, 720.0) - 75.0).abs() < 1e-3, "100 units across of 960 over 720 pixels");
        assert!((ortho_px(50.0, 480.0, 720.0) - 150.0).abs() < 1e-3, "half the view area, twice the size");
        let projection = OrthographicProjection { area: Rect::new(-500.0, -480.0, 500.0, 480.0), near: 0.0, far: 6000.0, ..OrthographicProjection::default_3d() };
        let eye = Vec3::new(0.0, 0.0, 3000.0);
        let frustum = Projection::Orthographic(projection).compute_frustum(&GlobalTransform::from(Transform::from_translation(eye)));
        let table = View { eye, lens: Lens::Orthographic(960.0), viewport_h: 720.0, layers: RenderLayers::layer(7), frustum: Some(frustum) };
        // The primary far off: 100,000 units from the table.
        let views = Views { primary: Some(perspective_view(Vec3::new(0.0, 100_000.0, 0.0), RenderLayers::default())), others: vec![table] };
        let size = views.size(Vec3::new(100.0, 0.0, 0.0), 50.0, &RenderLayers::layer(7)).expect("on the table");
        assert!(near(size.px, 75.0));
        let off = views.size(Vec3::new(2000.0, 0.0, 0.0), 50.0, &RenderLayers::layer(7)).unwrap();
        assert_eq!(off.px, off.primary, "off the table's view: the primary's alone");
    }

    /// The clip-from-view matrix Bevy's camera system computes for an orthographic camera
    /// whose view area is `area`, from `near` to `far` (`CameraProjection::get_clip_from_view`).
    fn ortho_matrix(area: Rect, near: f32, far: f32) -> Mat4 {
        Projection::Orthographic(OrthographicProjection { area, near, far, ..OrthographicProjection::default_3d() }).get_clip_from_view()
    }

    /// An orthographic view's height comes from the projection matrix it draws with; a matrix
    /// that gives no finite height above zero, or a perspective one, gives none.
    #[test]
    fn an_orthographic_views_height_is_read_from_its_matrix() {
        let m = ortho_matrix(Rect::new(-640.0, -360.0, 640.0, 600.0), 1.0, 3000.0);
        assert!(ortho_view_height(m).is_some_and(|h| (h - 960.0).abs() < 1e-2), "{:?}", ortho_view_height(m));
        let m = ortho_matrix(Rect::new(-10.0, -2.5, 10.0, 2.5), 0.0, 100.0);
        assert!(ortho_view_height(m).is_some_and(|h| (h - 5.0).abs() < 1e-4));
        assert_eq!(ortho_view_height(Mat4::ZERO), None, "no height");
        assert_eq!(ortho_view_height(Mat4::from_scale(Vec3::new(1.0, -0.5, 1.0))), None, "below zero");
        assert_eq!(ortho_view_height(Mat4::from_scale(Vec3::splat(f32::NAN))), None);
        let perspective = Projection::Perspective(PerspectiveProjection { fov: 1.0, aspect_ratio: 1.5, near: 2.0, ..default() }).get_clip_from_view();
        assert_eq!(ortho_view_height(perspective), None, "a perspective matrix");
        assert_eq!(ortho_view_height(Mat4::IDENTITY), Some(2.0), "the identity is orthographic: the target size guards it");
    }

    /// An eye inside the shape's sphere in any view that draws it gives the floor.
    #[test]
    fn an_eye_inside_the_sphere_in_any_view_wins() {
        let primary = perspective_view(Vec3::ZERO, RenderLayers::default());
        let at = Vec3::new(0.0, 0.0, -3000.0);
        let views = Views { primary: Some(primary), others: vec![perspective_view(at, RenderLayers::default())] };
        let size = views.size(at, 50.0, &RenderLayers::default()).unwrap();
        assert_eq!(size.px, None);
        assert!(size.primary.is_some(), "the primary sees it small");
    }

    /// The views a frame collects: inactive cameras and those with no viewport height are
    /// skipped; the player's camera is the primary, else the active camera of the highest
    /// order; the water mirror's and the scene cube's are left out of the others; a camera on
    /// another layer is among the others with its layers and frustum; an orthographic one
    /// takes its height from its matrix, and gives no view before its target size is known or
    /// as the primary.
    #[test]
    fn the_views_are_the_active_cameras_the_primary_by_the_old_rule() {
        use bevy::camera::Viewport;
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let camera = |order: isize, is_active: bool, h: u32| Camera { order, is_active, viewport: Some(Viewport { physical_size: UVec2::new(h * 2, h), ..default() }), ..default() };
        let at = |x: f32| GlobalTransform::from(Transform::from_xyz(x, 0.0, 0.0));
        let perspective = || Projection::Perspective(PerspectiveProjection::default());
        let mut spawn = |c: Camera, x: f32, p: Projection| world.spawn((Camera3d::default(), c, p, at(x))).id();
        spawn(camera(10, false, 720), 1.0, perspective());
        let player = spawn(camera(0, true, 720), 2.0, perspective());
        let other = spawn(camera(5, true, 512), 3.0, perspective());
        let mirror = spawn(camera(-1, true, 720), 4.0, perspective());
        let cube = spawn(camera(-2, true, 128), 5.0, perspective());
        // An orthographic camera as the camera system leaves it: its matrix and target size.
        let ortho = |order: isize| {
            let mut c = camera(order, true, 720);
            c.computed.clip_from_view = ortho_matrix(Rect::new(-640.0, -480.0, 640.0, 480.0), 1.0, 6000.0);
            c.computed.target_info = Some(bevy::camera::RenderTargetInfo { physical_size: UVec2::new(1440, 720), scale_factor: 1.0 });
            c
        };
        let orthographic = || Projection::Orthographic(OrthographicProjection::default_3d());
        spawn(ortho(1), 6.0, orthographic());
        spawn(camera(2, true, 0), 7.0, perspective());
        // Before the camera system's first run: an identity matrix, no target size, but an
        // explicit viewport.
        spawn(camera(-3, true, 720), 9.0, orthographic());
        world.entity_mut(player).insert(nvf_play::PlayerCamera);
        world.entity_mut(other).insert(RenderLayers::layer(7));
        world.entity_mut(mirror).insert(crate::reflection::ReflectionCamera);
        world.entity_mut(cube).insert(crate::scene_cube::SceneCubeCamera);

        let mut state: SystemState<Query<CameraItem, With<Camera3d>>> = SystemState::new(&mut world);
        let collect = |state: &mut SystemState<Query<CameraItem, With<Camera3d>>>, world: &World| {
            let mut views = Views::default();
            collect_views(&state.get(world).expect("cameras"), &mut views);
            views
        };
        let eyes = |views: &Views| {
            let mut x: Vec<f32> = views.others.iter().map(|v| v.eye.x).collect();
            x.sort_by(f32::total_cmp);
            x
        };

        let views = collect(&mut state, &world);
        assert_eq!(views.primary.as_ref().map(|v| v.eye.x), Some(2.0), "the player's camera");
        assert_eq!(eyes(&views), vec![3.0, 6.0], "the inactive, mirror, cube and zero-height cameras left out");
        let staged = views.others.iter().find(|v| v.eye.x == 3.0).unwrap();
        assert_eq!((&staged.layers, staged.frustum.is_some(), staged.viewport_h), (&RenderLayers::layer(7), true, 512.0));
        let table = views.others.iter().find(|v| v.eye.x == 6.0).unwrap();
        assert!(matches!(table.lens, Lens::Orthographic(h) if (h - 960.0).abs() < 1e-2), "{:?}", table.lens);
        assert_eq!(table.layers, RenderLayers::default(), "no layers: the default one");

        // No player's camera: the active camera of the highest order with a view (the
        // zero-height one, order 2, is below the other's 5).
        world.despawn(player);
        let views = collect(&mut state, &world);
        assert_eq!(views.primary.as_ref().map(|v| v.eye.x), Some(3.0));
        assert_eq!(eyes(&views), vec![6.0]);

        // The primary's viewport has no height (a minimised window): no primary view, and the
        // camera is not among the others either.
        world.get_mut::<Camera>(other).unwrap().viewport = Some(Viewport { physical_size: UVec2::new(16, 0), ..default() });
        let views = collect(&mut state, &world);
        assert!(views.primary.is_none());
        assert_eq!(eyes(&views), vec![6.0]);
        assert_eq!(views.size(Vec3::new(6.0, 0.0, -100.0), 50.0, &RenderLayers::default()), None, "nothing sized");

        // An orthographic camera of the highest order and no player's camera: no primary view
        // (as before #9019), and it is not among the others either.
        let mut spawn = |c: Camera, x: f32, p: Projection| world.spawn((Camera3d::default(), c, p, at(x))).id();
        spawn(ortho(50), 8.0, orthographic());
        let views = collect(&mut state, &world);
        assert!(views.primary.is_none());
        assert_eq!(eyes(&views), vec![6.0]);
    }

    /// A promotion whose target only another view asked for is counted apart; one the
    /// primary asked for as sharp is not.
    #[test]
    fn promotions_another_view_wanted_are_counted() {
        let mut t = Tracker::default();
        t.refresh([(1, info(2)), (2, info(2)), (3, info(2)), (4, info(2))], none(), 0.0);
        // 1: small in the primary, big in another view. 2: the primary alone, big. 3: as
        // sharp in both. 4: tiny in the primary, the floor in another view (its eye inside).
        t.see_sized(1, ShapeSize { px: Some(1024.0), primary: Some(1.0) });
        t.see(2, Some(1024.0));
        t.see_sized(3, ShapeSize { px: Some(1024.0), primary: Some(1024.0) });
        t.see_sized(4, ShapeSize { px: None, primary: Some(0.5) });
        t.end_sweep(0.0);
        for now in [1.0, 1.1] {
            for pick in t.choose(now, OPEN) {
                assert_eq!(pick.kind, Kind::Promote);
                t.started(&pick, now);
            }
        }
        for key in 1..=4 {
            assert_eq!(t.landed(key, Ok(0), 2.0), Some(Kind::Promote), "texture {key}");
        }
        assert_eq!((t.counters.promoted, t.counters.promoted_by_other), (4, 2), "1 and 4");
    }

    #[test]
    fn the_wanted_level_is_two_texels_a_pixel_within_the_range() {
        // 2048 texels; 12 levels; floor 0: levels 0 ..= 9.
        assert_eq!(wanted_level(None, 2048, 0, 12), 0, "camera inside: the floor");
        assert_eq!(wanted_level(Some(1024.0), 2048, 0, 12), 0, "2048 texels wanted");
        assert_eq!(wanted_level(Some(5000.0), 2048, 0, 12), 0, "more than the file has");
        assert_eq!(wanted_level(Some(50.0), 2048, 0, 12), 4, "100 texels: 2048 / 100 = 20.5, level 4");
        assert_eq!(wanted_level(Some(256.0), 2048, 0, 12), 2);
        assert_eq!(wanted_level(Some(0.01), 2048, 0, 12), 9, "far: the blurriest that keeps three levels");
        assert_eq!(wanted_level(Some(0.0), 2048, 0, 12), 9);
        assert_eq!(wanted_level(Some(1024.0), 2048, 1, 12), 1, "never past the floor");
        assert_eq!(wanted_level(None, 2048, 2, 12), 2);
    }

    #[test]
    fn a_promotion_waits_half_a_second_and_goes_straight_to_the_target() {
        let t = swept(&[(1, Some(1024.0))], 10.0);
        assert!(t.choose(10.0, OPEN).is_empty(), "just wanted");
        assert!(t.choose(10.4, OPEN).is_empty());
        assert_eq!(t.choose(10.5, OPEN), vec![Pick { key: 1, level: 0, kind: Kind::Promote }], "two levels at once");
        assert!(t.choose(10.5, Gate::default()).is_empty(), "nothing while the place settles or a loading screen waits for the world");
    }

    #[test]
    fn a_promotion_that_landed_counts_its_wait_and_settles() {
        let mut t = swept(&[(1, Some(1024.0))], 10.0);
        let pick = t.choose(11.0, OPEN).remove(0);
        t.started(&pick, 11.0);
        assert!(t.choose(11.0, OPEN).is_empty(), "in flight");
        assert_eq!(t.landed(1, Ok(0), 11.5), Some(Kind::Promote));
        assert_eq!((t.counters.promoted, t.tally()), (1, (1, 0, 0)));
        assert!((t.mean_wait_ms() - 1500.0).abs() < 1e-6, "wanted at 10.0, drawn at 11.5");
        assert!(t.choose(20.0, OPEN).is_empty(), "at its target");
        assert_eq!(t.landed(7, Ok(0), 12.0), None, "a reload it did not ask");
    }

    #[test]
    fn the_caps_hold_and_promotions_go_by_levels_missing_then_size() {
        // Six textures at level 2: 1-4 want level 0 (sizes 1024 .. 4096), 5 and 6 level 1.
        let keys = [(1, Some(1024.0)), (2, Some(2048.0)), (3, Some(3072.0)), (4, Some(4096.0)), (5, Some(400.0)), (6, Some(512.0))];
        let mut t = swept(&keys, 0.0);
        let first = t.choose(1.0, OPEN);
        assert_eq!(first.iter().map(|p| p.key).collect::<Vec<_>>(), vec![4, 3], "two a frame, the most levels missing and the biggest first");
        first.iter().for_each(|p| t.started(p, 1.0));
        let second = t.choose(1.0, OPEN);
        assert_eq!(second.iter().map(|p| p.key).collect::<Vec<_>>(), vec![2, 1]);
        second.iter().for_each(|p| t.started(p, 1.0));
        assert!(t.choose(1.0, OPEN).is_empty(), "four in flight");
        assert_eq!(t.landed(4, Ok(0), 1.5), Some(Kind::Promote));
        assert_eq!(t.choose(1.5, OPEN).iter().map(|p| (p.key, p.level)).collect::<Vec<_>>(), vec![(6, 1)], "one slot free; one level missing");
    }

    #[test]
    fn a_texture_waits_two_seconds_between_reloads() {
        let mut t = swept(&[(1, Some(1024.0))], 0.0);
        t.refused(1, 1.0);
        assert!(t.choose(2.9, OPEN).is_empty());
        assert_eq!(t.choose(3.0, OPEN).len(), 1);
    }

    #[test]
    fn a_demotion_needs_tight_memory_and_ten_seconds_and_goes_one_level() {
        // Seen at level 2 earlier, then unseen: its target is the blurriest level (9).
        let mut t = Tracker::default();
        t.refresh([(1, info(2))], none(), 0.0);
        t.end_sweep(0.0);
        assert!(t.choose(60.0, OPEN).is_empty(), "memory not tight: it stays as sharp as it got");
        assert!(t.choose(9.9, TIGHT).is_empty());
        assert_eq!(t.choose(10.0, TIGHT), vec![Pick { key: 1, level: 3, kind: Kind::Demote }]);
        // Seen big again: the timer stops.
        t.see(1, Some(256.0));
        t.end_sweep(11.0);
        assert!(t.choose(30.0, TIGHT).is_empty(), "wanted at its level");
    }

    #[test]
    fn promotions_go_before_demotions() {
        let mut t = Tracker::default();
        t.refresh([(1, info(2)), (2, info(2))], none(), 0.0);
        t.see(1, Some(1024.0));
        t.end_sweep(0.0);
        let picks = t.choose(20.0, TIGHT);
        assert_eq!(picks.iter().map(|p| p.kind).collect::<Vec<_>>(), vec![Kind::Promote, Kind::Demote]);
    }

    #[test]
    fn a_failed_reload_waits_thirty_seconds() {
        let mut t = swept(&[(1, Some(1024.0))], 0.0);
        let pick = t.choose(1.0, OPEN).remove(0);
        t.started(&pick, 1.0);
        assert_eq!(t.landed(1, Err("read failed"), 2.0), Some(Kind::Promote));
        assert_eq!(t.counters.failed, 1);
        assert!(t.choose(31.9, OPEN).is_empty());
        assert_eq!(t.choose(32.0, OPEN).len(), 1, "tried again");
    }

    #[test]
    fn a_pinned_texture_is_put_back_first_and_then_let_go() {
        let mut t = swept(&[(1, Some(1024.0))], 0.0);
        t.refresh([(1, info(2))], [(2, info(2))], 0.0);
        let picks = t.choose(1.0, OPEN);
        assert_eq!(picks[0], Pick { key: 2, level: 0, kind: Kind::Restore }, "before the promotion");
        assert_eq!(picks[1].kind, Kind::Promote);
        t.started(&picks[0], 1.0);
        assert_eq!(t.landed(2, Ok(0), 2.0), Some(Kind::Restore));
        assert_eq!((t.counters.restored, t.key_of(2)), (1, None), "no more streaming's");
    }

    #[test]
    fn the_census_drops_what_the_cache_let_go_unless_in_flight() {
        let mut t = swept(&[(1, Some(1024.0)), (2, Some(1024.0))], 0.0);
        let picks = t.choose(1.0, OPEN);
        t.started(picks.iter().find(|p| p.key == 1).unwrap(), 1.0);
        t.refresh(none(), none(), 2.0);
        assert!(t.key_of(1).is_some(), "in flight");
        assert!(t.key_of(2).is_none());
    }

    #[test]
    fn a_sweep_starts_no_sooner_than_a_quarter_second_after_the_last() {
        // A small place: 300 shapes, all looked at in the sweep's first frame (at 5.0).
        assert!(!sweep_due(300, 300, 5.1, 5.0), "all looked at, but too soon");
        assert!(sweep_due(300, 300, 5.25, 5.0), "a quarter second on");
        assert!(!sweep_due(120, 300, 9.0, 5.0), "shapes left to look at");
        // No shapes (a loading screen): the same wait.
        assert!(!sweep_due(0, 0, 5.2, 5.0));
        assert!(sweep_due(0, 0, 5.3, 5.0));
        // The start: no sweep yet (begun at 0), the first comes a quarter second in.
        assert!(!sweep_due(0, 0, 0.1, 0.0));
        assert!(sweep_due(0, 0, 0.25, 0.0));
        // A big place whose sweep took longer than the wait starts the next at once.
        assert!(sweep_due(50_000, 50_000, 5.6, 5.0));
    }

    #[test]
    fn behind_a_screen_a_promotion_does_not_wait() {
        let t = swept(&[(1, Some(1024.0))], 10.0);
        assert!(t.choose(10.0, OPEN).is_empty(), "in play it waits half a second");
        assert_eq!(t.choose(10.0, BEHIND), vec![Pick { key: 1, level: 0, kind: Kind::Promote }], "at once, straight to the target");
    }

    #[test]
    fn behind_a_screen_more_reloads_run_and_start_at_once() {
        // Twenty textures at level 2, each wanting level 0.
        let keys: Vec<(u32, Option<f32>)> = (1..=20).map(|k| (k, Some(1000.0 + k as f32))).collect();
        let mut t = swept(&keys, 0.0);
        assert_eq!(t.choose(1.0, OPEN).len(), MAX_STARTS_PER_FRAME, "in play");
        let first = t.choose(1.0, BEHIND);
        assert_eq!(first.len(), BEHIND_STARTS_PER_FRAME);
        assert_eq!(first[0].key, 20, "the biggest first");
        first.iter().for_each(|p| t.started(p, 1.0));
        assert!(t.choose(1.0, BEHIND).is_empty(), "{BEHIND_MAX_IN_FLIGHT} in flight");
        assert_eq!(t.landed(20, Ok(0), 1.2), Some(Kind::Promote));
        assert_eq!(t.choose(1.2, BEHIND).len(), 1, "one slot free");
        assert!(t.choose(1.2, OPEN).is_empty(), "in play the smaller limit holds");
    }

    #[test]
    fn behind_a_screen_no_demotion_starts() {
        // Unseen at level 2: its target is the blurriest level, memory tight.
        let mut t = Tracker::default();
        t.refresh([(1, info(2))], none(), 0.0);
        t.end_sweep(0.0);
        assert!(t.choose(60.0, BEHIND_TIGHT).is_empty());
        assert_eq!(t.choose(60.0, TIGHT).len(), 1, "in play it would go");
    }

    #[test]
    fn behind_a_screen_the_gap_goes_but_a_refusal_and_a_failure_wait() {
        let mut t = swept(&[(1, Some(1024.0))], 0.0);
        t.refused(1, 1.0);
        assert!(t.choose(2.9, BEHIND).is_empty(), "the cache refused it: the gap stays");
        let pick = t.choose(3.0, BEHIND).remove(0);
        t.started(&pick, 3.0);
        assert_eq!(t.landed(1, Ok(1), 3.2), Some(Kind::Promote));
        // Reloaded to level 1 just now; its target is level 0.
        assert!(t.choose(3.3, OPEN).is_empty(), "in play the gap holds");
        let pick = t.choose(3.3, BEHIND).remove(0);
        assert_eq!(pick, Pick { key: 1, level: 0, kind: Kind::Promote }, "held: no gap after its last reload");
        t.started(&pick, 3.3);
        assert_eq!(t.landed(1, Err("read failed"), 3.5), Some(Kind::Promote));
        assert!(t.choose(33.4, BEHIND).is_empty(), "the failed back-off stays");
        assert_eq!(t.choose(33.5, BEHIND).len(), 1);
        // A pinned texture is still put back first.
        t.refresh([(1, info(2))], [(2, info(2))], 34.0);
        assert_eq!(t.choose(34.0, BEHIND)[0], Pick { key: 2, level: 0, kind: Kind::Restore });
    }

    /// Nothing is left for a screen when nothing is in flight and no texture is below its
    /// target or to be put back, a failed one waiting out its back-off aside.
    #[test]
    fn sharpened_when_nothing_is_in_flight_or_left_below() {
        let mut t = swept(&[(1, Some(1024.0)), (2, Some(0.5))], 0.0);
        assert!(!t.sharpened(0.0), "1 below its target");
        let pick = t.choose(0.0, BEHIND).remove(0);
        t.started(&pick, 0.0);
        assert!(!t.sharpened(0.1), "in flight");
        t.landed(1, Ok(0), 0.4);
        assert!(t.sharpened(0.4), "at its target; 2 is wanted no sharper than loaded");
        // A texture to put back at its floor.
        t.refresh([(1, info(0)), (2, info(2))], [(3, info(2))], 0.5);
        assert!(!t.sharpened(0.5));
        let pick = t.choose(0.5, BEHIND).remove(0);
        t.started(&pick, 0.5);
        t.landed(3, Ok(0), 0.7);
        assert!(t.sharpened(0.7));
        // A failed reload: nothing for a screen while it waits out its back-off.
        t.see(2, Some(1024.0));
        t.end_sweep(1.0);
        let pick = t.choose(1.0, BEHIND).remove(0);
        t.started(&pick, 1.0);
        t.landed(2, Err("read failed"), 1.5);
        assert!(t.sharpened(1.5));
        assert!(!t.sharpened(1.5 + FAILED_BACKOFF_SECS), "tried again after it");
    }

    const SCREEN: Option<(u32, u32)> = Some((1, 0));

    fn clean(step: HoldStep, secs: f64) -> bool {
        matches!(step, HoldStep::Clean { secs: s } if (s - secs).abs() < 1e-9)
    }

    /// One frame of the hold, both steps: the screen, whether ready, the sweep's end; what
    /// the frame did (the clean end, else the first step's word).
    fn frame(h: &mut Hold, screen: Option<(u32, u32)>, ready: bool, swept: Option<bool>, now: f64) -> HoldStep {
        let first = h.begin_frame(screen, ready, now);
        match h.after_sweep(swept, now) {
            end @ HoldStep::Clean { .. } => end,
            _ => first,
        }
    }

    /// The hold begins on the first ready frame and ends on the end of a sweep that began
    /// while held and left nothing; then it is over until the next screen.
    #[test]
    fn the_hold_begins_when_the_world_is_in_and_ends_on_a_clean_sweep() {
        let mut h = Hold::default();
        assert_eq!(frame(&mut h, SCREEN, false, Some(true), 0.0), HoldStep::Idle, "the world not in");
        assert!(!h.busy() && !h.begun());
        assert_eq!(frame(&mut h, SCREEN, true, None, 1.0), HoldStep::Began);
        assert!(h.busy() && h.begun());
        assert_eq!(frame(&mut h, SCREEN, true, Some(true), 1.1), HoldStep::Holding, "that sweep began before the hold");
        assert_eq!(frame(&mut h, SCREEN, true, Some(false), 1.2), HoldStep::Holding, "something left");
        assert!(h.busy());
        assert!(clean(frame(&mut h, SCREEN, true, Some(true), 1.3), 0.3));
        assert!(!h.busy() && h.begun(), "over, the gate stays open");
        assert_eq!(frame(&mut h, SCREEN, true, Some(false), 1.4), HoldStep::Idle, "one hold a screen");
        assert!(!h.busy());
        assert_eq!(frame(&mut h, None, false, None, 2.0), HoldStep::Idle);
        assert!(!h.begun());
        // The next screen arms it again; a sweep ending on the hold's first frame began
        // before it, the one beginning then counts.
        let next = Some((2, 1));
        assert_eq!(frame(&mut h, next, true, Some(true), 5.0), HoldStep::Began);
        assert!(clean(frame(&mut h, next, true, Some(true), 5.02), 0.02));
    }

    #[test]
    fn the_hold_ends_at_its_cap() {
        let mut h = Hold::default();
        assert_eq!(frame(&mut h, SCREEN, true, None, 10.0), HoldStep::Began);
        assert_eq!(frame(&mut h, SCREEN, true, Some(false), 10.0 + TEXTURES_HOLD_SECS - 0.01), HoldStep::Holding);
        assert_eq!(frame(&mut h, SCREEN, true, Some(true), 10.0 + TEXTURES_HOLD_SECS), HoldStep::Capped, "the cap, even on a clean end");
        assert!(!h.busy());
        assert_eq!(frame(&mut h, SCREEN, true, Some(false), 20.0), HoldStep::Idle);
    }

    /// Frames not ready in between are not held and break the sweep under way, but the cap
    /// counts from the first ready frame: waits that come and go cannot hold a screen past it.
    #[test]
    fn a_flapping_wait_does_not_restart_the_cap() {
        let mut h = Hold::default();
        assert_eq!(frame(&mut h, SCREEN, true, Some(false), 1.0), HoldStep::Began);
        for (i, now) in [1.5, 2.5, 3.5].into_iter().enumerate() {
            assert_eq!(frame(&mut h, SCREEN, false, Some(false), now), HoldStep::Idle, "the place unsettled again ({i})");
            assert!(!h.busy(), "not held while not ready");
            assert_eq!(frame(&mut h, SCREEN, true, None, now + 0.2), HoldStep::Holding, "held again, not begun again");
            assert!(h.busy());
        }
        assert_eq!(frame(&mut h, SCREEN, false, None, 3.9), HoldStep::Idle);
        assert_eq!(frame(&mut h, SCREEN, false, None, 1.0 + TEXTURES_HOLD_SECS), HoldStep::Capped, "at the cap, ready or not");
        assert!(!h.busy());
        assert_eq!(frame(&mut h, SCREEN, true, Some(true), 5.0), HoldStep::Idle, "over for this screen");
    }

    /// A sweep counts only if it began on a ready frame and every frame since was ready.
    #[test]
    fn a_sweep_broken_by_a_frame_not_ready_does_not_end_the_hold() {
        let mut h = Hold::default();
        frame(&mut h, SCREEN, true, Some(false), 1.0);
        assert_eq!(frame(&mut h, SCREEN, false, None, 1.1), HoldStep::Idle);
        assert_eq!(frame(&mut h, SCREEN, true, Some(true), 1.2), HoldStep::Holding, "that sweep spanned a frame not ready");
        assert!(clean(frame(&mut h, SCREEN, true, Some(true), 1.3), 0.3));
    }

    /// Never held with no screen up or before the world is in, and not after the screen
    /// comes down.
    #[test]
    fn the_hold_is_never_busy_without_a_screen_or_the_world() {
        let mut h = Hold::default();
        assert_eq!(frame(&mut h, None, true, Some(true), 0.0), HoldStep::Idle, "no screen");
        assert!(!h.busy());
        assert_eq!(frame(&mut h, SCREEN, false, None, 0.5), HoldStep::Idle, "the world not in");
        assert!(!h.busy());
        frame(&mut h, SCREEN, true, None, 1.0);
        assert_eq!(frame(&mut h, None, false, None, 1.1), HoldStep::Idle, "the screen came down while held");
        assert!(!h.busy() && !h.begun());
    }

    /// No primary view (a minimised window, the menu's cameras off): nothing can be sized, so
    /// the frame is not ready and the screen gains nothing, its turn or not.
    #[test]
    fn no_primary_view_no_hold() {
        assert!(!hold_ready(true, true, true, false));
        let mut h = Hold::default();
        for i in 0..5 {
            assert_eq!(frame(&mut h, SCREEN, hold_ready(true, true, true, false), Some(true), f64::from(i)), HoldStep::Idle);
            assert!(!h.busy());
        }
    }

    /// Ready only with all four: a screen up, the place settled, the textures' turn, a
    /// primary view.
    #[test]
    fn the_hold_is_ready_with_a_screen_the_place_its_turn_and_a_view() {
        assert!(hold_ready(true, true, true, true));
        for i in 0..4 {
            let mut v = [true; 4];
            v[i] = false;
            assert!(!hold_ready(v[0], v[1], v[2], v[3]), "{v:?}");
        }
    }

    /// With no screen up the gate is play's, as before #9020 (open: the place settled; never
    /// behind); behind a screen it opens once the hold has begun, never before.
    #[test]
    fn the_gate_with_no_screen_is_plays() {
        for (settled, tight, begun) in [(false, false, false), (true, false, false), (true, true, true), (false, true, true)] {
            assert_eq!(gate_for(settled, false, begun, tight, false), Gate { open: settled, tight, behind: false });
        }
        assert!(!gate_for(true, true, false, false, false).open, "a screen up, the hold not begun");
        assert_eq!(gate_for(true, true, true, false, true), BEHIND, "held");
        assert_eq!(gate_for(true, true, true, false, false), OPEN, "over: play's rules behind the screen");
        assert!(!gate_for(false, true, true, false, false).open, "the place unsettled");
    }

    /// The textures left for a screen leave those waiting out a failed reload's back-off apart,
    /// as the hold's own test does.
    #[test]
    fn the_textures_left_set_a_failed_reload_apart() {
        let mut t = swept(&[(1, Some(1024.0)), (2, Some(1024.0))], 0.0);
        assert_eq!(t.left(0.0), (2, 0));
        let pick = t.choose(0.0, BEHIND).into_iter().find(|p| p.key == 1).unwrap();
        t.started(&pick, 0.0);
        t.landed(1, Err("read failed"), 0.5);
        assert_eq!(t.left(0.5), (1, 1));
        assert_eq!(t.left(0.5 + FAILED_BACKOFF_SECS), (2, 0), "tried again after it");
    }

    /// A sweep that sized no shape (every shape hidden) does not end the hold, whatever is
    /// left: it goes on, to its cap if no sweep sizes anything.
    #[test]
    fn a_sweep_that_sized_nothing_does_not_end_the_hold() {
        assert!(clean_sweep(true, 1));
        assert!(!clean_sweep(true, 0), "nothing sized");
        assert!(!clean_sweep(false, 3_000), "something left");
        let mut h = Hold::default();
        frame(&mut h, SCREEN, true, Some(false), 1.0);
        for i in 1..30 {
            let now = 1.0 + f64::from(i) * 0.1;
            assert_eq!(frame(&mut h, SCREEN, true, Some(clean_sweep(true, 0)), now), HoldStep::Holding, "{now}");
        }
        assert_eq!(frame(&mut h, SCREEN, true, Some(clean_sweep(true, 0)), 1.0 + TEXTURES_HOLD_SECS), HoldStep::Capped);
    }

    /// Behind the screen every shape shown counts, with memory to spare; while memory is
    /// tight, and in play, only those some view drew.
    #[test]
    fn what_counts_as_seen_behind_the_screen_and_in_play() {
        // (viewed, shown) of a shape behind the player, shown but not drawn.
        let s = |held: bool, tight: bool, began: bool| Seeing { held, tight, began };
        assert!(counts_as_seen(false, true, s(true, false, false)), "held, memory to spare");
        assert!(counts_as_seen(false, true, s(true, false, true)), "and on the hold's first frame");
        assert!(!counts_as_seen(false, true, s(true, true, false)), "held, memory tight: as in play");
        assert!(!counts_as_seen(false, true, s(false, false, false)), "in play");
        assert!(counts_as_seen(true, true, s(true, true, false)) && counts_as_seen(true, true, s(false, true, false)), "drawn: seen either way");
        assert!(!counts_as_seen(false, false, s(true, false, false)), "hidden");
        // Memory tight, the hold's first frame: last frame's view was the prewarm's, unculled.
        assert!(!counts_as_seen(true, true, s(true, true, true)), "nothing counts");
        assert!(counts_as_seen(true, true, s(false, true, true)), "in play the rule is play's");
    }

    /// A travel gone out under the same screen (the start's) is a new wait: the hold is
    /// armed again, over or not.
    #[test]
    fn a_travel_under_the_same_screen_arms_the_hold_again() {
        let mut h = Hold::default();
        frame(&mut h, SCREEN, true, Some(false), 1.0);
        frame(&mut h, SCREEN, true, Some(false), 1.05);
        assert!(clean(frame(&mut h, SCREEN, true, Some(true), 1.1), 0.1));
        let travelled = Some((1, 1));
        assert_eq!(frame(&mut h, travelled, false, None, 1.2), HoldStep::Idle, "the destination still loading");
        assert!(!h.begun(), "the gate shut again behind the screen");
        assert_eq!(frame(&mut h, travelled, true, None, 3.0), HoldStep::Began);
        assert!(h.busy());
        assert_eq!(frame(&mut h, Some((1, 2)), true, None, 3.1), HoldStep::Began, "armed again while held");
    }

    #[test]
    fn the_sweeps_ends_are_counted_with_their_mean_and_longest() {
        let mut ends = SweepEnds::default();
        assert_eq!((ends.count, ends.mean_us(), ends.max_us()), (0, 0.0, 0.0), "none yet");
        ends.add(0.000_1);
        ends.add(0.000_3);
        assert_eq!(ends.count, 2);
        assert!((ends.mean_us() - 200.0).abs() < 1e-6, "100 and 300 µs");
        assert!((ends.max_us() - 300.0).abs() < 1e-6);
    }

    #[test]
    fn the_test_aid_takes_one_for_on_and_zero_for_off() {
        assert_eq!([aid_value("1"), aid_value(" on "), aid_value("TRUE")], [Some(true); 3]);
        assert_eq!([aid_value("0"), aid_value("off"), aid_value(" False ")], [Some(false); 3]);
        assert_eq!([aid_value(""), aid_value("yes please"), aid_value("2")], [None; 3]);
    }

    #[test]
    fn the_test_aid_wins_over_the_row_and_the_row_decides_without_it() {
        use Source::{Default, Setting, TestAid};
        // (aid, saved row) -> (on, what decided).
        let cases = [
            (None, Some(false), (false, Setting)),
            (None, Some(true), (true, Setting)),
            (Some("0"), Some(false), (false, TestAid)),
            (Some("0"), Some(true), (false, TestAid)),
            (Some("1"), Some(false), (true, TestAid)),
            (Some("1"), Some(true), (true, TestAid)),
        ];
        for (aid, stored, expected) in cases {
            assert_eq!(decide(aid, false, stored), expected, "aid {aid:?}, row {stored:?}");
        }
        assert_eq!(decide(None, false, None), (true, Default), "on by default (#8266)");
        assert_eq!(decide(Some("0"), false, None), (false, TestAid), "the aid still turns it off");
        assert_eq!(decide(Some("1"), false, None), (true, TestAid));
        assert_eq!(decide(Some("maybe"), false, Some(true)), (true, Setting), "an aid value other than 1 or 0 leaves the row's");
        assert_eq!(decide(Some("maybe"), false, None), (true, Default), "and with no saved row, the default");
        assert_eq!(decide(Some("off"), false, Some(true)), (false, TestAid));
        assert_eq!(decide(None, false, Some(false)), (false, Setting), "a saved 0 stays");
    }

    #[test]
    fn a_benchmark_takes_neither_the_row_nor_its_default() {
        use Source::{Benchmark, TestAid};
        assert_eq!(decide(None, true, None), (false, Benchmark));
        assert_eq!(decide(None, true, Some(true)), (false, Benchmark));
        assert_eq!(decide(Some("1"), true, None), (true, TestAid), "the test aid still works there");
        assert_eq!(decide(Some("0"), true, None), (false, TestAid));
    }

    #[test]
    fn the_start_line_says_what_decided() {
        assert_eq!(Source::Setting.describe(true), "setting");
        assert_eq!(Source::Default.describe(true), "default");
        assert_eq!(Source::Benchmark.describe(false), "a benchmark measures fixed settings");
        assert_eq!(Source::TestAid.describe(true), "test aid NVF_TEXTURE_STREAMING=1");
        assert_eq!(Source::TestAid.describe(false), "test aid NVF_TEXTURE_STREAMING=0");
    }

    #[test]
    fn the_note_fits_and_says_when_it_applies() {
        assert!(NOTE.chars().count() <= 200, "{} characters", NOTE.chars().count());
        assert!(NOTE.ends_with("Takes effect at the next start."), "worded as the Texture size row's");
        assert!(nvf_play::settings::note_says_next_start(NOTE));
    }

    #[test]
    fn the_row_keeps_the_next_starts_choice() {
        let mut app = App::new();
        add_row(&mut app, "Graphics");
        let settings = app.world().resource::<nvf_play::settings::Settings>();
        let row = settings.list().iter().find(|s| s.key == KEY).copied().expect("registered");
        assert_eq!((row.label, row.note), (LABEL, NOTE));
        assert!(settings.applies_at_start(KEY));
        (row.set)(app.world_mut(), true);
        assert!(app.world().resource::<TextureStreamingRow>().0);
    }

    #[test]
    fn gpu_mip_feedback_side_drives_exact_wanted_level_and_promotion() {
        let mut t = Tracker::default();
        t.refresh([(10u32, info(2)), (11u32, info(2))], none(), 0.0);
        // GPU shader measured 2048 texels needed on slot 10 (mip 0), 1024 on slot 11 (mip 1).
        t.see_needed_side(10, 2048.0);
        t.see_needed_side(11, 1024.0);
        t.end_sweep(0.0);
        let policy = StreamPolicy::phase4_fast(true);
        assert!(t.choose_with_policy(0.05, OPEN, policy).is_empty(), "waits 100ms");
        let picks = t.choose_with_policy(0.11, OPEN, policy);
        assert_eq!(
            picks,
            vec![
                Pick { key: 10, level: 0, kind: Kind::Promote },
                Pick { key: 11, level: 1, kind: Kind::Promote },
            ]
        );
    }

    #[test]
    fn budget_ceiling_pauses_promotions_while_allowing_demotions_and_restores() {
        let mut t = Tracker::default();
        t.refresh([(1u32, info(2)), (2u32, info(1))], [(3u32, info(2))], 0.0);
        t.see_needed_side(1, 2048.0); // wants promote to 0
        // key 2 not seen -> wants demote from 1 -> 2
        t.end_sweep(0.0);
        let ceiling_hit = StreamPolicy::phase4_fast(false);
        let picks = t.choose_with_policy(5.0, TIGHT, ceiling_hit);
        assert_eq!(
            picks,
            vec![
                Pick { key: 3, level: 0, kind: Kind::Restore },
                Pick { key: 2, level: 2, kind: Kind::Demote },
            ],
            "promotions pause at hard budget ceiling while restores & demotions proceed"
        );
    }
}
