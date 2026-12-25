//! An in-engine CPU profile by span (docs/design/frame-rate-audit.md §1), for finding what
//! costs the frames without a sampling profiler (xperf needs elevation;
//! docs/design/streaming-hitches.md §1).
//!
//! `NVF_PLAY_TEST_PROFILE=<seconds>`: every that many real seconds one line
//! `profile: <s> s, <n> frames, frame mean <m> ms, cpu <c> ms a frame; per frame: <span>
//! <ms>, …` (cpu: the process's processor time over every thread, which other programs
//! on a busy machine do not inflate as they do wall times) with the
//! spans that took the most time in the window, summed over every thread and divided by
//! the frames (a system that runs on a worker thread beside others counts its own time,
//! not the frame's). The spans are Bevy's: each system (`system` spans, by the system's
//! name), the schedules, the render graph's nodes and the render app's systems. They exist
//! only in a build with Bevy's `trace` feature (`cargo build --release --features
//! profile`); without it the lines say no spans were seen. The layer is installed only
//! when the variable is set. rapier's own inner spans are filtered out of that build
//! ([`SOLVER_SPAN_DIRECTIVES`], #2871); `NVF_PLAY_TEST_PROFILE_SOLVER_SPANS=1` keeps them.
//!
//! A frame of 100 ms or more ([`HITCH_MS`], real time from one frame's report to the
//! next; `NVF_PLAY_TEST_PROFILE_HITCH_MS=<ms>` sets another threshold, to see what the
//! occasional 20 ms frames hold) also logs `profile hitch: <ms> ms; spans ms: <span> <ms> (<entries>), …`: the
//! spans that ended in it, over every thread, so a single stall is not lost in a window's
//! means. A line lists the [`LISTED_HITCH`] heaviest; `NVF_PLAY_TEST_PROFILE_HITCH_SPANS=<n>`
//! lists more, for the small spans inside a system (`tiles::write::<part>`, issue #1457).
//!
//! Each window also logs `profile scene: <n> mesh entities (<v> visible, <c> moved this
//! frame), <m> distinct meshes, <u> distinct materials in use (<a> material assets)`: what
//! the renderer batches by, and how many entities it extracts again because their
//! transform changed. And from the render world `profile batches: <phase> <v> views,
//! <m> multi-drawn sets, <b> batched bins, <u> unbatched bins; …` per binned phase,
//! summed over its views: each multi-drawn set is one indirect draw, each other bin one
//! draw, and the per-view preparing scales with them (graphics-enhanced.md §5.5); then
//! `transparent <v> views, <n> sorted draws`, the blended draws, one each.
//!
//! `profile particles: <n> frames; per frame: regular <p> published, <c> culled; effect
//! <p> published, <c> culled` (issue #1417): per frame of the window, the model particle
//! systems (`particles.rs`) and effect-shader bursts (`effect_particles.rs`) with live
//! particles whose mesh was rebuilt, and those left out because no active camera drawing
//! their layers could see them (their render entity hidden): [`ParticleCull`].
//!
//! `profile changes:` counts the meshes, images and game materials made, changed and
//! dropped per frame, and `profile change sources:` splits the changed meshes and game
//! materials by the system holding them when they changed (faces, vertex morphs,
//! particles, fades, effect shaders, rig and actor material animation, emittance; the rest
//! by the entity using them) and counts the changes of the other material types (water,
//! sky, grass, trees): `classify_changes`.
//!
//! `profile outfits:` counts successful NPC spawns by appearance source and committed
//! `follow_inventory` replacements per window, with their total synchronous time in ms.
//! A replacement counts one actor, even if both its armour and weapon change. Failed
//! appearance resolutions and unchanged outfits do not count [design].
//!
//! `NVF_PLAY_TEST_PROFILE_COUNTS=1` (a measuring aid of its own, with or without the
//! span profile): every window (`NVF_PLAY_TEST_PROFILE`'s seconds when that is set, else
//! [`COUNTS_SECONDS`]) two lines of counts, for attributing what the spans time:
//! `phys-refresh: secs=<s> frames=<n> refreshes=<n> by_consumer=player:<n>/npc:<n>/step:<n>/cast:<n> …`
//! (the broad-phase refreshes, `fnv_phys::RefreshStats`) and
//! `ai-counts: secs=<s> frames=<n> think=<n> path_searches=<n> …` (the residents' AI work).
//! Every field is `key=value`; the keys are listed in [`phys_refresh_line`] and
//! [`ai_counts_line`]. Without the variable nothing is logged and the AI counters (here and
//! `fnv_ai::apart::probe`) are not touched; `fnv_nav::path::probe` counts always.

use bevy::log::tracing::field::{Field, Visit};
use bevy::log::tracing::span::{Attributes, Id};
use bevy::log::tracing::Subscriber;
use bevy::log::tracing_subscriber::layer::Context;
use bevy::log::tracing_subscriber::registry::LookupSpan;
use bevy::log::tracing_subscriber::Layer;
use bevy::log::BoxedLayer;
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d};
use bevy::core_pipeline::prepass::{AlphaMask3dPrepass, Opaque3dPrepass};
use bevy::prelude::*;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Spans listed in a line, the most costly first.
const LISTED: usize = 40;

/// A frame at least this long (milliseconds of real time from one report to the next)
/// logs its own spans (`profile hitch:`), which a window's means would hide.
const HITCH_MS: f64 = 100.0;

/// The hitch threshold: [`HITCH_MS`] or `NVF_PLAY_TEST_PROFILE_HITCH_MS`.
fn hitch_ms() -> f64 {
    static MS: OnceLock<f64> = OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var("NVF_PLAY_TEST_PROFILE_HITCH_MS").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(HITCH_MS)
    })
}

/// Spans listed in a hitch's line.
const LISTED_HITCH: usize = 25;

/// How many spans a hitch's line lists: [`LISTED_HITCH`] or `NVF_PLAY_TEST_PROFILE_HITCH_SPANS`.
fn listed_hitch() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("NVF_PLAY_TEST_PROFILE_HITCH_SPANS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(LISTED_HITCH))
}

/// The window in seconds, when `NVF_PLAY_TEST_PROFILE` asks for a profile.
pub fn interval() -> Option<f32> {
    static EVERY: OnceLock<Option<f32>> = OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("NVF_PLAY_TEST_PROFILE").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| *s > 0.0))
}

/// The counts' window in seconds when the span profile does not give one.
pub const COUNTS_SECONDS: f32 = 5.0;

/// Whether `NVF_PLAY_TEST_PROFILE_COUNTS` asks for the count lines.
pub fn counts_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("NVF_PLAY_TEST_PROFILE_COUNTS").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0"))
}

/// The residents' AI work counted for `ai-counts:` (cumulative; diagnostics only).
#[derive(Clone, Copy)]
pub enum AiCount {
    /// `Core::think` calls.
    Think,
    /// Residents `Core::process_levels` classified.
    Classified,
    /// Residents whose remaining path it scanned for the loaded area (the `Coming` test).
    ComingScans,
    /// Path points that scan tested.
    PathPointsTested,
    /// Process levels it changed.
    LevelChanges,
    /// `switch_navmeshes` calls (each polls the three below once).
    NavPolls,
    /// Navmesh switches in the game's list at each poll, summed.
    SwitchesPolled,
    /// Polls whose navmesh switches changed the graph.
    SwitchesChanged,
    /// Polls that saw a lock serial other than the last poll's.
    LockSerialChanges,
    /// Polls whose door locks changed the graph.
    LocksChanged,
    /// Nav obstacles visited at each poll, summed.
    ObstaclesPolled,
    /// Polls whose obstacles changed the graph.
    ObstaclesChanged,
    /// Actors `show_actor` asked to be drawn that were ready (spawn calls).
    Spawns,
    /// Scans of every reference root for an actor's root (`show_actor`).
    RootScans,
}

const AI_COUNTS: usize = AiCount::RootScans as usize + 1;
static AI: [AtomicU64; AI_COUNTS] = [const { AtomicU64::new(0) }; AI_COUNTS];

/// Count `n` of `c` (nothing without `NVF_PLAY_TEST_PROFILE_COUNTS`).
pub fn ai_count(c: AiCount, n: usize) {
    if counts_on() {
        AI[c as usize].fetch_add(n as u64, Relaxed);
    }
}

/// The door-lock serial a navigation poll saw: counts a change from the last poll's.
pub fn ai_lock_serial(serial: u64) {
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    if counts_on() && LAST.swap(serial, Relaxed) != serial {
        AI[AiCount::LockSerialChanges as usize].fetch_add(1, Relaxed);
    }
}

/// Time per span key: (seconds, entries), in the current window (`totals`) and since the
/// last frame's report (`frame`). One lock for both, taken once per span exit (#2871).
struct Sums {
    totals: Option<HashMap<String, (f64, u64)>>,
    frame: Option<HashMap<String, (f64, u64)>>,
}

static SUMS: Mutex<Sums> = Mutex::new(Sums { totals: None, frame: None });

/// Adds one exit of `key` to a map, allocating the key only the first time it is seen.
fn add_exit(map: &mut Option<HashMap<String, (f64, u64)>>, key: &str, secs: f64) {
    let map = map.get_or_insert_with(HashMap::new);
    let e = match map.get_mut(key) {
        Some(e) => e,
        None => map.entry(key.to_string()).or_default(),
    };
    e.0 += secs;
    e.1 += 1;
}

/// The filter directives the `profile` build adds to the log filter: rapier's own spans
/// (its `#[profiling::function]`s, at INFO level, which Bevy's `trace` feature turns into
/// spans through `bevy_render`'s `profiling/profile-with-tracing`) are left out, so the
/// solver's tens of thousands of inner calls a frame in a battle do not each pay the span
/// layers' cost (#2871: [observed] `battle-50` 36 ms a frame in the profile build against
/// 19 ms in release). Their warnings and errors stay. `phys::world_step` and the other
/// `phys::*` spans around the step, and the solver timers (`fnv-phys/solver-timers`),
/// stay. `NVF_PLAY_TEST_PROFILE_SOLVER_SPANS=1` keeps rapier's spans, for profiling the
/// solver itself. A `RUST_LOG` variable replaces the whole filter, these directives too.
pub const SOLVER_SPAN_DIRECTIVES: &str = "rapier3d=warn,parry3d=warn";

/// [`SOLVER_SPAN_DIRECTIVES`] when they apply: in a `profile` build, unless `keep`
/// (`NVF_PLAY_TEST_PROFILE_SOLVER_SPANS`) asks for the spans.
fn solver_span_directives(profile_build: bool, keep: Option<&str>) -> Option<&'static str> {
    let keep = keep.is_some_and(|v| !v.trim().is_empty() && v.trim() != "0");
    (profile_build && !keep).then_some(SOLVER_SPAN_DIRECTIVES)
}

/// The log filter with the profile build's directives added (`filter`: the one it starts from).
pub fn log_filter(filter: String) -> String {
    let keep = std::env::var("NVF_PLAY_TEST_PROFILE_SOLVER_SPANS").ok();
    log_filter_from(filter, cfg!(feature = "profile"), keep.as_deref())
}

fn log_filter_from(filter: String, profile_build: bool, keep: Option<&str>) -> String {
    match solver_span_directives(profile_build, keep) {
        Some(d) => format!("{},{d}", filter.trim_end_matches(',')),
        None => filter,
    }
}

/// NPC outfit work in this report window. Callers accumulate locally, then add once
/// per system call; no per-actor locks and no timings when profiling is disabled.
#[derive(Default)]
struct Outfits {
    equipment: usize,
    record: usize,
    replacements: usize,
    replacement_ms: f64,
}

static OUTFITS: Mutex<Outfits> = Mutex::new(Outfits { equipment: 0, record: 0, replacements: 0, replacement_ms: 0.0 });

pub fn actor_spawns(equipment: usize, record: usize) {
    if interval().is_none() || equipment + record == 0 {
        return;
    }
    let mut o = OUTFITS.lock().unwrap_or_else(|e| e.into_inner());
    o.equipment += equipment;
    o.record += record;
}

pub fn outfit_replacements(count: usize, ms: f64) {
    if interval().is_none() || count == 0 {
        return;
    }
    let mut o = OUTFITS.lock().unwrap_or_else(|e| e.into_inner());
    o.replacements += count;
    o.replacement_ms += ms;
}

/// The render world's pipeline cache, as of its last frame: pipelines made, and those
/// still waiting to compile ([`pipeline_counts`]); a hitch line gives both, so a stall can
/// be told apart from one that waited on pipelines compiling (2026-10-28: material writes
/// and the window's frame took 100-500 ms on long tours with nothing else in them).
static PIPELINES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PIPELINES_WAITING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PHASE_OPAQUE_BINS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PHASE_MASK_BINS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PHASE_SHADOW_BINS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PHASE_TRANS_ITEMS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PROBE_SPAN_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Per-frame span accumulator for the standalone Performance Probe (`deep_probe`).
static PROBE_FRAME: Mutex<Option<HashMap<String, (f64, u64)>>> = Mutex::new(None);

/// Returns whether the standalone `F9` Performance Probe is actively recording spans.
#[inline]
pub fn probe_active() -> bool {
    PROBE_SPAN_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Zero-cost release-mode scope timer for F9 Deep Probe sub-stages (`upd::*`, `rgraph::*`).
/// When Deep Probe is inactive, compiles down to a single relaxed atomic load (`probe_active()`).
pub struct ProbeScope {
    key: &'static str,
    started: Option<Instant>,
}

impl ProbeScope {
    #[inline]
    pub fn enter(key: &'static str) -> Self {
        let started = probe_active().then(Instant::now);
        Self { key, started }
    }
}

impl Drop for ProbeScope {
    #[inline]
    fn drop(&mut self) {
        if let Some(t0) = self.started {
            record_probe_span(self.key, t0.elapsed().as_secs_f64());
        }
    }
}

/// Records a lightweight release-mode stage timing (e.g. `schedule::Update`, `render::Prepare`)
/// directly into the F9 Performance Probe's current-frame accumulator. Zero cost when idle.
#[inline]
pub fn record_probe_span(key: &str, secs: f64) {
    if !probe_active() || !secs.is_finite() || secs < 0.0 {
        return;
    }
    let mut pf = PROBE_FRAME.lock().unwrap_or_else(|e| e.into_inner());
    let map = pf.get_or_insert_with(HashMap::new);
    if let Some(entry) = map.get_mut(key) {
        entry.0 += secs;
        entry.1 += 1;
    } else {
        map.insert(key.to_string(), (secs, 1));
    }
}

/// Returns true when the current thread belongs to a detached background worker pool whose
/// spans do not block the main or render frame (e.g. `IoTaskPool` audio decode, `NVF Read Pool`
/// streaming, `AsyncComputeTaskPool`). Spans that miss read-ahead and run synchronously on the
/// main thread return false and remain flagged as real frame-blocking work.
#[inline]
fn is_background_worker_thread() -> bool {
    std::thread::current().name().is_some_and(|n| {
        n.starts_with("IO Task Pool")
            || n.starts_with("Async Compute Task Pool")
            || n.starts_with("NVF Read Pool")
    })
}

/// Enables or disables live span & render-phase telemetry for `deep_probe` (zero cost when off).
pub fn set_probe_active(on: bool) {
    PROBE_SPAN_ACTIVE.store(on, std::sync::atomic::Ordering::Release);
    if !on {
        if let Ok(mut f) = PROBE_FRAME.lock() {
            *f = None;
        }
    }
}

/// Drains the spans recorded since the previous frame for `deep_probe`.
pub fn take_probe_frame() -> HashMap<String, (f64, u64)> {
    let mut f = PROBE_FRAME.lock().unwrap_or_else(|e| e.into_inner());
    f.take().unwrap_or_default()
}

/// Latest `(ready_pipelines, waiting_pipelines)` snapshot from the render world.
pub fn pipeline_snapshot() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (PIPELINES.load(Relaxed), PIPELINES_WAITING.load(Relaxed))
}

/// Latest `(opaque_bins, alpha_mask_bins, shadow_bins, transparent_items)` from the render world.
pub fn phase_bin_snapshot() -> (u32, u32, u32, u32) {
    use std::sync::atomic::Ordering::Relaxed;
    (
        PHASE_OPAQUE_BINS.load(Relaxed),
        PHASE_MASK_BINS.load(Relaxed),
        PHASE_SHADOW_BINS.load(Relaxed),
        PHASE_TRANS_ITEMS.load(Relaxed),
    )
}

/// Always installs `SpanTimes`, which short-circuits on a single relaxed atomic check when
/// neither `NVF_PLAY_TEST_PROFILE` nor the standalone Performance Probe (`F9`) is active.
pub fn layer() -> Option<BoxedLayer> {
    Some(Box::new(SpanTimes))
}

struct SpanTimes;

/// A span's key (its name, with the `name` field of Bevy's system spans, or the `system`
/// field of the render app's `finish_command_buffer` spans: which render system recorded the
/// encoder being finished) and when it was last entered.
struct Timing {
    key: String,
    entered: Option<Instant>,
}

/// Reads the `name` and `system` fields of a span.
#[derive(Default)]
struct NameField {
    name: Option<String>,
    system: Option<String>,
}

impl NameField {
    fn slot(&mut self, field: &Field) -> Option<&mut Option<String>> {
        match field.name() {
            "name" => Some(&mut self.name),
            "system" => Some(&mut self.system),
            _ => None,
        }
    }
}

impl Visit for NameField {
    fn record_str(&mut self, field: &Field, value: &str) {
        if let Some(slot) = self.slot(field) {
            *slot = Some(value.to_string());
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if let Some(slot) = self.slot(field).filter(|s| s.is_none()) {
            *slot = Some(format!("{value:?}").trim_matches('"').to_string());
        }
    }
}

/// The key a span's time is summed under: a system span by its system's short name, a
/// span with a `system` field (`finish_command_buffer`) by its own name and that system's.
fn span_key(base: &str, fields: NameField) -> String {
    match fields {
        NameField { name: Some(n), .. } => short_name(&n),
        NameField { system: Some(s), .. } => format!("{base}[{}]", short_name(&s)),
        _ => base.to_string(),
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for SpanTimes {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if interval().is_none() && !PROBE_SPAN_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut fields = NameField::default();
        attrs.record(&mut fields);
        let key = span_key(attrs.metadata().name(), fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(Timing { key, entered: None });
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        if interval().is_none() && !PROBE_SPAN_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if let Some(span) = ctx.span(id) {
            if let Some(t) = span.extensions_mut().get_mut::<Timing>() {
                t.entered = Some(Instant::now());
            }
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let prof_on = interval().is_some();
        let probe_on = PROBE_SPAN_ACTIVE.load(std::sync::atomic::Ordering::Relaxed);
        if !prof_on && !probe_on {
            return;
        }
        let Some(span) = ctx.span(id) else { return };
        let mut ext = span.extensions_mut();
        let Some(t) = ext.get_mut::<Timing>() else { return };
        let Some(at) = t.entered.take() else { return };
        let secs = at.elapsed().as_secs_f64();
        if prof_on {
            let mut sums = SUMS.lock().unwrap_or_else(|e| e.into_inner());
            add_exit(&mut sums.totals, &t.key, secs);
            add_exit(&mut sums.frame, &t.key, secs);
        }
        if probe_on {
            let mut pf = PROBE_FRAME.lock().unwrap_or_else(|e| e.into_inner());
            let map = pf.get_or_insert_with(HashMap::new);
            if is_background_worker_thread() {
                let worker_key = format!("{} [worker]", t.key);
                let e = map.entry(worker_key).or_default();
                e.0 += secs;
                e.1 += 1;
            } else {
                let e = map.entry(t.key.clone()).or_default();
                e.0 += secs;
                e.1 += 1;
            }
        }
    }
}

/// A system's type path without its modules: `nvforever::residents::drive` →
/// `residents::drive` (the last two segments outside generics).
pub fn short_name(full: &str) -> String {
    let head = full.split('<').next().unwrap_or(full);
    let parts: Vec<&str> = head.split("::").collect();
    let keep = parts.len().saturating_sub(2);
    let mut s = parts[keep..].join("::");
    if head.len() < full.len() {
        s.push_str("<…>");
    }
    s
}

pub struct ProfilePlugin;

impl Plugin for ProfilePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var("NVF_PLAY_TEST_ACTOR_NO_SHADOWS").is_ok_and(|v| v == "1") {
            info!("test aid NVF_PLAY_TEST_ACTOR_NO_SHADOWS: actors cast no shadows");
            app.add_systems(Last, actors_cast_no_shadows);
        }
        if counts_on() {
            info!("test aid NVF_PLAY_TEST_PROFILE_COUNTS: physics refresh and AI counts every {} s", interval().unwrap_or(COUNTS_SECONDS));
            // This library counter counts only from here, like `ai_count`; `fnv_nav`'s always.
            fnv_ai::apart::probe::enable();
            app.add_systems(Last, report_counts);
        }
        // Always install lightweight gated render-world counters for `deep_probe` (single
        // relaxed atomic early-return when neither `NVF_PLAY_TEST_PROFILE` nor `deep_probe` is active).
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.add_systems(bevy::render::Render, probe_render_counters.in_set(bevy::render::RenderSystems::Render));
        }
        let Some(every) = interval() else { return };
        info!("test aid NVF_PLAY_TEST_PROFILE: a span profile every {every} s");
        // GPU time per render pass (timestamp queries, Vulkan and DX12): `profile gpu:`.
        crate::graphics::ensure_render_diagnostics(app);
        app.insert_resource(ProfileWindow { every, ..default() }).init_resource::<AssetChanges>().init_resource::<ChangedAssets>().add_systems(
            Last,
            (
                count_asset_changes,
                count_material_type::<crate::water::WaterMaterial>,
                count_material_type::<crate::sky::SkyMaterial>,
                count_material_type::<crate::grass::GrassMaterial>,
                count_material_type::<crate::tree::LeafMaterial>,
                count_material_type::<crate::tree::BarkMaterial>,
                count_material_type::<crate::tree::BillboardMaterial>,
                classify_changes,
                report,
                report_change_sources,
            )
                .chain(),
        );
        // The particle builds count into it when it is there (`profile particles:`).
        app.insert_resource(ParticleCull { every, ..default() }).add_systems(Last, report_particles);
        // #7556: the mesh change sync and the occlusion layer pass count into these.
        app.insert_resource(MeshSyncCounts { every, ..default() }).add_systems(Last, report_mesh_sync);
        app.insert_resource(OcclusionLayerCounts { every, ..default() }).add_systems(Last, report_occlusion_layers);
        // #7559: the actor pose, material and animation-request counters.
        crate::anim_probe::enable();
        app.insert_resource(AnimWindow { every, ..default() }).add_systems(Last, report_anims);
        // #7562: the Code Mods presentation counters.
        crate::codemod_probe::enable();
        app.insert_resource(CodemodWindow { every, ..default() }).add_systems(Last, (count_text_changes, report_codemods).chain());
        // #7558: the lamp, room probe and ray-traced shadow setup counters.
        crate::lamp_probe::enable();
        app.insert_resource(LampWindow { every, ..default() }).add_systems(Last, report_lamps);
        // #7561: the HUD text and UI cache counters.
        nvf_play::hud_probe::enable();
        fnv_game::ui_cache::probe::enable();
        app.insert_resource(HudWindow { every, ..default() }).add_systems(Last, report_hud);
        // #7560: the ambient audio counters.
        nvf_play::audio_probe::enable();
        app.insert_resource(AudioWindow { every, ..default() }).add_systems(Last, report_audio);
        // #7557: the streaming and planning counters of nvf_play::perf_probe.
        nvf_play::perf_probe::enable();
        app.insert_resource(StreamingWindow { every, ..default() }).add_systems(Last, report_streaming);
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.add_systems(bevy::render::Render, pipeline_counts.in_set(bevy::render::RenderSystems::Render));
            render.add_systems(bevy::render::Render, (move |mut last: Local<Option<Instant>>, shadow: Res<ViewBinnedRenderPhases<bevy::pbr::Shadow>>, opaque: Res<ViewBinnedRenderPhases<Opaque3d>>, mask: Res<ViewBinnedRenderPhases<AlphaMask3d>>, prepass: Res<ViewBinnedRenderPhases<Opaque3dPrepass>>, mask_prepass: Res<ViewBinnedRenderPhases<AlphaMask3dPrepass>>, transparent: Res<bevy::render::render_phase::ViewSortedRenderPhases<bevy::core_pipeline::core_3d::Transparent3d>>| {
                // The render world has no clock of its own: real time.
                let now = Instant::now();
                let at = *last.get_or_insert(now);
                if now.duration_since(at).as_secs_f32() < every {
                    return;
                }
                *last = Some(now);
                info!(
                    "profile batches: {}; {}; {}; {}; {}; transparent {} views, {} sorted draws",
                    batches("shadow", &shadow),
                    batches("opaque", &opaque),
                    batches("alpha-mask", &mask),
                    batches("opaque prepass", &prepass),
                    batches("alpha-mask prepass", &mask_prepass),
                    transparent.len(),
                    transparent.values().map(|p| p.items.len()).sum::<usize>()
                );
            })
            .in_set(bevy::render::RenderSystems::Render));
        }
    }
}

/// Keep the pipeline counts for the main world's hitch lines.
fn pipeline_counts(cache: Res<bevy::render::render_resource::PipelineCache>) {
    use std::sync::atomic::Ordering::Relaxed;
    PIPELINES.store(cache.pipelines().count() as u64, Relaxed);
    PIPELINES_WAITING.store(cache.waiting_pipelines().count() as u64, Relaxed);
}

/// Lightweight gated render-world telemetry for `deep_probe` (pipeline & binned phase counts).
fn probe_render_counters(
    cache: Res<bevy::render::render_resource::PipelineCache>,
    shadow: Res<ViewBinnedRenderPhases<bevy::pbr::Shadow>>,
    opaque: Res<ViewBinnedRenderPhases<Opaque3d>>,
    mask: Res<ViewBinnedRenderPhases<AlphaMask3d>>,
    transparent: Res<bevy::render::render_phase::ViewSortedRenderPhases<bevy::core_pipeline::core_3d::Transparent3d>>,
) {
    use std::sync::atomic::Ordering::Relaxed;
    if !PROBE_SPAN_ACTIVE.load(Relaxed) {
        return;
    }
    PIPELINES.store(cache.pipelines().count() as u64, Relaxed);
    PIPELINES_WAITING.store(cache.waiting_pipelines().count() as u64, Relaxed);
    let count_bins = |m: usize, b: usize, u: usize| -> u32 { (m + b + u).min(u32::MAX as usize) as u32 };
    let sum_phase = |phases: &ViewBinnedRenderPhases<Opaque3d>| -> u32 {
        phases.values().map(|p| count_bins(p.multidrawable_meshes.len(), p.batchable_meshes.len(), p.unbatchable_meshes.len())).sum()
    };
    let sum_mask = |phases: &ViewBinnedRenderPhases<AlphaMask3d>| -> u32 {
        phases.values().map(|p| count_bins(p.multidrawable_meshes.len(), p.batchable_meshes.len(), p.unbatchable_meshes.len())).sum()
    };
    let sum_shadow = |phases: &ViewBinnedRenderPhases<bevy::pbr::Shadow>| -> u32 {
        phases.values().map(|p| count_bins(p.multidrawable_meshes.len(), p.batchable_meshes.len(), p.unbatchable_meshes.len())).sum()
    };
    PHASE_OPAQUE_BINS.store(sum_phase(&opaque), Relaxed);
    PHASE_MASK_BINS.store(sum_mask(&mask), Relaxed);
    PHASE_SHADOW_BINS.store(sum_shadow(&shadow), Relaxed);
    let trans_items: usize = transparent.values().map(|p| p.items.len()).sum();
    PHASE_TRANS_ITEMS.store(trans_items.min(u32::MAX as usize) as u32, Relaxed);
}

/// `<phase> <v> views, <m> multi-drawn sets, <b> batched bins, <u> unbatched bins`, summed
/// over the phase's views.
fn batches<BPI: bevy::render::render_phase::BinnedPhaseItem>(name: &str, phases: &ViewBinnedRenderPhases<BPI>) -> String {
    let (mut m, mut b, mut u) = (0, 0, 0);
    for phase in phases.values() {
        m += phase.multidrawable_meshes.len();
        b += phase.batchable_meshes.len();
        u += phase.unbatchable_meshes.len();
    }
    format!("{name} {} views, {m} multi-drawn sets, {b} batched bins, {u} unbatched bins", phases.len())
}

/// The asset changes of a window, for `profile changes:`: each made, changed or dropped
/// mesh, image and game material is sent to the GPU again (its staging memory included);
/// the night stalls came with GPU memory made and freed hundreds of times a second
/// (Nsight Systems, 2026-10-29), so this says what the frames send.
#[derive(Resource, Default)]
struct AssetChanges {
    /// (added, modified, removed) per kind: meshes, images, materials.
    counts: [[u64; 3]; 3],
    /// Bytes of the added and modified meshes' vertices and the images' pixels.
    mesh_bytes: u64,
    image_bytes: u64,
}

/// Which of (made, changed, dropped) an asset event counts as.
fn slot<A: Asset>(e: &AssetEvent<A>) -> Option<usize> {
    match e {
        AssetEvent::Added { .. } => Some(0),
        AssetEvent::Modified { .. } => Some(1),
        AssetEvent::Removed { .. } | AssetEvent::Unused { .. } => Some(2),
        _ => None,
    }
}

fn count_asset_changes(
    mut c: ResMut<AssetChanges>,
    mut by_asset: ResMut<ChangedAssets>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    mut image_events: MessageReader<AssetEvent<Image>>,
    mut material_events: MessageReader<AssetEvent<nvf_assets::NifMaterial>>,
    meshes: Res<Assets<Mesh>>,
    images: Res<Assets<Image>>,
) {
    for e in mesh_events.read() {
        if let Some(i) = slot(e) {
            c.counts[0][i] += 1;
        }
        if let AssetEvent::Modified { id } = e {
            by_asset.frame_meshes.push(*id);
        }
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = e {
            if let Some(m) = meshes.get(*id) {
                c.mesh_bytes += (m.count_vertices() * m.get_vertex_size() as usize) as u64;
            }
        }
    }
    for e in image_events.read() {
        if let Some(i) = slot(e) {
            c.counts[1][i] += 1;
        }
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = e {
            if let Some(d) = images.get(*id).and_then(|im| im.data.as_ref()) {
                c.image_bytes += d.len() as u64;
            }
        }
    }
    for e in material_events.read() {
        if let Some(i) = slot(e) {
            c.counts[2][i] += 1;
        }
        if let AssetEvent::Modified { id } = e {
            by_asset.frame_materials.push(*id);
        }
    }
}

/// Which particle build a count comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParticleKind {
    /// The model particle systems (`particles.rs`).
    Regular = 0,
    /// The effect shaders' particles (`effect_particles.rs`).
    Effect = 1,
}

/// The particle builds' counts of a window for `profile particles:`. Present only while
/// the profile aid runs; the builds (`particles::draw`, `effect_particles::build`) count
/// into it when it is there and do nothing more without it.
#[derive(Resource, Default)]
pub struct ParticleCull {
    every: f32,
    /// Real seconds and frames of the window so far.
    since: f32,
    frames: u32,
    /// Per kind ([`ParticleKind`]), summed over the window's frames: systems with live
    /// particles whose mesh was rebuilt, and those left out (no camera could see them).
    published: [u64; 2],
    culled: [u64; 2],
    /// Per kind, summed over the window: squares built, bytes the build allocated (fresh
    /// buffers, or growth of reused ones), seconds building, and squares built whose own
    /// particle no camera could see (a burst seen only in part, #7556).
    quads: [u64; 2],
    bytes: [u64; 2],
    secs: [f64; 2],
    unseen_quads: [u64; 2],
    /// The largest square count of one system in the window.
    most_quads: [u64; 2],
    /// Active cameras summed over the frames (once a frame, from the regular build).
    views: u64,
}

impl ParticleCull {
    /// The frame's active camera count.
    pub fn views(&mut self, n: usize) {
        self.views += n as u64;
    }

    /// A system's mesh built this frame: `quads` squares, `bytes` allocated, `secs` spent,
    /// `unseen` of the squares outside every view.
    pub fn built(&mut self, kind: ParticleKind, quads: usize, bytes: usize, secs: f64, unseen: usize) {
        let k = kind as usize;
        self.quads[k] += quads as u64;
        self.bytes[k] += bytes as u64;
        self.secs[k] += secs;
        self.unseen_quads[k] += unseen as u64;
        self.most_quads[k] = self.most_quads[k].max(quads as u64);
    }

    /// A system with live particles this frame: rebuilt when `seen`, else left out.
    pub fn count(&mut self, kind: ParticleKind, seen: bool) {
        let n = if seen { &mut self.published } else { &mut self.culled };
        n[kind as usize] += 1;
    }

    /// The window's sums so far: (published, culled) per kind.
    #[cfg(test)]
    pub fn totals(&self) -> ([u64; 2], [u64; 2]) {
        (self.published, self.culled)
    }
}

/// `profile particles: <n> frames; per frame: regular <p> published, <c> culled; effect
/// <p> published, <c> culled`.
fn particles_line(frames: u32, published: [u64; 2], culled: [u64; 2]) -> String {
    let per = |n: u64| n as f64 / f64::from(frames.max(1));
    format!(
        "profile particles: {frames} frames; per frame: regular {:.2} published, {:.2} culled; effect {:.2} published, {:.2} culled",
        per(published[0]),
        per(culled[0]),
        per(published[1]),
        per(culled[1])
    )
}

/// `profile particles:` every `NVF_PLAY_TEST_PROFILE` real seconds; the frame's builds ran
/// in `PostUpdate`, before this.
fn report_particles(time: Res<Time<Real>>, mut c: ResMut<ParticleCull>) {
    c.since += time.delta_secs();
    c.frames += 1;
    if c.since < c.every {
        return;
    }
    info!("{}", particles_line(c.frames, c.published, c.culled));
    info!("{}", particle_build_line(&c));
    *c = ParticleCull { every: c.every, ..default() };
}

/// `profile particle builds: per frame: regular <q> squares, <b> bytes, <t> ms, most <m>;
/// effect <q> squares (<u> unseen), …` (#7556). Only the effect builds count their squares
/// outside every view; the regular ones do not, so their line has no unseen figure.
fn particle_build_line(c: &ParticleCull) -> String {
    let per = |n: f64| n / f64::from(c.frames.max(1));
    let kind = |k: usize| {
        let unseen = if k == ParticleKind::Effect as usize { format!(" ({:.1} unseen)", per(c.unseen_quads[k] as f64)) } else { String::new() };
        format!(
            "{:.1} squares{unseen}, {:.0} bytes, {:.4} ms, most {}",
            per(c.quads[k] as f64),
            per(c.bytes[k] as f64),
            per(c.secs[k] * 1000.0),
            c.most_quads[k]
        )
    };
    format!("profile particle builds: {} frames; per frame: regular {}; effect {}; {:.2} views", c.frames, kind(0), kind(1), per(c.views as f64))
}

/// The mesh change sync's counts of a window (`mesh_asset_sync`, #7556): Modified mesh
/// events, distinct meshes among them, entities marked changed, the largest frame's batch,
/// and the seconds the de-duplication took as written (a list) and with a set, timed
/// side by side on the same events. Present only while the profile aid runs.
#[derive(Resource, Default)]
pub struct MeshSyncCounts {
    every: f32,
    since: f32,
    frames: u32,
    events: u64,
    distinct: u64,
    entities: u64,
    most: u64,
    list_secs: f64,
    set_secs: f64,
}

impl MeshSyncCounts {
    /// One frame's sync: `events` Modified events of `distinct` meshes, `entities` marked.
    pub fn frame(&mut self, events: usize, distinct: usize, entities: usize, list_secs: f64, set_secs: f64) {
        self.events += events as u64;
        self.distinct += distinct as u64;
        self.entities += entities as u64;
        self.most = self.most.max(events as u64);
        self.list_secs += list_secs;
        self.set_secs += set_secs;
    }
}

fn report_mesh_sync(time: Res<Time<Real>>, mut c: ResMut<MeshSyncCounts>) {
    c.since += time.delta_secs();
    c.frames += 1;
    if c.since < c.every {
        return;
    }
    let per = |n: f64| n / f64::from(c.frames.max(1));
    info!(
        "profile mesh sync: {} frames; per frame: {:.1} modified events, {:.1} distinct meshes, {:.1} entities marked; most events in a frame {}; de-duplication {:.4} ms (list), {:.4} ms (set)",
        c.frames,
        per(c.events as f64),
        per(c.distinct as f64),
        per(c.entities as f64),
        c.most,
        per(c.list_secs * 1000.0),
        per(c.set_secs * 1000.0)
    );
    *c = MeshSyncCounts { every: c.every, ..default() };
}

/// The first-person layer pass of the occlusion culling (`gpu_occlusion`, #7556): meshes
/// the query matched, those on a first-person layer, and the inserts issued. Present only
/// while the profile aid runs.
#[derive(Resource, Default)]
pub struct OcclusionLayerCounts {
    every: f32,
    since: f32,
    frames: u32,
    matched: u64,
    first_person: u64,
}

impl OcclusionLayerCounts {
    pub fn frame(&mut self, matched: usize, first_person: usize) {
        self.matched += matched as u64;
        self.first_person += first_person as u64;
    }
}

fn report_occlusion_layers(time: Res<Time<Real>>, mut c: ResMut<OcclusionLayerCounts>) {
    c.since += time.delta_secs();
    c.frames += 1;
    if c.since < c.every {
        return;
    }
    let per = |n: f64| n / f64::from(c.frames.max(1));
    info!(
        "profile occlusion layers: {} frames; per frame: {:.1} meshes matched, {:.1} on a first-person layer (an insert each)",
        c.frames,
        per(c.matched as f64),
        per(c.first_person as f64)
    );
    *c = OcclusionLayerCounts { every: c.every, ..default() };
}

/// The window of `profile streaming:` (#7557).
#[derive(Resource, Default)]
struct StreamingWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// `profile streaming:` every `NVF_PLAY_TEST_PROFILE` real seconds: per frame, the
/// terrain planner (plans, empty plans, ms, quadrants looked at, jobs), the physics model
/// cache (lookups, keys made, new slots, lock µs), ground queries (queries, triangles
/// tested, triangles in the height window, hits), physics cell plans (plans, non-empty),
/// the draw-distance pass (passes, full passes, meshes, inserts) and the terrain wireframe
/// (syncs, shown cells, cells outlined again).
fn report_streaming(time: Res<Time<Real>>, mut w: ResMut<StreamingWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = nvf_play::perf_probe::take();
    let per = |n: u64| n as f64 / f64::from(w.frames.max(1));
    info!(
        "profile streaming: {} frames; per frame: terrain {:.2} plans ({:.2} empty), {:.4} ms, {:.1} quadrants, {:.2} jobs; model cache {:.2} lookups, {:.2} keys, {:.3} new, {:.2} us locked; ground {:.2} queries, {:.1} triangles, {:.1} in window, {:.2} hits; physics plans {:.2} ({:.3} non-empty); draw distance {:.3} passes ({:.3} full), {:.1} meshes, {:.2} inserts; wireframe {:.2} syncs, {:.1} cells, {:.2} redrawn",
        w.frames,
        per(c[0]),
        per(c[1]),
        per(c[2]) / 1e6,
        per(c[3]),
        per(c[4]),
        per(c[5]),
        per(c[6]),
        per(c[7]),
        per(c[8]) / 1e3,
        per(c[9]),
        per(c[10]),
        per(c[11]),
        per(c[12]),
        per(c[13]),
        per(c[14]),
        per(c[15]),
        per(c[16]),
        per(c[17]),
        per(c[18]),
        per(c[19]),
        per(c[20]),
        per(c[21])
    );
    *w = StreamingWindow { every: w.every, ..default() };
}

/// The window of `profile audio:` (#7560).
#[derive(Resource, Default)]
struct AudioWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// `profile audio:` every `NVF_PLAY_TEST_PROFILE` real seconds, per frame (the counters
/// of `nvf_play::audio_probe::K`, in its order; the queue's most is the window's largest).
fn report_audio(time: Res<Time<Real>>, mut w: ResMut<AudioWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = nvf_play::audio_probe::take();
    let p = |i: usize| c[i] as f64 / f64::from(w.frames.max(1));
    info!(
        "profile audio: {} frames; per frame: ambient {:.3} passes, {:.2} loops, {:.2} sounding, {:.2} compares, {:.5} ms, {:.4} stops; grid {:.3} queries, {:.2} buckets, {:.2} out, sort {:.5} ms; split {:.3} merges, {:.2} theirs, {:.5} ms; cover {:.3} scans, {:.2} notes, {:.3} expired, {:.5} ms, {:.3} noted; queue {:.3} drains, {:.3} requests, {:.4} full, most {}",
        w.frames,
        p(0), p(1), p(2), p(3), p(4) / 1e6, p(5),
        p(6), p(7), p(8), p(9) / 1e6,
        p(10), p(11), p(12) / 1e6,
        p(13), p(14), p(15), p(16) / 1e6, p(21),
        p(17), p(18), p(19), c[20]
    );
    *w = AudioWindow { every: w.every, ..default() };
}

/// The window of `profile hud:` (#7561).
#[derive(Resource, Default)]
struct HudWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// `profile hud:` every `NVF_PLAY_TEST_PROFILE` real seconds, per frame (the counters of
/// `nvf_play::hud_probe::K`, in its order, then `fnv_game::ui_cache::probe`'s; the cache's
/// most is the window's largest).
fn report_hud(time: Res<Time<Real>>, mut w: ResMut<HudWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = nvf_play::hud_probe::take();
    let r = fnv_game::ui_cache::probe::take();
    let f = f64::from(w.frames.max(1));
    let p = |i: usize| c[i] as f64 / f;
    let q = |i: usize| r[i] as f64 / f;
    info!(
        "profile hud: {} frames; per frame: subtitles {:.3} builds ({:.3} redraw check, {:.3} tiles), {:.2} lines, {:.2} heard, {:.2} strings, {:.1} bytes, {:.5} ms, {:.4} changed; needs {:.3} passes, {:.2} strings, {:.1} bytes, {:.5} ms, {:.4} changed; choices {:.3} passes, {:.2} labels, {:.1} bytes, {:.5} ms, {:.4} changed; ui cache {:.4} ranges, {:.2} scanned, {:.2} own, {:.2} out, {:.5} ms, most {}",
        w.frames,
        p(0), p(1), p(2), p(3), p(4), p(5), p(6), p(7) / 1e6, p(8),
        p(9), p(10), p(11), p(12) / 1e6, p(13),
        p(14), p(15), p(16), p(17) / 1e6, p(18),
        q(0), q(1), q(2), q(3), q(4) / 1e6, r[5]
    );
    *w = HudWindow { every: w.every, ..default() };
}

/// The window of `profile lamps:` (#7558).
#[derive(Resource, Default)]
struct LampWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// `profile lamps:` every `NVF_PLAY_TEST_PROFILE` real seconds, per frame: the fixture
/// search (`soften` runs on Quality, runs after new fixtures, lamps, searches, fixtures
/// visited, matches, fixtures present, ms), the room probes (input passes, refills, discards,
/// lamps looked at, reach ms, inputs ms), the room split (classifications, runs in and out,
/// merge ms) and the shadow slot list (rebuilds, changes, slots).
fn report_lamps(time: Res<Time<Real>>, mut w: ResMut<LampWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = crate::lamp_probe::take();
    let per = |n: u64| n as f64 / f64::from(w.frames.max(1));
    info!(
        "profile lamps: {} frames; per frame: fixtures {:.3} runs ({:.3} after new fixtures), {:.2} lamps, {:.3} searches, {:.1} visits, {:.3} matched, {:.1} present, {:.4} ms; room probes {:.3} passes, {:.3} refills, {:.3} discarded, {:.1} lamps, reach {:.5} ms, inputs {:.5} ms; split {:.4} classes, {:.1} runs in, {:.1} out, {:.5} ms; slots {:.2} rebuilds, {:.4} changes, {:.2} lamps",
        w.frames,
        per(c[0]),
        per(c[1]),
        per(c[2]),
        per(c[3]),
        per(c[4]),
        per(c[5]),
        per(c[6]),
        per(c[7]) / 1e6,
        per(c[8]),
        per(c[9]),
        per(c[10]),
        per(c[11]),
        per(c[12]) / 1e6,
        per(c[13]) / 1e6,
        per(c[14]),
        per(c[15]),
        per(c[16]),
        per(c[17]) / 1e6,
        per(c[18]),
        per(c[19]),
        per(c[20])
    );
    *w = LampWindow { every: w.every, ..default() };
}

/// The window of `profile anims:` (#7559).
#[derive(Resource, Default)]
struct AnimWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// `profile anims:` every `NVF_PLAY_TEST_PROFILE` real seconds, per frame (the counters of
/// `anim_probe::K`, in its order).
fn report_anims(time: Res<Time<Real>>, mut w: ResMut<AnimWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = crate::anim_probe::take();
    let p = |i: usize| c[i] as f64 / f64::from(w.frames.max(1));
    info!(
        "profile anims: {} frames; per frame: materials {:.2} poses, {:.2} names ({:.1} bytes), {:.2} searches, {:.1} nodes, {:.2} misses, {:.3} look-again; jumps {:.2} updates, {:.1} tracked, {:.4} events; paths {:.3} runs, {:.1} actors, {:.2} overridden, {:.1} bytes copied, {:.4} changed; state {:.1} paths ({:.0} bytes), {:.1} hits; poses {:.2} publishes, {:.1} rigs, {:.0} bytes, {:.5} ms; groups {:.3} asked, {:.3} named ({:.1} bytes), {:.3} repeats, {:.3} keys ({:.1} bytes), {:.3} hits, {:.3} already",
        w.frames,
        p(0), p(1), p(2), p(3), p(4), p(5), p(6),
        p(7), p(8), p(9),
        p(10), p(11), p(12), p(13), p(14),
        p(15), p(16), p(17),
        p(18), p(19), p(20), p(21) / 1e6,
        p(22), p(23), p(24), p(25), p(26), p(27), p(28), p(29)
    );
    *w = AnimWindow { every: w.every, ..default() };
}

/// The window of `profile codemods:` (#7562).
#[derive(Resource, Default)]
struct CodemodWindow {
    every: f32,
    since: f32,
    frames: u32,
}

/// UI text entities marked changed since this system last ran (#7562).
fn count_text_changes(changed: Query<(), Changed<Text>>) {
    crate::codemod_probe::add(crate::codemod_probe::K::TextChanged, changed.iter().count() as u64);
}

/// `profile codemods:` every `NVF_PLAY_TEST_PROFILE` real seconds, per frame (the counters
/// of `crate::codemod_probe::K`, in its order).
fn report_codemods(time: Res<Time<Real>>, mut w: ResMut<CodemodWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < w.every {
        return;
    }
    let c = crate::codemod_probe::take();
    let p = |i: usize| c[i] as f64 / f64::from(w.frames.max(1));
    info!(
        "profile codemods: {} frames; per frame: weather {:.3} passes, {:.2} layers, {:.3} override, {:.4} refresh, {:.4} phase-only, {:.5} ms; sky {:.3} passes, {:.4} changed, {:.5} ms; anim {:.3} passes, {:.2} handles; props {:.3} passes, {:.2} handles; rigs {:.3} resolves, {:.2} compared, {:.2} live, {:.4} misses, {:.5} ms; binds {:.4}, reuse {:.3}, anim {:.5} ms; bars {:.3} updates, {:.3} label writes, {:.3} same, {:.4} spawned, {:.4} removed; texts {:.3} updates, {:.3} same; ui text changed {:.3}",
        w.frames,
        p(0), p(1), p(2), p(3), p(4), p(5) / 1e6,
        p(6), p(7), p(8) / 1e6,
        p(9), p(10), p(11), p(12),
        p(13), p(14), p(15), p(16), p(17) / 1e6,
        p(18), p(19), p(20) / 1e6,
        p(21), p(22), p(23), p(24), p(25),
        p(26), p(27), p(28)
    );
    *w = CodemodWindow { every: w.every, ..default() };
}

/// The changed (modified) meshes and game materials of a window, by the source holding
/// them when they changed, and the other material types' changes by type, for `profile
/// change sources:` (which systems the `profile changes:` counts come from). Filled only
/// while the profile aid runs.
#[derive(Resource, Default)]
struct ChangedAssets {
    frames: u32,
    /// This frame's Modified events, classified by `classify_changes` the same frame.
    frame_meshes: Vec<AssetId<Mesh>>,
    frame_materials: Vec<AssetId<nvf_assets::NifMaterial>>,
    /// Changes of the window by (source, detail); the detail is set for [`OTHER`] only.
    meshes: HashMap<(&'static str, String), u32>,
    materials: HashMap<(&'static str, String), u32>,
    other_types: std::collections::BTreeMap<&'static str, u64>,
    /// The first user's label of each `other` asset seen, kept across windows so that
    /// the users are looked for once per asset ([`user_label`]).
    mesh_labels: HashMap<AssetId<Mesh>, String>,
    material_labels: HashMap<AssetId<nvf_assets::NifMaterial>, String>,
    /// The `report` window last listed.
    reported: u32,
}

/// Count the modified assets of another material type, under [`type_label`].
fn count_material_type<M: Asset>(mut c: ResMut<ChangedAssets>, mut events: MessageReader<AssetEvent<M>>) {
    let n = events.read().filter(|e| matches!(e, AssetEvent::Modified { .. })).count();
    if n > 0 {
        *c.other_types.entry(type_label::<M>()).or_default() += n as u64;
    }
}

/// A material type's own name: the last path segment, inside an `ExtendedMaterial`'s
/// generics the extension's (`GrassSway`, `WaterMaterial`).
fn type_label<M>() -> &'static str {
    let full = std::any::type_name::<M>().trim_end_matches('>');
    full.rsplit("::").next().unwrap_or(full)
}

/// The source the `other` entries of a split fall under; their details are listed.
const OTHER: &str = "other";

/// Changes per frame by source, the most first, with the busiest `other` details after:
/// `faces 3.00, other 1.50 (ref 0010ABCD 1.00, …)`. `items`: (source, detail, changes);
/// the detail counts only for [`OTHER`].
fn sources_text(items: &[(&'static str, String, u32)], frames: f64, details: usize) -> String {
    let mut sources: HashMap<&str, u64> = HashMap::new();
    let mut others: HashMap<&str, u64> = HashMap::new();
    for (source, detail, n) in items {
        *sources.entry(source).or_default() += u64::from(*n);
        if *source == OTHER {
            *others.entry(detail.as_str()).or_default() += u64::from(*n);
        }
    }
    fn sorted(m: HashMap<&str, u64>) -> Vec<(&str, u64)> {
        let mut v: Vec<(&str, u64)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    }
    let per = |n: u64| n as f64 / frames.max(1.0);
    let others = sorted(others);
    let parts: Vec<String> = sorted(sources)
        .into_iter()
        .map(|(s, n)| {
            if s != OTHER {
                return format!("{s} {:.2}", per(n));
            }
            let mut listed: Vec<String> = others.iter().take(details).map(|(d, n)| format!("{d} {:.2}", per(*n))).collect();
            if others.len() > details {
                listed.push(format!("{} more", others.len() - details));
            }
            format!("{s} {:.2} ({})", per(n), listed.join(", "))
        })
        .collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(", ")
    }
}

/// The source of a changed asset: the first of `sources` (name, the ids that source
/// holds) that holds it, else [`OTHER`].
fn source_of<I: PartialEq>(id: &I, sources: &[(&'static str, Vec<I>)]) -> &'static str {
    sources.iter().find(|(_, ids)| ids.contains(id)).map_or(OTHER, |(name, _)| *name)
}

type UserLabels<'w, 's> = Query<'w, 's, (Option<&'static Name>, Option<&'static nvf_play::RefVisual>)>;

/// What a changed asset's first user is called: its own or an ancestor's `Name` (a NIF
/// node or file, an actor), or the placed reference it belongs to.
fn user_label(e: Entity, parents: &Query<&ChildOf>, labels: &UserLabels) -> String {
    for a in std::iter::once(e).chain(parents.iter_ancestors(e)) {
        match labels.get(a) {
            Ok((Some(n), _)) => return n.as_str().rsplit(['\\', '/']).next().unwrap_or(n.as_str()).to_string(),
            Ok((None, Some(r))) => return format!("ref {:08X}", r.0),
            _ => {}
        }
    }
    "(unnamed)".into()
}

/// Classify this frame's changed meshes and game materials by the asset ids the writing
/// systems hold now, so a fade, face or particle burst that ends inside the window is
/// still counted as what it was when it changed.
///
/// Meshes: the moving faces (`lips`), the vertex morphs, the particle systems, the
/// effect-shader bursts, the sky dome. Game materials: the see-through copies of fading
/// meshes (`nvf_play::fade`), the effect shaders' overlay and hole copies, the copies a
/// rig's clips drive (`material_anim`, `RigMaterials` slots it owns), the materials an
/// actor's clips drive (`actor_materials`: each driven shape's own copy and the material
/// it wears now, which is what posing writes while the shape fades or is drawn faded by
/// actor alpha; NPCs' rigs and the player's, `PlayerRigMaterials`), the emittance copies.
/// These are the assets
/// each system writes, but holding is not writing: an asset two of them hold is counted
/// under the first in that order (an actor's material copy that is fading is written by
/// the fade and may be by `actor_materials` too: it counts as a fade), and a write by any
/// other system to an asset one of them holds counts under that one. The rest is `other`,
/// by its first user's [`user_label`], looked for once per asset (a scan of the users
/// only on frames that bring an `other` asset not seen before).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn classify_changes(
    mut changed: ResMut<ChangedAssets>,
    (lips, models, particles, effect_particles, shaders, emittance): (
        Option<Res<crate::lips::LipState>>,
        Option<Res<nvf_assets::ModelCache>>,
        Option<Res<crate::particles::Particles>>,
        Option<Res<crate::effect_particles::EffectParticles>>,
        Option<Res<crate::effect_shaders::Shaders>>,
        Option<Res<crate::emittance::EmittanceState>>,
    ),
    (domes, fading, rigs, actors, player_rigs): (
        Query<&Mesh3d, With<crate::sky::SkyDome>>,
        Query<&nvf_play::fade::Fading>,
        Query<&nvf_assets::material_anim::RigMaterials>,
        Query<&crate::actor_materials::ActorMaterials>,
        Option<Res<crate::actor_materials::PlayerRigMaterials>>,
    ),
    mesh_users: Query<(Entity, &Mesh3d)>,
    material_users: Query<(Entity, &MeshMaterial3d<nvf_assets::NifMaterial>)>,
    parents: Query<&ChildOf>,
    labels: UserLabels,
) {
    let c = &mut *changed;
    c.frames += 1;
    if !c.frame_meshes.is_empty() {
        let sources = [
            ("faces", lips.iter().flat_map(|l| l.face_meshes()).collect::<Vec<_>>()),
            ("vertex morphs", models.iter().flat_map(|m| m.morphs.ids()).collect()),
            ("particles", particles.iter().flat_map(|p| p.mesh_ids()).collect()),
            ("effect particles", effect_particles.iter().flat_map(|p| p.mesh_ids()).collect()),
            ("sky dome", domes.iter().map(|m| m.0.id()).collect()),
        ];
        let ids = std::mem::take(&mut c.frame_meshes);
        let classified: Vec<(&'static str, AssetId<Mesh>)> = ids.iter().map(|id| (source_of(id, &sources), *id)).collect();
        if classified.iter().any(|(s, id)| *s == OTHER && !c.mesh_labels.contains_key(id)) {
            if c.mesh_labels.len() > 20_000 {
                c.mesh_labels.clear();
            }
            for (e, m) in &mesh_users {
                let id = m.0.id();
                if !c.mesh_labels.contains_key(&id) && classified.iter().any(|(s, i)| *s == OTHER && *i == id) {
                    c.mesh_labels.insert(id, user_label(e, &parents, &labels));
                }
            }
        }
        for (source, id) in classified {
            let detail = if source == OTHER { c.mesh_labels.get(&id).cloned().unwrap_or_else(|| "(no user)".into()) } else { String::new() };
            *c.meshes.entry((source, detail)).or_default() += 1;
        }
    }
    if !c.frame_materials.is_empty() {
        let sources = [
            ("fades", fading.iter().map(|f| f.copy().id()).collect::<Vec<_>>()),
            ("effect shaders", shaders.iter().flat_map(|s| s.active.values().flat_map(|a| a.materials()).collect::<Vec<_>>()).collect()),
            ("rig material animation", rigs.iter().flat_map(|r| r.slots.iter().filter(|s| s.own).map(|s| s.handle.id())).collect()),
            ("actor material animation", {
                // Each driven shape's own copy and the material it wears now (a faded
                // shape's posing writes that one), NPCs' and the player's rigs alike.
                let player = player_rigs.iter().flat_map(|p| p.0.values());
                let shapes = actors.iter().chain(player).flat_map(|a| a.shapes());
                shapes.flat_map(|(e, mine)| mine.into_iter().chain(material_users.get(e).ok().map(|(_, m)| m.0.id()))).collect()
            }),
            ("emittance", emittance.iter().flat_map(|e| e.copies()).collect()),
        ];
        let ids = std::mem::take(&mut c.frame_materials);
        let classified: Vec<(&'static str, AssetId<nvf_assets::NifMaterial>)> = ids.iter().map(|id| (source_of(id, &sources), *id)).collect();
        if classified.iter().any(|(s, id)| *s == OTHER && !c.material_labels.contains_key(id)) {
            if c.material_labels.len() > 20_000 {
                c.material_labels.clear();
            }
            for (e, m) in &material_users {
                let id = m.0.id();
                if !c.material_labels.contains_key(&id) && classified.iter().any(|(s, i)| *s == OTHER && *i == id) {
                    c.material_labels.insert(id, user_label(e, &parents, &labels));
                }
            }
        }
        for (source, id) in classified {
            let detail = if source == OTHER { c.material_labels.get(&id).cloned().unwrap_or_else(|| "(no user)".into()) } else { String::new() };
            *c.materials.entry((source, detail)).or_default() += 1;
        }
    }
}

/// `profile change sources:` after each `report` window (`classify_changes` says what
/// the sources are).
fn report_change_sources(w: Res<ProfileWindow>, mut changed: ResMut<ChangedAssets>) {
    if w.reports == changed.reported {
        return;
    }
    let c = &mut *changed;
    c.reported = w.reports;
    let frames = f64::from(c.frames.max(1));
    let items = |m: &HashMap<(&'static str, String), u32>| m.iter().map(|((s, d), n)| (*s, d.clone(), *n)).collect::<Vec<_>>();
    let types: Vec<String> = c.other_types.iter().map(|(t, n)| format!("{t} {:.2}", *n as f64 / frames)).collect();
    info!(
        "profile change sources: per frame: meshes changed: {}; game materials changed: {}; other material types changed: {}",
        sources_text(&items(&c.meshes), frames, 6),
        sources_text(&items(&c.materials), frames, 6),
        if types.is_empty() { "none".into() } else { types.join(", ") }
    );
    c.frames = 0;
    c.meshes.clear();
    c.materials.clear();
    c.other_types.clear();
}

#[derive(Resource, Default)]
struct ProfileWindow {
    every: f32,
    /// Windows reported so far (`report_change_sources` follows them).
    reports: u32,
    /// The process's processor time at the window's start (seconds).
    cpu_at: Option<f64>,
    since: f32,
    frames: u32,
    frame_secs: f32,
}

/// Test aid `NVF_PLAY_TEST_ACTOR_NO_SHADOWS=1`: every mesh under an actor's skeleton stops
/// casting shadows (still drawn), for measuring what the actors' shadows cost.
fn actors_cast_no_shadows(
    mut commands: Commands,
    meshes: Query<Entity, (With<Mesh3d>, Without<bevy::light::NotShadowCaster>)>,
    parents: Query<&ChildOf>,
    rigs: Query<(), With<crate::limbs::ActorRig>>,
    mut checked: Local<std::collections::HashSet<Entity>>,
    mut marked: Local<usize>,
) {
    let before = *marked;
    for e in &meshes {
        if !checked.insert(e) {
            continue;
        }
        if parents.iter_ancestors(e).any(|a| rigs.contains(a)) {
            commands.entity(e).insert(bevy::light::NotShadowCaster);
            *marked += 1;
        }
    }
    if *marked / 100 != before / 100 || (before == 0 && *marked > 0) {
        info!("test aid NVF_PLAY_TEST_ACTOR_NO_SHADOWS: {} actor meshes cast no shadows, {} rigs", *marked, rigs.iter().count());
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn report(
    time: Res<Time<Real>>,
    mut w: ResMut<ProfileWindow>,
    // Without the light in the air's solid cores, counted on their own (solid_cores.rs).
    meshes: Query<(&Mesh3d, Option<&MeshMaterial3d<nvf_assets::NifMaterial>>, &ViewVisibility), Without<crate::solid_cores::SolidCore>>,
    (moved, cores): (Query<(), (With<Mesh3d>, Changed<GlobalTransform>, Without<crate::solid_cores::SolidCore>)>, Query<(), With<crate::solid_cores::SolidCore>>),
    materials: Res<Assets<nvf_assets::NifMaterial>>,
    mut last: Local<Option<Instant>>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    mut pipelines_before: Local<u64>,
    (diagnostics, mut changes): (Res<bevy::diagnostic::DiagnosticsStore>, ResMut<AssetChanges>),
    (suns, visibles): (
        Query<(Entity, &bevy::camera::visibility::CascadesVisibleEntities), With<DirectionalLight>>,
        Query<(&InheritedVisibility, Has<Mesh3d>, Has<Children>)>,
    ),
    (transforms, changed_transforms, same_transforms): (
        Query<(), With<Transform>>,
        Query<(Entity, Has<Mesh3d>, Option<&Name>), Changed<Transform>>,
        Query<Ref<GlobalTransform>, Changed<Transform>>,
    ),
) {
    let pipelines = PIPELINES.load(std::sync::atomic::Ordering::Relaxed);
    let new_pipelines = pipelines.saturating_sub(*pipelines_before);
    *pipelines_before = pipelines;
    // A slow frame's own spans: those ended since the last report, whatever the thread.
    let now = Instant::now();
    let frame = SUMS.lock().unwrap_or_else(|e| e.into_inner()).frame.take().unwrap_or_default();
    if let Some(at) = last.replace(now) {
        let ms = now.duration_since(at).as_secs_f64() * 1000.0;
        if ms >= hitch_ms() {
            let line = format!(
                "{}; pipelines {pipelines} ({new_pipelines} new since the frame before, {} waiting)",
                hitch_line(ms, &frame, listed_hitch()),
                PIPELINES_WAITING.load(std::sync::atomic::Ordering::Relaxed)
            );
            if loading.as_deref().is_some_and(nvf_play::loading::Loading::unseen_frames) {
                // Not seen: kept apart from the hitches (`profile hitch (behind a loading screen):`).
                info!("{}", line.replacen("profile hitch:", "profile hitch (behind a loading screen):", 1));
            } else {
                info!("{line}");
            }
        }
    }
    let dt = time.delta_secs();
    w.since += dt;
    w.frames += 1;
    w.frame_secs += dt;
    if w.since < w.every {
        return;
    }
    let totals = SUMS.lock().unwrap_or_else(|e| e.into_inner()).totals.take().unwrap_or_default();
    let frames = w.frames.max(1) as f64;
    let cpu = process_cpu_secs();
    let cpu_ms = cpu.zip(w.cpu_at).map(|(now, at)| (now - at) * 1000.0 / frames);
    let text = line(w.since, w.frames, w.frame_secs, &totals, frames);
    info!("{}", match cpu_ms {
        Some(c) => text.replacen(" ms; ", &format!(" ms, cpu {c:.1} ms a frame; "), 1),
        None => text,
    });
    let (mut visible, mut ids, mut mats) = (0usize, std::collections::HashSet::new(), std::collections::HashSet::new());
    for (mesh, material, vis) in &meshes {
        visible += usize::from(vis.get());
        ids.insert(mesh.0.id());
        if let Some(m) = material {
            mats.insert(m.0.id());
        }
    }
    info!(
        "profile scene: {} mesh entities ({visible} visible, {} moved this frame), {} distinct meshes, {} distinct materials in use ({} material assets){}",
        meshes.iter().count(),
        moved.iter().count(),
        ids.len(),
        mats.len(),
        materials.len(),
        match cores.iter().count() {
            0 => String::new(),
            n => format!("; {n} solid cores besides"),
        }
    );
    // Shadow casters each cascade of each directional light drew this frame: whether a nearer,
    // smaller cascade really holds fewer casters than the far one.
    let shadows: Vec<String> = suns
        .iter()
        .flat_map(|(light, c)| c.entities.values().map(move |cascades| {
            let counts: Vec<String> = cascades.iter().map(|v| v.entities.len().to_string()).collect();
            format!("light {light}: {}", counts.join("/"))
        }))
        .collect();
    // Every entity with visibility is walked by Bevy's visibility systems each frame, meshes or not.
    let (mut with_vis, mut shown, mut bare) = (0usize, 0usize, 0usize);
    for (inherited, mesh, children) in &visibles {
        with_vis += 1;
        shown += usize::from(inherited.get());
        bare += usize::from(!mesh && !children);
    }
    info!("profile visibility: {with_vis} entities with visibility ({shown} not hidden), {bare} with neither a mesh nor children");
    // Transforms written this frame (each makes its tree dirty for propagation), how many
    // of them carry a mesh, the most common names, and how many ended where they were.
    let mut names: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let (mut changed, mut with_mesh) = (0usize, 0usize);
    for (_, mesh, name) in &changed_transforms {
        changed += 1;
        with_mesh += usize::from(mesh);
        let key = name.map(|n| n.as_str().split(|c: char| c.is_ascii_digit()).next().unwrap_or("").to_string()).unwrap_or_else(|| "(no name)".into());
        *names.entry(key).or_default() += 1;
    }
    let unmoved = same_transforms.iter().filter(|g| !g.is_changed()).count();
    let mut top: Vec<(String, usize)> = names.into_iter().collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.1));
    let top: Vec<String> = top.iter().take(8).map(|(n, c)| format!("{n} {c}")).collect();
    info!(
        "profile transforms: {changed} of {} written this frame ({with_mesh} with a mesh; {unmoved} not yet propagated), most: {}",
        transforms.iter().count(),
        top.join(", ")
    );
    info!("profile shadows: casters per cascade, nearest first: {}", shadows.join("; "));
    let per = |n: u64| n as f64 / frames;
    let o = std::mem::take(&mut *OUTFITS.lock().unwrap_or_else(|e| e.into_inner()));
    info!(
        "profile outfits: {} NPCs spawned ({} simulation equipment, {} record fallback); {} follow_inventory replacements ({:.2} ms)",
        o.equipment + o.record, o.equipment, o.record, o.replacements, o.replacement_ms
    );
    let c = std::mem::take(&mut *changes);
    info!(
        "profile changes: per frame: meshes {:.1} made {:.1} changed {:.1} dropped ({:.2} MB of vertices), images {:.1} made {:.1} changed {:.1} dropped ({:.2} MB of pixels), materials {:.1} made {:.1} changed {:.1} dropped",
        per(c.counts[0][0]),
        per(c.counts[0][1]),
        per(c.counts[0][2]),
        per(c.mesh_bytes) / 1e6,
        per(c.counts[1][0]),
        per(c.counts[1][1]),
        per(c.counts[1][2]),
        per(c.image_bytes) / 1e6,
        per(c.counts[2][0]),
        per(c.counts[2][1]),
        per(c.counts[2][2]),
    );
    // The render passes' GPU time (Bevy's render diagnostics, averaged over their last
    // samples), the costliest first: which pass grows when the frame waits on the GPU.
    let mut gpu: Vec<(String, f64)> = diagnostics
        .iter()
        .filter(|d| d.path().as_str().ends_with("/elapsed_gpu"))
        .filter_map(|d| Some((d.path().as_str().trim_start_matches("render/").trim_end_matches("/elapsed_gpu").to_string(), d.average()?)))
        .collect();
    gpu.sort_by(|a, b| b.1.total_cmp(&a.1));
    if !gpu.is_empty() {
        let listed: Vec<String> = gpu.iter().take(if std::env::var_os("NVF_PLAY_TEST_PROFILE_ENCODERS").is_some() { 80 } else { 16 }).map(|(k, ms)| format!("{k} {ms:.2}")).collect();
        info!("profile gpu: ms a frame: {}", listed.join(", "));
    }
    *w = ProfileWindow { every: w.every, cpu_at: cpu, reports: w.reports.wrapping_add(1), ..default() };
}

/// The counts at the start of a window (`report_counts`).
#[derive(Default)]
struct CountsWindow {
    since: f32,
    frames: u32,
    phys: fnv_phys::RefreshStats,
    nav: (u64, u64),
    apart: (u64, u64, u64),
    ai: [u64; AI_COUNTS],
}

/// `NVF_PLAY_TEST_PROFILE_COUNTS`: the `phys-refresh:` and `ai-counts:` lines, each the
/// differences of cumulative counts over the window. Reads the physics state only (no
/// change detection is set off).
fn report_counts(time: Res<Time<Real>>, phys: Option<Res<nvf_play::phys::PhysState>>, mut w: Local<CountsWindow>) {
    w.since += time.delta_secs();
    w.frames += 1;
    if w.since < interval().unwrap_or(COUNTS_SECONDS) {
        return;
    }
    let (secs, frames) = (w.since, w.frames);
    if let Some(p) = phys {
        let now = p.world.refresh_stats();
        // A new world starts its counts again.
        let before = if now.refreshes < w.phys.refreshes || now.marks.iter().zip(&w.phys.marks).any(|(a, b)| a < b) { fnv_phys::RefreshStats::default() } else { w.phys };
        info!("{}", phys_refresh_line(secs, frames, &now, &before, p.world.standalone_hit_volumes()));
        w.phys = now;
    }
    let nav = fnv_nav::path::probe::searches();
    let apart = fnv_ai::apart::probe::separations();
    let ai: [u64; AI_COUNTS] = std::array::from_fn(|i| AI[i].load(Relaxed));
    info!("{}", ai_counts_line(secs, frames, (nav.0 - w.nav.0, nav.1 - w.nav.1), (apart.0 - w.apart.0, apart.1 - w.apart.1, apart.2 - w.apart.2), &std::array::from_fn(|i| ai[i] - w.ai[i])));
    *w = CountsWindow { phys: w.phys, nav, apart, ai, ..default() };
}

/// `phys-refresh: secs=<s> frames=<n> refreshes=<n> by_consumer=player:<n>/npc:<n>/step:<n>/cast:<n>
/// hitvol_only=player:<n>/npc:<n>/step:<n>/cast:<n> dirty_hitvol=<n> dirty_bodies=<n>
/// dirty_transform=<n> dirty_other=<n> with_hitvol=<n> with_bodies=<n> with_transform=<n>
/// with_other=<n> step_absorbed=<n> hitvol_colliders=<n> colliders_mean=<x>
/// repair_new=<n> repair_sleep=<n> repair_struck=<n> hitvol_written=<n> hitvol_skipped=<n>
/// hitvol_standalone=<0|1>`, the counts of `now` less `before`; `hitvol_standalone` is the
/// world's setting (1 unless `nvf_play::phys::HITVOL_ATTACHED_VAR`), not a count.
fn phys_refresh_line(secs: f32, frames: u32, now: &fnv_phys::RefreshStats, before: &fnv_phys::RefreshStats, standalone: bool) -> String {
    let d = |a: u64, b: u64| a.saturating_sub(b);
    let by = |a: &[u64; 4], b: &[u64; 4]| format!("player:{}/npc:{}/step:{}/cast:{}", d(a[0], b[0]), d(a[1], b[1]), d(a[2], b[2]), d(a[3], b[3]));
    let refreshes = d(now.refreshes, before.refreshes);
    let colliders = d(now.colliders, before.colliders) as f64 / refreshes.max(1) as f64;
    format!(
        "phys-refresh: secs={secs:.1} frames={frames} refreshes={refreshes} by_consumer={} hitvol_only={} dirty_hitvol={} dirty_bodies={} dirty_transform={} dirty_other={} with_hitvol={} with_bodies={} with_transform={} with_other={} step_absorbed={} hitvol_colliders={} colliders_mean={colliders:.0} repair_new={} repair_sleep={} repair_struck={} hitvol_written={} hitvol_skipped={} hitvol_standalone={}",
        by(&now.by_consumer, &before.by_consumer),
        by(&now.hitvol_only, &before.hitvol_only),
        d(now.marks[0], before.marks[0]),
        d(now.marks[1], before.marks[1]),
        d(now.marks[2], before.marks[2]),
        d(now.marks[3], before.marks[3]),
        d(now.refreshes_with[0], before.refreshes_with[0]),
        d(now.refreshes_with[1], before.refreshes_with[1]),
        d(now.refreshes_with[2], before.refreshes_with[2]),
        d(now.refreshes_with[3], before.refreshes_with[3]),
        d(now.step_absorbed, before.step_absorbed),
        d(now.hitvol_colliders, before.hitvol_colliders),
        d(now.repair_new, before.repair_new),
        d(now.repair_sleep, before.repair_sleep),
        d(now.repair_struck, before.repair_struck),
        d(now.hitvol_written, before.hitvol_written),
        d(now.hitvol_skipped, before.hitvol_skipped),
        u8::from(standalone),
    )
}

/// `ai-counts: secs=<s> frames=<n> think=<n> path_searches=<n> path_hits=<n>
/// separation_passes=<n> separation_bodies=<n> separation_pairs=<n> classified=<n>
/// coming_scans=<n> path_points_tested=<n> level_changes=<n> nav_polls=<n>
/// switches_polled=<n> switches_changed=<n> lock_serial_changes=<n> locks_changed=<n>
/// obstacles_polled=<n> obstacles_changed=<n> spawns=<n> root_scans=<n>`.
fn ai_counts_line(secs: f32, frames: u32, nav: (u64, u64), apart: (u64, u64, u64), ai: &[u64; AI_COUNTS]) -> String {
    let c = |k: AiCount| ai[k as usize];
    format!(
        "ai-counts: secs={secs:.1} frames={frames} think={} path_searches={} path_hits={} separation_passes={} separation_bodies={} separation_pairs={} classified={} coming_scans={} path_points_tested={} level_changes={} nav_polls={} switches_polled={} switches_changed={} lock_serial_changes={} locks_changed={} obstacles_polled={} obstacles_changed={} spawns={} root_scans={}",
        c(AiCount::Think),
        nav.0,
        nav.1,
        apart.0,
        apart.1,
        apart.2,
        c(AiCount::Classified),
        c(AiCount::ComingScans),
        c(AiCount::PathPointsTested),
        c(AiCount::LevelChanges),
        c(AiCount::NavPolls),
        c(AiCount::SwitchesPolled),
        c(AiCount::SwitchesChanged),
        c(AiCount::LockSerialChanges),
        c(AiCount::LocksChanged),
        c(AiCount::ObstaclesPolled),
        c(AiCount::ObstaclesChanged),
        c(AiCount::Spawns),
        c(AiCount::RootScans),
    )
}

/// The line for a window.
fn line(secs: f32, frames: u32, frame_secs: f32, totals: &HashMap<String, (f64, u64)>, per: f64) -> String {
    let mut spans: Vec<(&String, &(f64, u64))> = totals.iter().collect();
    spans.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let listed: Vec<String> = spans.iter().take(if std::env::var_os("NVF_PLAY_TEST_PROFILE_ENCODERS").is_some() { 140 } else { LISTED }).map(|(k, (s, _))| format!("{k} {:.2}", s * 1000.0 / per)).collect();
    let mean = if frames > 0 { frame_secs * 1000.0 / frames as f32 } else { 0.0 };
    if listed.is_empty() {
        format!("profile: {secs:.1} s, {frames} frames, frame mean {mean:.1} ms; no spans seen (build with --features profile)")
    } else {
        format!("profile: {secs:.1} s, {frames} frames, frame mean {mean:.1} ms; per frame ms: {}", listed.join(", "))
    }
}

/// The line for one slow frame: `profile hitch: <ms> ms; spans ms: <span> <ms> (<n>), …`,
/// each span's time in that frame and how often it was entered.
fn hitch_line(ms: f64, frame: &HashMap<String, (f64, u64)>, listed: usize) -> String {
    let mut spans: Vec<(&String, &(f64, u64))> = frame.iter().collect();
    spans.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let listed: Vec<String> = spans.iter().take(listed).map(|(k, (s, n))| format!("{k} {:.1} ({n})", s * 1000.0)).collect();
    if listed.is_empty() {
        format!("profile hitch: {ms:.0} ms; no spans seen (build with --features profile)")
    } else {
        format!("profile hitch: {ms:.0} ms; spans ms: {}", listed.join(", "))
    }
}

/// The processor time the process has used so far, user and kernel, seconds.
#[cfg(windows)]
pub(crate) fn process_cpu_secs() -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME::default(); 4];
    // SAFETY: the pseudo handle of the current process needs no closing; the four out
    // pointers are to live FILETIMEs.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut t[0], &mut t[1], &mut t[2], &mut t[3]) };
    let secs = |f: &FILETIME| ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as f64 * 1e-7;
    (ok != 0).then(|| secs(&t[2]) + secs(&t[3]))
}

#[cfg(target_os = "android")]
pub(crate) fn process_cpu_secs() -> Option<f64> {
    cpu_clock_secs(libc::CLOCK_PROCESS_CPUTIME_ID)
}

#[cfg(not(any(windows, target_os = "android")))]
pub(crate) fn process_cpu_secs() -> Option<f64> {
    None
}

/// The processor time the calling thread has used so far, user and kernel, seconds (the
/// frame-time log's main-thread figure, graphics.rs).
#[cfg(windows)]
pub(crate) fn thread_cpu_secs() -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let mut t = [FILETIME::default(); 4];
    // SAFETY: the pseudo handle of the current thread needs no closing; the four out
    // pointers are to live FILETIMEs.
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut t[0], &mut t[1], &mut t[2], &mut t[3]) };
    let secs = |f: &FILETIME| ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as f64 * 1e-7;
    (ok != 0).then(|| secs(&t[2]) + secs(&t[3]))
}

#[cfg(target_os = "android")]
pub(crate) fn thread_cpu_secs() -> Option<f64> {
    cpu_clock_secs(libc::CLOCK_THREAD_CPUTIME_ID)
}

#[cfg(target_os = "android")]
fn cpu_clock_secs(clock: libc::clockid_t) -> Option<f64> {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: time is a live timespec, and both callers use a CPU clock ID.
    let status = unsafe { libc::clock_gettime(clock, &mut time) };
    (status == 0).then_some(time.tv_sec as f64 + time.tv_nsec as f64 / 1e9)
}

#[cfg(not(any(windows, target_os = "android")))]
pub(crate) fn thread_cpu_secs() -> Option<f64> {
    None
}

/// One thread of the process and the processor time it has used so far, user and kernel
/// ([`threads_cpu`]; the frame-time log's `cpu time by thread:` line, graphics.rs).
#[cfg_attr(not(any(windows, target_os = "linux", target_os = "android")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ThreadCpu {
    /// The OS's thread id (Windows' thread id, Linux's tid).
    pub id: u64,
    /// The thread's name as the OS holds it (Windows' thread description, Linux's `comm`,
    /// which keeps the first 15 bytes); empty when it has none.
    pub name: String,
    pub secs: f64,
    /// The process's first thread (Windows: the earliest created; Linux: tid = pid).
    pub main: bool,
}

/// The groups of the `cpu time by thread:` line, in its order; `true`: listed even when
/// the window gave it nothing, so lines of different runs line up.
const THREAD_GROUPS: [(&str, bool); 14] = [
    ("main", true),
    ("render", true),
    ("read pool", true),
    ("compute", true),
    ("async compute", true),
    ("io", true),
    ("pipelines", true),
    ("terrain bake", false),
    ("clouds", false),
    ("physics", false),
    ("scripts", false),
    ("audio", false),
    ("present", false),
    ("other", true),
];

/// Thread name prefixes and their group, the first match winning. Each prefix is at most 15
/// bytes, so Linux's cut names (`comm`, 15 bytes) match too. Where the names come from:
/// - `Render thread`: Bevy's pipelined rendering (vendor/bevy_render pipelined_rendering.rs);
/// - `NVF Read Pool (<i>)`: nvf-assets read_pool.rs;
/// - `Async Compute Task Pool (<i>)`, `Compute Task Pool (<i>)`, `IO Task Pool (<i>)`:
///   bevy_app's task_pool_plugin.rs (bevy_tasks names a pool's threads `<name> (<i>)`);
///   the async one is tried first, as `Compute` alone would also start it after a cut;
/// - `Pipeline Compile Pool`, `Pipeline List Pool`: vendor/bevy_render pipeline_cache.rs;
/// - `lodgen <i>` (generated terrain LOD, lodgen.rs), `sun heightfield <i>`
///   (sun_heightfield.rs): terrain bake;
/// - `nvf-cloud-bake` (cloud_archetypes.rs), `cloud ground` (cloud_shadows.rs),
///   `cloud-noise` (volumetric_clouds.rs): clouds;
/// - `nvf-phys-loader`, `nvf-phys-release` (nvf-play phys): physics; `nvf-scripts`
///   (nvf-play script.rs): scripts; `audio output` (nvf-play audio_out.rs): audio;
/// - `nvf-deferred-present` (deferred_present.rs), `nvf-frame-gen-present`
///   (fg_presenter.rs): present.
///
/// Anything else (the rayon pool, the OS's, drivers' and audio libraries' unnamed threads,
/// the small helpers) is `other`.
const THREAD_PREFIXES: [(&str, &str); 16] = [
    ("Render thread", "render"),
    ("NVF Read Pool", "read pool"),
    ("Async Compute", "async compute"),
    ("Compute Task", "compute"),
    ("IO Task Pool", "io"),
    ("Pipeline ", "pipelines"),
    ("lodgen ", "terrain bake"),
    ("sun heightfield", "terrain bake"),
    ("nvf-cloud-bake", "clouds"),
    ("cloud ground", "clouds"),
    ("cloud-noise", "clouds"),
    ("nvf-phys-", "physics"),
    ("nvf-scripts", "scripts"),
    ("audio output", "audio"),
    ("nvf-deferred-p", "present"),
    ("nvf-frame-gen-p", "present"),
];

/// The group of a thread named `name` ([`THREAD_PREFIXES`]); the process's first thread is
/// `main` whatever its name.
fn thread_group(name: &str, main: bool) -> &'static str {
    if main {
        return "main";
    }
    THREAD_PREFIXES.iter().find(|(prefix, _)| name.starts_with(*prefix)).map_or("other", |(_, group)| *group)
}

/// What the threads used between two samples, per group of [`THREAD_GROUPS`] (seconds), and
/// (threads in `after`, threads new since `before`, threads gone). A new thread counts all
/// its time (it started in the window); a gone thread's time since `before` is lost (its
/// times went with it). A thread id the OS gave again to a new thread shows as less time
/// than before: it counts as new.
fn thread_group_secs(before: &[ThreadCpu], after: &[ThreadCpu]) -> ([f64; THREAD_GROUPS.len()], (usize, usize, usize)) {
    let earlier: HashMap<u64, f64> = before.iter().map(|t| (t.id, t.secs)).collect();
    let mut secs = [0.0; THREAD_GROUPS.len()];
    let mut new = 0;
    for t in after {
        let used = match earlier.get(&t.id) {
            Some(&b) if b <= t.secs => t.secs - b,
            _ => {
                new += 1;
                t.secs
            }
        };
        let group = thread_group(&t.name, t.main);
        if let Some(i) = THREAD_GROUPS.iter().position(|(g, _)| *g == group) {
            secs[i] += used;
        }
    }
    let now: std::collections::HashSet<u64> = after.iter().map(|t| t.id).collect();
    let gone = before.iter().filter(|t| !now.contains(&t.id)).count();
    (secs, (after.len(), new, gone))
}

/// The `cpu time by thread:` line: each group's processor time between the two samples, ms
/// a frame over `frames`, then the thread count (and the threads that started and ended).
pub(crate) fn threads_line(before: &[ThreadCpu], after: &[ThreadCpu], frames: u32) -> String {
    let (secs, (threads, new, gone)) = thread_group_secs(before, after);
    let per = f64::from(frames.max(1));
    let groups: Vec<String> = THREAD_GROUPS
        .iter()
        .zip(secs)
        .filter(|((_, always), s)| *always || s * 1e3 / per >= 0.005)
        .map(|((g, _), s)| format!("{g} {:.2}", s * 1e3 / per))
        .collect();
    let changed = if new > 0 || gone > 0 { format!("; {new} new, {gone} gone") } else { String::new() };
    format!("cpu time by thread: {} ms a frame ({threads} threads{changed})", groups.join(", "))
}

/// The processor time each group used between two samples, whole seconds and tenths, for the
/// stall watch (stall_watch.rs): the main and render threads always, the others from 0.1 s.
pub(crate) fn threads_secs(before: &[ThreadCpu], after: &[ThreadCpu]) -> String {
    let (secs, _) = thread_group_secs(before, after);
    let groups: Vec<String> =
        THREAD_GROUPS.iter().zip(secs).filter(|((g, _), s)| matches!(*g, "main" | "render") || *s >= 0.05).map(|((g, _), s)| format!("{g} {s:.1}")).collect();
    groups.join(", ")
}

/// Every thread of the process with its name and processor time so far: a Toolhelp
/// snapshot of the threads, then each one opened for `GetThreadTimes` and
/// `GetThreadDescription` (which std's `thread::Builder::name` sets) and closed. A thread
/// that ended between the snapshot and its opening is left out. Costs a snapshot of the
/// machine's threads, so it is only called by the frame-time aid, once a window, and by the
/// stall watch while no frame comes (stall_watch.rs).
#[cfg(windows)]
pub(crate) fn threads_cpu() -> Option<Vec<ThreadCpu>> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetThreadDescription, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};

    /// `THREADENTRY32` of tlhelp32.h [documented: Microsoft Learn, "THREADENTRY32
    /// structure"]; the OS fills it, only the two ids are read.
    #[repr(C)]
    #[allow(dead_code)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        thread_id: u32,
        owner_process_id: u32,
        base_priority: i32,
        delta_priority: i32,
        flags: u32,
    }
    /// `TH32CS_SNAPTHREAD` [documented: Microsoft Learn, "CreateToolhelp32Snapshot"].
    const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
    // Toolhelp is kernel32's, which is linked anyway; windows-sys has it only under its
    // feature `Win32_System_Diagnostics_ToolHelp`, which this crate does not turn on, so
    // the three functions are declared here.
    #[link(name = "kernel32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> HANDLE;
        fn Thread32First(snapshot: HANDLE, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snapshot: HANDLE, entry: *mut ThreadEntry32) -> i32;
    }

    // SAFETY: no arguments; it cannot fail.
    let pid = unsafe { GetCurrentProcessId() };
    // SAFETY: a plain call; the handle it gives is closed below, on every path.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut entry = ThreadEntry32 { size: std::mem::size_of::<ThreadEntry32>() as u32, usage: 0, thread_id: 0, owner_process_id: 0, base_priority: 0, delta_priority: 0, flags: 0 };
    let mut ids = Vec::new();
    // SAFETY: `snapshot` is the live snapshot; `entry` is a live THREADENTRY32 whose size
    // field is set, as both calls ask.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.owner_process_id == pid {
            ids.push(entry.thread_id);
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot is open and not used after this.
    unsafe { CloseHandle(snapshot) };

    let secs = |f: &FILETIME| ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as f64 * 1e-7;
    let mut threads = Vec::with_capacity(ids.len());
    let mut first: Option<(u64, usize)> = None;
    for id in ids {
        // SAFETY: a plain call; a null handle (the thread ended) is skipped, any other is
        // closed below.
        let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id) };
        if handle.is_null() {
            continue;
        }
        let mut t = [FILETIME::default(); 4];
        // SAFETY: `handle` is open with the query right GetThreadTimes needs; the four out
        // pointers are to live FILETIMEs.
        let timed = unsafe { GetThreadTimes(handle, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) } != 0;
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: `handle` is open with the query right GetThreadDescription needs; `text`
        // is a live out pointer.
        let described = unsafe { GetThreadDescription(handle, &mut text) } >= 0;
        let mut name = String::new();
        if described && !text.is_null() {
            let mut len = 0;
            // SAFETY: on success the description is a nul-terminated UTF-16 string the OS
            // allocated: every unit up to the nul is readable, then the units are copied
            // out and the string freed with LocalFree, as the documentation asks, once.
            unsafe {
                while *text.add(len) != 0 {
                    len += 1;
                }
                name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
                LocalFree(text.cast());
            }
        }
        // SAFETY: the handle is open and not used after this.
        unsafe { CloseHandle(handle) };
        if timed {
            let created = (u64::from(t[0].dwHighDateTime) << 32) | u64::from(t[0].dwLowDateTime);
            if first.is_none_or(|(c, _)| created < c) {
                first = Some((created, threads.len()));
            }
            threads.push(ThreadCpu { id: u64::from(id), name, secs: secs(&t[2]) + secs(&t[3]), main: false });
        }
    }
    if let Some((_, i)) = first {
        threads[i].main = true;
    }
    Some(threads)
}

/// Every thread of the process with its name and processor time so far, from
/// `/proc/self/task/<tid>/stat` [documented: proc(5)]. A thread that ended between the
/// listing and its read is left out.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn threads_cpu() -> Option<Vec<ThreadCpu>> {
    let pid = u64::from(std::process::id());
    let mut threads = Vec::new();
    for entry in std::fs::read_dir("/proc/self/task").ok()?.flatten() {
        let Some(id) = entry.file_name().to_str().and_then(|s| s.parse::<u64>().ok()) else { continue };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        if let Some((name, secs)) = task_stat(&stat) {
            threads.push(ThreadCpu { id, name, secs, main: id == pid });
        }
    }
    Some(threads)
}

/// No reading of the threads here: no `cpu time by thread:` line.
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
pub(crate) fn threads_cpu() -> Option<Vec<ThreadCpu>> {
    None
}

/// A thread's name and processor seconds from its `/proc/<pid>/task/<tid>/stat`: the name
/// is `comm`, between the first `(` and the last `)` (it may hold spaces and brackets);
/// utime and stime are fields 14 and 15, in clock ticks of 100 a second on the x86-64 and
/// ARM kernels this runs on [documented: proc(5), time(7); perf_overlay/usage.rs's
/// `USER_HZ`].
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn task_stat(stat: &str) -> Option<(String, f64)> {
    const USER_HZ: f64 = 100.0;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat.get(open + 1..close)?.to_string();
    let after_comm: Vec<&str> = stat[close + 1..].split_whitespace().collect();
    // Field 3 (state) is the first here, so field 14 is index 11.
    let utime: u64 = after_comm.get(11)?.parse().ok()?;
    let stime: u64 = after_comm.get(12)?.parse().ok()?;
    Some((name, (utime + stime) as f64 / USER_HZ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solver_spans_are_left_out_of_the_profile_build_only() {
        assert_eq!(solver_span_directives(true, None), Some(SOLVER_SPAN_DIRECTIVES));
        assert_eq!(solver_span_directives(true, Some("0")), Some(SOLVER_SPAN_DIRECTIVES));
        assert_eq!(solver_span_directives(true, Some("1")), None);
        assert_eq!(solver_span_directives(false, None), None);
    }

    #[test]
    fn solver_span_filter_drops_rapier_spans_and_keeps_the_rest() {
        use bevy::log::tracing::{self, Level};
        use bevy::log::tracing_subscriber::{layer::SubscriberExt, EnvFilter, Registry};
        // As the LogPlugin builds it: its level (INFO), then the filter.
        let filter = format!("info,{}", log_filter_from(bevy::log::DEFAULT_FILTER.to_string(), true, None));
        let subscriber = Registry::default().with(EnvFilter::try_new(&filter).expect("the directives parse"));
        tracing::subscriber::with_default(subscriber, || {
            // rapier's `#[profiling::function]` spans: INFO, under the rapier3d target.
            assert!(tracing::span!(target: "rapier3d::dynamics::solver", Level::INFO, "solve").is_disabled());
            assert!(tracing::span!(target: "parry3d::query", Level::INFO, "cast").is_disabled());
            assert!(tracing::enabled!(target: "rapier3d::dynamics", Level::WARN));
            // The engine's own spans around the step stay.
            assert!(!tracing::span!(target: "nvf_play::player", Level::INFO, "phys::world_step").is_disabled());
        });
    }

    #[test]
    fn exits_add_up_under_their_key() {
        let mut map = None;
        add_exit(&mut map, "phys::world_step", 0.5);
        add_exit(&mut map, "phys::world_step", 0.25);
        add_exit(&mut map, "other", 1.0);
        let map = map.unwrap();
        assert_eq!(map["phys::world_step"], (0.75, 2));
        assert_eq!(map["other"], (1.0, 1));
    }

    #[test]
    fn particles_line_gives_per_frame_counts() {
        let mut c = ParticleCull::default();
        for _ in 0..21 {
            c.count(ParticleKind::Regular, true);
        }
        for _ in 0..123 {
            c.count(ParticleKind::Regular, false);
        }
        c.count(ParticleKind::Effect, false);
        assert_eq!(
            particles_line(10, c.published, c.culled),
            "profile particles: 10 frames; per frame: regular 2.10 published, 12.30 culled; effect 0.00 published, 0.10 culled"
        );
        assert!(particles_line(0, [0; 2], [0; 2]).starts_with("profile particles: 0 frames; per frame: regular 0.00 published"));
    }

    #[test]
    fn change_sources_sum_per_source_and_list_the_others() {
        let items = vec![
            ("faces", String::new(), 30),
            ("faces", String::new(), 10),
            (OTHER, "ref 00000001".to_string(), 5),
            (OTHER, "ref 00000002".to_string(), 15),
            (OTHER, "ref 00000002".to_string(), 5),
            (OTHER, "Flag".to_string(), 1),
        ];
        assert_eq!(sources_text(&items, 10.0, 2), "faces 4.00, other 2.60 (ref 00000002 2.00, ref 00000001 0.50, 1 more)");
        assert_eq!(sources_text(&[], 10.0, 2), "none");
    }

    #[test]
    fn actor_material_writes_count_under_their_writer_faded_or_the_player_s() {
        use crate::actor_materials::{ActorMaterials, PlayerRigMaterials};
        use bevy::ecs::system::RunSystemOnce;
        let h = |n: u128| Handle::<nvf_assets::NifMaterial>::Uuid(bevy::asset::uuid::Uuid::from_u128(n), Default::default());
        let mut world = World::new();
        // An NPC's driven shape with no copy of its own: drawn faded (actor alpha), posing
        // writes the see-through material it wears.
        let faded = world.spawn(MeshMaterial3d(h(1))).id();
        world.spawn(ActorMaterials::with_shape(faded));
        // The player's weapon in hand, driven by the first-person rig's clips.
        let weapon = world.spawn(MeshMaterial3d(h(2))).id();
        let mut player = PlayerRigMaterials::default();
        player.0.insert(Entity::PLACEHOLDER, ActorMaterials::with_shape(weapon));
        world.insert_resource(player);
        world.insert_resource(ChangedAssets { frame_materials: vec![h(1).id(), h(2).id(), h(3).id()], ..default() });
        world.run_system_once(classify_changes).unwrap();
        let c = world.resource::<ChangedAssets>();
        assert_eq!(c.materials.get(&("actor material animation", String::new())), Some(&2));
        assert_eq!(c.materials.get(&(OTHER, "(no user)".to_string())), Some(&1));
    }

    #[test]
    fn a_change_counts_under_the_first_source_holding_it() {
        let sources = [("fades", vec![1, 2]), ("rig material animation", vec![2, 3])];
        assert_eq!(source_of(&2, &sources), "fades");
        assert_eq!(source_of(&3, &sources), "rig material animation");
        assert_eq!(source_of(&9, &sources), OTHER);
    }

    #[test]
    fn material_types_are_named_by_their_own_part() {
        assert_eq!(type_label::<crate::water::WaterMaterial>(), "WaterMaterial");
        assert_eq!(type_label::<crate::grass::GrassMaterial>(), "GrassSway");
    }

    #[test]
    fn system_names_keep_their_module() {
        assert_eq!(short_name("nvforever::residents::drive"), "residents::drive");
        assert_eq!(short_name("drive"), "drive");
        assert_eq!(short_name("bevy_ecs::event::update<nvf_play::Foo>"), "event::update<…>");
    }

    #[test]
    fn finished_encoders_are_keyed_by_the_system_that_recorded_them() {
        let f = |name: Option<&str>, system: Option<&str>| NameField { name: name.map(Into::into), system: system.map(Into::into) };
        assert_eq!(span_key("system", f(Some("nvforever::residents::drive"), None)), "residents::drive");
        assert_eq!(span_key("finish_command_buffer", f(None, Some("bevy_pbr::ssao::ssao"))), "finish_command_buffer[ssao::ssao]");
        assert_eq!(span_key("queue_submit", f(None, None)), "queue_submit");
    }

    #[test]
    fn a_line_lists_the_costliest_first_per_frame() {
        let mut t = HashMap::new();
        t.insert("a".to_string(), (0.010, 10));
        t.insert("b".to_string(), (0.100, 10));
        let l = line(1.0, 10, 1.0, &t, 10.0);
        assert!(l.contains("per frame ms: b 10.00, a 1.00"), "{l}");
        assert!(line(1.0, 0, 0.0, &HashMap::new(), 1.0).contains("no spans seen"));
    }

    #[test]
    fn count_lines_are_key_value_pairs_after_their_prefix() {
        let mut now = fnv_phys::RefreshStats { refreshes: 7, colliders: 70, ..Default::default() };
        now.by_consumer = [4, 2, 0, 1];
        let l = phys_refresh_line(5.0, 300, &now, &fnv_phys::RefreshStats::default(), true);
        assert!(l.starts_with("phys-refresh: secs=5.0 frames=300 refreshes=7 by_consumer=player:4/npc:2/step:0/cast:1 "), "{l}");
        assert!(l.contains(" colliders_mean=10 "), "{l}");
        assert!(l.ends_with(" hitvol_written=0 hitvol_skipped=0 hitvol_standalone=1"), "{l}");
        let a = ai_counts_line(5.0, 300, (3, 2), (1, 4, 6), &[0; AI_COUNTS]);
        assert!(a.starts_with("ai-counts: secs=5.0 frames=300 think=0 path_searches=3 path_hits=2 separation_passes=1 separation_bodies=4 separation_pairs=6 "), "{a}");
        for l in [&l, &a] {
            assert!(l.split_once(": ").unwrap().1.split(' ').all(|kv| kv.split_once('=').is_some_and(|(k, v)| !k.is_empty() && !v.is_empty())), "{l}");
        }
    }

    #[test]
    fn a_hitch_lists_its_own_spans_costliest_first() {
        let mut t = HashMap::new();
        t.insert("a".to_string(), (0.010, 1));
        t.insert("b".to_string(), (0.500, 3));
        let l = hitch_line(612.4, &t, LISTED_HITCH);
        assert!(l.starts_with("profile hitch: 612 ms; spans ms: b 500.0 (3), a 10.0 (1)"), "{l}");
        assert!(hitch_line(150.0, &HashMap::new(), LISTED_HITCH).contains("no spans seen"));
    }

    fn thread(id: u64, name: &str, secs: f64) -> ThreadCpu {
        ThreadCpu { id, name: name.to_string(), secs, main: false }
    }

    #[test]
    fn threads_group_by_name_whole_or_cut_to_linux_15_bytes() {
        assert_eq!(thread_group("Render thread", false), "render");
        assert_eq!(thread_group("NVF Read Pool (3)", false), "read pool");
        assert_eq!(thread_group("NVF Read Pool (", false), "read pool");
        assert_eq!(thread_group("Compute Task Pool (0)", false), "compute");
        assert_eq!(thread_group("Compute Task Po", false), "compute");
        assert_eq!(thread_group("Async Compute Task Pool (1)", false), "async compute");
        assert_eq!(thread_group("Async Compute T", false), "async compute");
        assert_eq!(thread_group("IO Task Pool (0)", false), "io");
        assert_eq!(thread_group("Pipeline Compile Pool (2)", false), "pipelines");
        assert_eq!(thread_group("Pipeline List Pool (0)", false), "pipelines");
        assert_eq!(thread_group("lodgen 1", false), "terrain bake");
        assert_eq!(thread_group("sun heightfield 0", false), "terrain bake");
        assert_eq!(thread_group("audio output", false), "audio");
        assert_eq!(thread_group("nvf-rayon-3", false), "other");
        assert_eq!(thread_group("", false), "other");
        assert_eq!(thread_group("", true), "main");
        assert_eq!(thread_group("Render thread", true), "main");
        for (prefix, group) in THREAD_PREFIXES {
            assert!(prefix.len() <= 15, "{prefix}");
            assert!(THREAD_GROUPS.iter().any(|(g, _)| *g == group), "{group}");
        }
    }

    #[test]
    fn thread_line_gives_each_groups_time_between_samples_per_frame() {
        let mut main = thread(1, "", 10.0);
        main.main = true;
        let before = vec![main.clone(), thread(2, "Render thread", 5.0), thread(3, "Compute Task Pool (0)", 1.0), thread(4, "Compute Task Pool (1)", 2.0), thread(9, "cloud-noise", 3.0)];
        main.secs = 10.5;
        let after = vec![main, thread(2, "Render thread", 5.31), thread(3, "Compute Task Pool (0)", 1.1), thread(4, "Compute Task Pool (1)", 2.09), thread(5, "lodgen 0", 0.02)];
        assert_eq!(
            threads_line(&before, &after, 100),
            "cpu time by thread: main 5.00, render 3.10, read pool 0.00, compute 1.90, async compute 0.00, io 0.00, pipelines 0.00, terrain bake 0.20, other 0.00 ms a frame (5 threads; 1 new, 1 gone)"
        );
        assert_eq!(
            threads_line(&before, &before, 0),
            "cpu time by thread: main 0.00, render 0.00, read pool 0.00, compute 0.00, async compute 0.00, io 0.00, pipelines 0.00, other 0.00 ms a frame (5 threads)"
        );
    }

    #[test]
    fn a_thread_id_given_again_counts_as_new() {
        let before = vec![thread(7, "IO Task Pool (0)", 4.0)];
        let after = vec![thread(7, "nvf-scripts", 0.5)];
        let (secs, counts) = thread_group_secs(&before, &after);
        let at = |g: &str| secs[THREAD_GROUPS.iter().position(|(n, _)| *n == g).unwrap()];
        assert_eq!((at("scripts"), at("io")), (0.5, 0.0));
        assert_eq!(counts, (1, 1, 0));
        assert_eq!(thread_group_secs(&[], &[]).1, (0, 0, 0));
    }

    #[test]
    fn task_stat_reads_comm_and_cpu_seconds() {
        let stat = "4242 (Compute Task Po) S 1 4242 4242 0 -1 4194368 1 0 0 0 250 75 0 0 20 0 30 0 100 0 0";
        assert_eq!(task_stat(stat), Some(("Compute Task Po".to_string(), 3.25)));
        let odd = "7 (a) b (c)) R 1 1 1 0 -1 0 0 0 0 0 10 0 0 0 20 0 1 0 1 0 0";
        assert_eq!(task_stat(odd), Some(("a) b (c)".to_string(), 0.1)));
        assert_eq!(task_stat("7 (short) R 1"), None);
        assert_eq!(task_stat(""), None);
    }
}
