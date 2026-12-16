//! Standalone `F9` Performance Probe (`deep_probe`) for NVForever.
//!
//! Completely independent of the `O` shader overlay (`shader_overlay`), with its own full-width
//! floating window (`F9` toggle, `Esc` close) and compact corner `LiveHud` (`Shift+F9` toggle).
//!
//! Zero overhead when idle: nothing records histograms, engine spans, per-script timings,
//! GPU timestamps, scene census, or `frames.csv` until the user starts a timed capture
//! (`5s` / `10s` / `20s`), Live Mode, or an automated Effect Impact Sweep.

pub mod stats;
pub mod sweep;
pub mod ui;
pub mod writer;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use nvf_play::bindings::{KeyboardCapture, OverlayCapture};
use nvf_play::loading::Loading;
use nvf_play::phys::PhysState;
use nvf_play::{Location, PlayWorld, RefVisual};

use crate::gi::{GiStatus, GiTuning};
use crate::graphics::{Graphics, MsaaSetting};
use crate::grass::GrassConfig;
use crate::grass_gpu::{GrassGpuState, GRASS_PLANT_STRIDE, MAX_GRASS_CELLS, MAX_VISIBLE_PLANTS};
use crate::light_shadows::LightShadows;
use crate::limbs::ActorRig;
use crate::memory_budget::MemoryBudget;
use crate::perf_overlay::{DeepProbeProfilerDemand, ProfilerSnapshot};
use crate::shader_overlay::ShaderOverlayState;
use crate::stress_sample::LoadedCounts;
use crate::upscaler::{DrawnUpscale, UpscaleDrawn, UpscalerStatus};

use stats::{
    diagnose_bottleneck, format_full_report, stage_rows_from_totals, DrawMeshRow, DrawModRow,
    ForeverTelemetry, FrameHistogram, GpuPassRow, ProbeSummary, RecordTypeRow, SampleAcc,
    SceneCensus, ScriptModRow, ScriptRow, SpikeRow, SweepSummary,
};
use sweep::{SweepRunner, SweepWorld};
use writer::{FrameRec, FLAG_LOADING, FLAG_SPIKE};

/// Minimum spike threshold in ms (also triggers at `> 2.5x` rolling mean).
pub const DEFAULT_SPIKE_MS: f64 = 25.0;
/// Maximum spike frames retained in memory for the Spikes tab & report.
pub const MAX_SPIKES: usize = 64;
/// Rolling 1-second snapshots kept for Live Mode `1s` / `10s` windows.
const ROLLING_SNAPS: usize = 11;
/// Seconds between Live Mode report autosaves on the background writer thread.
const LIVE_AUTOSAVE_SECS: f64 = 10.0;

/// Mirrors whether the standalone `F9` Performance Probe window currently holds focus so
/// `shader_overlay` and `deep_probe` cooperate on [`OverlayCapture`] without overwriting each other.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeepProbeOpen(pub bool);

/// Active tab inside the standalone `F9` Performance Probe window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProbeTab {
    Live,
    #[default]
    Overview,
    Subsystems,
    StagesGpu,
    ScriptsMods,
    Pipelines,
    SceneCensus,
    Forever,
    Spikes,
    Sweep,
    FullReport,
}

impl ProbeTab {
    pub const ALL: &'static [Self] = &[
        Self::Live,
        Self::Overview,
        Self::Subsystems,
        Self::StagesGpu,
        Self::ScriptsMods,
        Self::Pipelines,
        Self::SceneCensus,
        Self::Forever,
        Self::Spikes,
        Self::Sweep,
        Self::FullReport,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Overview => "Overview",
            Self::Subsystems => "Subsystems",
            Self::StagesGpu => "Stages & GPU",
            Self::ScriptsMods => "Scripts & Mods",
            Self::Pipelines => "Pipelines",
            Self::SceneCensus => "Scene Census",
            Self::Forever => "Forever",
            Self::Spikes => "Spikes",
            Self::Sweep => "Sweep",
            Self::FullReport => "Full Report",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "overview" => Some(Self::Overview),
            "subsystems" | "dlls" => Some(Self::Subsystems),
            "stages" | "gpu" | "stagesgpu" | "stages_gpu" => Some(Self::StagesGpu),
            "scripts" | "mods" | "scriptsmods" | "scripts_mods" => Some(Self::ScriptsMods),
            "pipelines" | "shaders" => Some(Self::Pipelines),
            "census" | "scene" | "scenecensus" | "scene_census" => Some(Self::SceneCensus),
            "forever" | "telemetry" => Some(Self::Forever),
            "spikes" => Some(Self::Spikes),
            "sweep" => Some(Self::Sweep),
            "report" | "full" | "fullreport" | "full_report" => Some(Self::FullReport),
            _ => None,
        }
    }
}

/// Rolling window selector for Live Mode (`1s`, `10s`, or entire `Session`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveWindow {
    Sec1,
    #[default]
    Sec10,
    Session,
}

impl LiveWindow {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sec1 => "1 s",
            Self::Sec10 => "10 s",
            Self::Session => "Session",
        }
    }
}

/// Rolling 1-second bucket used by Live Mode for `1s` / `10s` windows.
#[derive(Clone, Debug, Default)]
struct SecBucket {
    frames: u64,
    frame_ms_sum: f64,
    frame_ms_max: f64,
    frame_times: Vec<f32>,
    main_sum: f64,
    main_n: u64,
    render_sum: f64,
    render_n: u64,
    wait_sum: f64,
    wait_n: u64,
    gpu_sum: f64,
    gpu_n: u64,
    script_sum: f64,
    spikes: u64,
    spans: HashMap<String, (f64, u64)>,
    gpu_passes: HashMap<String, (f64, u32)>,
    script_mods: HashMap<String, f64>,
}

/// Aggregated Live Mode view surfaced to the `Live` tab and compact corner `LiveHud`.
#[derive(Clone, Debug, Default)]
pub struct LiveView {
    pub active: bool,
    pub elapsed_sec: f64,
    pub window_label: String,
    pub frames: u64,
    pub avg_ms: f64,
    pub fps: f64,
    pub p50_ms: f64,
    pub low_1pct_ms: f64,
    pub max_ms: f64,
    pub main_ms: f64,
    pub render_ms: f64,
    pub wait_ms: f64,
    pub gpu_ms: f64,
    pub script_ms: f64,
    pub spikes: u64,
    pub bottleneck: String,
    pub top_stages: Vec<(String, f64)>,
    pub top_passes: Vec<(String, f64)>,
    pub top_script_mods: Vec<(String, f64)>,
    pub recent_spikes: Vec<SpikeRow>,
    pub folder_path: String,
}

#[derive(Clone, Debug, Default)]
struct ScriptAccum {
    form_id: u32,
    mod_name: String,
    label: String,
    self_ns: u64,
    incl_ns: u64,
    calls: u64,
    max_call_ns: u64,
}

/// Active capture accumulator (used by both Timed Capture and Live Mode).
#[derive(Default)]
struct CaptureSession {
    active: bool,
    live: bool,
    duration_target_sec: f64,
    reopen_menu_on_finish: bool,
    started_at: Option<Instant>,
    cpu_start_secs: Option<f64>,
    last_autosave: Option<Instant>,
    live_folder: Option<PathBuf>,
    frame_index: u32,
    frames: u64,
    hist: FrameHistogram,
    main_sum: f64,
    main_n: u64,
    render_sum: f64,
    render_n: u64,
    wait_sum: f64,
    wait_n: u64,
    gpu_sum: f64,
    gpu_n: u64,
    script_sum: f64,
    probe_sum: f64,
    last_profiler_seq: u64,
    last_pipelines_ready: u64,
    span_totals: HashMap<String, (f64, u64)>,
    span_peaks: HashMap<String, SampleAcc>,
    gpu_passes: HashMap<String, SampleAcc>,
    scripts: HashMap<u32, ScriptAccum>,
    spike_count: u64,
    spikes: VecDeque<SpikeRow>,
    census_done: bool,
    census: SceneCensus,
    forever: ForeverTelemetry,
    /// Rolling 1-second buckets for Live Mode `1s` / `10s` views.
    sec_started: Option<Instant>,
    cur_bucket: SecBucket,
    buckets: VecDeque<SecBucket>,
}

/// Requests queued by UI buttons, hotkeys, or `NVF_DEEP_PROBE` env var.
#[derive(Clone, Debug)]
pub enum ProbeAction {
    StartTimed(u32),
    StartLive,
    SetLiveWindow(LiveWindow),
    StopCapture,
    StartSweep,
    StopSweep,
    CopyFullReport,
    CopySweepReport,
}

/// Main resource for the standalone `F9` Performance Probe window.
#[derive(Resource)]
pub struct DeepProbeState {
    pub open: bool,
    pub closed_this_frame: bool,
    pub active_tab: ProbeTab,
    pub duration_secs: u32,
    pub auto_close_menu: bool,
    pub live_window: LiveWindow,
    pub live_hud_enabled: bool,
    pub sweep_sort_by_gpu: bool,
    pub status_line: String,
    pub copied_notice: Option<(String, Instant)>,
    pub summary: ProbeSummary,
    pub live_view: LiveView,
    pub sweep_summary: SweepSummary,
    pub latest_forever: ForeverTelemetry,
    pub pending_actions: Vec<ProbeAction>,
    capture: CaptureSession,
    sweep: SweepRunner,
    env_driver: EnvDriver,
    /// Bumped whenever UI content/tabs change so `ui.rs` only rebuilds on changes.
    pub ui_rev: u64,
    last_ui_refresh: Option<Instant>,
}

impl Default for DeepProbeState {
    fn default() -> Self {
        Self {
            open: false,
            closed_this_frame: false,
            active_tab: ProbeTab::Overview,
            duration_secs: 10,
            auto_close_menu: true,
            live_window: LiveWindow::Sec10,
            live_hud_enabled: true,
            sweep_sort_by_gpu: false,
            status_line: "Idle - F9 toggle window | Shift+F9 toggle Live Mode | Esc close".into(),
            copied_notice: None,
            summary: ProbeSummary::default(),
            live_view: LiveView::default(),
            sweep_summary: SweepSummary::default(),
            latest_forever: ForeverTelemetry::default(),
            pending_actions: Vec::new(),
            capture: CaptureSession::default(),
            sweep: SweepRunner::default(),
            env_driver: EnvDriver::from_env(),
            ui_rev: 1,
            last_ui_refresh: None,
        }
    }
}

impl DeepProbeState {
    pub fn is_capturing(&self) -> bool {
        self.capture.active
    }

    pub fn is_live(&self) -> bool {
        self.capture.active && self.capture.live
    }

    pub fn is_sweeping(&self) -> bool {
        self.sweep.active
    }

    #[cfg(test)]
    pub(super) fn start_live_for_test(&mut self) {
        self.capture.active = true;
        self.capture.live = true;
    }

    pub fn progress_label(&self) -> String {
        if self.sweep.active {
            return self.sweep.progress_text();
        }
        if self.capture.active {
            let elapsed = self.capture.started_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
            if self.capture.live {
                return format!("LIVE {:.0}s | {} frames | Shift+F9 stop", elapsed, self.capture.frames);
            }
            let left = (self.capture.duration_target_sec - elapsed).max(0.0);
            return format!(
                "Capturing {:.1}s / {:.0}s ({:.1}s left | {} frames)",
                elapsed, self.capture.duration_target_sec, left, self.capture.frames
            );
        }
        self.status_line.clone()
    }
}

/// Optional env-var driver (`NVF_DEEP_PROBE`) for automated verification without user input.
/// Examples:
///   `NVF_DEEP_PROBE=open` (opens `F9` window after settle)
///   `NVF_DEEP_PROBE=timed:3` (runs a 3s timed capture, reopens window with report)
///   `NVF_DEEP_PROBE=live` (starts Live Mode with corner `LiveHud`)
///   `NVF_DEEP_PROBE=sweep` (runs Effect Impact Sweep, opens `Sweep` tab on finish)
/// Optional `NVF_DEEP_PROBE_TAB=<tab>` selects the tab to display once open.
#[derive(Default)]
struct EnvDriver {
    mode: Option<String>,
    tab: Option<ProbeTab>,
    delay_secs: f32,
    elapsed: f32,
    triggered: bool,
}

impl EnvDriver {
    fn from_env() -> Self {
        let mode = std::env::var("NVF_DEEP_PROBE").ok().filter(|s| !s.trim().is_empty());
        let tab = std::env::var("NVF_DEEP_PROBE_TAB").ok().and_then(|s| ProbeTab::from_name(&s));
        let delay_secs = std::env::var("NVF_DEEP_PROBE_DELAY")
            .ok()
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(5.0);
        Self { mode, tab, delay_secs, elapsed: 0.0, triggered: false }
    }
}

/// Standalone plugin for the `F9` Performance Probe window and `Shift+F9` Live HUD.
pub struct DeepProbePlugin;

impl Plugin for DeepProbePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DeepProbeState>()
            .init_resource::<DeepProbeOpen>()
            .add_systems(PreUpdate, handle_hotkeys)
            .add_systems(
                Update,
                (
                    drive_env_automation,
                    process_actions_and_tick,
                    ui::update_probe_ui,
                    sync_overlay_capture_after_ui,
                    flush_on_exit,
                )
                    .chain(),
            );
    }
}

/// Handles `F9` (toggle standalone Performance Probe window), `Shift+F9` (toggle Live Mode +
/// corner HUD), and `Esc` (close Performance Probe window). Clears `KeyCode::F9` before
/// `nvf_play::save::requests` runs so `F9` never triggers QuickLoad accidentally.
fn handle_hotkeys(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    kb_capture: Option<Res<KeyboardCapture>>,
    shader_open: Option<Res<ShaderOverlayState>>,
    mut state: ResMut<DeepProbeState>,
    mut probe_open: ResMut<DeepProbeOpen>,
    mut capture: Option<ResMut<OverlayCapture>>,
) {
    state.closed_this_frame = false;
    if kb_capture.as_deref().is_some_and(|k| k.0)
        || shader_open
            .as_deref()
            .is_some_and(|s| s.open && (s.search_focused || s.export_name_focused))
    {
        return;
    }
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let sup = keys.pressed(KeyCode::SuperLeft) || keys.pressed(KeyCode::SuperRight);

    if !ctrl && !alt && !sup && keys.just_pressed(KeyCode::F9) {
        // Consume F9 so `nvf_play::save::requests` does not trigger QuickLoad.
        keys.clear_just_pressed(KeyCode::F9);
        if shift {
            if state.is_live() {
                state.pending_actions.push(ProbeAction::StopCapture);
            } else {
                state.pending_actions.push(ProbeAction::StartLive);
            }
        } else {
            state.open = !state.open;
            if !state.open {
                state.closed_this_frame = true;
            }
            state.ui_rev = state.ui_rev.wrapping_add(1);
        }
    } else if state.open && keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        state.open = false;
        state.closed_this_frame = true;
        state.ui_rev = state.ui_rev.wrapping_add(1);
    }

    let want_probe_hold = state.open || state.closed_this_frame;
    probe_open.set_if_neq(DeepProbeOpen(want_probe_hold));
    if let Some(ref mut cap) = capture {
        let shader_holds = shader_open
            .as_deref()
            .is_some_and(|s| s.open || s.closed_this_frame);
        cap.set_if_neq(OverlayCapture(want_probe_hold || shader_holds));
    }
}

/// Keeps `DeepProbeOpen` and `OverlayCapture` synchronized on the exact same frame when the
/// user clicks the `X` close button or an auto-close capture finishes inside `Update`.
fn sync_overlay_capture_after_ui(
    state: Res<DeepProbeState>,
    shader_open: Option<Res<ShaderOverlayState>>,
    mut probe_open: ResMut<DeepProbeOpen>,
    mut capture: Option<ResMut<OverlayCapture>>,
) {
    let want_probe_hold = state.open || state.closed_this_frame;
    probe_open.set_if_neq(DeepProbeOpen(want_probe_hold));
    if let Some(ref mut cap) = capture {
        let shader_holds = shader_open
            .as_deref()
            .is_some_and(|s| s.open || s.closed_this_frame);
        cap.set_if_neq(OverlayCapture(want_probe_hold || shader_holds));
    }
}

fn drive_env_automation(time: Res<Time<Real>>, loading: Option<Res<Loading>>, mut state: ResMut<DeepProbeState>) {
    if state.env_driver.triggered || state.env_driver.mode.is_none() {
        return;
    }
    if loading.as_deref().is_some_and(|l| l.active()) {
        return;
    }
    state.env_driver.elapsed += time.delta_secs();
    if state.env_driver.elapsed < state.env_driver.delay_secs {
        return;
    }
    state.env_driver.triggered = true;
    let mode = state.env_driver.mode.clone().unwrap_or_default().to_ascii_lowercase();
    if let Some(tab) = state.env_driver.tab {
        state.active_tab = tab;
    }
    if mode == "open" {
        state.open = true;
        state.ui_rev = state.ui_rev.wrapping_add(1);
    } else if mode == "live" {
        state.open = false;
        state.live_hud_enabled = true;
        state.pending_actions.push(ProbeAction::StartLive);
    } else if mode == "sweep" {
        state.auto_close_menu = false;
        state.open = true;
        state.pending_actions.push(ProbeAction::StartSweep);
    } else if let Some(rest) = mode.strip_prefix("timed:") {
        let secs = rest.parse::<u32>().unwrap_or(5).clamp(2, 60);
        state.duration_secs = secs;
        state.auto_close_menu = true;
        state.open = true;
        state.pending_actions.push(ProbeAction::StartTimed(secs));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn process_actions_and_tick(
    time: Res<Time<Real>>,
    mut state: ResMut<DeepProbeState>,
    mut probe_demand: Option<ResMut<DeepProbeProfilerDemand>>,
    profiler: Option<Res<ProfilerSnapshot>>,
    loading: Option<Res<Loading>>,
    mut sweep_res: (
        Option<ResMut<Graphics>>,
        Option<ResMut<ShaderOverlayState>>,
        Option<ResMut<LightShadows>>,
        Option<ResMut<GrassConfig>>,
    ),
    telemetry_res: (
        Option<Res<MemoryBudget>>,
        Option<Res<GrassGpuState>>,
        Option<Res<GiStatus>>,
        Option<Res<GiTuning>>,
        Option<Res<UpscalerStatus>>,
        Option<Res<UpscaleDrawn>>,
        Option<Res<MsaaSetting>>,
        Option<Res<PhysState>>,
        Option<Res<nvf_play::phys_rate::PhysRate>>,
        Option<Res<PlayWorld>>,
        Option<Res<Location>>,
        Option<Res<crate::frame_gen::GeneratedFrames>>,
        Option<Res<Assets<Mesh>>>,
        Option<Res<Assets<Image>>>,
        Query<&Window, With<PrimaryWindow>>,
        Query<&GlobalTransform, crate::fly::WorldCamera>,
    ),
    census_q: (
        LoadedCounts,
        Query<(&RefVisual, Option<&Children>, Option<&Name>)>,
        Query<MeshCensusItem, With<Mesh3d>>,
        Query<&ChildOf>,
        Query<&PointLight>,
        Query<&SpotLight>,
        Query<&DirectionalLight>,
        Query<&GlobalTransform, With<ActorRig>>,
        Query<AncestorCensusItem>,
    ),
    outer_gpu: Option<Res<crate::outer_world_gpu::OuterWorldGpuState>>,
    tex_streaming: Option<Res<crate::texture_streaming::Streaming>>,
) {
    let tick_start = Instant::now();

    // 1. Drain pending actions from buttons, hotkeys, or env automation.
    let actions: Vec<ProbeAction> = std::mem::take(&mut state.pending_actions);
    for action in actions {
        match action {
            ProbeAction::StartTimed(secs) => {
                if state.sweep.active {
                    let mut sw = SweepWorld {
                        graphics: sweep_res.0.as_deref_mut(),
                        overlay: sweep_res.1.as_deref_mut(),
                        light_shadows: sweep_res.2.as_deref_mut(),
                        grass_config: sweep_res.3.as_deref_mut(),
                    };
                    state.sweep.cancel(&mut sw);
                }
                let auto_close = state.auto_close_menu;
                start_capture(&mut state, false, secs as f64, auto_close);
                if auto_close {
                    state.open = false;
                }
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeAction::StartLive => {
                if state.sweep.active {
                    let mut sw = SweepWorld {
                        graphics: sweep_res.0.as_deref_mut(),
                        overlay: sweep_res.1.as_deref_mut(),
                        light_shadows: sweep_res.2.as_deref_mut(),
                        grass_config: sweep_res.3.as_deref_mut(),
                    };
                    state.sweep.cancel(&mut sw);
                }
                start_capture(&mut state, true, 0.0, false);
                state.active_tab = ProbeTab::Live;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeAction::SetLiveWindow(w) => {
                state.live_window = w;
                state.live_view = build_live_view(&state.capture, w);
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeAction::StopCapture => {
                if state.capture.active {
                    let loc = describe_location(telemetry_res.9.as_deref(), telemetry_res.10.as_deref());
                    let rt = describe_runtime(sweep_res.0.as_deref(), telemetry_res.4.as_deref(), telemetry_res.6.as_deref());
                    finish_capture(&mut state, &loc, &rt, true);
                    state.ui_rev = state.ui_rev.wrapping_add(1);
                }
            }
            ProbeAction::StartSweep => {
                if state.capture.active {
                    let loc = describe_location(telemetry_res.9.as_deref(), telemetry_res.10.as_deref());
                    let rt = describe_runtime(sweep_res.0.as_deref(), telemetry_res.4.as_deref(), telemetry_res.6.as_deref());
                    finish_capture(&mut state, &loc, &rt, true);
                }
                let reopen = state.auto_close_menu;
                let res = {
                    let mut sw = SweepWorld {
                        graphics: sweep_res.0.as_deref_mut(),
                        overlay: sweep_res.1.as_deref_mut(),
                        light_shadows: sweep_res.2.as_deref_mut(),
                        grass_config: sweep_res.3.as_deref_mut(),
                    };
                    state.sweep.start(&mut sw, reopen)
                };
                match res {
                    Ok(n) => {
                        state.status_line = format!("Effect Sweep started across {n} active live effects (keep camera still)");
                        info!("deep probe: {}", state.status_line);
                        if state.auto_close_menu {
                            state.open = false;
                        }
                    }
                    Err(msg) => {
                        state.status_line = msg;
                    }
                }
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeAction::StopSweep => {
                if state.sweep.active {
                    let mut sw = SweepWorld {
                        graphics: sweep_res.0.as_deref_mut(),
                        overlay: sweep_res.1.as_deref_mut(),
                        light_shadows: sweep_res.2.as_deref_mut(),
                        grass_config: sweep_res.3.as_deref_mut(),
                    };
                    state.sweep.cancel(&mut sw);
                    state.status_line = "Effect Sweep canceled - all effects restored cleanly.".into();
                    state.ui_rev = state.ui_rev.wrapping_add(1);
                }
            }
            ProbeAction::CopyFullReport => {
                if !state.summary.report_text.is_empty() {
                    let ok = writer::copy_to_clipboard(&state.summary.report_text);
                    let msg = if ok { "Copied full report to clipboard!" } else { "Clipboard copy unavailable" };
                    state.copied_notice = Some((msg.into(), Instant::now()));
                    state.ui_rev = state.ui_rev.wrapping_add(1);
                }
            }
            ProbeAction::CopySweepReport => {
                if !state.sweep_summary.report_text.is_empty() {
                    let ok = writer::copy_to_clipboard(&state.sweep_summary.report_text);
                    let msg = if ok { "Copied sweep report to clipboard!" } else { "Clipboard copy unavailable" };
                    state.copied_notice = Some((msg.into(), Instant::now()));
                    state.ui_rev = state.ui_rev.wrapping_add(1);
                }
            }
        }
    }

    // 2. Sync instrumentation gates (zero overhead when idle).
    let active_any = state.capture.active || state.sweep.active;
    let need_gpu = active_any || state.open;
    if let Some(ref mut d) = probe_demand {
        d.set_if_neq(DeepProbeProfilerDemand(need_gpu));
    }
    crate::profile::set_probe_active(state.capture.active || state.open);
    fnv_game::script_probe::set_active(state.capture.active);

    if let Some((_, at)) = state.copied_notice {
        if at.elapsed() > Duration::from_secs(3) {
            state.copied_notice = None;
            state.ui_rev = state.ui_rev.wrapping_add(1);
        }
    }

    // Refresh Forever telemetry periodically when the Forever tab is visible even while idle.
    let should_refresh_forever = state.open
        && state.active_tab == ProbeTab::Forever
        && state.last_ui_refresh.is_none_or(|t| t.elapsed() >= Duration::from_millis(400));
    if should_refresh_forever {
        state.latest_forever = collect_forever_telemetry(
            &sweep_res,
            &telemetry_res,
            &census_q.7,
            outer_gpu.as_deref(),
            tex_streaming.as_deref(),
        );
        state.last_ui_refresh = Some(Instant::now());
        state.ui_rev = state.ui_rev.wrapping_add(1);
    }

    if !active_any {
        return;
    }

    let dt_ms = (time.delta_secs_f64() * 1000.0).clamp(0.0, 2000.0);
    let is_loading = loading.as_deref().is_some_and(|l| l.active());
    let snap = profiler.as_deref();

    // 3. Advance Effect Impact Sweep if running.
    if state.sweep.active {
        if !is_loading {
            let loc = describe_location(telemetry_res.9.as_deref(), telemetry_res.10.as_deref());
            let rt = describe_runtime(sweep_res.0.as_deref(), telemetry_res.4.as_deref(), telemetry_res.6.as_deref());
            let mut sw = SweepWorld {
                graphics: sweep_res.0.as_deref_mut(),
                overlay: sweep_res.1.as_deref_mut(),
                light_shadows: sweep_res.2.as_deref_mut(),
                grass_config: sweep_res.3.as_deref_mut(),
            };
            let finished = state.sweep.tick(
                &mut sw,
                dt_ms,
                snap.and_then(|p| p.gpu_ms),
                snap.and_then(|p| p.main_ms),
                snap.and_then(|p| p.render_ms),
                &loc,
                &rt,
            );
            if let Some(sum) = finished {
                let n = sum.rows.len();
                let path = sum.report_path.clone();
                state.sweep_summary = sum;
                state.active_tab = ProbeTab::Sweep;
                state.status_line = format!("Sweep complete: {n} effects measured -> {path}");
                info!("deep probe sweep complete: {n} effects -> {path}");
                if state.sweep.reopen_menu || state.env_driver.mode.as_deref() == Some("sweep") {
                    state.open = true;
                }
                state.ui_rev = state.ui_rev.wrapping_add(1);
            } else if state.last_ui_refresh.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
                state.last_ui_refresh = Some(Instant::now());
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
        }
        return;
    }

    // 4. Advance Timed Capture or Live Mode.
    let frame_spans = crate::profile::take_probe_frame();
    let frame_scripts = fnv_game::script_probe::drain_frame();
    let (pipes_ready, _) = crate::profile::pipeline_snapshot();

    let cap = &mut state.capture;
    cap.frame_index = cap.frame_index.wrapping_add(1);
    let new_pipelines = pipes_ready.saturating_sub(cap.last_pipelines_ready) as u32;
    cap.last_pipelines_ready = pipes_ready;

    // 1-frame Scene Census on the first non-loading frame of the capture.
    if !cap.census_done && !is_loading {
        cap.census = collect_scene_census(
            telemetry_res.9.as_deref(),
            telemetry_res.10.as_deref(),
            &census_q,
        );
        cap.forever = collect_forever_telemetry(
            &sweep_res,
            &telemetry_res,
            &census_q.7,
            outer_gpu.as_deref(),
            tex_streaming.as_deref(),
        );
        cap.census_done = true;
    }

    // Script samples for this frame.
    let mut frame_script_ns: u64 = 0;
    let mut top_script_frame: (u64, String) = (0, String::new());
    for sc in frame_scripts {
        frame_script_ns = frame_script_ns.saturating_add(sc.self_ns);
        let (mod_name, label) = split_script_key(&sc.key);
        if sc.self_ns > top_script_frame.0 {
            top_script_frame = (sc.self_ns, format!("{mod_name}:{label} ({:.2}ms)", sc.self_ns as f64 / 1e6));
        }
        let acc = cap.scripts.entry(sc.form_id).or_insert_with(|| ScriptAccum {
            form_id: sc.form_id,
            mod_name: mod_name.to_string(),
            label: label.to_string(),
            ..Default::default()
        });
        acc.self_ns = acc.self_ns.saturating_add(sc.self_ns);
        acc.incl_ns = acc.incl_ns.saturating_add(sc.incl_ns);
        acc.calls = acc.calls.saturating_add(sc.calls);
        if sc.max_call_ns > acc.max_call_ns {
            acc.max_call_ns = sc.max_call_ns;
        }
        if cap.live {
            *cap.cur_bucket.script_mods.entry(mod_name.to_string()).or_insert(0.0) += sc.self_ns as f64 / 1e6;
        }
    }
    let frame_script_ms = frame_script_ns as f64 / 1e6;

    // Span samples for this frame.
    let mut top_spans_frame: Vec<(&str, f64)> = Vec::new();
    for (k, (secs, calls)) in &frame_spans {
        let entry = cap.span_totals.entry(k.clone()).or_default();
        entry.0 += *secs;
        entry.1 += *calls;
        let ms = (*secs * 1000.0) as f32;
        cap.span_peaks.entry(k.clone()).or_default().push(ms);
        if cap.live {
            let b = cap.cur_bucket.spans.entry(k.clone()).or_default();
            b.0 += *secs;
            b.1 += *calls;
        }
        if ms >= 0.25 && !stats::is_worker_span(k) {
            top_spans_frame.push((k.as_str(), *secs * 1000.0));
        }
    }

    // Split & GPU pass samples (only consume when ProfilerSnapshot published a fresh sequence).
    let mut cur_main = 0.0f32;
    let mut cur_render = 0.0f32;
    let mut cur_wait = 0.0f32;
    let mut cur_gpu = 0.0f32;
    if let Some(p) = snap {
        cur_main = p.main_ms.unwrap_or(0.0);
        cur_render = p.render_ms.unwrap_or(0.0);
        cur_wait = p.wait_ms.unwrap_or(0.0);
        cur_gpu = p.gpu_ms.unwrap_or(0.0);
        if p.seq != cap.last_profiler_seq {
            cap.last_profiler_seq = p.seq;
            if let Some(m) = p.main_ms.filter(|v| v.is_finite()) {
                cap.main_sum += m as f64;
                cap.main_n += 1;
            }
            if let Some(r) = p.render_ms.filter(|v| v.is_finite()) {
                cap.render_sum += r as f64;
                cap.render_n += 1;
            }
            if let Some(w) = p.wait_ms.filter(|v| v.is_finite()) {
                cap.wait_sum += w as f64;
                cap.wait_n += 1;
            }
            if let Some(g) = p.gpu_ms.filter(|v| v.is_finite() && *v > 0.0) {
                cap.gpu_sum += g as f64;
                cap.gpu_n += 1;
            }
            for (pass_name, pass_ms) in &p.passes {
                cap.gpu_passes.entry(pass_name.clone()).or_default().push(*pass_ms);
                if cap.live {
                    let gp = cap.cur_bucket.gpu_passes.entry(pass_name.clone()).or_default();
                    gp.0 += *pass_ms as f64;
                    gp.1 += 1;
                }
            }
        }
    }

    let mut flags = 0u8;
    if is_loading {
        flags |= FLAG_LOADING;
    } else {
        cap.frames += 1;
        cap.hist.push(dt_ms);
        cap.script_sum += frame_script_ms;

        // Rolling mean spike detection (> 25 ms or > 2.5x avg, after first 20 frames).
        let dyn_thresh = if cap.frames >= 20 {
            DEFAULT_SPIKE_MS.max(cap.hist.avg_ms() * 2.5)
        } else {
            DEFAULT_SPIKE_MS
        };
        if dt_ms > dyn_thresh {
            flags |= FLAG_SPIKE;
            cap.spike_count += 1;
            top_spans_frame.sort_by(|a, b| b.1.total_cmp(&a.1));
            let top_stages = top_spans_frame
                .iter()
                .take(3)
                .map(|(n, ms)| format!("{n}({ms:.1}ms)"))
                .collect::<Vec<_>>()
                .join(", ");
            let extra = if new_pipelines > 0 {
                format!("+{new_pipelines} pipelines")
            } else {
                String::new()
            };
            if cap.spikes.len() >= MAX_SPIKES {
                cap.spikes.pop_front();
            }
            cap.spikes.push_back(SpikeRow {
                frame: cap.frame_index,
                ago_sec: 0.0,
                ms: dt_ms as f32,
                main_ms: cur_main,
                render_ms: cur_render,
                gpu_ms: cur_gpu,
                script_ms: frame_script_ms as f32,
                top_stages,
                top_script: top_script_frame.1,
                new_pipelines,
                extra,
            });
        }
    }

    let probe_ms = tick_start.elapsed().as_secs_f64() * 1000.0;
    cap.probe_sum += probe_ms;

    // Stream frame record to non-blocking background CSV writer.
    writer::push_frame(FrameRec {
        frame: cap.frame_index,
        ms: dt_ms as f32,
        main_ms: cur_main,
        render_ms: cur_render,
        wait_ms: cur_wait,
        gpu_ms: cur_gpu,
        script_ms: frame_script_ms as f32,
        probe_ms: probe_ms as f32,
        new_pipelines,
        flags,
    });

    // Live Mode 1-second rolling bucket rotation & periodic autosave.
    if cap.live {
        if !is_loading {
            cap.cur_bucket.frames += 1;
            cap.cur_bucket.frame_ms_sum += dt_ms;
            if dt_ms > cap.cur_bucket.frame_ms_max {
                cap.cur_bucket.frame_ms_max = dt_ms;
            }
            if cap.cur_bucket.frame_times.len() < 1024 {
                cap.cur_bucket.frame_times.push(dt_ms as f32);
            }
            if let Some(m) = snap.and_then(|p| p.main_ms).filter(|v| v.is_finite()) {
                cap.cur_bucket.main_sum += m as f64;
                cap.cur_bucket.main_n += 1;
            }
            if let Some(r) = snap.and_then(|p| p.render_ms).filter(|v| v.is_finite()) {
                cap.cur_bucket.render_sum += r as f64;
                cap.cur_bucket.render_n += 1;
            }
            if let Some(w) = snap.and_then(|p| p.wait_ms).filter(|v| v.is_finite()) {
                cap.cur_bucket.wait_sum += w as f64;
                cap.cur_bucket.wait_n += 1;
            }
            if cur_gpu > 0.0 {
                cap.cur_bucket.gpu_sum += cur_gpu as f64;
                cap.cur_bucket.gpu_n += 1;
            }
            cap.cur_bucket.script_sum += frame_script_ms;
            if (flags & FLAG_SPIKE) != 0 {
                cap.cur_bucket.spikes += 1;
            }
        }
        let sec_elapsed = cap.sec_started.map_or(1.0, |t| t.elapsed().as_secs_f64());
        if sec_elapsed >= 1.0 {
            let finished_bucket = std::mem::take(&mut cap.cur_bucket);
            if cap.buckets.len() >= ROLLING_SNAPS {
                cap.buckets.pop_front();
            }
            cap.buckets.push_back(finished_bucket);
            cap.sec_started = Some(Instant::now());
            cap.forever = collect_forever_telemetry(
            &sweep_res,
            &telemetry_res,
            &census_q.7,
            outer_gpu.as_deref(),
            tex_streaming.as_deref(),
        );

            let loc = describe_location(telemetry_res.9.as_deref(), telemetry_res.10.as_deref());
            let rt = describe_runtime(sweep_res.0.as_deref(), telemetry_res.4.as_deref(), telemetry_res.6.as_deref());
            let win = state.live_window;
            state.live_view = build_live_view(&state.capture, win);
            state.summary = build_summary(&state.capture, &loc, &rt, false);

            let due_autosave = state
                .capture
                .last_autosave
                .is_none_or(|t| t.elapsed().as_secs_f64() >= LIVE_AUTOSAVE_SECS);
            if due_autosave {
                state.capture.last_autosave = Some(Instant::now());
                if let Some(ref folder) = state.capture.live_folder {
                    let path = folder.join("report.txt");
                    writer::write_atomic_async(path, state.summary.report_text.clone());
                }
            }
            state.ui_rev = state.ui_rev.wrapping_add(1);
        }
        return;
    }

    // Timed capture completion check.
    let elapsed = cap.started_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
    if elapsed >= cap.duration_target_sec {
        cap.forever = collect_forever_telemetry(
            &sweep_res,
            &telemetry_res,
            &census_q.7,
            outer_gpu.as_deref(),
            tex_streaming.as_deref(),
        );
        let loc = describe_location(telemetry_res.9.as_deref(), telemetry_res.10.as_deref());
        let rt = describe_runtime(sweep_res.0.as_deref(), telemetry_res.4.as_deref(), telemetry_res.6.as_deref());
        finish_capture(&mut state, &loc, &rt, true);
        state.ui_rev = state.ui_rev.wrapping_add(1);
    } else if state.last_ui_refresh.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
        state.last_ui_refresh = Some(Instant::now());
        state.ui_rev = state.ui_rev.wrapping_add(1);
    }
}

fn start_capture(state: &mut DeepProbeState, live: bool, duration_sec: f64, reopen_on_finish: bool) {
    let ts = writer::timestamp_slug();
    let logs = writer::logs_dir();
    let (live_folder, csv_path) = if live {
        let dir = logs.join(format!("DeepProbe_Live_{ts}"));
        let csv = dir.join("frames.csv");
        (Some(dir), csv)
    } else {
        let csv = logs.join(format!("DeepProbe_{ts}_frames.csv"));
        (None, csv)
    };
    writer::open_frames(csv_path);

    let (pipes_ready, _) = crate::profile::pipeline_snapshot();
    // Clear stale pre-capture samples before starting.
    let _ = crate::profile::take_probe_frame();
    let _ = fnv_game::script_probe::drain_frame();

    state.capture = CaptureSession {
        active: true,
        live,
        duration_target_sec: duration_sec,
        reopen_menu_on_finish: reopen_on_finish,
        started_at: Some(Instant::now()),
        cpu_start_secs: crate::profile::process_cpu_secs(),
        last_autosave: Some(Instant::now()),
        live_folder: live_folder.clone(),
        last_pipelines_ready: pipes_ready,
        sec_started: Some(Instant::now()),
        ..Default::default()
    };
    state.live_view = LiveView {
        active: live,
        window_label: state.live_window.label().into(),
        folder_path: live_folder.map_or_else(String::new, |p| p.display().to_string()),
        ..Default::default()
    };
    state.status_line = if live {
        "Live Mode active - Shift+F9 to stop".into()
    } else {
        format!("Timed probe started ({duration_sec:.0}s)...")
    };
    info!("deep probe: {}", state.status_line);
}

fn finish_capture(state: &mut DeepProbeState, location: &str, runtime_desc: &str, is_final: bool) {
    let was_live = state.capture.live;
    let reopen = state.capture.reopen_menu_on_finish;
    let mut sum = build_summary(&state.capture, location, runtime_desc, is_final);

    let report_path = if was_live {
        state
            .capture
            .live_folder
            .clone()
            .unwrap_or_else(writer::logs_dir)
            .join("report.txt")
    } else {
        writer::logs_dir().join(format!("DeepProbe_{}.txt", writer::timestamp_slug()))
    };
    sum.report_path = report_path.display().to_string();
    writer::write_atomic_async(report_path.clone(), sum.report_text.clone());
    writer::close_frames();

    let frames = sum.frames;
    let avg = sum.avg_ms;
    state.summary = sum;
    state.capture.active = false;
    state.capture.live = false;
    state.live_view.active = false;
    state.status_line = format!(
        "Done ({frames} frames, avg {avg:.2} ms) -> {}",
        report_path.display()
    );
    info!("deep probe finished: {}", state.status_line);
    if !was_live {
        if state.env_driver.tab.is_none() {
            state.active_tab = ProbeTab::Overview;
        }
        if reopen {
            state.open = true;
        }
    }
}

fn build_summary(cap: &CaptureSession, location: &str, runtime_desc: &str, is_final: bool) -> ProbeSummary {
    let duration_sec = cap.started_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
    let frames = cap.frames;
    let f = frames.max(1) as f64;
    let avg_ms = cap.hist.avg_ms();
    let main_ms = if cap.main_n > 0 { cap.main_sum / cap.main_n as f64 } else { 0.0 };
    let render_ms = if cap.render_n > 0 { cap.render_sum / cap.render_n as f64 } else { 0.0 };
    let wait_ms = if cap.wait_n > 0 { cap.wait_sum / cap.wait_n as f64 } else { 0.0 };
    let gpu_ms = if cap.gpu_n > 0 { cap.gpu_sum / cap.gpu_n as f64 } else { 0.0 };
    let script_ms = cap.script_sum / f;
    let probe_ms = cap.probe_sum / f;
    let cores_busy = cap
        .cpu_start_secs
        .zip(crate::profile::process_cpu_secs())
        .and_then(|(s, e)| (duration_sec > 0.05).then(|| ((e - s).max(0.0)) / duration_sec));

    let (stages, subsystems) = stage_rows_from_totals(&cap.span_totals, &cap.span_peaks, frames, avg_ms);

    let mut gpu_passes: Vec<GpuPassRow> = cap
        .gpu_passes
        .iter()
        .map(|(name, acc)| {
            let (p50, p90, _) = acc.quantiles();
            let avg_run = acc.avg();
            let per_frame = if cap.gpu_n > 0 { acc.sum / cap.gpu_n as f64 } else { avg_run };
            let is_subpass = name.contains('/') || name.starts_with("nvf_");
            GpuPassRow {
                name: name.clone(),
                avg_run_ms: avg_run,
                per_frame_ms: per_frame,
                p50_ms: p50,
                p90_ms: p90,
                max_ms: acc.max_ms as f64,
                samples: acc.count,
                zero_samples: acc.zero_samples,
                is_subpass,
            }
        })
        .collect();
    gpu_passes.sort_by(|a, b| b.per_frame_ms.total_cmp(&a.per_frame_ms));

    // Scripts by mod + individual scripts.
    let mut by_mod: HashMap<String, (f64, f64, u64, f64, u32)> = HashMap::new();
    let mut scripts: Vec<ScriptRow> = cap
        .scripts
        .values()
        .map(|sc| {
            let self_ms = (sc.self_ns as f64 / 1e6) / f;
            let incl_ms = (sc.incl_ns as f64 / 1e6) / f;
            let max_call_ms = sc.max_call_ns as f64 / 1e6;
            let e = by_mod.entry(sc.mod_name.clone()).or_insert((0.0, 0.0, 0, 0.0, 0));
            e.0 += self_ms;
            e.1 += incl_ms;
            e.2 += sc.calls;
            if max_call_ms > e.3 {
                e.3 = max_call_ms;
            }
            e.4 += 1;
            ScriptRow {
                label: sc.label.clone(),
                mod_name: sc.mod_name.clone(),
                form_id: sc.form_id,
                self_ms,
                incl_ms,
                calls_per_frame: sc.calls as f64 / f,
                max_call_ms,
                calls: sc.calls,
            }
        })
        .collect();
    scripts.sort_by(|a, b| b.self_ms.total_cmp(&a.self_ms));

    let mut script_mods: Vec<ScriptModRow> = by_mod
        .into_iter()
        .map(|(mod_name, (self_ms, incl_ms, calls, max_call_ms, unique_scripts))| ScriptModRow {
            mod_name,
            self_ms,
            incl_ms,
            calls_per_frame: calls as f64 / f,
            max_call_ms,
            unique_scripts,
        })
        .collect();
    script_mods.sort_by(|a, b| b.self_ms.total_cmp(&a.self_ms));

    let bottleneck = diagnose_bottleneck(avg_ms, main_ms, render_ms, wait_ms, gpu_ms);
    let spike_threshold_ms = DEFAULT_SPIKE_MS.max(avg_ms * 2.5);
    let mut census = cap.census.clone();
    if census.valid && census.opaque_bins == 0 && census.shadow_bins == 0 {
        let (ob, mb, sb, ti) = crate::profile::phase_bin_snapshot();
        census.opaque_bins = ob;
        census.alpha_mask_bins = mb;
        census.shadow_bins = sb;
        census.transparent_items = ti;
    }

    let mut sum = ProbeSummary {
        valid: frames > 0,
        live: cap.live,
        final_report: is_final,
        duration_sec,
        frames,
        avg_ms,
        p50_ms: cap.hist.percentile(0.50),
        p95_ms: cap.hist.percentile(0.95),
        p99_ms: cap.hist.percentile(0.99),
        low_1pct_ms: cap.hist.worst_mean(0.01),
        low_01pct_ms: cap.hist.worst_mean(0.001),
        max_ms: cap.hist.max_ms(),
        main_ms,
        render_ms,
        wait_ms,
        gpu_ms,
        script_ms,
        probe_ms,
        cores_busy,
        bottleneck,
        location: location.to_string(),
        runtime_desc: runtime_desc.to_string(),
        spike_count: cap.spike_count,
        spike_threshold_ms,
        dropped_csv_frames: writer::dropped_frames(),
        subsystems,
        stages,
        gpu_passes,
        script_mods,
        scripts,
        census,
        forever: cap.forever.clone(),
        spikes: cap.spikes.iter().rev().cloned().collect(),
        report_path: String::new(),
        report_text: String::new(),
    };
    sum.report_text = format_full_report(&sum);
    sum
}

fn build_live_view(cap: &CaptureSession, win: LiveWindow) -> LiveView {
    let elapsed_sec = cap.started_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
    let folder_path = cap.live_folder.as_ref().map_or_else(String::new, |p| p.display().to_string());
    let recent_spikes: Vec<SpikeRow> = cap.spikes.iter().rev().take(8).cloned().collect();

    if win == LiveWindow::Session {
        let f = cap.frames.max(1) as f64;
        let avg_ms = cap.hist.avg_ms();
        let main_ms = if cap.main_n > 0 { cap.main_sum / cap.main_n as f64 } else { 0.0 };
        let render_ms = if cap.render_n > 0 { cap.render_sum / cap.render_n as f64 } else { 0.0 };
        let wait_ms = if cap.wait_n > 0 { cap.wait_sum / cap.wait_n as f64 } else { 0.0 };
        let gpu_ms = if cap.gpu_n > 0 { cap.gpu_sum / cap.gpu_n as f64 } else { 0.0 };
        let mut top_stages: Vec<(String, f64)> = cap
            .span_totals
            .iter()
            .map(|(k, &(s, _))| (k.clone(), (s * 1000.0) / f))
            .collect();
        top_stages.sort_by(|a, b| b.1.total_cmp(&a.1));
        top_stages.truncate(8);

        let mut top_passes: Vec<(String, f64)> = cap
            .gpu_passes
            .iter()
            .map(|(k, a)| (k.clone(), if cap.gpu_n > 0 { a.sum / cap.gpu_n as f64 } else { a.avg() }))
            .collect();
        top_passes.sort_by(|a, b| b.1.total_cmp(&a.1));
        top_passes.truncate(8);

        let mut mod_acc: HashMap<String, f64> = HashMap::new();
        for sc in cap.scripts.values() {
            *mod_acc.entry(sc.mod_name.clone()).or_insert(0.0) += (sc.self_ns as f64 / 1e6) / f;
        }
        let mut top_script_mods: Vec<(String, f64)> = mod_acc.into_iter().collect();
        top_script_mods.sort_by(|a, b| b.1.total_cmp(&a.1));
        top_script_mods.truncate(8);

        return LiveView {
            active: cap.live,
            elapsed_sec,
            window_label: win.label().into(),
            frames: cap.frames,
            avg_ms,
            fps: if avg_ms > 0.001 { 1000.0 / avg_ms } else { 0.0 },
            p50_ms: cap.hist.percentile(0.50),
            low_1pct_ms: cap.hist.worst_mean(0.01),
            max_ms: cap.hist.max_ms(),
            main_ms,
            render_ms,
            wait_ms,
            gpu_ms,
            script_ms: cap.script_sum / f,
            spikes: cap.spike_count,
            bottleneck: diagnose_bottleneck(avg_ms, main_ms, render_ms, wait_ms, gpu_ms),
            top_stages,
            top_passes,
            top_script_mods,
            recent_spikes,
            folder_path,
        };
    }

    let take_n = match win {
        LiveWindow::Sec1 => 1,
        LiveWindow::Sec10 => 10,
        LiveWindow::Session => cap.buckets.len(),
    };
    let slice: Vec<&SecBucket> = cap.buckets.iter().rev().take(take_n).collect();
    let mut frames = 0u64;
    let mut ms_sum = 0.0;
    let mut max_ms = 0.0f64;
    let mut win_times: Vec<f32> = Vec::new();
    let mut main_sum = 0.0;
    let mut main_n = 0u64;
    let mut render_sum = 0.0;
    let mut render_n = 0u64;
    let mut wait_sum = 0.0;
    let mut wait_n = 0u64;
    let mut gpu_sum = 0.0;
    let mut gpu_n = 0u64;
    let mut script_sum = 0.0;
    let mut spikes = 0u64;
    let mut spans: HashMap<String, f64> = HashMap::new();
    let mut passes: HashMap<String, (f64, u32)> = HashMap::new();
    let mut smods: HashMap<String, f64> = HashMap::new();

    for b in slice {
        frames += b.frames;
        ms_sum += b.frame_ms_sum;
        if b.frame_ms_max > max_ms {
            max_ms = b.frame_ms_max;
        }
        win_times.extend_from_slice(&b.frame_times);
        main_sum += b.main_sum;
        main_n += b.main_n;
        render_sum += b.render_sum;
        render_n += b.render_n;
        wait_sum += b.wait_sum;
        wait_n += b.wait_n;
        gpu_sum += b.gpu_sum;
        gpu_n += b.gpu_n;
        script_sum += b.script_sum;
        spikes += b.spikes;
        for (k, &(secs, _)) in &b.spans {
            *spans.entry(k.clone()).or_insert(0.0) += secs * 1000.0;
        }
        for (k, &(sum, n)) in &b.gpu_passes {
            let e = passes.entry(k.clone()).or_insert((0.0, 0));
            e.0 += sum;
            e.1 += n;
        }
        for (k, &ms) in &b.script_mods {
            *smods.entry(k.clone()).or_insert(0.0) += ms;
        }
    }

    let f = frames.max(1) as f64;
    let avg_ms = ms_sum / f;
    let main_ms = if main_n > 0 { main_sum / main_n as f64 } else { 0.0 };
    let render_ms = if render_n > 0 { render_sum / render_n as f64 } else { 0.0 };
    let wait_ms = if wait_n > 0 { wait_sum / wait_n as f64 } else { 0.0 };
    let gpu_ms = if gpu_n > 0 { gpu_sum / gpu_n as f64 } else { 0.0 };

    let (p50_ms, low_1pct_ms) = if win_times.is_empty() {
        (0.0, 0.0)
    } else {
        win_times.sort_by(|a, b| a.total_cmp(b));
        let n = win_times.len();
        let p50 = win_times[n / 2] as f64;
        let worst_n = ((n as f64) * 0.01).ceil().max(1.0) as usize;
        let low1 = win_times[n - worst_n..].iter().map(|&v| v as f64).sum::<f64>() / worst_n as f64;
        (p50, low1)
    };

    let mut top_stages: Vec<(String, f64)> = spans.into_iter().map(|(k, ms)| (k, ms / f)).collect();
    top_stages.sort_by(|a, b| b.1.total_cmp(&a.1));
    top_stages.truncate(8);

    let mut top_passes: Vec<(String, f64)> = passes
        .into_iter()
        .map(|(k, (sum, n))| (k, if n > 0 { sum / n as f64 } else { 0.0 }))
        .collect();
    top_passes.sort_by(|a, b| b.1.total_cmp(&a.1));
    top_passes.truncate(8);

    let mut top_script_mods: Vec<(String, f64)> = smods.into_iter().map(|(k, ms)| (k, ms / f)).collect();
    top_script_mods.sort_by(|a, b| b.1.total_cmp(&a.1));
    top_script_mods.truncate(8);

    LiveView {
        active: cap.live,
        elapsed_sec,
        window_label: win.label().into(),
        frames,
        avg_ms,
        fps: if avg_ms > 0.001 { 1000.0 / avg_ms } else { 0.0 },
        p50_ms,
        low_1pct_ms,
        max_ms,
        main_ms,
        render_ms,
        wait_ms,
        gpu_ms,
        script_ms: script_sum / f,
        spikes,
        bottleneck: diagnose_bottleneck(avg_ms, main_ms, render_ms, wait_ms, gpu_ms),
        top_stages,
        top_passes,
        top_script_mods,
        recent_spikes,
        folder_path,
    }
}

fn split_script_key(key: &str) -> (&str, &str) {
    match key.split_once('|') {
        Some((plugin, owner)) => (plugin, owner),
        None => ("<unknown>", key),
    }
}

fn describe_location(play: Option<&PlayWorld>, loc: Option<&Location>) -> String {
    let Some(loc) = loc else { return "Unknown".into() };
    let world_id = loc.interior.unwrap_or(loc.world);
    let kind = if loc.interior.is_some() { "Interior" } else { "Exterior" };
    if let Some(p) = play {
        let mod_idx = (world_id >> 24) as usize;
        let plugin = p.0.lo.plugins.get(mod_idx).map_or("?", |pl| pl.name.as_str());
        return format!("{kind} 0x{world_id:08X} ({plugin})");
    }
    format!("{kind} 0x{world_id:08X}")
}

#[derive(bevy::ecs::query::QueryData)]
struct AncestorCensusItem {
    ring_cell: Has<crate::full_detail::RingCell>,
    distant_cell: Has<crate::distant_objects::DistantCell>,
    actor_rig: Has<ActorRig>,
    group_rig: Has<crate::object_anims::GroupRig>,
    name: Option<&'static Name>,
}

#[derive(bevy::ecs::query::QueryData)]
struct MeshCensusItem {
    entity: Entity,
    skinned: Option<&'static bevy::mesh::skinning::SkinnedMesh>,
    not_shadow: Has<bevy::light::NotShadowCaster>,
    gpu_shadow: Has<crate::static_shadows_gpu::GpuStaticShadowCaster>,
    land: Has<crate::terrain::LandMesh>,
    tree_part: Has<crate::shadow_rate::TreePart>,
    tree_billboard: Has<crate::world::TreeBillboard>,
    lod_mesh: Has<crate::lod::LodMesh>,
    static_batch: Has<crate::static_batch::StaticBatchMesh>,
    solid_core: Has<crate::solid_cores::SolidCore>,
    grass_chunk: Has<crate::grass::GrassChunk>,
    distant_water: Has<crate::water::DistantWater>,
    layers: Option<&'static bevy::camera::visibility::RenderLayers>,
    name: Option<&'static Name>,
}

fn effective_msaa(
    gfx: Option<&Graphics>,
    upscaler: Option<&UpscalerStatus>,
    msaa: Option<&MsaaSetting>,
) -> Msaa {
    let Some(m) = msaa else { return Msaa::Off };
    let Some(g) = gfx else { return m.0 };
    let eff_up = upscaler.map_or(g.upscaler, |u| u.effective());
    let temporal = eff_up != crate::upscaler::UpscalerChoice::Off
        || g.screen_aa == crate::graphics::ScreenAa::Taa;
    if g.screen_aa == crate::graphics::ScreenAa::Off && !temporal {
        m.0
    } else {
        Msaa::Off
    }
}

fn format_msaa_desc(
    gfx: Option<&Graphics>,
    upscaler: Option<&UpscalerStatus>,
    msaa: Option<&MsaaSetting>,
) -> String {
    let eff = effective_msaa(gfx, upscaler, msaa);
    match msaa {
        Some(m) if m.0 != eff => format!("{eff:?} (pref {:?})", m.0),
        _ => format!("{eff:?}"),
    }
}

fn describe_runtime(
    gfx: Option<&Graphics>,
    upscaler: Option<&UpscalerStatus>,
    msaa: Option<&MsaaSetting>,
) -> String {
    let mut parts = Vec::new();
    parts.push("NVForever (Rust/Bevy 0.20.1 Vulkan)".to_string());
    if let Some(g) = gfx {
        parts.push(if g.physical_pbr { "Physical PBR".into() } else { "Standard PBR".into() });
        parts.push(format!("Upscaler={:?}", upscaler.map_or(g.upscaler, |u| u.effective())));
        parts.push(format!("AA={:?}", g.screen_aa));
    }
    if msaa.is_some() {
        parts.push(format!("MSAA={}", format_msaa_desc(gfx, upscaler, msaa)));
    }
    parts.join(" | ")
}

#[allow(clippy::type_complexity)]
fn collect_scene_census(
    play: Option<&PlayWorld>,
    loc: Option<&Location>,
    census_q: &(
        LoadedCounts,
        Query<(&RefVisual, Option<&Children>, Option<&Name>)>,
        Query<MeshCensusItem, With<Mesh3d>>,
        Query<&ChildOf>,
        Query<&PointLight>,
        Query<&SpotLight>,
        Query<&DirectionalLight>,
        Query<&GlobalTransform, With<ActorRig>>,
        Query<AncestorCensusItem>,
    ),
) -> SceneCensus {
    let loaded = census_q.0.read();
    let (opaque_bins, alpha_mask_bins, shadow_bins, transparent_items) = crate::profile::phase_bin_snapshot();

    // Walk up ChildOf links from Mesh3d entities (bounded depth <= 8).
    let mut by_mod: HashMap<String, (u32, u32, u32, u32)> = HashMap::new();
    let mut mesh_names: HashMap<(String, String), (u32, bool)> = HashMap::new();
    // kind -> (meshes, cpu_shadows, gpu_shadows, in_ring)
    let mut by_kind: HashMap<String, (u32, u32, u32, u32)> = HashMap::new();
    let mut ref_kind_cache: HashMap<u32, String> = HashMap::new();
    let mut mesh_entities = 0u32;
    let mut skinned_meshes = 0u32;
    let mut shadow_casters = 0u32;

    let plugin_of = |form_id: u32| -> String {
        let mod_idx = (form_id >> 24) as usize;
        play.and_then(|p| p.0.lo.plugins.get(mod_idx))
            .map_or_else(|| format!("0x{mod_idx:02X}"), |pl| pl.name.clone())
    };
    let mut record_kind_of = |ref_id: u32| -> String {
        if let Some(cached) = ref_kind_cache.get(&ref_id) {
            return cached.clone();
        }
        let kind = play
            .and_then(|p| p.0.index.placement(p.0.lo, p.0.schema, ref_id))
            .and_then(|pl| pl.base)
            .and_then(|b| {
                play.and_then(|p| fnv_world::placed::base_object(p.0.lo, p.0.schema, b))
                    .map(|bo| String::from_utf8_lossy(&bo.sig).into_owned())
            })
            .unwrap_or_else(|| "REF?".into());
        ref_kind_cache.insert(ref_id, kind.clone());
        kind
    };

    // Count RefVisual roots by plugin.
    for (rv, _, _) in census_q.1.iter() {
        let mod_name = plugin_of(rv.0);
        by_mod.entry(mod_name).or_default().0 += 1;
    }

    for item in census_q.2.iter() {
        mesh_entities += 1;
        let is_skinned = item.skinned.is_some();
        if is_skinned {
            skinned_meshes += 1;
        }
        if !item.not_shadow {
            shadow_casters += 1;
        }
        // Climb up to 20 hops to find owning RefVisual and structural ancestor tags.
        let mut cur = item.entity;
        let mut found: Option<(String, String, u32)> = None;
        let mut in_ring = false;
        let mut in_distant = false;
        let mut in_actor = false;
        let mut in_rig = false;
        let mut in_imposter = false;
        for _ in 0..20 {
            if let Ok(anc) = census_q.8.get(cur) {
                if anc.ring_cell {
                    in_ring = true;
                }
                if anc.distant_cell {
                    in_distant = true;
                }
                if anc.actor_rig {
                    in_actor = true;
                }
                if anc.group_rig {
                    in_rig = true;
                }
                if anc.name.is_some_and(|n| n.as_str().starts_with("Imposter ")) {
                    in_imposter = true;
                }
            }
            if found.is_none() {
                if let Ok((rv, _, name)) = census_q.1.get(cur) {
                    let m = plugin_of(rv.0);
                    let lbl = name.map_or_else(|| format!("0x{:08X}", rv.0), |n| n.as_str().to_string());
                    found = Some((m, lbl, rv.0));
                }
            }
            if let Ok(parent) = census_q.3.get(cur) {
                cur = parent.parent();
            } else {
                break;
            }
        }
        let (mod_name, label, kind) = if let Some((m, lbl, rv_id)) = found {
            let k = if in_imposter {
                "<Engine:Imposter>".to_string()
            } else if in_distant {
                "<Engine:DistantObj>".to_string()
            } else {
                record_kind_of(rv_id)
            };
            (m, lbl, k)
        } else {
            let is_arms = item
                .layers
                .is_some_and(|l| l.intersects(&bevy::camera::visibility::RenderLayers::layer(crate::sky::ARMS_LAYER)));
            let is_water_layer = item
                .layers
                .is_some_and(|l| l.intersects(&bevy::camera::visibility::RenderLayers::layer(crate::reflection::WATER_LAYER)));
            let engine_bucket = if item.land {
                "<Engine:LandMesh>"
            } else if item.tree_part {
                "<Engine:TreePart>"
            } else if item.tree_billboard {
                "<Engine:TreeBillboard>"
            } else if item.lod_mesh {
                "<Engine:LodMesh>"
            } else if item.static_batch {
                "<Engine:StaticBatch>"
            } else if item.solid_core {
                "<Engine:SolidCore>"
            } else if item.grass_chunk {
                "<Engine:Grass>"
            } else if item.distant_water || is_water_layer {
                "<Engine:Water>"
            } else if is_arms {
                "<Engine:PlayerArms>"
            } else if in_imposter {
                "<Engine:Imposter>"
            } else if in_distant {
                "<Engine:DistantObj>"
            } else if in_actor {
                "<Engine:ActorPart>"
            } else if in_rig {
                "<Engine:RiggedShape>"
            } else if in_ring {
                "<Engine:RingOther>"
            } else {
                "<Engine:Other>"
            };
            let lbl = item
                .name
                .map_or_else(|| engine_bucket.to_string(), |n| n.as_str().to_string());
            (engine_bucket.to_string(), lbl, engine_bucket.to_string())
        };

        let entry = by_mod.entry(mod_name.clone()).or_default();
        entry.1 += 1;
        if is_skinned {
            entry.2 += 1;
        }
        if !item.not_shadow {
            entry.3 += 1;
        }

        let krow = by_kind.entry(kind).or_default();
        krow.0 += 1;
        if !item.not_shadow {
            krow.1 += 1;
        }
        if item.gpu_shadow {
            krow.2 += 1;
        }
        if in_ring {
            krow.3 += 1;
        }

        let mrow = mesh_names.entry((mod_name, label)).or_insert((0, is_skinned));
        mrow.0 += 1;
    }

    let mut by_mod_rows: Vec<DrawModRow> = by_mod
        .into_iter()
        .map(|(mod_name, (entities, meshes, skinned, shadow_casters))| DrawModRow {
            mod_name,
            entities,
            meshes,
            skinned,
            shadow_casters,
        })
        .collect();
    by_mod_rows.sort_by(|a, b| b.meshes.cmp(&a.meshes).then(b.entities.cmp(&a.entities)));
    by_mod_rows.truncate(24);

    let mut by_record_type: Vec<RecordTypeRow> = by_kind
        .into_iter()
        .map(|(kind, (meshes, cpu_shadows, gpu_shadows, in_ring))| RecordTypeRow {
            kind,
            meshes,
            cpu_shadows,
            gpu_shadows,
            in_ring,
        })
        .collect();
    by_record_type.sort_by(|a, b| b.meshes.cmp(&a.meshes).then(b.cpu_shadows.cmp(&a.cpu_shadows)));

    let mut top_meshes: Vec<DrawMeshRow> = mesh_names
        .into_iter()
        .map(|((mod_name, label), (instances, skinned))| DrawMeshRow {
            label,
            mod_name,
            instances,
            skinned,
        })
        .collect();
    top_meshes.sort_by_key(|a| std::cmp::Reverse(a.instances));
    top_meshes.truncate(24);

    let mut point_lights = 0u32;
    let mut alcs_shadow_lights = 0u32;
    for pl in census_q.4.iter() {
        point_lights += 1;
        if pl.shadow_maps_enabled {
            alcs_shadow_lights += 1;
        }
    }
    let mut spot_lights = 0u32;
    for sl in census_q.5.iter() {
        spot_lights += 1;
        if sl.shadow_maps_enabled {
            alcs_shadow_lights += 1;
        }
    }
    let dir_lights = census_q.6.iter().count() as u32;

    SceneCensus {
        valid: true,
        cell_desc: describe_location(play, loc),
        total_entities: loaded.entities,
        loaded_cells: loaded.cells,
        loaded_refs: loaded.refs,
        loaded_actors: loaded.actors,
        ring_refs: loaded.ring_refs,
        mesh_entities,
        skinned_meshes,
        shadow_casters,
        opaque_bins,
        alpha_mask_bins,
        transparent_items,
        shadow_bins,
        point_lights,
        spot_lights,
        dir_lights,
        alcs_shadow_lights,
        by_mod: by_mod_rows,
        top_meshes,
        by_record_type,
        static_rejections: crate::static_batch::rejection_snapshot(),
    }
}

#[allow(clippy::type_complexity)]
fn collect_forever_telemetry(
    sweep_res: &(
        Option<ResMut<Graphics>>,
        Option<ResMut<ShaderOverlayState>>,
        Option<ResMut<LightShadows>>,
        Option<ResMut<GrassConfig>>,
    ),
    t: &(
        Option<Res<MemoryBudget>>,
        Option<Res<GrassGpuState>>,
        Option<Res<GiStatus>>,
        Option<Res<GiTuning>>,
        Option<Res<UpscalerStatus>>,
        Option<Res<UpscaleDrawn>>,
        Option<Res<MsaaSetting>>,
        Option<Res<PhysState>>,
        Option<Res<nvf_play::phys_rate::PhysRate>>,
        Option<Res<PlayWorld>>,
        Option<Res<Location>>,
        Option<Res<crate::frame_gen::GeneratedFrames>>,
        Option<Res<Assets<Mesh>>>,
        Option<Res<Assets<Image>>>,
        Query<&Window, With<PrimaryWindow>>,
        Query<&GlobalTransform, crate::fly::WorldCamera>,
    ),
    actors: &Query<&GlobalTransform, With<ActorRig>>,
    outer_gpu: Option<&crate::outer_world_gpu::OuterWorldGpuState>,
    tex_streaming: Option<&crate::texture_streaming::Streaming>,
) -> ForeverTelemetry {
    let (vram_used_mb, vram_budget_mb, vram_pressed, vram_domains, ram_share_pct) = t
        .0
        .as_deref()
        .map_or((None, None, false, Default::default(), None), |b| {
            let (u, bud) = b.vram_use_mb.map_or((None, b.vram_mb), |(u, bud)| (Some(u), Some(bud)));
            (u, bud, b.pressed, b.domains, b.ram_share.map(|s| s * 100.0))
        });

    let (grass_active_cells, grass_bucket_count, grass_lod_enabled, grass_lod_dist, grass_shadows, grass_density_pct, grass_spacing) =
        t.1.as_deref().map_or((0, 0, false, 0.0, false, 100.0, 80.0), |gg| {
            (
                gg.active_cell_count(),
                gg.buckets.len(),
                gg.lod_enabled,
                gg.lod_distance,
                gg.cast_shadows,
                gg.density_scale * 100.0,
                gg.min_size,
            )
        });
    // Fixed GPU grass working set: MAX_VISIBLE_PLANTS * (2*GRASS_PLANT_STRIDE + 4B slot) + 128 cells height/cov (~59 MB).
    let est_grass_gpu_mb = if sweep_res.3.as_deref().is_some_and(|g| g.enabled) {
        (MAX_VISIBLE_PLANTS as f32 * (2.0 * GRASS_PLANT_STRIDE as f32 + 4.0)
            + MAX_GRASS_CELLS as f32 * 40_000.0)
            / (1024.0 * 1024.0)
    } else {
        0.0
    };

    let (gi_supported, gi_active, gi_blas_count, gi_tlas_instances) = t
        .2
        .as_deref()
        .map_or((false, false, 0, 0), |s| (s.ray_query_supported, s.active, s.blas_count, s.tlas_instances));
    let gi_quality = t.3.as_deref().map_or(0, |gt| gt.quality);

    let upscaler_desc = match (sweep_res.0.as_deref(), t.4.as_deref()) {
        (Some(g), Some(st)) => format!("{:?} (requested {:?})", st.effective(), g.upscaler),
        (Some(g), None) => format!("{:?}", g.upscaler),
        _ => "Unknown".into(),
    };
    let (internal_res, drawn_out) = match t.5.as_deref().and_then(|d| d.get()) {
        Some(DrawnUpscale::Upscaled { render, output, .. }) => {
            (Some((render.x, render.y)), Some((output.x, output.y)))
        }
        Some(DrawnUpscale::Native { output, .. }) => (None, Some((output.x, output.y))),
        None => (None, None),
    };
    let output_res = drawn_out.or_else(|| {
        t.14.single().ok().map(|w| {
            let p = w.physical_size();
            (p.x, p.y)
        })
    });
    let anti_aliasing_desc = match sweep_res.0.as_deref() {
        Some(g) => format!(
            "{:?} / MSAA={}",
            g.screen_aa,
            format_msaa_desc(Some(g), t.4.as_deref(), t.6.as_deref())
        ),
        None => "--".into(),
    };

    let (phys_active_bodies, phys_colliders) = t
        .7
        .as_deref()
        .map_or((0, 0), |p| {
            let st = p.world.stats();
            (
                st.bodies_fixed + st.bodies_kinematic + st.bodies_dynamic,
                st.colliders.values().sum(),
            )
        });
    let physics_rate_hz = t.8.as_deref().map_or(60, |r| if r.hz > 0 { r.hz } else { r.wanted.max(60) });
    let cam_pos = t.15.iter().next().map(|c| c.translation());
    let mut actor_count = 0usize;
    let mut actor_lod_near = 0u32;
    let mut actor_lod_mid = 0u32;
    let mut actor_lod_far = 0u32;
    for gt in actors.iter() {
        actor_count += 1;
        let dist = cam_pos.map_or(0.0, |cp| cp.distance(gt.translation()));
        if dist <= 1200.0 {
            actor_lod_near += 1;
        } else if dist <= 2800.0 {
            actor_lod_mid += 1;
        } else {
            actor_lod_far += 1;
        }
    }
    let (pipelines_ready, pipelines_waiting) = crate::profile::pipeline_snapshot();

    let mut active_feats = Vec::new();
    if let Some(g) = sweep_res.0.as_deref() {
        if g.physical_pbr { active_feats.push("PhysicalPBR"); }
        if g.volumetric_clouds { active_feats.push("Clouds"); }
        if g.screen_space_shadows { active_feats.push("BendSSS"); }
        if g.ambient_occlusion { active_feats.push("GTAO"); }
        if g.ssgi { active_feats.push("SSGI"); }
        if g.volumetric_light { active_feats.push("VolLight"); }
        if g.bloom { active_feats.push("Bloom"); }
    }
    if gi_active { active_feats.push("HW-RTGI"); }
    if sweep_res.1.as_deref().is_some_and(|o| o.config.depth_of_field.enabled) {
        active_feats.push("PBR-DoF");
    }
    if sweep_res.2.as_deref().is_some_and(|ls| ls.choice != 0) {
        active_feats.push("ALCS");
    }

    ForeverTelemetry {
        vram_used_mb,
        vram_budget_mb,
        vram_pressed,
        vram_domains,
        tex_stream: tex_streaming.map(crate::texture_streaming::Streaming::telemetry),
        ram_used_mb: process_ram_mb(),
        ram_share_pct,
        loaded_mesh_assets: t.12.as_deref().map_or(0, |a| a.len()),
        loaded_image_assets: t.13.as_deref().map_or(0, |a| a.len()),
        est_grass_gpu_mb,
        grass_enabled: sweep_res.3.as_deref().is_some_and(|g| g.enabled),
        grass_lod_enabled,
        grass_lod_dist,
        grass_shadows,
        grass_active_cells,
        grass_max_cells: MAX_GRASS_CELLS,
        grass_max_plants: MAX_VISIBLE_PLANTS,
        grass_bucket_count,
        grass_density_pct,
        grass_spacing,
        gi_supported,
        gi_active,
        gi_quality,
        gi_blas_count,
        gi_tlas_instances,
        gi_max_tlas: 16_384,
        outer_gpu_enabled: outer_gpu.is_some_and(|g| g.enabled()),
        outer_gpu_shadows: outer_gpu.is_some_and(|g| g.static_shadows_enabled()),
        outer_gpu: outer_gpu.map(|g| g.stats()),
        upscaler_desc,
        internal_res,
        output_res,
        frame_gen_active: t
            .11
            .as_deref()
            .is_some_and(|g| g.0.load(std::sync::atomic::Ordering::Relaxed) > 0),
        anti_aliasing_desc,
        physics_rate_hz,
        phys_active_bodies,
        phys_colliders,
        actor_count,
        actor_lod_near,
        actor_lod_mid,
        actor_lod_far,
        pipelines_ready,
        pipelines_waiting,
        active_features_summary: active_feats.join(", "),
    }
}

#[cfg(windows)]
fn process_ram_mb() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            Some((pmc.WorkingSetSize as u64) / (1024 * 1024))
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn process_ram_mb() -> Option<u64> {
    None
}

/// Ensures any active Live Mode report or `frames.csv` flushes cleanly and any running Sweep
/// restores modified settings before exit.
fn flush_on_exit(
    mut exit: MessageReader<AppExit>,
    mut state: ResMut<DeepProbeState>,
    mut graphics: Option<ResMut<Graphics>>,
    mut overlay: Option<ResMut<ShaderOverlayState>>,
    mut light_shadows: Option<ResMut<LightShadows>>,
    mut grass_cfg: Option<ResMut<GrassConfig>>,
) {
    if exit.read().next().is_none() {
        return;
    }
    if state.sweep.active {
        let mut sw = SweepWorld {
            graphics: graphics.as_deref_mut(),
            overlay: overlay.as_deref_mut(),
            light_shadows: light_shadows.as_deref_mut(),
            grass_config: grass_cfg.as_deref_mut(),
        };
        state.sweep.cancel(&mut sw);
    }
    if state.capture.active {
        finish_capture(&mut state, "Exit", "NVForever", true);
    }
    crate::profile::set_probe_active(false);
    fnv_game::script_probe::set_active(false);
    writer::flush(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f9_hotkey_toggles_probe_and_consumes_key_so_quickload_does_not_fire() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<OverlayCapture>()
            .init_resource::<DeepProbeState>()
            .init_resource::<DeepProbeOpen>()
            .add_systems(PreUpdate, handle_hotkeys);

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::F9);
        app.update();

        assert!(app.world().resource::<DeepProbeState>().open);
        assert!(app.world().resource::<DeepProbeOpen>().0);
        assert!(app.world().resource::<OverlayCapture>().0);
        assert!(
            !app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::F9),
            "F9 must be consumed so QuickLoad does not trigger"
        );

        // Esc closes cleanly.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        assert!(!app.world().resource::<DeepProbeState>().open);
    }

    #[test]
    fn shift_f9_toggles_live_mode_without_opening_window() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<OverlayCapture>()
            .init_resource::<DeepProbeState>()
            .init_resource::<DeepProbeOpen>()
            .add_systems(PreUpdate, handle_hotkeys);

        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::ShiftLeft);
        keys.press(KeyCode::F9);
        app.update();

        let st = app.world().resource::<DeepProbeState>();
        assert!(!st.open);
        assert!(matches!(st.pending_actions.as_slice(), [ProbeAction::StartLive]));
    }

    #[test]
    fn tab_name_parser_covers_all_tabs() {
        for &tab in ProbeTab::ALL {
            assert!(!tab.label().is_empty());
        }
        assert_eq!(ProbeTab::from_name("sweep"), Some(ProbeTab::Sweep));
        assert_eq!(ProbeTab::from_name("forever"), Some(ProbeTab::Forever));
        assert_eq!(ProbeTab::from_name("scripts"), Some(ProbeTab::ScriptsMods));
    }

    #[test]
    fn live_window_quantiles_match_rolling_bucket_not_stale_session_spike() {
        let mut cap = CaptureSession {
            active: true,
            live: true,
            ..Default::default()
        };
        // Earlier session had a huge 80 ms spike, but the newest 1 s bucket is clean 8 ms frames.
        cap.hist.push(80.0);
        for _ in 0..50 {
            cap.hist.push(8.0);
        }
        let mut b = SecBucket::default();
        for _ in 0..60 {
            b.frames += 1;
            b.frame_ms_sum += 8.0;
            b.frame_ms_max = 8.5;
            b.frame_times.push(8.0);
            b.main_sum += 4.0;
            b.main_n += 1;
        }
        cap.buckets.push_back(b);

        let lv_1s = build_live_view(&cap, LiveWindow::Sec1);
        assert!(lv_1s.low_1pct_ms <= lv_1s.max_ms, "1% low ({}) must never exceed window max ({})", lv_1s.low_1pct_ms, lv_1s.max_ms);
        assert!((lv_1s.p50_ms - 8.0).abs() < 0.01);
        assert!((lv_1s.main_ms - 4.0).abs() < 0.01);
    }

    #[test]
    fn deep_probe_plugin_systems_run_without_ecs_conflicts() {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<OverlayCapture>()
            .init_resource::<DeepProbeProfilerDemand>()
            .init_resource::<ProfilerSnapshot>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .add_message::<bevy::input::mouse::MouseWheel>()
            .add_message::<AppExit>()
            .add_plugins(DeepProbePlugin);

        // Open window, cycle every tab, toggle Live Mode, switch LiveWindow, stop, close.
        app.world_mut().resource_mut::<DeepProbeState>().open = true;
        app.update();
        assert!(app.world().resource::<DeepProbeOpen>().0);
        assert!(app.world().resource::<OverlayCapture>().0);

        for &tab in ProbeTab::ALL {
            {
                let mut st = app.world_mut().resource_mut::<DeepProbeState>();
                st.active_tab = tab;
                st.ui_rev = st.ui_rev.wrapping_add(1);
            }
            app.update();
        }

        // Start Live, switch window, then stop cleanly.
        app.world_mut().resource_mut::<DeepProbeState>().pending_actions.push(ProbeAction::StartLive);
        app.update();
        assert!(app.world().resource::<DeepProbeState>().is_live());
        app.world_mut()
            .resource_mut::<DeepProbeState>()
            .pending_actions
            .push(ProbeAction::SetLiveWindow(LiveWindow::Sec1));
        app.update();
        assert_eq!(app.world().resource::<DeepProbeState>().live_view.window_label, "1 s");
        app.world_mut().resource_mut::<DeepProbeState>().pending_actions.push(ProbeAction::StopCapture);
        app.update();
        assert!(!app.world().resource::<DeepProbeState>().is_capturing());
    }
}
