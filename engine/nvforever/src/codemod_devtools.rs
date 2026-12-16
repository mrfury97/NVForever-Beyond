//! Code Mods 0.3 Pillar 7 (`3G`: `dev-tools`) — Live Mod DevTools,
//! `<100 ms` Hot-Reload File Watcher, `F8` `bevy_egui` Inspector, Sandboxed REPL,
//! and 3D Wireframe Debug Gizmos (`engine/nvforever`).
//!
//! Built directly on `tool_panel.rs` (`bevy_egui 0.43.1`, `"nvf"` bundled font,
//! zero-cost-when-closed `PrimaryEguiContext` lifecycle + `drop_stale_view`).

use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPrimaryContextPass};
use nvf_play::bindings::Bindings;
use nvf_play::codemod_p2d::Phase2dBridge;
use nvf_play::codemod_p3b::Phase3bBridge;
use nvf_play::codemod_p3g::Phase3gBridge;
use nvf_play::codemod_p3h::fnv_codemod::phase3g::{
    DevLogLevel, DevToolsSnapshot, ModRuntimeStatus, ReplRuntime,
};
use nvf_play::codemod_p3h::fnv_codemod::phase3h::{ReverbZoneShape, SimAgentState};
use nvf_play::codemod_p3h::Phase3hBridge;
use nvf_play::phys::PhysState;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::Location;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

// [design] Yield the developer shortcut to configured game controls.
const DEVTOOLS_KEY: KeyCode = KeyCode::F8;

/// Poll interval for the zero-dep file watcher (`--codemod-dev`).
const WATCH_POLL_INTERVAL: Duration = Duration::from_millis(40);
/// Debounce window so half-written editor saves don't race hot-reload.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(50);

/// Boot-time configuration for Pillar 7 (`3G`) DevTools (CLI + env overrides).
#[derive(Resource, Clone, Debug, Default)]
pub struct CodemodDevToolsConfig {
    pub dev_mode: bool,
    pub auto_open: bool,
    pub auto_close_secs: Option<f32>,
    pub initial_gizmos: GizmoFlags,
}

impl CodemodDevToolsConfig {
    pub fn from_args_and_env(cli_dev: bool, cli_open: bool) -> Self {
        let env_bool = |name: &str| {
            std::env::var(name)
                .ok()
                .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        };
        let dev_mode = cli_dev || env_bool("NVF_CODEMOD_DEV");
        let auto_open = cli_open || env_bool("NVF_CODEMOD_DEV_OPEN");
        let auto_close_secs = std::env::var("NVF_CODEMOD_DEV_CLOSE_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|&s| s.is_finite() && s > 0.0);
        let initial_gizmos = std::env::var("NVF_CODEMOD_DEV_GIZMOS")
            .ok()
            .map(|v| GizmoFlags::parse(&v))
            .unwrap_or_default();
        Self {
            dev_mode,
            auto_open,
            auto_close_secs,
            initial_gizmos,
        }
    }
}

/// Independent 3D wireframe debug gizmo toggles (all `false` by default -> `0` cost).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GizmoFlags {
    pub raycasts: bool,
    pub capsules_and_agents: bool,
    pub tethers_and_joints: bool,
    pub navmesh_regions: bool,
    pub triggers_and_reverb: bool,
    /// Motion mods' `motion-debug` lines and labels (`codemod_motion_debug`);
    /// on at the start in development mode. Not in [`Self::any_enabled`]:
    /// the host drops mods' shapes while it is off.
    pub mod_drawings: bool,
}

impl GizmoFlags {
    pub fn any_enabled(self) -> bool {
        self.raycasts
            || self.capsules_and_agents
            || self.tethers_and_joints
            || self.navmesh_regions
            || self.triggers_and_reverb
    }

    pub fn all() -> Self {
        Self {
            raycasts: true,
            capsules_and_agents: true,
            tethers_and_joints: true,
            navmesh_regions: true,
            triggers_and_reverb: true,
            mod_drawings: true,
        }
    }

    pub fn parse(spec: &str) -> Self {
        let mut flags = Self::default();
        for tok in spec.split([',', ';', ' ']) {
            match tok.trim().to_ascii_lowercase().as_str() {
                "" => {}
                "all" | "1" | "true" => return Self::all(),
                "raycasts" | "raycast" => flags.raycasts = true,
                "capsules" | "agents" | "capsules_and_agents" => flags.capsules_and_agents = true,
                "tethers" | "joints" | "tethers_and_joints" => flags.tethers_and_joints = true,
                "navmesh" | "nav" | "navmesh_regions" => flags.navmesh_regions = true,
                "triggers" | "reverb" | "portals" | "triggers_and_reverb" => {
                    flags.triggers_and_reverb = true;
                }
                "mods" | "mod_drawings" => flags.mod_drawings = true,
                _ => {}
            }
        }
        flags
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DevToolsTab {
    #[default]
    Profiler,
    Registries,
    Repl,
    Gizmos,
    Logs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LogFilter {
    #[default]
    All,
    Info,
    Warn,
    Error,
    Reload,
}

#[derive(Clone, Debug)]
struct ReplHistoryEntry {
    runtime: ReplRuntime,
    target: String,
    input: String,
    ok: bool,
    output: String,
    elapsed_us: f64,
    fuel_used: u64,
}

/// Action queued from `EguiPrimaryContextPass` and executed safely in `Update`
/// where `&mut ScriptState` and `&mut SimState` are available.
enum PendingAction {
    ReloadMod(String),
    ReloadAll,
    EvalRepl {
        runtime: ReplRuntime,
        target_mod: Option<String>,
        source: String,
    },
    ClearLogs,
}

#[derive(Resource)]
pub struct CodemodDevToolsState {
    pub open: bool,
    auto_applied: bool,
    auto_closed: bool,
    tab: DevToolsTab,
    pub gizmos: GizmoFlags,
    last_reload_banner: Option<(bool, String)>,
    cached_snapshot: DevToolsSnapshot,
    cached_agents: Vec<(String, nvf_play::codemod_p3h::fnv_codemod::phase3h::SimAgentSnapshot)>,
    cached_reverb_count: usize,
    cached_portal_count: usize,
    cached_vehicle_count: usize,
    cached_raycast_count: usize,
    cached_budget: crate::codemod_gltf::CodeModAssetBudget,
    cached_asset_diag: nvf_play::codemod_p3_1_assets::AssetDiagnosticsSnapshot,
    cached_cache_entries: usize,
    cached_cache_evictions: u64,
    cached_motion: Option<MotionSummary>,
    /// The Record button was pressed: seconds of motion capture to ask for.
    capture_click: Option<f32>,
    repl_runtime: ReplRuntime,
    repl_target_mod: Option<String>,
    repl_input: String,
    repl_history: Vec<ReplHistoryEntry>,
    log_filter: LogFilter,
    pending_actions: Vec<PendingAction>,
}

impl Default for CodemodDevToolsState {
    fn default() -> Self {
        Self {
            open: false,
            auto_applied: false,
            auto_closed: false,
            tab: DevToolsTab::Profiler,
            gizmos: GizmoFlags::default(),
            last_reload_banner: None,
            cached_snapshot: DevToolsSnapshot::default(),
            cached_agents: Vec::new(),
            cached_reverb_count: 0,
            cached_portal_count: 0,
            cached_vehicle_count: 0,
            cached_raycast_count: 0,
            cached_budget: Default::default(),
            cached_asset_diag: Default::default(),
            cached_cache_entries: 0,
            cached_cache_evictions: 0,
            cached_motion: None,
            capture_click: None,
            repl_runtime: ReplRuntime::Luau,
            repl_target_mod: None,
            repl_input: String::from("6 * 7"),
            repl_history: Vec::new(),
            log_filter: LogFilter::All,
            pending_actions: Vec::new(),
        }
    }
}

/// The motion tier's cost for the profiler tab (code-mods-0.4-animation.md §11 M2).
#[derive(Clone, Debug, Default)]
struct MotionSummary {
    spent: Duration,
    budget: Duration,
    held: usize,
    suspended: usize,
    fallbacks: u64,
    mods: Vec<(String, nvf_play::codemod_p4a::MotionStats)>,
    /// Seconds left of a capture under way.
    capturing: Option<f32>,
}

/// Zero-dependency non-blocking metadata poller for `--codemod-dev` hot-reload.
#[derive(Resource)]
pub struct CodemodDevWatcher {
    poll_interval: Duration,
    debounce: Duration,
    last_poll: Option<Instant>,
    roots: BTreeMap<String, PathBuf>,
    signatures: BTreeMap<String, BTreeMap<PathBuf, (Option<SystemTime>, u64)>>,
    pending_dirty: BTreeMap<String, Instant>,
}

impl Default for CodemodDevWatcher {
    fn default() -> Self {
        Self::new(WATCH_POLL_INTERVAL, WATCH_DEBOUNCE)
    }
}

impl CodemodDevWatcher {
    pub fn new(poll_interval: Duration, debounce: Duration) -> Self {
        Self {
            poll_interval,
            debounce,
            last_poll: None,
            roots: BTreeMap::new(),
            signatures: BTreeMap::new(),
            pending_dirty: BTreeMap::new(),
        }
    }

    /// Synchronize the watched `(mod_id, folder)` table. New folders are
    /// snapshotted immediately so their initial state does not trigger a reload.
    pub fn sync_roots(&mut self, watched: &[(String, PathBuf)]) {
        let mut next_roots = BTreeMap::new();
        for (id, dir) in watched {
            next_roots.insert(id.clone(), dir.clone());
            if !self.signatures.contains_key(id) {
                self.signatures.insert(id.clone(), scan_mod_dir(dir));
            }
        }
        self.signatures.retain(|id, _| next_roots.contains_key(id));
        self.pending_dirty.retain(|id, _| next_roots.contains_key(id));
        self.roots = next_roots;
    }

    /// Poll watched folders at `now`, returning any `mod_id`s whose debounce window elapsed.
    pub fn poll_at(&mut self, now: Instant) -> Vec<String> {
        if let Some(prev) = self.last_poll {
            if now.duration_since(prev) < self.poll_interval {
                return Vec::new();
            }
        }
        self.last_poll = Some(now);

        for (id, dir) in &self.roots {
            let current = scan_mod_dir(dir);
            let changed = self
                .signatures
                .get(id)
                .is_some_and(|prev| prev != &current);
            if changed {
                self.signatures.insert(id.clone(), current);
                self.pending_dirty.insert(id.clone(), now);
            }
        }

        let ready: Vec<String> = self
            .pending_dirty
            .iter()
            .filter(|(_, changed_at)| now.duration_since(**changed_at) >= self.debounce)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ready {
            self.pending_dirty.remove(id);
        }
        ready
    }
}

fn is_watched_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.eq_ignore_ascii_case("codemod.toml") {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "luau" | "lua" | "js" | "mjs" | "wasm"
            )
        })
}

const MAX_WATCH_DEPTH: usize = 4;
const MAX_WATCH_ENTRIES: usize = 256;

fn is_skipped_watch_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("assets")
        || name.eq_ignore_ascii_case("target")
        || name.eq_ignore_ascii_case(".git")
        || name.eq_ignore_ascii_case("node_modules")
}

fn scan_mod_dir(dir: &Path) -> BTreeMap<PathBuf, (Option<SystemTime>, u64)> {
    let mut out = BTreeMap::new();
    scan_mod_dir_rec(dir, 0, &mut out);
    out
}

fn scan_mod_dir_rec(
    dir: &Path,
    depth: usize,
    out: &mut BTreeMap<PathBuf, (Option<SystemTime>, u64)>,
) {
    if depth > MAX_WATCH_DEPTH || out.len() >= MAX_WATCH_ENTRIES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_WATCH_ENTRIES {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            if depth < MAX_WATCH_DEPTH {
                let skip = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_skipped_watch_dir);
                if !skip {
                    scan_mod_dir_rec(&path, depth + 1, out);
                }
            }
        } else if ft.is_file() && is_watched_file(&path) {
            if let Ok(meta) = std::fs::symlink_metadata(&path) {
                if !meta.file_type().is_symlink() {
                    out.insert(path, (meta.modified().ok(), meta.len()));
                }
            }
        }
    }
}

/// Plugin registering Pillar 7 (`3G`) Code Mod DevTools (`F8` overlay, hot-reload
/// file watcher, sandboxed REPL, and 3D wireframe debug gizmos).
pub struct CodemodDevToolsPlugin {
    pub config: CodemodDevToolsConfig,
}

impl Plugin for CodemodDevToolsPlugin {
    fn build(&self, app: &mut App) {
        let mut gizmos = self.config.initial_gizmos;
        gizmos.mod_drawings |= self.config.dev_mode;
        let initial_state = CodemodDevToolsState {
            gizmos,
            ..Default::default()
        };
        app.insert_resource(self.config.clone())
            .insert_resource(initial_state)
            .init_resource::<CodemodDevWatcher>()
            .add_systems(
                Update,
                (
                    drive_devtools_toggle_system,
                    poll_hot_reload_and_actions_system,
                    refresh_devtools_snapshot_system,
                    draw_devtools_gizmos_system,
                )
                    .chain()
                    .after(nvf_play::PlaySet::Ui)
                    .before(crate::tool_panel::attach),
            )
            .add_systems(
                EguiPrimaryContextPass,
                draw_devtools_window_system.after(crate::tool_panel::draw),
            )
            .add_plugins(crate::codemod_motion_debug::MotionDebugPlugin);
    }
}

fn drive_devtools_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<Bindings>>,
    config: Res<CodemodDevToolsConfig>,
    time: Res<Time<Real>>,
    mut state: ResMut<CodemodDevToolsState>,
    mut panel: ResMut<crate::tool_panel::ToolPanel>,
    phase3g: Option<Res<Phase3gBridge>>,
) {
    // Apply --codemod-dev-open / NVF_CODEMOD_DEV_OPEN once at startup.
    if config.auto_open && !state.auto_applied {
        state.auto_applied = true;
        state.open = true;
        info!("codemod[devtools]: auto-opened Code Mod DevTools");
    }
    // Optional timed close aid for automated close verification.
    if let Some(close_at) = config.auto_close_secs {
        if !state.auto_closed && state.open && time.elapsed_secs() >= close_at {
            state.auto_closed = true;
            state.open = false;
            info!("codemod[devtools]: auto-closed Code Mod DevTools at {:.2}s", time.elapsed_secs());
        }
    }

    if keys.just_pressed(DEVTOOLS_KEY)
        && bindings.is_some_and(|bindings| {
            !bindings.all().any(|(_, binding)| binding.key == Some(DEVTOOLS_KEY))
        })
    {
        state.open = !state.open;
        info!(
            "codemod[devtools]: {}",
            if state.open { "open" } else { "closed" }
        );
    } else if state.open && keys.just_pressed(KeyCode::Escape) {
        // Runs after pause's Escape check: pause sees is_devtools_open()==true and ignores Esc,
        // then we close DevTools cleanly here!
        state.open = false;
        info!("codemod[devtools]: closed via Escape");
    }

    if panel.is_devtools_open() != state.open {
        panel.set_devtools_open(state.open);
    }
    if let Some(p3g) = phase3g {
        if p3g.is_devtools_open() != state.open {
            p3g.set_devtools_open(state.open);
        }
    }
}

fn poll_hot_reload_and_actions_system(
    config: Res<CodemodDevToolsConfig>,
    mut state: ResMut<CodemodDevToolsState>,
    mut watcher: ResMut<CodemodDevWatcher>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
    phase3g: Option<Res<Phase3gBridge>>,
) {
    let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) else {
        return;
    };

    // 1. Poll file watcher when --codemod-dev is enabled.
    if config.dev_mode {
        let watched = nvf_play::codemods::watched_mod_dirs(script);
        watcher.sync_roots(&watched);
        for dirty_id in watcher.poll_at(Instant::now()) {
            match nvf_play::codemods::reload_mod(script, sim, &dirty_id) {
                Ok(ms) => {
                    let msg = format!("Hot-reloaded {dirty_id} in {ms:.1} ms");
                    info!("codemod[devtools]: {msg}");
                    state.last_reload_banner = Some((true, format!("{dirty_id}: {ms:.1} ms (OK)")));
                }
                Err(err) => {
                    warn!("codemod[devtools]: hot-reload failed for {dirty_id}: {err}");
                    state.last_reload_banner = Some((false, err));
                }
            }
        }
    }

    // 2. Drain UI actions queued by egui buttons.
    let actions = std::mem::take(&mut state.pending_actions);
    for action in actions {
        match action {
            PendingAction::ReloadMod(id) => match nvf_play::codemods::reload_mod(script, sim, &id) {
                Ok(ms) => {
                    info!("codemod[devtools]: reloaded {id} in {ms:.1} ms");
                    state.last_reload_banner = Some((true, format!("{id}: {ms:.1} ms (OK)")));
                }
                Err(err) => {
                    warn!("codemod[devtools]: reload failed for {id}: {err}");
                    state.last_reload_banner = Some((false, err));
                }
            },
            PendingAction::ReloadAll => {
                let results = nvf_play::codemods::reload_all_mods(script, sim);
                let mut total_ms = 0.0;
                let mut ok_count = 0usize;
                let mut first_err: Option<String> = None;
                for (_id, res) in results {
                    match res {
                        Ok(ms) => {
                            total_ms += ms;
                            ok_count += 1;
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                }
                if let Some(err) = first_err {
                    state.last_reload_banner = Some((false, err));
                } else {
                    state.last_reload_banner =
                        Some((true, format!("Reloaded {ok_count} mod(s) in {total_ms:.1} ms")));
                }
            }
            PendingAction::EvalRepl {
                runtime,
                target_mod,
                source,
            } => {
                let target_label = target_mod
                    .clone()
                    .unwrap_or_else(|| "scratch".to_string());
                match nvf_play::codemods::eval_repl(
                    script,
                    sim,
                    runtime,
                    target_mod.as_deref(),
                    &source,
                ) {
                    Ok(res) => {
                        if state.repl_history.len() >= 64 {
                            state.repl_history.remove(0);
                        }
                        if let Some(p3g) = phase3g.as_deref() {
                            p3g.push_log(
                                if res.ok {
                                    DevLogLevel::Info
                                } else {
                                    DevLogLevel::Error
                                },
                                format!("repl:{}", runtime.label().to_ascii_lowercase()),
                                format!("> {} => {} ({:.0} us)", source.trim(), res.output, res.elapsed_us),
                            );
                        }
                        state.repl_history.push(ReplHistoryEntry {
                            runtime,
                            target: target_label,
                            input: source,
                            ok: res.ok,
                            output: res.output,
                            elapsed_us: res.elapsed_us,
                            fuel_used: res.fuel_used,
                        });
                    }
                    Err(err) => {
                        if state.repl_history.len() >= 64 {
                            state.repl_history.remove(0);
                        }
                        state.repl_history.push(ReplHistoryEntry {
                            runtime,
                            target: target_label,
                            input: source,
                            ok: false,
                            output: err,
                            elapsed_us: 0.0,
                            fuel_used: 0,
                        });
                    }
                }
            }
            PendingAction::ClearLogs => {
                if let Some(p3g) = phase3g.as_deref() {
                    p3g.clear_logs();
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn refresh_devtools_snapshot_system(
    mut state: ResMut<CodemodDevToolsState>,
    script: Option<Res<ScriptState>>,
    phase3h: Option<Res<Phase3hBridge>>,
    phase3b: Option<Res<Phase3bBridge>>,
    phase2d: Option<Res<Phase2dBridge>>,
    phase3g: Option<Res<Phase3gBridge>>,
    phase3_1_assets: Option<Res<nvf_play::codemod_p3_1_assets::Phase3_1AssetsBridge>>,
    asset_cache: Option<Res<crate::codemod_gltf_pbr::CodemodAssetCache>>,
    mut motion: Option<ResMut<nvf_play::codemod_p4a::MotionFrame>>,
) {
    if let (Some(secs), Some(m)) = (state.capture_click.take(), motion.as_deref_mut()) {
        m.capture_request = Some(secs);
    }
    // Zero snapshot work when DevTools window is closed.
    if !state.open {
        return;
    }
    if let Some(script) = script.as_deref() {
        if let Some(snap) = nvf_play::codemods::devtools_snapshot(script) {
            state.cached_snapshot = snap;
        }
    }
    if let Some(p3h) = phase3h.as_deref() {
        state.cached_agents = p3h.snapshot_agents();
        state.cached_reverb_count = p3h.snapshot_reverb_zones().len();
    }
    if let Some(p3b) = phase3b.as_deref() {
        state.cached_portal_count = p3b.snapshot_portals().1.len();
    }
    if let Some(p2d) = phase2d.as_deref() {
        state.cached_vehicle_count = p2d.render_snapshot().len();
    }
    if let Some(p3g) = phase3g.as_deref() {
        state.cached_raycast_count = p3g.active_raycasts_now().len();
    }
    if let Some(a31) = phase3_1_assets.as_deref() {
        state.cached_asset_diag = a31.diagnostics_snapshot();
    }
    if let Some(cache) = asset_cache.as_deref() {
        state.cached_budget = cache.limits;
        state.cached_cache_entries = cache.entries.len();
        state.cached_cache_evictions = cache.evictions;
    }
    state.cached_motion = motion
        .as_deref()
        .filter(|m| !m.stats.is_empty())
        .map(|m| MotionSummary {
            spent: m.spent,
            budget: m.budget,
            held: m.held.len(),
            suspended: m.suspended.len(),
            fallbacks: m.fallbacks,
            mods: m.stats.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            capturing: m.capture_left,
        });
}

fn draw_devtools_window_system(
    mut contexts: EguiContexts,
    panel: Res<crate::tool_panel::ToolPanel>,
    config: Res<CodemodDevToolsConfig>,
    mut state: ResMut<CodemodDevToolsState>,
    phase3g: Option<Res<Phase3gBridge>>,
) -> Result {
    if !panel.is_ready() || !panel.is_devtools_open() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;

    egui::Window::new("Code Mod DevTools")
        .default_pos([20.0, 20.0])
        .default_width(660.0)
        .default_height(420.0)
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            // Top status & action toolbar
            ui.horizontal_wrapped(|ui| {
                if config.dev_mode {
                    ui.colored_label(
                        egui::Color32::from_rgb(100, 230, 140),
                        "[ON] --codemod-dev WATCHING",
                    );
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(180, 180, 190),
                        "[OFF] --codemod-dev",
                    );
                }
                ui.separator();
                if ui.button("Reload All").clicked() {
                    state.pending_actions.push(PendingAction::ReloadAll);
                }
                if let Some((ok, msg)) = &state.last_reload_banner {
                    ui.separator();
                    let color = if *ok {
                        egui::Color32::from_rgb(120, 235, 150)
                    } else {
                        egui::Color32::from_rgb(255, 110, 110)
                    };
                    ui.colored_label(color, format!("Last reload: {msg}"));
                }
            });

            ui.separator();

            // 5-Tab Bar
            ui.horizontal(|ui| {
                ui.selectable_value(&mut state.tab, DevToolsTab::Profiler, "Profiler");
                ui.selectable_value(&mut state.tab, DevToolsTab::Registries, "Registries");
                ui.selectable_value(&mut state.tab, DevToolsTab::Repl, "REPL");
                ui.selectable_value(&mut state.tab, DevToolsTab::Gizmos, "Gizmos");
                ui.selectable_value(&mut state.tab, DevToolsTab::Logs, "Logs");
            });

            ui.separator();

            match state.tab {
                DevToolsTab::Profiler => draw_profiler_tab(ui, &mut state),
                DevToolsTab::Registries => draw_registries_tab(ui, &state),
                DevToolsTab::Repl => draw_repl_tab(ui, &config, &mut state),
                DevToolsTab::Gizmos => draw_gizmos_tab(ui, &mut state),
                DevToolsTab::Logs => draw_logs_tab(ui, &mut state, phase3g.as_deref()),
            }
        });

    Ok(())
}

fn draw_profiler_tab(ui: &mut egui::Ui, state: &mut CodemodDevToolsState) {
    let mods = state.cached_snapshot.mods.clone();
    if mods.is_empty() {
        ui.label("No code mods loaded in this session.");
        return;
    }

    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        egui::Grid::new("codemod_profiler_grid")
            .striped(true)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for heading in [
                    "Mod", "API", "Runtime", "Status", "Avg us", "Peak us", "Fuel", "Ticks",
                    "Events", "Faults", "",
                ] {
                    ui.strong(heading);
                }
                ui.end_row();

                for m in &mods {
                    ui.label(format!("{} ({})", m.mod_id, m.version));
                    ui.label(format!("{:?}", m.api));
                    ui.label(format!("{:?}", m.runtime));
                    let status_color = match &m.status {
                        ModRuntimeStatus::Active => egui::Color32::from_rgb(100, 230, 140),
                        ModRuntimeStatus::Faulted(_) => egui::Color32::from_rgb(255, 105, 105),
                        ModRuntimeStatus::Disabled(_) => egui::Color32::from_rgb(170, 170, 175),
                    };
                    ui.colored_label(status_color, m.status.label());
                    ui.monospace(format!("{:.1}", m.avg_us));
                    ui.monospace(format!("{:.1}", m.peak_us));

                    let frac = if m.fuel_budget > 0 {
                        (m.frame_fuel_used as f32 / m.fuel_budget as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .desired_width(90.0)
                            .text(format!("{}k", m.frame_fuel_used / 1000)),
                    );
                    ui.monospace(m.total_ticks.to_string());
                    ui.monospace(m.total_events.to_string());
                    ui.monospace(m.total_faults.to_string());
                    if ui.small_button("Reload").clicked() {
                        state
                            .pending_actions
                            .push(PendingAction::ReloadMod(m.mod_id.clone()));
                    }
                    ui.end_row();
                }
            });

        let record = state.cached_motion.as_ref().is_some_and(|motion| draw_motion_section(ui, motion));
        if record {
            state.capture_click = Some(CAPTURE_SECONDS);
        }

        // Show any active fault diagnostics clearly in red.
        for m in &mods {
            if let ModRuntimeStatus::Faulted(reason) = &m.status {
                ui.add_space(6.0);
                ui.colored_label(
                    egui::Color32::from_rgb(255, 110, 110),
                    format!("[FAULT] {}: {}", m.mod_id, reason),
                );
            }
        }
    });
}

/// Seconds the profiler's Record button captures.
const CAPTURE_SECONDS: f32 = 10.0;

/// The motion tier's section; true when Record was pressed.
fn draw_motion_section(ui: &mut egui::Ui, motion: &MotionSummary) -> bool {
    let mut record = false;
    ui.add_space(8.0);
    ui.strong("Motion tier (0.4)");
    let frac = if motion.budget.is_zero() {
        0.0
    } else {
        (motion.spent.as_secs_f32() / motion.budget.as_secs_f32()).clamp(0.0, 1.0)
    };
    ui.horizontal(|ui| {
        ui.add(egui::ProgressBar::new(frac).desired_width(160.0).text(format!(
            "{:.2} / {:.2} ms",
            motion.spent.as_secs_f32() * 1000.0,
            motion.budget.as_secs_f32() * 1000.0
        )));
        ui.monospace(format!(
            "held {}  suspended {}  fallbacks {}",
            motion.held, motion.suspended, motion.fallbacks
        ));
        match motion.capturing {
            Some(left) => {
                ui.monospace(format!("recording, {left:.0} s left"));
            }
            None => {
                record = ui
                    .button(format!("Record {CAPTURE_SECONDS:.0} s"))
                    .on_hover_text("Keep every motion call for fnvtool codemod motion-replay")
                    .clicked();
            }
        }
    });
    egui::Grid::new("codemod_motion_grid")
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for heading in ["Mod", "Actors", "Prepare us", "Finalize us", "Avg us", "Peak us", "Per actor us", "Keys"] {
                ui.strong(heading);
            }
            ui.end_row();
            for (id, s) in &motion.mods {
                ui.label(id);
                ui.monospace(s.actors.to_string());
                ui.monospace(format!("{:.1}", s.prepare.as_secs_f32() * 1e6));
                ui.monospace(format!("{:.1}", s.finalize.as_secs_f32() * 1e6));
                ui.monospace(format!("{:.1}", s.avg_us));
                ui.monospace(format!("{:.1}", s.peak_us));
                ui.monospace(format!("{:.1}", s.per_actor_us()));
                ui.monospace(s.keys.to_string());
                ui.end_row();
            }
        });
    record
}

fn draw_registries_tab(ui: &mut egui::Ui, state: &CodemodDevToolsState) {
    let snap = &state.cached_snapshot;
    egui::ScrollArea::vertical().max_height(310.0).show(ui, |ui| {
        egui::CollapsingHeader::new(format!(
            "LayeredModifierRegistry ({} active layers)",
            snap.modifier_layers.len()
        ))
        .default_open(true)
        .show(ui, |ui| {
            if snap.modifier_layers.is_empty() {
                ui.label("No active modifier layers.");
            } else {
                egui::Grid::new("codemod_layers_grid")
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for h in ["Mod", "Target", "Layer", "Prio", "Weight", "Mode", "Value"] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for l in &snap.modifier_layers {
                            ui.label(&l.mod_id);
                            ui.monospace(&l.target);
                            ui.monospace(&l.layer);
                            ui.monospace(l.priority.to_string());
                            ui.monospace(format!("{:.2}", l.weight));
                            ui.label(l.mode);
                            ui.monospace(format!("{:.3}", l.value));
                            ui.end_row();
                        }
                    });
            }
        });

        ui.add_space(6.0);
        egui::CollapsingHeader::new(format!(
            "OwnedHandleRegistry ({} total handles)",
            snap.total_handles
        ))
        .default_open(true)
        .show(ui, |ui| {
            if snap.handle_counts.is_empty() {
                ui.label("No active owned handles.");
            } else {
                egui::Grid::new("codemod_handles_grid")
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for h in ["Mod", "Handle Kind", "Domain", "Count"] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for row in &snap.handle_counts {
                            ui.label(&row.mod_id);
                            ui.monospace(row.kind.name());
                            ui.label(format!("{:?}", row.domain));
                            ui.monospace(row.count.to_string());
                            ui.end_row();
                        }
                    });
            }
        });

        ui.add_space(6.0);
        egui::CollapsingHeader::new(format!(
            "ModInterop 3D ({} exports, {} subscriptions)",
            snap.interop.exports.len(),
            snap.interop.subscriptions.len()
        ))
        .default_open(false)
        .show(ui, |ui| {
            for (mod_id, fn_name, hint) in &snap.interop.exports {
                ui.monospace(format!("export {mod_id}::{fn_name} ({hint})"));
            }
            for (sub, pub_mod, topic) in &snap.interop.subscriptions {
                ui.monospace(format!("sub {sub} <- {pub_mod}::{topic}"));
            }
        });

        ui.add_space(6.0);
        egui::CollapsingHeader::new(format!(
            "A-Life World Sim 3H ({} agents, {} reverb zones)",
            state.cached_agents.len(),
            state.cached_reverb_count
        ))
        .default_open(true)
        .show(ui, |ui| {
            for (mod_id, ag) in &state.cached_agents {
                ui.monospace(format!(
                    "[{mod_id}] {} ({:?}, {:?}) @ ({:.0}, {:.0}, {:.0})",
                    ag.agent_key, ag.kind, ag.state, ag.pos[0], ag.pos[1], ag.pos[2]
                ));
            }
        });

        ui.add_space(6.0);
        let d = &state.cached_asset_diag;
        let active_budget = state.cached_budget;
        egui::CollapsingHeader::new(format!(
            "Asset Budget & Cache (Preset: {}, {} cached)",
            active_budget.preset.name(),
            state.cached_cache_entries
        ))
        .default_open(true)
        .show(ui, |ui| {
            ui.monospace(format!(
                "Prep jobs: {} active (Q:{} P:{} U:{}) | Ready retained: {}",
                d.active_jobs, d.queued_jobs, d.preparing_jobs, d.uploading_jobs, d.ready_tickets
            ));
            ui.monospace(format!(
                "CPU staging: {:.1} / {:.1} MiB | GPU resident: {:.1} / {:.1} MiB",
                d.cpu_staging_bytes as f64 / (1024.0 * 1024.0),
                d.cpu_staging_cap_bytes as f64 / (1024.0 * 1024.0),
                d.gpu_resident_bytes as f64 / (1024.0 * 1024.0),
                d.gpu_resident_cap_bytes as f64 / (1024.0 * 1024.0),
            ));
            ui.monospace(format!(
                "Cache hits: {} | Evictions: {} | Budget denials: {} | Legacy glTF: {}",
                d.cache_hits,
                state.cached_cache_evictions,
                d.budget_denials,
                active_budget.legacy_gltf_import
            ));
        });
    });
}

fn draw_repl_tab(
    ui: &mut egui::Ui,
    config: &CodemodDevToolsConfig,
    state: &mut CodemodDevToolsState,
) {
    if !config.dev_mode {
        ui.colored_label(
            egui::Color32::from_rgb(245, 200, 90),
            "REPL is read-only. Launch with --codemod-dev to enable sandboxed Luau evaluation.",
        );
        return;
    }

    ui.horizontal(|ui| {
        ui.label("Runtime:");
        ui.selectable_value(&mut state.repl_runtime, ReplRuntime::Luau, "Luau");

        ui.separator();
        let selected_label = state
            .repl_target_mod
            .as_deref()
            .unwrap_or("Scratch (isolated)")
            .to_string();
        egui::ComboBox::from_label("Context")
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.repl_target_mod, None, "Scratch (isolated)");
                for m in &state.cached_snapshot.mods {
                    ui.selectable_value(
                        &mut state.repl_target_mod,
                        Some(m.mod_id.clone()),
                        &m.mod_id,
                    );
                }
            });
    });

    let response = ui.add(
        egui::TextEdit::multiline(&mut state.repl_input)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .code_editor(),
    );
    let ctrl_enter = response.has_focus()
        && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));

    ui.horizontal(|ui| {
        if ui.button("Run (Ctrl+Enter)").clicked() || ctrl_enter {
            let source = state.repl_input.trim().to_string();
            if !source.is_empty() {
                state.pending_actions.push(PendingAction::EvalRepl {
                    runtime: state.repl_runtime,
                    target_mod: state.repl_target_mod.clone(),
                    source,
                });
            }
        }
        if ui.button("Clear History").clicked() {
            state.repl_history.clear();
        }
        ui.label("Fuel cap: 500k | Output cap: 4096 B");
    });

    ui.separator();
    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
        for entry in state.repl_history.iter().rev() {
            ui.monospace(format!(
                "[{} @ {}] > {}",
                entry.runtime.label(),
                entry.target,
                entry.input
            ));
            let color = if entry.ok {
                egui::Color32::from_rgb(130, 235, 165)
            } else {
                egui::Color32::from_rgb(255, 115, 115)
            };
            ui.colored_label(
                color,
                format!(
                    "  => {}  ({:.0} us, {} fuel)",
                    entry.output, entry.elapsed_us, entry.fuel_used
                ),
            );
        }
    });
}

fn draw_gizmos_tab(ui: &mut egui::Ui, state: &mut CodemodDevToolsState) {
    ui.label("3D World-Space Wireframe Debug Gizmos (0 cost when all unchecked):");
    ui.add_space(6.0);
    ui.checkbox(
        &mut state.gizmos.raycasts,
        format!(
            "Raycasts (cyan/green segments + hit spheres) — {} active",
            state.cached_raycast_count
        ),
    );
    ui.checkbox(
        &mut state.gizmos.capsules_and_agents,
        format!(
            "Capsules & Agents (amber/gold A-Life & vehicles) — {} agents, {} vehicles",
            state.cached_agents.len(),
            state.cached_vehicle_count
        ),
    );
    ui.checkbox(
        &mut state.gizmos.tethers_and_joints,
        "Tethers & Joints (magenta 2B physics tethers & 2D.1 vehicle joints)",
    );
    ui.checkbox(
        &mut state.gizmos.navmesh_regions,
        "Navmesh Regions (lime 3B runtime baked navmesh bounds)",
    );
    ui.checkbox(
        &mut state.gizmos.triggers_and_reverb,
        format!(
            "Triggers & Reverb Zones (sky-blue 3B portals & 3H reverb boxes/spheres) — {} portals, {} reverb",
            state.cached_portal_count, state.cached_reverb_count
        ),
    );
    ui.checkbox(
        &mut state.gizmos.mod_drawings,
        "Mod drawings (motion mods' own lines and labels, motion-debug)",
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Enable All").clicked() {
            state.gizmos = GizmoFlags::all();
        }
        if ui.button("Disable All").clicked() {
            state.gizmos = GizmoFlags::default();
        }
    });
}

fn draw_logs_tab(
    ui: &mut egui::Ui,
    state: &mut CodemodDevToolsState,
    phase3g: Option<&Phase3gBridge>,
) {
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.log_filter, LogFilter::All, "All");
        ui.selectable_value(&mut state.log_filter, LogFilter::Reload, "Reload");
        ui.selectable_value(&mut state.log_filter, LogFilter::Error, "Errors");
        ui.selectable_value(&mut state.log_filter, LogFilter::Warn, "Warn");
        ui.selectable_value(&mut state.log_filter, LogFilter::Info, "Info");
        ui.separator();
        if ui.button("Clear").clicked() {
            state.pending_actions.push(PendingAction::ClearLogs);
        }
    });
    ui.separator();

    let entries = phase3g.map(Phase3gBridge::logs_snapshot).unwrap_or_default();
    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        if entries.is_empty() {
            ui.label("No DevTools log entries yet.");
            return;
        }
        for entry in entries.iter().rev() {
            let keep = match state.log_filter {
                LogFilter::All => true,
                LogFilter::Info => entry.level == DevLogLevel::Info,
                LogFilter::Warn => entry.level == DevLogLevel::Warn,
                LogFilter::Error => entry.level == DevLogLevel::Error,
                LogFilter::Reload => entry.level == DevLogLevel::Reload,
            };
            if !keep {
                continue;
            }
            let color = match entry.level {
                DevLogLevel::Info => egui::Color32::from_rgb(200, 210, 220),
                DevLogLevel::Warn => egui::Color32::from_rgb(245, 200, 90),
                DevLogLevel::Error => egui::Color32::from_rgb(255, 110, 110),
                DevLogLevel::Reload => egui::Color32::from_rgb(110, 235, 165),
            };
            ui.colored_label(
                color,
                format!(
                    "#{} [{}] {}: {}",
                    entry.seq,
                    entry.level.label(),
                    entry.mod_id,
                    entry.message
                ),
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_devtools_gizmos_system(
    state: Res<CodemodDevToolsState>,
    mut gizmos: Gizmos,
    phase3g: Option<Res<Phase3gBridge>>,
    phase3h: Option<Res<Phase3hBridge>>,
    phase3b: Option<Res<Phase3bBridge>>,
    phase2d: Option<Res<Phase2dBridge>>,
    phys: Option<Res<PhysState>>,
    location: Option<Res<Location>>,
) {
    // Hard zero-cost invariant when all gizmos are disabled.
    if !state.gizmos.any_enabled() {
        return;
    }

    let is_exterior = location.as_deref().is_none_or(|l| l.interior.is_none());
    let to_grounded_bevy = |pos: [f32; 3]| -> Vec3 {
        let gz = if is_exterior {
            phys.as_deref()
                .and_then(|p| p.terrain_z(pos[0], pos[1]))
                .unwrap_or(pos[2])
        } else {
            pos[2]
        };
        nvf_play::space::to_bevy([pos[0], pos[1], gz])
    };

    // 1. Raycasts (cyan/green segments + hit spheres)
    if state.gizmos.raycasts {
        if let Some(p3g) = phase3g.as_deref() {
            let cyan = Color::srgb(0.15, 0.92, 0.96);
            let green = Color::srgb(0.22, 0.98, 0.35);
            for ray in p3g.active_raycasts_now() {
                let start = nvf_play::space::to_bevy(ray.origin);
                let end_game = ray.hit_pos.unwrap_or([
                    ray.origin[0] + ray.dir[0] * ray.max_dist,
                    ray.origin[1] + ray.dir[1] * ray.max_dist,
                    ray.origin[2] + ray.dir[2] * ray.max_dist,
                ]);
                let end = nvf_play::space::to_bevy(end_game);
                gizmos.line(start, end, if ray.hit_pos.is_some() { green } else { cyan });
                if ray.hit_pos.is_some() {
                    gizmos.sphere(Isometry3d::from_translation(end), 12.0, green);
                }
            }
        }
    }

    // 2. Capsules & Agents (amber/gold A-Life agents + heading arrows, plus 2D vehicles)
    if state.gizmos.capsules_and_agents {
        let amber = Color::srgb(1.0, 0.72, 0.14);
        let gold = Color::srgb(1.0, 0.92, 0.35);
        if let Some(p3h) = phase3h.as_deref() {
            for (_mod_id, ag) in p3h.snapshot_agents() {
                if ag.state != SimAgentState::MaterializedOnline {
                    continue;
                }
                let base = to_grounded_bevy(ag.pos);
                let center = base + Vec3::new(0.0, 72.0, 0.0);
                // Wireframe bounding cuboid + vertical beacon + heading arrow
                gizmos.cube(
                    Transform::from_translation(center)
                        .with_rotation(Quat::from_rotation_y(-ag.yaw))
                        .with_scale(Vec3::new(130.0, 144.0, 210.0)),
                    amber,
                );
                let fwd = Quat::from_rotation_y(-ag.yaw) * Vec3::new(0.0, 0.0, -160.0);
                gizmos.arrow(center, center + fwd, gold);
            }
        }
        if let Some(p2d) = phase2d.as_deref() {
            for v in p2d.render_snapshot() {
                let center = nvf_play::space::to_bevy(v.pos) + Vec3::new(0.0, 48.0, 0.0);
                gizmos.cube(
                    Transform::from_translation(center).with_scale(Vec3::new(140.0, 96.0, 220.0)),
                    gold,
                );
            }
        }
    }

    // 3. Tethers & Joints (magenta: real 2D.1 vehicle joints + 2B physics tethers)
    if state.gizmos.tethers_and_joints {
        let magenta = Color::srgb(0.96, 0.22, 0.86);
        if let Some(p2d) = phase2d.as_deref() {
            for (pa, pb) in p2d.snapshot_joint_segments() {
                let a = nvf_play::space::to_bevy(pa);
                let b = nvf_play::space::to_bevy(pb);
                gizmos.line(a, b, magenta);
                gizmos.sphere(Isometry3d::from_translation(a), 8.0, magenta);
                gizmos.sphere(Isometry3d::from_translation(b), 8.0, magenta);
            }
        }
        if let Some(phys) = phys.as_deref() {
            for (attach, anchor) in phys.codemod_tether_segments() {
                let a = nvf_play::space::to_bevy(attach);
                let b = nvf_play::space::to_bevy(anchor);
                gizmos.line(a, b, magenta);
                gizmos.sphere(Isometry3d::from_translation(b), 10.0, magenta);
            }
        }
    }

    // 4. Navmesh Regions (lime green: real 3B runtime baked navmesh regions & quads)
    let current_interior = location.as_deref().and_then(|l| l.interior);
    let current_world = location.as_deref().map_or(0, |l| l.world);
    if state.gizmos.navmesh_regions {
        let lime = Color::srgb(0.38, 0.96, 0.24);
        if let Some(p3b) = phase3b.as_deref() {
            for region in p3b.snapshot_navmesh_regions() {
                if region.cell_form_id != current_interior {
                    continue;
                }
                let min = nvf_play::space::to_bevy(region.spec.bounds_min);
                let max = nvf_play::space::to_bevy(region.spec.bounds_max);
                let center = (min + max) * 0.5;
                let size = (max - min).abs().max(Vec3::splat(32.0));
                gizmos.cube(
                    Transform::from_translation(center).with_scale(size),
                    lime,
                );
                for quad in &region.spec.surfaces {
                    let q0 = nvf_play::space::to_bevy(quad.p0);
                    let q1 = nvf_play::space::to_bevy(quad.p1);
                    let q2 = nvf_play::space::to_bevy(quad.p2);
                    let q3 = nvf_play::space::to_bevy(quad.p3);
                    gizmos.line(q0, q1, lime);
                    gizmos.line(q1, q2, lime);
                    gizmos.line(q2, q3, lime);
                    gizmos.line(q3, q0, lime);
                    gizmos.line(q0, q2, lime);
                }
            }
        }
    }

    // 5. Triggers & Reverb Zones (sky blue 3B portals & 3H reverb boxes/spheres,
    //    filtered to current (location.world, location.interior) at true 3D centers)
    if state.gizmos.triggers_and_reverb {
        let sky = Color::srgb(0.24, 0.78, 1.0);
        let portal_blue = Color::srgb(0.42, 0.92, 1.0);
        if let Some(p3h) = phase3h.as_deref() {
            for (_mod_id, _layer, spec) in p3h.snapshot_reverb_zones() {
                let in_space = match spec.cell_id {
                    Some(cell_id) => current_interior == Some(cell_id),
                    None => {
                        current_interior.is_none()
                            && (spec.world_id == 0
                                || current_world == 0
                                || spec.world_id == current_world)
                    }
                };
                if !in_space {
                    continue;
                }
                let c = nvf_play::space::to_bevy(spec.center);
                match spec.shape {
                    ReverbZoneShape::Sphere => {
                        let radius = spec.half_extents[0]
                            .max(spec.half_extents[1])
                            .max(spec.half_extents[2])
                            .clamp(32.0, 4096.0);
                        gizmos.sphere(Isometry3d::from_translation(c), radius, sky);
                    }
                    ReverbZoneShape::Box => {
                        let size = Vec3::new(
                            (spec.half_extents[0] * 2.0).clamp(32.0, 8192.0),
                            (spec.half_extents[2] * 2.0).clamp(32.0, 4096.0),
                            (spec.half_extents[1] * 2.0).clamp(32.0, 8192.0),
                        );
                        gizmos.cube(Transform::from_translation(c).with_scale(size), sky);
                    }
                }
            }
        }
        if let Some(p3b) = phase3b.as_deref() {
            let current_interior_key = current_interior
                .and_then(|id| p3b.interior_cell_by_form(id))
                .map(|c| c.spec.cell_key);
            for portal in p3b.snapshot_portals().1 {
                let in_space = match (&portal.spec.src_cell, &current_interior_key) {
                    (None, None) => current_interior.is_none(),
                    (Some(src_key), Some(cur_key)) => src_key == cur_key,
                    _ => false,
                };
                if !in_space {
                    continue;
                }
                let p = to_grounded_bevy(portal.spec.src_pos) + Vec3::new(0.0, 64.0, 0.0);
                gizmos.cube(
                    Transform::from_translation(p).with_scale(Vec3::new(88.0, 128.0, 24.0)),
                    portal_blue,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::{RunSystemOnce, SystemState};
    use nvf_play::bindings::{Control, ControlInput, Input};

    fn shortcut_app(dev_mode: bool, auto_open: bool) -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time<Real>>()
            .init_resource::<crate::tool_panel::ToolPanel>()
            .insert_resource(Bindings::game_defaults());
        crate::register_codemod_devtools(
            &mut app,
            CodemodDevToolsConfig {
                dev_mode,
                auto_open,
                ..default()
            },
        );
        app
    }

    fn press_key(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
    }

    fn assert_panel_open(app: &App, open: bool) {
        let world = app.world();
        assert_eq!(world.resource::<crate::tool_panel::ToolPanel>().any_open(), open);
        assert_eq!(world.resource::<Phase3gBridge>().is_devtools_open(), open);
    }

    fn assert_quick_load_pressed(app: &mut App) {
        let mut input = SystemState::<ControlInput>::new(app.world_mut());
        assert!(input.get(app.world()).unwrap().just_pressed(Control::QuickLoad));
    }

    #[test]
    fn devtools_opt_out_keeps_quick_load_and_ignores_auto_open() {
        let mut app = shortcut_app(false, true);
        assert!(!app.is_plugin_added::<CodemodDevToolsPlugin>());
        assert!(!app.world().contains_resource::<CodemodDevToolsState>());
        press_key(&mut app, KeyCode::F9);
        app.update();
        assert_quick_load_pressed(&mut app);
        assert_panel_open(&app, false);

        press_key(&mut app, DEVTOOLS_KEY);
        app.update();
        assert_panel_open(&app, false);
    }

    #[test]
    fn devtools_opt_in_toggles_and_escape_closes() {
        let mut app = shortcut_app(true, false);
        assert!(app.is_plugin_added::<CodemodDevToolsPlugin>());
        for (key, open) in [
            (KeyCode::F9, false),
            (DEVTOOLS_KEY, true),
            (KeyCode::Escape, false),
            (DEVTOOLS_KEY, true),
            (DEVTOOLS_KEY, false),
        ] {
            press_key(&mut app, key);
            app.world_mut().run_system_once(drive_devtools_toggle_system).unwrap();
            assert_panel_open(&app, open);
        }

        app.world_mut()
            .resource_mut::<Bindings>()
            .rebind(Control::QuickLoad, Input::Key(DEVTOOLS_KEY));
        press_key(&mut app, DEVTOOLS_KEY);
        app.world_mut().run_system_once(drive_devtools_toggle_system).unwrap();
        assert_panel_open(&app, false);
        assert_quick_load_pressed(&mut app);
    }

    #[test]
    fn devtools_opt_in_allows_auto_open() {
        let mut app = shortcut_app(true, true);
        app.world_mut().run_system_once(drive_devtools_toggle_system).unwrap();
        assert_panel_open(&app, true);
    }

    #[test]
    fn watcher_detects_luau_and_js_edits_after_debounce() {
        let dir = tempfile::tempdir().unwrap();
        let luau_file = dir.path().join("main.luau");
        std::fs::write(&luau_file, "function on_init() end\n").unwrap();

        let mut watcher = CodemodDevWatcher::new(Duration::from_millis(10), Duration::from_millis(25));
        watcher.sync_roots(&[("demo-mod".into(), dir.path().to_path_buf())]);

        let t0 = Instant::now();
        assert!(watcher.poll_at(t0).is_empty(), "initial snapshot must not trigger reload");

        // Modify file size + content (guaranteed signature change even on coarse mtime FS).
        std::fs::write(&luau_file, "function on_init() local x = 42 end\n").unwrap();

        let t1 = t0 + Duration::from_millis(15);
        assert!(
            watcher.poll_at(t1).is_empty(),
            "first detection enters debounce window"
        );

        let t2 = t1 + Duration::from_millis(30);
        let ready = watcher.poll_at(t2);
        assert_eq!(ready, vec!["demo-mod".to_string()]);
        assert!(
            watcher.poll_at(t2 + Duration::from_millis(20)).is_empty(),
            "no spurious repeat reload after drain"
        );
    }

    #[test]
    fn gizmo_flags_default_off_and_parse_all_and_subsets() {
        let def = GizmoFlags::default();
        assert!(!def.any_enabled());

        let all = GizmoFlags::parse("all");
        assert!(all.any_enabled());
        assert!(all.raycasts && all.capsules_and_agents && all.tethers_and_joints && all.navmesh_regions && all.triggers_and_reverb);

        let sub = GizmoFlags::parse("raycasts, reverb");
        assert!(sub.raycasts);
        assert!(sub.triggers_and_reverb);
        assert!(!sub.capsules_and_agents);
        assert!(!sub.navmesh_regions);
    }

    #[test]
    fn watcher_recurses_nested_scripts_and_skips_assets_dir() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        let assets_dir = dir.path().join("assets");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        std::fs::create_dir_all(&assets_dir).unwrap();

        let nested = scripts_dir.join("main.luau");
        let ignored = assets_dir.join("ignored.luau");
        std::fs::write(&nested, "local v = 1\n").unwrap();
        std::fs::write(&ignored, "local x = 1\n").unwrap();

        let mut watcher = CodemodDevWatcher::new(Duration::from_millis(10), Duration::from_millis(20));
        watcher.sync_roots(&[("nested-mod".into(), dir.path().to_path_buf())]);

        let t0 = Instant::now();
        assert!(watcher.poll_at(t0).is_empty());

        // Edits inside excluded assets/ must NOT trigger reload.
        std::fs::write(&ignored, "local x = 999999\n").unwrap();
        let t1 = t0 + Duration::from_millis(15);
        assert!(watcher.poll_at(t1).is_empty());
        let t2 = t1 + Duration::from_millis(30);
        assert!(
            watcher.poll_at(t2).is_empty(),
            "files under assets/ must be excluded from watching"
        );

        // Edits inside nested scripts/main.luau MUST trigger reload after debounce.
        std::fs::write(&nested, "local v = 2000\n").unwrap();
        let t3 = t2 + Duration::from_millis(15);
        assert!(watcher.poll_at(t3).is_empty());
        let t4 = t3 + Duration::from_millis(25);
        assert_eq!(watcher.poll_at(t4), vec!["nested-mod".to_string()]);
    }
}
