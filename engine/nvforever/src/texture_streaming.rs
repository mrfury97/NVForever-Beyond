//! Texture streaming, the Graphics row Texture streaming (off by default; nothing while off):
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
//! **Targets.** Each frame [`stream`] looks at [`ENTITIES_PER_FRAME`] of the drawn shapes
//! with a NIF material (`MeshMaterial3d<NifMaterial>`, and the ground-blend variant through its
//! source material, `BlendShape`), round-robin; a pass over all of them is a sweep. For a
//! shape the play camera saw last frame (`ViewVisibility`), its bounding sphere's size on
//! screen in pixels is [`projected_px`]; each texture of its material then wants the level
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
//!   while the world streamer has not settled or a loading screen is up, and
//!   [`MIN_GAP_SECS`] between two reloads of one texture; a failed one waits
//!   [`FAILED_BACKOFF_SECS`]. Restores go first, then promotions by levels missing, then by
//!   size on screen, then demotions.
//!
//! Reloads go through `TextureCache::reload_at` (read on the read pool, the image replaced
//! under the same handle, materials pointed at it by nvf-assets `texture/view_swap.rs`).
//! A debug line every [`DEBUG_EVERY_SECS`] and a summary at exit (`texture streaming: N
//! promoted, M demoted, ...`) say what it did.
//!
//! **The run's state is fixed at the start** ([`wanted`]), as the Texture size row's: the test
//! aid `NVF_TEXTURE_STREAMING` (`1` on, `0` off) when set, else the row's saved value in
//! `NVForever.ini` (only for a `--play` run), else off. Textures start low as they load and
//! the cache keeps them, so the row keeps the next start's choice ([`TextureStreamingRow`]).
//! The start's info line says which decided. It stays off, with a warning, on a GPU that
//! draws the world's materials without bindless resources: a reloaded texture reaches the
//! materials only through the bindless slabs, so there it would never be seen while both
//! copies are held; the row is greyed there ([`NO_BINDLESS`]). It stays off while `NVF_PLAY_TEST_TEXTURE_SWAP`
//! is set: both take the cache's finished reloads. [design: a benchmark never reads the row
//! (settings.rs `BENCHMARK_ABSENT`): it measures fixed settings, and streaming changes what
//! is loaded while it measures; the test aid still works there]

use crate::memory_budget::MemoryBudget;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::ViewVisibility;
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

/// Seconds between two sweeps while a sweep finds no shapes. [design: nothing is drawn then,
/// so nothing is wanted; a quarter second notices the world's first shapes soon enough]
pub const EMPTY_SWEEP_SECS: f64 = 0.25;

/// Reloads started per frame at most. [design: spreads the read pool's work and the frame's
/// cost of asking]
#[allow(dead_code)]
pub const MAX_STARTS_PER_FRAME: usize = 2;

/// Seconds between two reloads of the same texture at least. [design: no texture flickers
/// between levels]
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

/// What decided the run's state (the start's info line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The row's saved value, or its default (off).
    Setting,
    /// The test aid [`ENV`].
    TestAid,
}

impl Source {
    /// The start's words for it, the state being `on`.
    fn describe(self, on: bool) -> String {
        match self {
            Source::Setting => "setting".to_string(),
            Source::TestAid => format!("test aid {ENV}={}", u8::from(on)),
        }
    }
}

/// The run's state (module notes), decided once.
static RUN: OnceLock<(bool, Source)> = OnceLock::new();

/// [`wanted`]'s rule: the test aid's value first, then the saved row, then off.
fn decide(aid: Option<&str>, stored: Option<bool>) -> (bool, Source) {
    match aid.and_then(aid_value) {
        Some(on) => (on, Source::TestAid),
        None => (stored.unwrap_or(false), Source::Setting),
    }
}

/// Whether this run streams textures, and what decided it: the test aid when set, else the
/// saved row (only for a `--play` run, `read_ini`, as for Occlusion culling), else ON by
/// default on bindless Vulkan (Phase 4 VRAM streaming). Decided at the first call.
pub fn wanted(read_ini: bool) -> (bool, Source) {
    *RUN.get_or_init(|| {
        let stored = if read_ini { crate::settings::stored_at_start(KEY).and_then(|v| nvf_play::settings::parse_switch(&v)) } else { None };
        decide(std::env::var(ENV).ok().as_deref(), stored.or(Some(true)))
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
    app.insert_resource(TextureStreamingRow(decide(std::env::var(ENV).ok().as_deref(), Some(true)).0));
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
    /// The last whole sweep's largest size on screen (orders promotions).
    px: f32,
    /// Since when the target has been sharper, or blurrier, than the level loaded.
    sharper_since: Option<f64>,
    blurrier_since: Option<f64>,
    /// When a reload of it was last asked (or refused), and when one last failed.
    last_reload: Option<f64>,
    failed_at: Option<f64>,
    /// Pinned after a low start: to be put back at its floor.
    restore: bool,
}

impl Tracked {
    fn new(info: Info, restore: bool) -> Self {
        Tracked { loaded: info.top_level, info, target: None, sweep: None, sweep_px: 0.0, px: 0.0, sharper_since: None, blurrier_since: None, last_reload: None, failed_at: None, restore }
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
}

/// What may be started this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// The place settled and no loading screen up.
    pub open: bool,
    /// Memory tight (module notes): demotions allowed.
    pub tight: bool,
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

    /// A shape seen in the sweep under way uses texture `key` at `px` pixels on screen
    /// ([`projected_px`]; `None`: the camera is inside it). Textures not followed are ignored.
    pub fn see(&mut self, key: K, px: Option<f32>) {
        let Some(t) = self.tracked.get_mut(&key) else { return };
        let level = wanted_level(px, t.info.file_side, t.info.floor, t.info.file_levels);
        t.sweep = Some(t.sweep.map_or(level, |l| l.min(level)));
        t.sweep_px = t.sweep_px.max(px.unwrap_or(f32::INFINITY));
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
            t.target = Some(t.sweep.take().unwrap_or_else(|| blurriest(t.info.floor, t.info.file_levels)));
            t.px = std::mem::take(&mut t.sweep_px);
            t.observe(now);
        }
    }

    /// The reloads to start now (module notes, "Promotion and demotion"), at most
    /// [`MAX_STARTS_PER_FRAME`] and no more than leave [`MAX_IN_FLIGHT`] in flight.
    #[allow(dead_code)]
    pub fn choose(&self, now: f64, gate: Gate) -> Vec<Pick<K>> {
        self.choose_with_policy(now, gate, StreamPolicy::LEGACY)
    }

    /// Whether any tracked texture currently wants a restore, promotion, or (when tight) demotion.
    pub fn has_actionable(&self, tight: bool, can_promote: bool) -> bool {
        self.tracked.values().any(|t| {
            if t.restore {
                return t.loaded > t.info.floor;
            }
            let Some(target) = t.target else { return false };
            (can_promote && target < t.loaded) || (tight && target > t.loaded)
        })
    }

    /// Budget-governed reload selection using an explicit [`StreamPolicy`] (Phase 4).
    pub fn choose_with_policy(&self, now: f64, gate: Gate, policy: StreamPolicy) -> Vec<Pick<K>> {
        let slots = policy.max_in_flight.saturating_sub(self.in_flight.len()).min(policy.max_starts_per_frame);
        if !gate.open || slots == 0 {
            return Vec::new();
        }
        let since = |t: Option<f64>, secs: f64| t.is_some_and(|t| now - t >= secs);
        // (rank, levels missing, size on screen): restores, then promotions, then demotions.
        let mut picks: Vec<(u8, u32, f32, Pick<K>)> = Vec::new();
        for (&key, t) in &self.tracked {
            if self.in_flight.contains_key(&key)
                || !t.failed_at.is_none_or(|f| now - f >= FAILED_BACKOFF_SECS)
                || !t.last_reload.is_none_or(|l| now - l >= MIN_GAP_SECS)
            {
                continue;
            }
            let cand = if t.restore {
                (t.loaded > t.info.floor).then_some((0, 0, 0.0, Pick { key, level: t.info.floor, kind: Kind::Restore }))
            } else if let Some(target) = t.target {
                if policy.can_promote && target < t.loaded && since(t.sharper_since, policy.promote_after_secs) {
                    Some((1, t.loaded - target, t.px, Pick { key, level: target, kind: Kind::Promote }))
                } else if gate.tight && target > t.loaded && since(t.blurrier_since, policy.demote_after_secs) {
                    Some((2, 0, -t.px, Pick { key, level: t.loaded + 1, kind: Kind::Demote }))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(c) = cand {
                picks.push(c);
            }
        }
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
        self.in_flight.insert(pick.key, InFlight { kind: pick.kind, wanted_since: t.sharper_since });
    }

    /// The cache refused a pick's reload at `now`: it waits [`MIN_GAP_SECS`] (the next census
    /// sets its level right or drops it).
    pub fn refused(&mut self, key: K, now: f64) {
        if let Some(t) = self.tracked.get_mut(&key) {
            t.last_reload = Some(now);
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

    /// The mean wait from wanted to drawn of the promotions, in milliseconds (0 without any).
    pub fn mean_wait_ms(&self) -> f64 {
        if self.counters.waits == 0 {
            0.0
        } else {
            self.counters.wait_secs * 1000.0 / self.counters.waits as f64
        }
    }
}

/// The streamer's state: the decisions, and where the sweep is.
#[derive(Resource, Default)]
pub struct Streaming {
    tracker: Tracker<AssetId<Image>>,
    /// The shapes of the sweep under way, and the next to look at.
    list: Vec<Entity>,
    cursor: usize,
    /// Per-material max projected pixel size accumulated during the current sweep (`None` = inside
    /// bounding sphere / infinite). Resolved once per unique material at sweep end instead of
    /// calling `materials.get` + `material_images` + `log2` on every entity.
    mat_px: HashMap<AssetId<NifMaterial>, Option<f32>>,
    /// Cached `TextureCache::generation()` and pinned count from the last `stream_census` call,
    /// avoiding ~1,600 String allocations per sweep end when no textures loaded/evicted/pinned.
    last_cache_gen: u64,
    last_pinned_len: usize,
    has_census: bool,
    /// Cached `has_actionable` summary updated on sweep end / census / reload transitions.
    cached_actionable: bool,
    /// Camera pose at the start of the last settled sweep `(eye, forward, fov, height)`.
    last_cam: Option<(Vec3, Vec3, f32, f32)>,
    /// When the sweep under way began (real seconds).
    swept_at: f64,
    /// When the last debug line was written (real seconds).
    last_debug: f64,
    /// Phase 4 GPU mip-feedback & domain budget diagnostics.
    last_gpu_feedback_slots: usize,
    last_gpu_feedback_readbacks: u64,
    last_budget_tight: bool,
    last_can_promote: bool,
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

/// The plugin; `read_ini`: a `--play` run, whose saved row counts ([`wanted`]).
pub struct TextureStreamingPlugin {
    pub read_ini: bool,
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
        let (on, source) = wanted(self.read_ini);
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
            .add_systems(Update, stream)
            .add_systems(Last, report);
    }
}

/// The shapes a sweep looks at: those drawn with a NIF material, or its ground-blend variant.
type SweptShapes = Or<(With<MeshMaterial3d<NifMaterial>>, With<BlendShape>)>;

/// What [`stream`] reads of a shape.
type ShapeItem = (&'static ViewVisibility, &'static GlobalTransform, &'static Aabb, Option<&'static MeshMaterial3d<NifMaterial>>, Option<&'static BlendShape>);

/// The world cameras, as [`play_camera`] reads them: the player's, or in a run without one
/// (explorer mode) the free camera.
type PlayCameras<'w, 's> = Query<'w, 's, (&'static Camera, &'static GlobalTransform, &'static Projection, Has<nvf_play::PlayerCamera>), With<Camera3d>>;

/// What tells whether memory is tight (module notes).
type MemoryState<'w> = (Option<Res<'w, MemoryBudget>>, Option<Res<'w, GpuLedger>>, Option<Res<'w, TextureByteBound>>);

/// The camera textures are judged from: its position, vertical field of view and viewport
/// height in pixels. The active player camera; without one (explorer mode has none), the
/// active 3D camera drawn last (the window's view, drawn after any view into a texture).
fn play_camera(cameras: &PlayCameras) -> Option<(Vec3, Vec3, f32, f32)> {
    let active = || cameras.iter().filter(|(c, ..)| c.is_active);
    let (camera, at, projection, _) = active().find(|(.., player)| *player).or_else(|| active().max_by_key(|(c, ..)| c.order))?;
    let Projection::Perspective(p) = projection else { return None };
    let height = camera.physical_viewport_size()?.y as f32;
    (height > 0.0).then_some((at.translation(), at.forward().as_vec3(), p.fov, height))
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
    (streamer, loading): (Option<Res<crate::world::Streamer>>, Option<Res<nvf_play::loading::Loading>>),
    (budget, ledger, bound): MemoryState,
    outer_feedback: Option<Res<crate::outer_world_gpu::OuterMipFeedbackBridge>>,
    cameras: PlayCameras,
    swept: Query<Entity, SweptShapes>,
    shapes: Query<ShapeItem>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::tex_streaming");
    let (Some(mut cache), Some(data)) = (cache, data) else { return };
    let now = real.elapsed_secs_f64();
    let state = &mut *state;

    // Phase 3+4: Hard domain VRAM budget governs proactive demotion (>78% texture pool)
    // and promotion ceiling (<86% texture pool), well ahead of 85%/95% global VRAM pressure.
    let pressed = budget.as_deref().is_some_and(|b| b.pressed);
    let domain_budget = budget.as_deref().and_then(|b| b.domains.budget);
    let tight = memory_tight(pressed, ledger.as_deref(), bound.as_deref())
        || domain_budget.is_some_and(|b| b.should_demote());
    let can_promote = domain_budget.is_none_or(|b| b.can_promote());
    let budget_changed = tight != state.last_budget_tight || can_promote != state.last_can_promote;
    state.last_budget_tight = tight;
    state.last_can_promote = can_promote;

    let cache_gen = cache.generation();
    let pinned_len = cache.pinned_count();
    let cache_changed = !state.has_census || cache_gen != state.last_cache_gen || pinned_len != state.last_pinned_len;

    let cam = play_camera(&cameras);
    let cam_moved = match (cam, state.last_cam) {
        (Some((eye, fwd, fov, h)), Some((pe, pf, pfov, ph))) => {
            eye.distance_squared(pe) >= 64.0
                || fwd.dot(pf) < 0.99996
                || (fov - pfov).abs() > 1e-4
                || (h - ph).abs() > 0.5
        }
        (Some(_), None) => true,
        _ => false,
    };

    // Idle maintenance interval: when the camera is settled, no textures loaded/evicted, and
    // nothing is pending promotion/demotion/restore, sweep at 4 Hz instead of 60-100 Hz so
    // moving actors/doors still sharpen while static frames spend ~0.01 ms here.
    const SETTLED_SWEEP_SECS: f64 = 0.25;
    let settled_idle = state.cursor >= state.list.len()
        && !state.list.is_empty()
        && !cam_moved
        && !cache_changed
        && !budget_changed
        && state.tracker.in_flight.is_empty()
        && !state.cached_actionable
        && now - state.swept_at < SETTLED_SWEEP_SECS;

    // The sweep: its end, then this frame's shapes. A sweep that found no ECS shapes waits
    // `EMPTY_SWEEP_SECS` unless GPU mip-feedback from `OuterWorldGpu` has active visible textures
    // (in which case sweeps tick at ~6 Hz so entity-less outer-world scenes stay crisp).
    let empty_wait = if state.list.is_empty() {
        let has_gpu_feedback = outer_feedback
            .as_deref()
            .and_then(|b| b.0.lock().ok())
            .is_some_and(|fb| !fb.demands.is_empty());
        let empty_interval = if has_gpu_feedback { 0.15 } else { EMPTY_SWEEP_SECS };
        now - state.swept_at < empty_interval
    } else {
        false
    };

    let mut tracker_dirty = budget_changed;
    if state.cursor >= state.list.len() && !empty_wait && !settled_idle {
        for (mat_id, px) in state.mat_px.drain() {
            let Some(material) = materials.get(mat_id) else { continue };
            let s = &material.extension;
            if s.first_person || s.pipboy_screen || nvf_assets::terrain_sampling::repeat_valid(s.terrain_repeat) {
                continue;
            }
            for image in nvf_assets::release::material_images(material) {
                state.tracker.see(image.id(), px);
            }
        }
        if let Some(ref bridge) = outer_feedback {
            if let Ok(fb) = bridge.0.lock() {
                state.last_gpu_feedback_slots = fb.last_nonzero_slots;
                state.last_gpu_feedback_readbacks = fb.readbacks_completed;
                for (&img_id, &needed_side) in &fb.demands {
                    state.tracker.see_needed_side(img_id, needed_side);
                }
            }
        }
        state.swept_at = now;
        state.last_cam = cam;
        state.tracker.end_sweep(now);
        if cache_changed {
            let census = cache.stream_census(&images);
            let pairs = |list: &[StreamedTexture]| list.iter().map(|t| (t.id, Info::from(t))).collect::<Vec<_>>();
            state.tracker.refresh(pairs(&census.streamed), pairs(&census.restore), now);
            state.last_cache_gen = cache_gen;
            state.last_pinned_len = pinned_len;
            state.has_census = true;
        }
        state.list.clear();
        state.list.extend(swept.iter());
        state.cursor = 0;
        tracker_dirty = true;
    }
    if !settled_idle {
        if let Some((eye, _fwd, fov, height)) = cam {
            let end = (state.cursor + ENTITIES_PER_FRAME).min(state.list.len());
            for &e in &state.list[state.cursor..end] {
                let Ok((seen, at, aabb, ordinary, blend)) = shapes.get(e) else { continue };
                if !seen.get() {
                    continue;
                }
                let Some(mat_id) = source_material(ordinary, blend).map(Handle::id) else { continue };
                let (centre, radius) = sphere(at, aabb);
                let px = projected_px(radius, centre.distance(eye), fov, height);
                state
                    .mat_px
                    .entry(mat_id)
                    .and_modify(|cur| match (*cur, px) {
                        (_, None) => *cur = None,
                        (Some(c), Some(p)) if p > c => *cur = Some(p),
                        _ => {}
                    })
                    .or_insert(px);
            }
            state.cursor = end;
        }
    }

    // The reloads landed (this streamer is the cache's only asker: plugin notes).
    let landed = cache.take_reloaded();
    if !landed.is_empty() {
        tracker_dirty = true;
        for r in landed {
            let result = r.result.as_ref().map(|_| r.level).map_err(String::as_str);
            if let (Some(kind), Err(why)) = (state.tracker.landed(r.id, result, now), &r.result) {
                debug!("texture streaming: {} not reloaded ({kind:?}): {why}", r.path);
            }
        }
    }

    if tracker_dirty {
        state.cached_actionable = state.tracker.has_actionable(tight, can_promote);
    }

    let open = streamer.as_deref().is_some_and(|s| s.settled) && !loading.as_deref().is_some_and(nvf_play::loading::Loading::active);
    let gate = Gate { open, tight };
    if gate.open && state.cached_actionable {
        let policy = StreamPolicy::phase4_fast(can_promote);
        let picks = state.tracker.choose_with_policy(now, gate, policy);
        if !picks.is_empty() {
            for pick in picks {
                let Some((path, usage)) = state.tracker.key_of(pick.key).map(|(p, u)| (p.to_string(), u)) else { continue };
                match cache.reload_at(&path, usage, pick.level, &data, &images, formats.as_deref()) {
                    Ok(_) => state.tracker.started(&pick, now),
                    Err(why) => {
                        debug!("texture streaming: {path} not asked at level {} ({:?}): {why}", pick.level, pick.kind);
                        state.tracker.refused(pick.key, now);
                    }
                }
            }
            state.cached_actionable = state.tracker.has_actionable(tight, can_promote);
        }
    }

    if now - state.last_debug >= DEBUG_EVERY_SECS {
        state.last_debug = now;
        let (followed, flying, below) = state.tracker.tally();
        let c = state.tracker.counters;
        debug!(
            "texture streaming: {followed} textures followed, {below} below target, {flying} reloads in flight; {} promoted, {} demoted, {} restored, {} failed; memory tight: {}",
            c.promoted,
            c.demoted,
            c.restored,
            c.failed,
            if gate.tight { "yes" } else { "no" }
        );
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
        if c.restored > 0 {
            info!("texture streaming: {} textures put back at their floor after something other than a world model asked for them", c.restored);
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

    const OPEN: Gate = Gate { open: true, tight: false };
    const TIGHT: Gate = Gate { open: true, tight: true };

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
        assert!(t.choose(10.5, Gate { open: false, tight: false }).is_empty(), "nothing while the place settles or a loading screen is up");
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
    fn the_test_aid_takes_one_for_on_and_zero_for_off() {
        assert_eq!([aid_value("1"), aid_value(" on "), aid_value("TRUE")], [Some(true); 3]);
        assert_eq!([aid_value("0"), aid_value("off"), aid_value(" False ")], [Some(false); 3]);
        assert_eq!([aid_value(""), aid_value("yes please"), aid_value("2")], [None; 3]);
    }

    #[test]
    fn the_test_aid_wins_over_the_row_and_the_row_decides_without_it() {
        use Source::{Setting, TestAid};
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
            assert_eq!(decide(aid, stored), expected, "aid {aid:?}, row {stored:?}");
        }
        assert_eq!(decide(None, None), (false, Setting), "off by default");
        assert_eq!(decide(Some("1"), None), (true, TestAid));
        assert_eq!(decide(Some("maybe"), Some(true)), (true, Setting), "an aid value other than 1 or 0 leaves the row's");
    }

    #[test]
    fn the_start_line_says_what_decided() {
        assert_eq!(Source::Setting.describe(true), "setting");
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
