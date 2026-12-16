use super::path::{Scene, Waypoint};
use super::report::{self, Conditions, Frame, GpuSample, Process, QualityTier, SceneReport, Stats};
use super::Job;
use crate::memory_budget::MemoryBudget;
use crate::sky::SkyState;
use crate::world::WorldData;
use bevy::diagnostic::{DiagnosticsStore, SystemInfo};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsRecorded;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::PrimaryWindow;
use std::time::{Duration, Instant};

const MAX_FRAMES: usize = 250_000;
const LOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// A battle scene's process starts the play mode (its scripts, actors and loading screen)
/// before its first cells count as loaded [our choice: the stress battle's play start
/// took far longer than a route's load, docs/design/stress-tests.md].
const BATTLE_LOAD_TIMEOUT: Duration = Duration::from_secs(300);
const GPU_DRAIN: Duration = Duration::from_millis(500);
/// Frames drawn with the black cover up before a shared process leaves a scene, as many
/// as the play mode's loading screen shows before its travel (`nvf_play::loading`).
const COVER_FRAMES: u32 = 2;

#[derive(Resource)]
pub(crate) struct Runtime {
    job: Job,
    /// The scene being run: an index into the job's scenes.
    index: usize,
    /// When the scene began loading: the process's launch for the first, the travel
    /// into it for the others.
    launched: Instant,
    pub(super) phase: Phase,
    load_s: f64,
    warmup_s: f64,
    conditions: Option<Conditions>,
    frames: Vec<Frame>,
    gpu_samples: Vec<GpuSample>,
    last_gpu_import: Option<Instant>,
    /// The full-window black cover between the scenes of a shared process.
    cover: Option<Entity>,
    /// The pipeline gate's render frames when the scene began loading.
    gate_frames: u32,
    /// The view the path asks for now: its first key until measuring, then the pose of the
    /// frame (a battle scene's free camera takes it, `battle::drive`).
    pub(super) view: Waypoint,
    /// A battle scene's staging and tallies, once staged (`battle::drive`).
    pub(super) battle: Option<super::battle::Tally>,
    /// A settings sweep's measurement window, while one is open ([`Phase::Sweep`]).
    window: Option<SweepWindow>,
}

/// A settings sweep's measurement window: frames are kept from `start` until `end`, GPU
/// samples recorded in between until the sweep takes them (sweep_run.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
struct SweepWindow {
    start: Instant,
    previous: Instant,
    end: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Phase {
    Loading,
    Warmup(Instant),
    Measuring {
        start: Instant,
        previous: Instant,
    },
    Drain {
        start: Instant,
        end: Instant,
    },
    /// The scene is saved and has a screenshot: a frame with the performance overlay hidden,
    /// so that the capture, spawned next, leaves it out.
    Hiding,
    Capturing(Instant),
    /// The cover is up over the finished scene: the frames drawn with it so far.
    Covering(u32),
    /// [`enter_scene`] takes the process into the next scene this frame.
    Entering,
    /// Warm-up is over and a settings sweep drives the process (sweep_run.rs): the camera
    /// stands at the scene's first key, and frames are kept only inside the sweep's windows.
    Sweep,
    Done,
}

/// What follows a saved scene: the cover before the next one, or the end.
fn after_scene(index: usize, scenes: usize) -> Phase {
    if index + 1 < scenes {
        Phase::Covering(0)
    } else {
        Phase::Done
    }
}

/// The cover is up from the end of a scene until the next one's cells are loaded, so
/// warm-up shows the scene as a fresh process does and no measured frame has it.
fn cover_up(phase: Phase, index: usize) -> bool {
    match phase {
        Phase::Covering(_) | Phase::Entering => true,
        Phase::Loading => index > 0,
        _ => false,
    }
}

/// Whether the performance overlay shows (`overlay`: `--benchmark-overlay`, on by default):
/// from the first frame to the last, warm-up and the measured frames included, but not on the
/// scene's screenshot, which is taken after measuring ended and is the scene's picture
/// [design: #5086]. Between the scenes of a shared process the cover hides it.
fn overlay_shown(phase: Phase, overlay: bool) -> bool {
    overlay && !matches!(phase, Phase::Hiding | Phase::Capturing(_))
}

/// Warm-up may end once two render frames of this scene have reported their pipelines
/// (`since`: the gate's count when the scene began loading) and none is still busy.
fn pipelines_ready(frames: u32, since: u32, busy: u32) -> bool {
    frames.saturating_sub(since) >= 2 && busy == 0
}

/// A screenshot's outcome, for [`tick`] to read.
#[derive(Resource, Default)]
pub(super) struct Captured(Option<Result<(), String>>);

/// With `--benchmark-settings stored`: the rows the run read, as the INI keeps them, once
/// read ([`record_settings`]), and whether the INI held none of them (no file, an empty one,
/// one without them: the rows are then a fresh install's); every scene's conditions list
/// them.
#[derive(Resource)]
pub(super) struct StoredSettings(std::collections::BTreeMap<String, String>, bool);

/// Note the rows a benchmark with stored settings read (settings.rs `benchmark_texts`), once
/// `nvf_play::settings::apply_stored` has set them, and log them. Whether the INI held any
/// of them is judged from its text, not from whether the file exists: the start's setup
/// can write an INI without them into a new home (fnv_install `adopt_legacy`).
pub(super) fn record_settings(world: &mut World) {
    let rows = crate::settings::benchmark_texts(world);
    let listed: Vec<String> = rows.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let file = nvf_play::settings::SettingsFile::for_run(false).0;
    let text = file
        .as_deref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let none = crate::settings::benchmark_rows_stored(&text) == 0;
    if none {
        info!(
            "benchmark: a fresh install's settings: {} holds none of the {} graphics and display rows: {}",
            file.map_or_else(
                || "NVForever.ini (no engine home)".to_owned(),
                |p| {
                    if p.is_file() {
                        p.display().to_string()
                    } else {
                        format!("{} (no such file)", p.display())
                    }
                }
            ),
            rows.len(),
            listed.join(", ")
        );
    } else {
        info!(
            "benchmark: {} stored graphics and display rows: {}",
            rows.len(),
            listed.join(", ")
        );
    }
    world.insert_resource(StoredSettings(rows, none));
}

/// With `--benchmark-quality`: the preset applied and its rows as drawn ([`apply_quality`]);
/// every scene's conditions carry it.
#[derive(Resource)]
pub(super) struct QualityApplied(QualityTier);

/// Apply the job's quality preset (`--benchmark-quality`) to the rows registered with no INI
/// (settings.rs `register_for_benchmark_quality`), at `PostStartup` before the run's smooth
/// terrain is fixed: each row as the Quality row's pick sets it (quality.rs `apply_preset`),
/// but a row whose switch the command line gives, which keeps the command line's state
/// (#1382's rule) [design: #5085]. Then note the preset's rows as they stand (a kept row
/// with the command line's state), log them, and keep them for the report. A preset the
/// process cannot find (its file gone since the driver read it) ends the run.
pub(super) fn apply_quality(world: &mut World) {
    let Some(label) = world
        .resource::<Runtime>()
        .job
        .quality()
        .map(|q| q.label.clone())
    else {
        return;
    };
    let Some(kept) =
        crate::quality::apply_preset(world, &label, crate::quality::given, true)
    else {
        let dir = world
            .get_resource::<crate::quality::QualityPresets>()
            .map(|p| p.dir.display().to_string())
            .unwrap_or_default();
        error!("benchmark: quality preset {label} not found in {dir}");
        world.write_message(AppExit::error());
        return;
    };
    for key in &kept {
        info!("benchmark: quality {label}: {key} kept from the command line");
    }
    let keys: Vec<&str> = world
        .resource::<crate::quality::QualityPresets>()
        .presets
        .iter()
        .find(|p| p.label == label)
        .map(|p| {
            p.rows
                .iter()
                .map(|(k, _)| *k)
                .chain(p.choices.iter().map(|(k, _)| *k))
                .collect()
        })
        .unwrap_or_default();
    let rows: std::collections::BTreeMap<String, String> = nvf_play::settings::texts_now(world)
        .into_iter()
        .filter(|(k, _)| keys.contains(k))
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    let listed: Vec<String> = rows.iter().map(|(k, v)| format!("{k}={v}")).collect();
    info!(
        "benchmark: quality preset {label}: {} rows: {}",
        rows.len(),
        listed.join(", ")
    );
    world.insert_resource(QualityApplied(QualityTier {
        preset: label,
        rows,
    }));
}

impl Runtime {
    pub(super) fn measuring(&self) -> bool {
        matches!(self.phase, Phase::Measuring { .. })
    }

    /// Warm-up is over and the settings sweep drives the process.
    pub(super) fn sweeping(&self) -> bool {
        self.phase == Phase::Sweep
    }

    /// Open a sweep window at `now`: what the last one kept goes.
    pub(super) fn begin_window(&mut self, now: Instant) {
        self.frames.clear();
        self.gpu_samples.clear();
        self.window = Some(SweepWindow { start: now, previous: now, end: None });
    }

    /// Stop keeping frames at `now`; GPU samples recorded before it still come in.
    pub(super) fn end_window(&mut self, now: Instant) {
        if let Some(w) = &mut self.window {
            w.end = Some(now);
        }
    }

    /// The window's frames and GPU samples; the window closes.
    pub(super) fn take_window(&mut self) -> (Vec<Frame>, Vec<GpuSample>) {
        self.window = None;
        (std::mem::take(&mut self.frames), std::mem::take(&mut self.gpu_samples))
    }

    /// When the scene began loading: the process's launch for the first scene (the sweep's
    /// ceiling counts from it).
    pub(super) fn launched(&self) -> Instant {
        self.launched
    }

    /// The conditions noted when warm-up ended.
    pub(super) fn conditions(&self) -> Option<&Conditions> {
        self.conditions.as_ref()
    }

    /// The scene, the look and the file the process writes its results to.
    pub(super) fn sweep_target(&self) -> (&str, &str, &std::path::Path) {
        (&self.scene().id, &self.job.preset, &self.job.scenes[self.index].report)
    }

    /// The sweep is over: nothing more is kept.
    pub(super) fn finish(&mut self) {
        self.window = None;
        self.phase = Phase::Done;
    }

    pub(super) fn new(job: Job, launched: Instant) -> Self {
        let view = job.scenes[0].scene.waypoints[0];
        Self {
            view,
            battle: None,
            job,
            index: 0,
            launched,
            phase: Phase::Loading,
            load_s: 0.0,
            warmup_s: 0.0,
            conditions: None,
            frames: Vec::new(),
            gpu_samples: Vec::new(),
            last_gpu_import: None,
            cover: None,
            gate_frames: 0,
            window: None,
        }
    }

    pub(super) fn scene(&self) -> &Scene {
        &self.job.scenes[self.index].scene
    }

    /// The run is over, or failed.
    pub(super) fn done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// End the run with `why` (a battle scene's staging that failed).
    pub(super) fn fail(&mut self, exit: &mut MessageWriter<AppExit>, why: String) {
        let id = self.scene().id.clone();
        self.phase = Phase::Done;
        exit.write(exit_status(Err(format!("{id}: {why}"))));
    }

    /// End the run for a data error (`why`): a scene-folder job writes its scene as skipped
    /// (`Job::skip`, #5088), any other fails.
    pub(super) fn fail_or_skip(&mut self, exit: &mut MessageWriter<AppExit>, why: String) {
        if !self.job.skips_data_errors() {
            return self.fail(exit, why);
        }
        self.phase = Phase::Done;
        exit.write(self.job.skip(&why));
    }

    /// Go on to the next scene: its keys, a new load clock and nothing measured yet;
    /// `gate_frames` is the pipeline gate's render frame count now.
    fn next_scene(&mut self, now: Instant, gate_frames: u32) {
        self.index += 1;
        self.launched = now;
        self.gate_frames = gate_frames;
        self.phase = Phase::Loading;
        self.load_s = 0.0;
        self.warmup_s = 0.0;
        self.view = self.job.scenes[self.index].scene.waypoints[0];
        self.battle = None;
        self.conditions = None;
        self.frames.clear();
        self.gpu_samples.clear();
        self.last_gpu_import = None;
    }

    /// The scene is saved: the cover goes up before the next one, or the process ends.
    fn finish_scene(&mut self, exit: &mut MessageWriter<AppExit>) {
        self.phase = after_scene(self.index, self.job.scenes.len());
        if self.phase == Phase::Done {
            exit.write(AppExit::Success);
        }
    }

    fn gpu(&mut self, inputs: &Inputs, start: Instant, end: Instant) {
        let Some((imported, recorded)) = inputs.gpu_frame.as_ref().and_then(|r| r.0) else {
            return;
        };
        if self.last_gpu_import == Some(imported) {
            return;
        }
        self.last_gpu_import = Some(imported);
        if !(start..end).contains(&recorded) {
            return;
        }
        let mut wall_ms = None;
        let mut passes_ms = std::collections::BTreeMap::new();
        for diagnostic in inputs.diagnostics.iter() {
            let Some(name) = diagnostic
                .path()
                .as_str()
                .strip_prefix("render/")
                .and_then(|s| s.strip_suffix("/elapsed_gpu"))
            else {
                continue;
            };
            let Some(m) = diagnostic
                .measurement()
                .filter(|m| m.time == imported && m.value.is_finite() && m.value >= 0.0)
            else {
                continue;
            };
            if name == "zz:wall" {
                wall_ms = Some(m.value);
            } else if !name.contains('/') && !name.starts_with("zz:") && !name.starts_with("enc:") {
                passes_ms.insert(name.to_owned(), m.value);
            }
        }
        if wall_ms.is_some() || !passes_ms.is_empty() {
            self.gpu_samples.push(GpuSample {
                recorded_elapsed_ns: nanos(recorded - start),
                wall_ms,
                passes_ms,
            });
        }
    }

    /// Keep the frame that ended at `now` (began at `previous`), with the split clock's
    /// `cpu` times and the counts beside it.
    fn push_frame(
        &mut self,
        inputs: &Inputs,
        cpu: crate::perf_overlay::split::Means,
        previous: Instant,
        now: Instant,
    ) -> Result<(), String> {
        if self.frames.len() == MAX_FRAMES {
            return Err("benchmark exceeded the frame capture limit".into());
        }
        let (vram_used_mib, vram_budget_mib) = frame_vram(inputs.budget.as_deref());
        self.frames.push(Frame {
            duration_ns: nanos(now - previous),
            // The main thread's frame: its own schedule and the extraction wait
            // after it. `main` alone leaves the wait out and makes the main thread
            // look idle while it waits for the render thread.
            main_thread_ms: cpu.main.map(|m| m + cpu.extract.unwrap_or(0.0)),
            extract_wait_ms: cpu.extract,
            render_thread_ms: cpu.render,
            surface_wait_ms: cpu.wait,
            loaded_cells: inputs.streamer.loaded.len(),
            entities: inputs.entities.iter().len(),
            vram_used_mib,
            vram_budget_mib,
            physics_step_ms: inputs.simulation.as_ref().and_then(|sim| sim.step_ms),
        });
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        let frames = std::mem::take(&mut self.frames);
        if frames.is_empty() {
            return Err("benchmark produced no measured frames".into());
        }
        self.gpu_samples
            .sort_unstable_by_key(|s| s.recorded_elapsed_ns);
        report::write_json(
            &self.job.scenes[self.index].report,
            &SceneReport {
                path: self.scene().clone(),
                load_s: self.load_s,
                warmup_s: self.warmup_s,
                conditions: self
                    .conditions
                    .take()
                    .ok_or("benchmark window metadata unavailable")?,
                stats: Stats::from_frames(frames.iter().map(|f| f.duration_ns)),
                frames,
                gpu_samples: std::mem::take(&mut self.gpu_samples),
                workload: self.job.torture.map(super::torture::Workload::descriptor),
                battle: self.battle.as_ref().map(super::battle::Tally::outcome).transpose()?,
            },
        )
    }
}

#[derive(SystemParam)]
pub(super) struct Inputs<'w, 's> {
    window: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    adapter: Option<Res<'w, RenderAdapterInfo>>,
    graphics: Res<'w, crate::graphics::Graphics>,
    sky: Res<'w, crate::sky::SkyState>,
    drawn: Option<Res<'w, crate::upscaler::UpscaleDrawn>>,
    clock: Res<'w, crate::perf_overlay::split::SplitClock>,
    budget: Option<Res<'w, MemoryBudget>>,
    diagnostics: Res<'w, DiagnosticsStore>,
    gpu_frame: Option<Res<'w, RenderDiagnosticsRecorded>>,
    entities: Query<'w, 's, Entity>,
    args: Res<'w, crate::Args>,
    lamps: Res<'w, crate::light_shadows::LightShadows>,
    streamer: Res<'w, crate::world::Streamer>,
    lod: Res<'w, crate::lod::LodState>,
    pipelines: Res<'w, crate::pipeline_gate::PipelineGate>,
    simulation: Option<Res<'w, super::torture::Simulation>>,
    stored: Option<Res<'w, StoredSettings>>,
    quality: Option<Res<'w, QualityApplied>>,
    /// The play mode's (a battle scene's process, #5421): its loading screen, physics and
    /// state.
    play_loading: Option<Res<'w, nvf_play::loading::Loading>>,
    phys: Option<Res<'w, nvf_play::phys::PhysState>>,
    play_state: Option<Res<'w, State<nvf_play::PlayState>>>,
    free_cam: Option<Res<'w, nvf_play::free_cam::FreeCam>>,
}

impl Inputs<'_, '_> {
    /// The play mode's own loading is done: its loading screen down, the physics' cells
    /// in, playing (the stress battle aid's condition, nvf-play `stress.rs`). True without
    /// the play mode.
    fn play_ready(&self) -> bool {
        let Some(state) = self.play_state.as_ref() else { return true };
        *state.get() == nvf_play::PlayState::Playing
            && self.play_loading.as_ref().is_none_or(|l| !l.active())
            && self.phys.as_ref().is_some_and(|p| p.loading_done())
    }

    fn conditions(
        &self,
        msaa_samples: u32,
        process: Process,
        ordinal: usize,
        overlay: bool,
    ) -> Result<Conditions, String> {
        let window = self.window.single().map_err(|e| e.to_string())?;
        let cpu = SystemInfo::default().cpu;
        let adapter = self.adapter.as_deref();
        Ok(Conditions {
            cpu: (!cpu.is_empty()).then_some(cpu),
            adapter: adapter.map(|a| a.name.clone()),
            backend: adapter.map(|a| format!("{:?}", a.backend)),
            driver: adapter.map(|a| format!("{} {}", a.driver, a.driver_info)),
            width_px: window.resolution.physical_width(),
            height_px: window.resolution.physical_height(),
            present_mode: format!("{:?}", window.present_mode),
            graphics: self.graphics.describe(),
            sun_shadows: self.sky.shadows,
            // The drawn choice: a shared process sets each scene's own.
            lamp_shadows: crate::light_shadows::CHOICES
                .get(self.lamps.choice)
                .copied()
                .unwrap_or(crate::light_shadows::CHOICES[0])
                .to_owned(),
            upscaler_requested: self.graphics.upscaler.describe(),
            upscaler_drawn: self
                .drawn
                .as_ref()
                .and_then(|d| d.get())
                .map(|v| format!("{v:?}")),
            msaa_samples,
            fov_degrees: self.args.fov,
            stream_radius: self.streamer.radius,
            plugins: self.args.plugins.clone(),
            process,
            ordinal,
            settings: self.stored.as_ref().map(|s| s.0.clone()),
            no_stored_rows: self.stored.as_ref().is_some_and(|s| s.1),
            overlay,
            quality: self.quality.as_ref().map(|q| q.0.clone()),
        })
    }
}

fn nanos(span: Duration) -> u64 {
    u64::try_from(span.as_nanos()).unwrap_or(u64::MAX)
}

fn pose(t: &mut Transform, cam: &mut crate::fly::FlyCam, p: Waypoint) {
    t.translation = crate::world::game_to_bevy().transform_point(Vec3::new(p.x, p.y, p.z));
    cam.yaw = -p.yaw.to_radians();
    cam.pitch = p.pitch.to_radians();
    t.rotation = Quat::from_euler(EulerRot::YXZ, cam.yaw, cam.pitch, 0.0);
}

pub(super) fn tick(
    mut run: ResMut<Runtime>,
    mut camera: Query<(&mut Transform, &mut crate::fly::FlyCam, &Msaa), crate::fly::WorldCamera>,
    inputs: Inputs,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    mut captured: ResMut<Captured>,
    mut counter: ResMut<crate::perf_overlay::FpsCounter>,
) {
    let now = Instant::now();
    let cpu = inputs.clock.0.take();
    let result = (|| -> Result<(), String> {
        match run.phase {
            Phase::Loading => {
                let battle = run.job.battle();
                let timeout = if battle { BATTLE_LOAD_TIMEOUT } else { LOAD_TIMEOUT };
                if now - run.launched >= timeout {
                    return Err("benchmark start cell loading timed out".into());
                }
                // A battle scene's warm-up begins once the play mode's own loading is done:
                // its first frame stages the battle (`battle::drive`).
                if run.job.synthetic()
                    || (inputs.streamer.settled
                        && inputs.lod.gen_pending() == 0
                        && (!battle || inputs.play_ready()))
                {
                    run.load_s = (now - run.launched).as_secs_f64();
                    run.phase = Phase::Warmup(now);
                }
            }
            Phase::Warmup(began) => {
                let elapsed = (now - began).as_secs_f64();
                let warmup = run.scene().warmup_secs;
                if elapsed > warmup + LOAD_TIMEOUT.as_secs_f64() {
                    return Err("benchmark render pipeline warmup timed out".into());
                }
                // A battle scene measures once its battle is staged and the free camera holds
                // the view (`battle::drive`).
                if elapsed >= warmup
                    && (!run.job.battle()
                        || (run.battle.is_some() && inputs.free_cam.as_ref().is_some_and(|f| f.on)))
                    && pipelines_ready(
                        inputs.pipelines.frames(),
                        run.gate_frames,
                        inputs.pipelines.busy(),
                    )
                {
                    let (_, _, msaa) = camera.single().map_err(|e| e.to_string())?;
                    let (process, ordinal) = (run.job.process, run.index);
                    // The overlay as drawn over the measured frames (`overlay_shown`).
                    let conditions =
                        inputs.conditions(msaa.samples(), process, ordinal, counter.show)?;
                    info!(
                        "benchmark {}: multisampling {}x, settings {}{}",
                        run.scene().id,
                        conditions.msaa_samples,
                        conditions.settings.as_ref().map_or_else(
                            || "from the command line".to_owned(),
                            |rows| format!("stored ({} rows)", rows.len())
                        ),
                        conditions.quality.as_ref().map_or_else(String::new, |q| format!(
                            ", quality preset {} ({} rows)",
                            q.preset,
                            q.rows.len()
                        ))
                    );
                    run.conditions = Some(conditions);
                    let start = Instant::now();
                    run.warmup_s = (start - began).as_secs_f64();
                    info!(
                        "benchmark {}: load {:.2} s, warmup {:.2} s",
                        run.scene().id,
                        run.load_s,
                        run.warmup_s
                    );
                    run.phase = if run.job.sweeps() {
                        Phase::Sweep
                    } else {
                        Phase::Measuring {
                            start,
                            previous: start,
                        }
                    };
                }
            }
            Phase::Measuring { start, previous } => {
                run.push_frame(&inputs, cpu, previous, now)?;
                run.gpu(&inputs, start, now);
                let (mut transform, mut cam, _) = camera.single_mut().map_err(|e| e.to_string())?;
                let elapsed = (now - start).as_secs_f64();
                let key = run.scene().pose(elapsed);
                pose(&mut transform, &mut cam, key);
                run.view = key;
                run.phase = if elapsed >= run.scene().duration() {
                    Phase::Drain { start, end: now }
                } else {
                    Phase::Measuring {
                        start,
                        previous: now,
                    }
                };
            }
            Phase::Drain { start, end } => {
                run.gpu(&inputs, start, end);
                // A battle scene's standing at the end is taken on the first drain frame
                // (`battle::drive`, after this system).
                let tallied = !run.job.battle() || run.battle.as_ref().is_some_and(|t| t.ended());
                if now - end >= GPU_DRAIN && tallied {
                    run.save()?;
                    if run.job.scenes[run.index].screenshot.is_some() {
                        // The overlay goes this frame (below); the capture the next.
                        run.phase = Phase::Hiding;
                    } else {
                        run.finish_scene(&mut exit);
                    }
                }
            }
            Phase::Hiding => {
                let path = run.job.scenes[run.index]
                    .screenshot
                    .clone()
                    .ok_or("benchmark screenshot path missing")?;
                captured.0 = None;
                commands.spawn(Screenshot::primary_window()).observe(
                    move |capture: On<ScreenshotCaptured>, mut captured: ResMut<Captured>| {
                        captured.0 = Some((|| -> Result<(), String> {
                            let rgb = capture
                                .image
                                .clone()
                                .try_into_dynamic()
                                .map_err(|e| e.to_string())?
                                .to_rgb8();
                            let mut encoder = png::Encoder::new(
                                report::writer(&path)?,
                                rgb.width(),
                                rgb.height(),
                            );
                            encoder.set_color(png::ColorType::Rgb);
                            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
                            writer
                                .write_image_data(rgb.as_raw())
                                .map_err(|e| e.to_string())?;
                            writer.finish().map_err(|e| e.to_string())
                        })());
                    },
                );
                run.phase = Phase::Capturing(now);
            }
            Phase::Capturing(since) => {
                if let Some(result) = captured.0.take() {
                    result?;
                    run.finish_scene(&mut exit);
                } else if now - since >= Duration::from_secs(20) {
                    return Err("benchmark screenshot timed out".into());
                }
            }
            Phase::Covering(drawn) => {
                run.phase = if drawn + 1 >= COVER_FRAMES {
                    Phase::Entering
                } else {
                    Phase::Covering(drawn + 1)
                };
            }
            Phase::Sweep => {
                // The camera held at the scene's first key every frame, as a measured path
                // poses it, so no input moves the view between windows.
                let (mut transform, mut cam, _) = camera.single_mut().map_err(|e| e.to_string())?;
                pose(&mut transform, &mut cam, run.scene().waypoints[0]);
                // Inside a window only, kept as a measured frame is.
                if let Some(mut w) = run.window {
                    if w.end.is_none() {
                        run.push_frame(&inputs, cpu, w.previous, now)?;
                        w.previous = now;
                    }
                    run.gpu(&inputs, w.start, w.end.unwrap_or(now));
                    run.window = Some(w);
                }
            }
            Phase::Entering | Phase::Done => {}
        }
        Ok(())
    })();
    if result.is_err() {
        run.phase = Phase::Done;
        exit.write(exit_status(result));
    }
    // Set only on a change: a change of the counter starts a new showing (`perf_overlay`).
    let show = overlay_shown(run.phase, run.job.overlay());
    if counter.show != show {
        counter.show = show;
    }
    match (cover_up(run.phase, run.index), run.cover) {
        (true, None) => {
            run.cover = Some(
                commands
                    .spawn((
                        Name::new("Benchmark scene cover"),
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::BLACK),
                        GlobalZIndex(i32::MAX),
                    ))
                    .id(),
            )
        }
        (false, Some(cover)) => {
            commands.entity(cover).despawn();
            run.cover = None;
        }
        _ => {}
    }
}

/// What taking a shared process into its next scene resets: door travel's worldspace
/// switch and the scene's own graphics choices.
#[derive(SystemParam)]
pub(super) struct SceneReset<'w, 's> {
    commands: Commands<'w, 's>,
    world: ResMut<'w, WorldData>,
    sky: ResMut<'w, SkyState>,
    lod: ResMut<'w, crate::lod::LodState>,
    water: ResMut<'w, crate::water::DistantWater>,
    sky_entities: Query<'w, 's, Entity, crate::worldspace::SkyEntity>,
    game: Res<'w, nvf_assets::GameData>,
    args: Res<'w, crate::Args>,
    graphics: ResMut<'w, crate::graphics::Graphics>,
    lamps: ResMut<'w, crate::light_shadows::LightShadows>,
    travel: MessageWriter<'w, nvf_play::Travel>,
    pipelines: Res<'w, crate::pipeline_gate::PipelineGate>,
}

/// Take a shared process into its next scene behind the cover, through door travel's
/// reset: the scene's worldspace drawn afresh with a new sky (`worldspace::switch_to`),
/// its graphics choices, the camera at its first key, and a travel there, which
/// `world::travel` (next) applies by dropping the loaded cells.
pub(super) fn enter_scene(
    mut run: ResMut<Runtime>,
    mut reset: SceneReset,
    mut camera: Query<(&mut Transform, &mut crate::fly::FlyCam), crate::fly::WorldCamera>,
    mut exit: MessageWriter<AppExit>,
) {
    if run.phase != Phase::Entering {
        return;
    }
    let result = (|| -> Result<(), String> {
        run.next_scene(Instant::now(), reset.pipelines.frames());
        let index = run.index;
        let scene = run.scene().clone();
        info!(
            "benchmark: scene {} of {}: {}",
            index + 1,
            run.job.scenes.len(),
            scene.id
        );
        let r = &mut reset;
        let to = r
            .world
            .index
            .world_by_name(&scene.world)
            .map(|w| w.form_id)
            .ok_or_else(|| format!("{}: no worldspace {}", scene.id, scene.world))?;
        let interior = r
            .world
            .index
            .cell_by_name(&scene.cell)
            .filter(|c| c.world.is_none())
            .map(|c| c.form_id);
        let (start, sky_day) = (r.args.start_weather.clone(), r.args.sky_day);
        crate::worldspace::switch_to(
            &mut r.commands,
            to,
            &mut r.world,
            &mut r.sky,
            &mut r.lod,
            &mut r.water,
            &r.sky_entities,
            &r.game,
            &r.args,
            true,
            |world, old| scene_sky(world, old, &scene, start.as_deref(), sky_day),
        )
        .map_err(|e| format!("{}: {e}", scene.id))?;
        run.job.apply_scene(index, &mut r.graphics, &mut r.lamps);
        let key = scene.waypoints[0];
        let (mut transform, mut cam) = camera.single_mut().map_err(|e| e.to_string())?;
        pose(&mut transform, &mut cam, key);
        r.travel.write(nvf_play::Travel {
            world: interior.is_none().then_some(to),
            interior,
            feet: [key.x, key.y, key.z],
            heading_deg: key.yaw,
            pitch_deg: Some(key.pitch),
        });
        Ok(())
    })();
    if result.is_err() {
        run.phase = Phase::Done;
        exit.write(exit_status(result));
    }
}

/// A scene's sky as a fresh process starts it: its weather, hour and day with the
/// benchmark's weather seed, so the weather rolls are the ones a fresh process makes.
/// The look the start took from the command line and the plugin INIs is kept; the
/// previous scene's clock and weather are not (`worldspace::carry_sky` would carry both).
fn scene_sky(
    world: &WorldData,
    old: &SkyState,
    scene: &Scene,
    start: Option<&str>,
    sky_day: Option<f32>,
) -> Result<SkyState, String> {
    let (weather, hour, seed) = (
        Some(scene.weather.as_str()),
        scene.hour,
        super::WEATHER_SEED,
    );
    let mut sky = SkyState::new(world, weather, start, hour, seed)
        .or_else(|e| SkyState::fallback(world, weather, start, hour, seed).map_err(|_| e))?;
    sky.shadows = old.shadows;
    sky.shadow_distance = old.shadow_distance;
    sky.shadow_reach = old.shadow_reach;
    sky.shadow_layout = old.shadow_layout;
    sky.grade = old.grade;
    sky.fog_override = old.fog_override;
    sky.moonlight = old.moonlight;
    sky.cloud_upgrade = old.cloud_upgrade;
    sky.time_scale = 0.0;
    sky.days_passed = crate::start_days(Some(scene.day), sky_day, None).1;
    Ok(sky)
}

pub(crate) fn exit_status(result: Result<(), String>) -> AppExit {
    match result {
        Ok(()) => AppExit::Success,
        Err(e) => {
            eprintln!("benchmark: {e}");
            AppExit::error()
        }
    }
}

/// Per-frame estimates are sampled together. Heap capacity is an overlay reading.
fn frame_vram(budget: Option<&MemoryBudget>) -> (Option<u64>, Option<u64>) {
    budget.and_then(|budget| budget.vram_use_mb).map_or((None, None), |(used, budget)| (Some(used), Some(budget)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_process_covers_only_the_change_between_scenes() {
        let launched = Instant::now();
        // The stock suite's world routes: all but the battle, which runs alone (#5421).
        let mut run = Runtime::new(super::super::shared_routes_job(), launched);
        let scenes = run.job.scenes.len();
        assert_eq!(scenes, 7);
        // The first scene loads as a fresh process does: no cover.
        assert!(!cover_up(Phase::Loading, 0));
        for phase in [
            Phase::Warmup(launched),
            Phase::Measuring {
                start: launched,
                previous: launched,
            },
            Phase::Drain {
                start: launched,
                end: launched,
            },
            Phase::Hiding,
            Phase::Capturing(launched),
            Phase::Done,
        ] {
            assert!(!cover_up(phase, 0) && !cover_up(phase, 3), "{phase:?}");
        }
        for index in 0..scenes - 1 {
            assert_eq!(after_scene(index, scenes), Phase::Covering(0));
        }
        assert_eq!(after_scene(scenes - 1, scenes), Phase::Done);
        assert_eq!(after_scene(0, 1), Phase::Done);
        assert!(cover_up(Phase::Covering(0), 0));
        assert!(cover_up(Phase::Entering, 0));
        // What the first scene measured goes; the next one loads behind the cover.
        run.load_s = 2.0;
        run.warmup_s = 8.0;
        run.frames.push(Frame {
            duration_ns: 1,
            main_thread_ms: None,
            extract_wait_ms: None,
            render_thread_ms: None,
            surface_wait_ms: None,
            loaded_cells: 1,
            entities: 1,
            vram_used_mib: None,
            vram_budget_mib: None,
            physics_step_ms: None,
        });
        run.last_gpu_import = Some(launched);
        let later = launched + Duration::from_secs(30);
        run.next_scene(later, 900);
        assert_eq!(
            (run.index, run.phase, run.launched, run.gate_frames),
            (1, Phase::Loading, later, 900)
        );
        assert_eq!(run.scene().id, run.job.scenes[1].scene.id);
        assert!(run.frames.is_empty() && run.gpu_samples.is_empty());
        assert!(run.conditions.is_none() && run.last_gpu_import.is_none());
        assert_eq!((run.load_s, run.warmup_s), (0.0, 0.0));
        assert!(cover_up(run.phase, run.index));
        // Loading done: the cover comes down before warm-up.
        assert!(!cover_up(Phase::Warmup(later), run.index));
    }

    /// #5086: the overlay shows from loading to the end of the drain, and again from the
    /// cover on; a scene with a screenshot walks Drain -> Hiding -> Capturing -> the next
    /// scene, the overlay hidden for the last two. Off, it never shows.
    #[test]
    fn the_overlay_shows_on_every_frame_but_the_screenshots() {
        let t = Instant::now();
        let walk = [
            (Phase::Loading, true),
            (Phase::Warmup(t), true),
            (Phase::Measuring { start: t, previous: t }, true),
            (Phase::Drain { start: t, end: t }, true),
            (Phase::Hiding, false),
            (Phase::Capturing(t), false),
            (after_scene(0, 5), true),
            (Phase::Entering, true),
            (after_scene(4, 5), true),
        ];
        assert_eq!(walk[6].0, Phase::Covering(0));
        assert_eq!(walk[8].0, Phase::Done);
        for (phase, shown) in walk {
            assert_eq!(overlay_shown(phase, true), shown, "{phase:?}");
            assert!(!overlay_shown(phase, false), "{phase:?}: --benchmark-overlay off");
        }
    }

    #[test]
    fn warmup_counts_render_frames_from_the_scenes_own_start() {
        // The first scene: frames since process start, as before.
        assert!(!pipelines_ready(1, 0, 0));
        assert!(pipelines_ready(2, 0, 0));
        assert!(!pipelines_ready(2, 0, 1));
        // A later scene: the process's earlier frames do not count.
        assert!(!pipelines_ready(900, 900, 0));
        assert!(!pipelines_ready(901, 900, 0));
        assert!(pipelines_ready(902, 900, 0));
        assert!(!pipelines_ready(902, 900, 3));
    }

    #[test]
    fn benchmark_vram_fields_require_process_usage_and_live_budget() {
        let mut budget = MemoryBudget::default();
        budget.vram_capacity_mb = Some(4096);
        assert_eq!(frame_vram(None), (None, None));
        assert_eq!(frame_vram(Some(&budget)), (None, None));
        budget.vram_use_mb = Some((512, 2048));
        assert_eq!(frame_vram(Some(&budget)), (Some(512), Some(2048)));
    }
}
