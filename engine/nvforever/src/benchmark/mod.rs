//! Serial benchmark orchestration. Each scene starts a fresh engine process, or, with
//! `--benchmark-process shared`, each preset starts one for all of its world routes.

mod battle;
mod folder;
mod path;
mod report;
mod runtime;
pub(crate) mod sweep;
mod sweep_report;
mod sweep_run;
mod torture;
mod upload;

pub(crate) use report::Process;
pub(crate) use runtime::{exit_status, Runtime};
pub(crate) use sweep::{Baseline as SweepBaseline, Mode as SweepMode};
pub(crate) use torture::Pool;

use crate::{graphics::Preset, Args};
use bevy::prelude::*;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const WEATHER_SEED: u64 = crate::sky::DEFAULT_WEATHER_SEED;

fn is_ttw(selection: &str) -> bool {
    matches!(
        selection,
        "ttw" | "ttw-megaton-night" | "ttw-dc-ruins" | "ttw-capital-stream"
    )
}

fn ttw_loaded(plugins: &[String]) -> bool {
    ["Fallout3.esm", "TaleOfTwoWastelands.esm"]
        .iter()
        .all(|master| plugins.iter().any(|p| p.eq_ignore_ascii_case(master)))
}

const TTW_REQUIRED: &str =
    "TTW requires Fallout3.esm and TaleOfTwoWastelands.esm in the active load order";

/// `--benchmark-settings`: where a run's look comes from beyond its preset.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSource {
    /// The preset and the command line alone, with the benchmark's own choices per scene.
    #[default]
    Flags,
    /// The Graphics and Display rows of the player's `NVForever.ini` over the preset, as the
    /// game applies them; the file is only read (settings.rs `register_for_benchmark`).
    Stored,
}

/// `--benchmark-overlay`: whether the scene processes draw the performance overlay.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Overlay {
    /// The frame rate row and the frame-time graph in every scene process, from its first
    /// frame, whatever `--fps` and the settings say [design: #5086].
    #[default]
    On,
    /// Drawn without it: the same build's A/B for what the overlay costs.
    Off,
}

/// `--benchmark-quality`: the install's quality preset a run applies over each look
/// (quality.rs, docs/spec-notes/quality-presets.md) [design: #5085].
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QualityArg {
    Low,
    Medium,
    High,
    #[value(alias = "veryhigh")]
    VeryHigh,
    /// High's file without sun shadows or smooth terrain (quality.rs `STEAM_DECK`).
    SteamDeck,
}

impl QualityArg {
    /// The preset's name as the Quality row shows it (quality.rs `PRESETS`, `STEAM_DECK`).
    fn label(self) -> &'static str {
        match self {
            Self::Low => crate::quality::PRESETS[0].0,
            Self::Medium => crate::quality::PRESETS[1].0,
            Self::High => crate::quality::PRESETS[2].0,
            Self::VeryHigh => crate::quality::PRESETS[3].0,
            Self::SteamDeck => crate::quality::STEAM_DECK,
        }
    }

    /// The preset of the file it is read from (Steam Deck: High's), as `PRESETS` names it.
    fn file(self) -> (&'static str, &'static str) {
        match self {
            Self::Low => crate::quality::PRESETS[0],
            Self::Medium => crate::quality::PRESETS[1],
            Self::High | Self::SteamDeck => crate::quality::PRESETS[2],
            Self::VeryHigh => crate::quality::PRESETS[3],
        }
    }

    /// The option's value as given on the command line.
    fn arg(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::VeryHigh => "very-high",
            Self::SteamDeck => "steam-deck",
        }
    }
}

/// The quality preset every scene process of a run applies: its name and the folder its
/// files are read from, which the driver found (the scene processes do not see the test
/// aid `NVF_PLAY_TEST_QUALITY_PRESETS`: `run` takes every `NVF_PLAY_TEST_*` variable but
/// the mute out of their environment) [design: #5085].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct QualityJob {
    pub(crate) label: String,
    pub(crate) dir: PathBuf,
}

/// The driver's checks of `--benchmark-quality` (`arg`), before anything is written: not with
/// stored settings, not with torture scenes, and its file in `dir` (quality.rs
/// `preset_folder`) read and setting at least one row. The job, and what the preset files
/// hold that is not taken (said as warnings).
fn quality_job(
    arg: Option<QualityArg>,
    stored: bool,
    torture: bool,
    dir: &std::path::Path,
) -> Result<Option<(QualityJob, Vec<String>)>, String> {
    let Some(arg) = arg else { return Ok(None) };
    if stored {
        return Err("--benchmark-quality sets the quality rows itself and --benchmark-settings stored reads the player's own: give one of them".into());
    }
    if torture {
        return Err("torture scenes bring their own graphics; --benchmark-quality is for world routes".into());
    }
    let (found, missing) = crate::quality::read_files(dir);
    let made_from = if arg == QualityArg::SteamDeck {
        " (the Steam Deck preset is made from High's file)"
    } else {
        ""
    };
    let (file_label, file) = arg.file();
    if let Some((_, why)) = missing.iter().find(|(l, _)| *l == file_label) {
        return Err(format!(
            "--benchmark-quality {}: {why} in {}{made_from}",
            arg.arg(),
            dir.display()
        ));
    }
    let (presets, problems) = crate::quality::build(&found);
    match presets.iter().find(|p| p.label == arg.label()) {
        Some(p) if !p.rows.is_empty() => Ok(Some((
            QualityJob {
                label: arg.label().to_owned(),
                dir: dir.to_path_buf(),
            },
            problems,
        ))),
        _ => Err(format!(
            "--benchmark-quality {}: {file} in {} sets no row (none of the keys the presets map is in it){made_from}",
            arg.arg(),
            dir.display()
        )),
    }
}

/// The overlay's rows in a benchmark: the frame rate (with the 1 % low of the last 10 s) and
/// the frame-time graph, nothing that starts the usage sampler or reads the frame split the
/// benchmark's own clock takes [design: #5086].
const OVERLAY_ROWS: crate::perf_overlay::Rows = crate::perf_overlay::Rows {
    fps: true,
    graph: true,
    split: false,
    cpu: false,
    gpu: false,
    vram: false,
    ram: false,
    loaded: false,
    upscale: false,
    // The result carries its build (`build` in the report): the measured picture stays the
    // two rows (#5092).
    version: false,
    low: crate::perf_overlay::Low::OnePercent,
};

/// The sun shadows a benchmark process starts with: a `--play` run's (`main`:
/// `sky_state.shadows`), Quality unless a mode is given or `--no-sun-shadows` turns them off.
/// A benchmark is not a `--play` run, so the mode goes into its arguments.
fn sun_shadows_at_start(
    no_sun_shadows: bool,
    given: Option<crate::shadow_rate::SunShadowMode>,
) -> Option<crate::shadow_rate::SunShadowMode> {
    match given {
        None if !no_sun_shadows => Some(crate::shadow_rate::SunShadowMode::Quality),
        given => given,
    }
}

/// What one engine process runs: one preset's scenes, in order.
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Job {
    preset: String,
    builtin: bool,
    ttw: bool,
    process: Process,
    /// Only in a job of one scene.
    torture: Option<torture::Workload>,
    scenes: Vec<SceneJob>,
    /// `--light-shadows` as given, before a scene's own choice.
    #[serde(skip)]
    lamp_shadows: Option<crate::light_shadows::LightShadowMode>,
    /// The preset's volumetric clouds, before a scene's own choice.
    #[serde(skip)]
    clouds: bool,
    /// `--benchmark-settings stored`: the player's stored rows stand, and no scene sets a
    /// choice of its own. Also for a settings sweep, whose rows must exist.
    #[serde(skip)]
    stored: bool,
    /// `--benchmark-overlay`: the performance overlay is drawn (the default).
    #[serde(skip)]
    overlay: bool,
    /// `--benchmark-quality`: the preset and the folder of its files, as the driver found
    /// them (sent: the scene process cannot see the test aid's folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<QualityJob>,
    /// Scenes of the scene folder (#5088): a scene the load order cannot run (its
    /// worldspace, cell or keys, its weather, a battle's base) is written as skipped, with
    /// the reason beside its capture ([`Job::skip`]), not a failed run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    skip_data_errors: bool,
    /// `--benchmark-sweep`: the process plans the settings sweep once the rows are registered,
    /// then prints the plan and exits (`--benchmark-sweep-plan`) or measures it after warm-up
    /// (sweep.rs, sweep_run.rs).
    #[serde(default)]
    sweep: Option<sweep::Request>,
}

#[derive(Debug, Deserialize, Serialize)]
struct SceneJob {
    scene: path::Scene,
    report: PathBuf,
    screenshot: Option<PathBuf>,
}

/// The scenes each engine process runs, as ranges of the suite: in a shared run each stretch
/// of world routes in one process, else one each. A battle scene always runs alone: its
/// process is a play-mode one (#5421).
fn batches(scenes: &[path::Scene], process: Process) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, scene) in scenes.iter().enumerate() {
        let joins = process == Process::Shared
            && scene.battle.is_none()
            && out
                .last()
                .is_some_and(|r| r.end == i && scenes[r.start].battle.is_none());
        match out.last_mut() {
            Some(last) if joins => last.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// The process mode a run uses: torture scenes switch world streaming off and bring their
/// own rigs, and actors build the start worldspace's residents and navmesh once, so both
/// keep one process per scene; so do scene-folder scenes (`folder`), so that a scene the
/// load order cannot run is skipped alone (#5088).
fn process_mode(requested: Process, torture: bool, actors: bool, folder: bool) -> Process {
    if torture || actors || folder {
        Process::Fresh
    } else {
        requested
    }
}

/// The mode a batch records: one scene alone in its process runs as a fresh one does.
fn batch_process(process: Process, scenes: usize) -> Process {
    if scenes > 1 {
        process
    } else {
        Process::Fresh
    }
}

/// How long one process may take: 900 s for each of its scenes.
fn deadline(scenes: usize) -> Duration {
    Duration::from_secs(900 * scenes.max(1) as u64)
}

pub(crate) fn compare(paths: &[PathBuf]) -> Result<(), String> {
    let before: report::Report = report::read_json(&paths[0])?;
    let after = report::read_json(&paths[1])?;
    print!("{}", before.compare(&after)?);
    Ok(())
}

fn preset_name(preset: Preset) -> &'static str {
    match preset {
        Preset::Vanilla => "vanilla",
        Preset::Enhanced => "enhanced",
    }
}

fn presets(args: &Args) -> Result<Vec<Preset>, String> {
    let presets = if args.benchmark_presets.is_empty() {
        vec![args.graphics.unwrap_or(Preset::Vanilla)]
    } else {
        args.benchmark_presets.clone()
    };
    if presets.len() > 2 || (presets.len() == 2 && presets[0] == presets[1]) {
        return Err("benchmark presets must be distinct".into());
    }
    Ok(presets)
}

pub(crate) fn run(args: &Args, selection: &str, line: &[String]) -> Result<(), String> {
    if cfg!(target_os = "android") {
        return Err("benchmark runs require the desktop executable".into());
    }
    let selected = path::Suite::select(selection, folder::default_folder().as_deref())?;
    let from_folder = selected.folder_scenes();
    let (scenes, builtin) = (selected.scenes, selected.builtin);
    if from_folder {
        eprintln!(
            "benchmark: {} scene(s) from the scene folder ({}); scenes the load order cannot run are skipped",
            scenes.len(),
            selected.files.join(", ")
        );
    }
    let ttw = is_ttw(selection);
    if torture::selection(selection) && args.benchmark_actors {
        return Err("torture scenes use their own procedural rigs".into());
    }
    let presets = presets(args)?;
    let stored = args.benchmark_settings == Some(SettingsSource::Stored);
    if stored && torture::selection(selection) {
        return Err("torture scenes bring their own graphics; --benchmark-settings stored is for world routes".into());
    }
    let install = crate::setup::game_install(args.data.as_deref(), true, &|_| {})?;
    let quality = quality_job(
        args.benchmark_quality,
        stored,
        torture::selection(selection),
        &crate::quality::preset_folder(&install.root),
    )?
    .map(|(job, problems)| {
        for p in problems {
            eprintln!("warning: quality presets: {p}");
        }
        eprintln!(
            "benchmark: quality preset {} from {}",
            job.label,
            job.dir.display()
        );
        job
    });
    let out = output_dir(args, &install)?;
    if args.benchmark_screenshots {
        std::fs::create_dir(out.join("screenshots")).map_err(|e| e.to_string())?;
    }
    let revision = revision();
    let build = build_info(revision.is_ok());
    let mut report = report::Report {
        schema_version: report::SCHEMA_VERSION,
        engine_version: nvf_build::describe().to_owned(),
        engine_revision: revision.as_ref().ok().cloned(),
        revision_unavailable: revision.err().map(str::to_owned),
        builtin,
        actors: args.benchmark_actors,
        weather_seed: WEATHER_SEED,
        suite_version: path::suite_version(selection, builtin),
        skipped: Vec::new(),
        scene_files: selected.files,
        build: Some(build),
        presets: Vec::new(),
    };
    let requested = args.benchmark_process.unwrap_or_default();
    let process = process_mode(
        requested,
        torture::selection(selection),
        args.benchmark_actors,
        from_folder,
    );
    if process != requested {
        // The launcher reads a line starting "torture scenes " as a notice (nvf-launcher
        // bench.rs `notice`).
        if from_folder {
            eprintln!("benchmark: scene-folder scenes run one process per scene");
        } else {
            eprintln!("benchmark: torture scenes and --benchmark-actors run one process per scene");
        }
    }
    if scenes.iter().any(|s| s.battle.is_some()) {
        eprintln!("benchmark: battle scenes run one process each, in the play mode, with actors whatever --benchmark-actors says");
    }
    if stored {
        // Whether the file holds any of the rows is known once a process has read it: the
        // process's log and the report say so (runtime.rs `record_settings`).
        match nvf_play::settings::SettingsFile::for_run(false).0 {
            Some(path) => eprintln!(
                "benchmark: graphics and display settings from {} (read only; a fresh install's where it holds none)",
                path.display()
            ),
            None => eprintln!(
                "benchmark: no engine home, so no NVForever.ini: graphics and display settings as a fresh install has them"
            ),
        }
    }
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    for preset in presets {
        let name = preset_name(preset);
        let stem = |scene: &path::Scene| format!("{name}-{}", scene.id);
        let mut results = Vec::new();
        for batch in batches(&scenes, process) {
            let batch = &scenes[batch];
            let ids: Vec<&str> = batch.iter().map(|scene| scene.id.as_str()).collect();
            eprintln!("benchmark: {name} / {}", ids.join(", "));
            let label = match batch {
                [scene] => stem(scene),
                _ => format!("{name}-shared"),
            };
            let job = Job {
                preset: name.to_owned(),
                builtin,
                ttw,
                process: batch_process(process, batch.len()),
                torture: torture::selection(selection)
                    .then(|| torture::Workload::named(&batch[0].id))
                    .flatten(),
                scenes: batch
                    .iter()
                    .map(|scene| SceneJob {
                        scene: scene.clone(),
                        report: out.join(format!(".{}.json", stem(scene))),
                        screenshot: args
                            .benchmark_screenshots
                            .then(|| out.join("screenshots").join(format!("{}.png", stem(scene)))),
                    })
                    .collect(),
                lamp_shadows: None,
                clouds: false,
                stored,
                overlay: true,
                quality: quality.clone(),
                skip_data_errors: from_folder,
                sweep: None,
            };
            run_job(&executable, &line[1..], &job, &label)?;
            for scene in &job.scenes {
                let stem = stem(&scene.scene);
                let result: Option<report::SceneReport> = report::read_json(&scene.report)?;
                let Some(result) = result else {
                    let reason = if ttw {
                        TTW_REQUIRED.to_owned()
                    } else {
                        // A scene-folder scene the load order cannot run (`Job::skip`).
                        let note = skip_note(&scene.report);
                        let reason = std::fs::read_to_string(&note)
                            .map_err(|_| format!("{stem}: missing scene capture"))?;
                        std::fs::remove_file(&note).map_err(|e| e.to_string())?;
                        reason.trim().to_owned()
                    };
                    report.skipped.push(format!("{stem} — {reason}"));
                    std::fs::remove_file(&scene.report).map_err(|e| e.to_string())?;
                    continue;
                };
                if result.path.id != scene.scene.id || result.frames.is_empty() {
                    return Err(format!("{stem}: incomplete scene capture"));
                }
                results.push(result);
            }
        }
        if !results.is_empty() {
            report
                .presets
                .push(report::PresetReport::new(name.to_owned(), results));
        }
    }
    report::write_json(&out.join("benchmark.json"), &report)?;
    let markdown = report.markdown();
    let mut summary = report::writer(&out.join("benchmark.md"))?;
    summary
        .write_all(markdown.as_bytes())
        .and_then(|_| summary.flush())
        .map_err(|e| e.to_string())?;
    for preset in &report.presets {
        for scene in &preset.scenes {
            let path = out.join(format!(".{}-{}.json", preset.name, scene.path.id));
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    println!("{markdown}");
    eprintln!("benchmark complete: {}", out.display());
    // Only now, with every scene measured and the report written; the children never send
    // (NVF_REPORTS=0 above), and the decision reads this, the parent's, environment.
    if args.benchmark_upload {
        upload::after_run(&report, args.data.is_some(), &install.data, &crate::report_mo2_folders(args));
    }
    Ok(())
}

/// Start one engine process for `job` with the command line `args` (after the program's name)
/// and wait for it to end, for at most [`deadline`] of its scenes.
fn run_job(executable: &std::path::Path, args: &[String], job: &Job, label: &str) -> Result<(), String> {
    let mut command = Command::new(executable);
    command.args(args).arg("--benchmark-job").stdin(Stdio::piped());
    // Test aids can move the camera, override the renderer or write extra output. The
    // mute only silences the output device, so a muted run's scenes stay muted (the
    // smoke runner mutes every game it starts, `nvf_play::audio_out::MUTE_AID`).
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| {
            let key = key.to_ascii_uppercase();
            (key.starts_with("NVF_PLAY_TEST_") && key != nvf_play::audio_out::MUTE_AID) || key == "NVF_PLAY_AIDS_FROM_SCRIPTS"
        }) {
            command.env_remove(key);
        }
    }
    command
        .env("NVF_PLAY_TEST_PROFILE_ENCODERS", "1")
        .env("NVF_REPORTS", "0");
    let payload = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    let mut child = command.spawn().map_err(|e| format!("{label}: {e}"))?;
    if let Err(e) = child
        .stdin
        .take()
        .expect("piped child stdin")
        .write_all(&payload)
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{label}: {e}"));
    }
    let deadline = Instant::now() + deadline(job.scenes.len());
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("{label} exited with {status}")),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            wait => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{label}: {}",
                    wait.err()
                        .map_or_else(|| "scene timed out".into(), |e| e.to_string())
                ));
            }
        }
    }
}

/// The run's new output folder: `--benchmark-out`, else a new one under the engine home's
/// `benchmarks`; never in the game folder (`fnv_install::guard_write`).
fn output_dir(args: &Args, install: &fnv_install::GameInstall) -> Result<PathBuf, String> {
    let out = match &args.benchmark_out {
        Some(path) => path.clone(),
        None => fnv_install::EngineHome::default_root()
            .ok_or("benchmark output requires --benchmark-out when no engine home is available")?
            .join("benchmarks")
            .join(uuid::Uuid::new_v4().to_string()),
    };
    let out = std::path::absolute(&out).map_err(|e| e.to_string())?;
    fnv_install::guard_write(&out, Some(install)).map_err(|e| e.to_string())?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::create_dir(&out).map_err(|e| {
        format!(
            "benchmark requires a new output directory ({}): {e}",
            out.display()
        )
    })?;
    Ok(out)
}

fn revision() -> Result<String, &'static str> {
    let built = std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok();
    crate::frame_telemetry::git_paths::engine_revision(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        built,
    )
}

/// What built this engine (report.rs `BuildInfo`, #5089). `checkout` says that the source
/// checkout is the one this build came from ([`revision`] found its commit unchanged since
/// the build), so only then are its uncommitted files counted.
fn build_info(checkout: bool) -> report::BuildInfo {
    let provenance = nvf_build::provenance();
    report::BuildInfo {
        provenance: provenance.label().to_owned(),
        official: provenance.is_official(),
        origin: nvf_build::ORIGIN.to_owned(),
        commit: crate::build_commit().or_else(nvf_build::commit).map(str::to_owned),
        profile: option_env!("NVF_BUILD_PROFILE").unwrap_or("unknown").to_owned(),
        opt_level: option_env!("NVF_OPT_LEVEL").unwrap_or("unknown").to_owned(),
        debug_assertions: cfg!(debug_assertions),
        uncommitted_files: checkout
            .then(|| {
                crate::frame_telemetry::git_paths::uncommitted_files(std::path::Path::new(env!(
                    "CARGO_MANIFEST_DIR"
                )))
            })
            .flatten(),
    }
}

impl Job {
    pub(crate) fn receive(args: &mut Args) -> Result<Self, String> {
        let mut data = Vec::new();
        std::io::stdin()
            .take(1 << 20)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        let mut job: Job =
            serde_json::from_slice(&data).map_err(|e| format!("invalid benchmark job: {e}"))?;
        job.check(args.benchmark_actors)?;
        job.stored =
            args.benchmark_settings == Some(SettingsSource::Stored) || job.sweep.is_some();
        job.overlay = args.benchmark_overlay.unwrap_or_default() == Overlay::On;
        let first = &job.scenes[0].scene;
        let start = first.waypoints[0];
        args.world.clone_from(&first.world);
        args.cell.clone_from(&first.cell);
        args.hour = Some(first.hour);
        args.weather = Some(first.weather.clone());
        args.weather_seed = Some(WEATHER_SEED);
        args.day = Some(first.day);
        args.pos = Some(format!("{},{},{}", start.x, start.y, start.z));
        args.eye_height = 0.0;
        args.heading = start.yaw;
        args.pitch = start.pitch;
        args.time_scale = 0.0;
        args.no_actors = !args.benchmark_actors;
        if args.benchmark_actors {
            args.npc_packages = vec!["all".into()];
            args.npc_timescale = 0.0;
        }
        if let Some(spot) = first.player_spot() {
            battle_args(args, start, spot);
        }
        args.no_overlay = true;
        args.no_music = true;
        args.no_sound = true;
        args.no_voice = true;
        args.frame_generation = Some(crate::frame_gen::FrameGenKind::Off);
        args.graphics = Some(Preset::from_str(&job.preset, false)?);
        // Both modes: the play mode's start, which a stored Sun shadows row then changes like
        // any row (it keeps this state only for a shadow switch given on the command line).
        args.sun_shadows = sun_shadows_at_start(args.no_sun_shadows, args.sun_shadows);
        if job.builtin {
            args.plugins = vec!["FalloutNV.esm".into()];
            args.mo2 = None;
            args.mod_layers.clear();
        }
        job.lamp_shadows = args.light_shadows;
        args.light_shadows = job.lamp_shadows_for(0);
        if job.synthetic() {
            args.no_lod = true;
            args.no_lodgen = true;
            args.no_grass = true;
            args.no_sun_shadows = true;
            args.sun_shadows = None;
        }
        Ok(job)
    }

    /// A job has valid scenes, and only world routes of a shared run share a process (never a
    /// battle scene).
    fn check(&self, actors: bool) -> Result<(), String> {
        if self.scenes.is_empty()
            || (self.scenes.len() > 1
                && (self.process != Process::Shared
                    || self.torture.is_some()
                    || actors
                    || self.scenes.iter().any(|s| s.scene.battle.is_some())))
        {
            return Err("invalid benchmark job: these scenes cannot share a process".into());
        }
        self.scenes.iter().try_for_each(|s| s.scene.validate())
    }

    pub(crate) fn builtin(&self) -> bool {
        self.builtin
    }

    pub(crate) fn ttw(&self) -> bool {
        self.ttw
    }

    pub(crate) fn synthetic(&self) -> bool {
        self.torture.is_some()
    }

    /// A battle scene's job (#5421): one scene, run in the play mode.
    pub(crate) fn battle(&self) -> bool {
        self.scenes.len() == 1 && self.scenes[0].scene.battle.is_some()
    }

    /// A settings sweep that measures: after warm-up the process stands at the first key and
    /// the sweep drives it (sweep_run.rs), instead of the scene's path.
    pub(crate) fn sweeps(&self) -> bool {
        self.sweep.as_ref().is_some_and(|s| s.measure)
    }

    /// `--benchmark-settings stored`, or a settings sweep: the rows are registered.
    pub(crate) fn stored_settings(&self) -> bool {
        self.stored
    }

    /// `--benchmark-overlay`: the performance overlay is drawn.
    pub(crate) fn overlay(&self) -> bool {
        self.overlay
    }

    /// `--benchmark-quality`: the quality preset this process applies.
    pub(crate) fn quality(&self) -> Option<&QualityJob> {
        self.quality.as_ref()
    }

    /// A scene-folder job (#5088): data errors skip its scenes.
    pub(crate) fn skips_data_errors(&self) -> bool {
        self.skip_data_errors
    }

    /// Write every scene of the job as skipped for `reason` (a scene-folder scene the load
    /// order cannot run): no capture, and the reason beside it for the driver
    /// ([`skip_note`]), which lists it in the report's `skipped`. The line said is the one
    /// the launcher reads (`benchmark: <id> skipped. <reason>`).
    pub(crate) fn skip(&self, reason: &str) -> AppExit {
        exit_status(self.scenes.iter().try_for_each(|scene| {
            let id = &scene.scene.id;
            let reason = reason.strip_prefix(&format!("{id}: ")).unwrap_or(reason);
            eprintln!("benchmark: {id} skipped. {reason}");
            report::write_json(&scene.report, &None::<report::SceneReport>)?;
            let mut note = report::writer(&skip_note(&scene.report))?;
            writeln!(note, "{reason}")
                .and_then(|_| note.flush())
                .map_err(|e| e.to_string())
        }))
    }

    /// Whether the registered rows take the INI's values: not for a sweep from a fresh
    /// install's (`--benchmark-sweep-baseline defaults`).
    pub(crate) fn reads_ini(&self) -> bool {
        self.stored
            && self
                .sweep
                .as_ref()
                .is_none_or(|sweep| sweep.baseline == sweep::Baseline::Stored)
    }

    /// Without the TTW masters every scene of the job is written as skipped.
    pub(crate) fn skip_if_missing_ttw(&self, plugins: &[String]) -> Option<AppExit> {
        if !self.ttw || ttw_loaded(plugins) {
            return None;
        }
        Some(exit_status(self.scenes.iter().try_for_each(|scene| {
            eprintln!("benchmark: {} skipped. {TTW_REQUIRED}", scene.scene.id);
            report::write_json(&scene.report, &None::<report::SceneReport>)
        })))
    }

    /// Lamp shadows for scene `index`: the command line's, else the stock and TTW night
    /// routes' own (not with stored settings, where the player's row stands).
    fn lamp_shadows_for(&self, index: usize) -> Option<crate::light_shadows::LightShadowMode> {
        let night = matches!(
            self.scenes[index].scene.id.as_str(),
            "strip-night" | "ttw-megaton-night"
        ) && (self.builtin || self.ttw)
            && !self.stored;
        match self.lamp_shadows {
            None if night => Some(crate::light_shadows::LightShadowMode::Performance),
            given => given,
        }
    }

    /// Volumetric clouds for scene `index`: the preset's, and on for the enhanced stock
    /// Hoover Dam view (not with stored settings, where the player's row stands).
    fn clouds_for(&self, index: usize) -> bool {
        self.clouds
            || (!self.stored
                && self.builtin
                && self.scenes[index].scene.id == "hoover-vista"
                && self.preset == "enhanced")
    }

    pub(crate) fn apply_graphics(&mut self, graphics: &mut crate::graphics::Graphics) {
        self.clouds = graphics.volumetric_clouds;
        graphics.volumetric_clouds = self.clouds_for(0);
        if self.torture == Some(torture::Workload::Overdraw) {
            graphics.volumetric_clouds = true;
            graphics.volumetric_light = true;
            graphics.water_reflections = true;
            graphics.water_effects = true;
        }
    }

    /// Scene `index`'s own graphics choices, live: what a fresh process sets for it at the
    /// start, with the previous scene's undone. None with stored settings: the player's rows
    /// stand for every scene.
    fn apply_scene(
        &self,
        index: usize,
        graphics: &mut crate::graphics::Graphics,
        lamps: &mut crate::light_shadows::LightShadows,
    ) {
        if self.stored {
            return;
        }
        let clouds = self.clouds_for(index);
        if graphics.volumetric_clouds != clouds {
            graphics.volumetric_clouds = clouds;
        }
        let mode = self
            .lamp_shadows_for(index)
            .unwrap_or(crate::light_shadows::LightShadowMode::Off);
        let wanted = crate::light_shadows::LightShadows::of(mode);
        if *lamps != wanted {
            *lamps = wanted;
        }
    }

    /// Every scene's worldspace, start cell and (outdoors) keys exist, so a bad route fails
    /// before the window opens and not after earlier scenes were measured. `world` draws
    /// the worldspace it drew before afterwards.
    pub(crate) fn validate_world(&self, world: &mut crate::world::WorldData) -> Result<(), String> {
        if self.synthetic() {
            return Ok(());
        }
        let drawn = world.world;
        let result = self.scenes.iter().try_for_each(|scene| {
            let scene = &scene.scene;
            let to = world
                .index
                .world_by_name(&scene.world)
                .map(|w| w.form_id)
                .ok_or_else(|| format!("{}: no worldspace {}", scene.id, scene.world))?;
            if to != world.world {
                world.set_world(to);
            }
            validate_scene(world, scene)?;
            // The sky the scene starts with, as the start and a shared process's travel
            // build it: a weather the load order lacks fails here, not mid-run.
            crate::sky::SkyState::new(world, Some(&scene.weather), None, scene.hour, WEATHER_SEED)
                .or_else(|e| {
                    crate::sky::SkyState::fallback(
                        world,
                        Some(&scene.weather),
                        None,
                        scene.hour,
                        WEATHER_SEED,
                    )
                    .map_err(|_| e)
                })
                .map(drop)
                .map_err(|e| format!("{}: sky: {e}", scene.id))
        });
        if world.world != drawn {
            world.set_world(drawn);
        }
        result
    }
}

/// Beside a scene's capture `report` (`.<preset>-<id>.json`): why the scene was skipped
/// (`.<preset>-<id>.skip`).
fn skip_note(report: &std::path::Path) -> PathBuf {
    report.with_extension("skip")
}

/// `scene`'s start cell and, outdoors, its keys exist in the worldspace `world` draws.
fn validate_scene(world: &crate::world::WorldData, scene: &path::Scene) -> Result<(), String> {
    let cell = &scene.cell;
    let interior = world
        .index
        .cell_by_name(cell)
        .is_some_and(|c| c.world.is_none());
    let grid = cell
        .split_once(',')
        .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
    let cell_exists = world
        .index
        .cell_by_name(cell)
        .is_some_and(|c| c.world.is_none() || c.world == Some(world.world))
        || grid.is_some_and(|g| world.grid_cell(g).is_some());
    if !cell_exists {
        return Err(format!("{}: no cell {cell} in {}", scene.id, scene.world));
    }
    if !interior {
        for p in &scene.waypoints {
            let grid = fnv_world::cell_of(p.x, p.y);
            if world.grid_cell(grid).is_none() {
                return Err(format!(
                    "{}: waypoint {},{} is outside mapped cells",
                    scene.id, p.x, p.y
                ));
            }
        }
    }
    if let Some(battle) = &scene.battle {
        // Fighters stand on the worldspace's ground (nvf-play `stage_battle`), so a battle
        // needs an exterior start cell, and each side and the player a mapped cell.
        if interior {
            return Err(format!(
                "{}: battle: {cell} is an interior cell; a battle needs an exterior scene",
                scene.id
            ));
        }
        let spots = battle
            .sides
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("side {}", i + 1), s.x, s.y))
            .chain(scene.player_spot().map(|p| ("player".to_owned(), p.x, p.y)));
        for (what, x, y) in spots {
            if world.grid_cell(fnv_world::cell_of(x, y)).is_none() {
                return Err(format!(
                    "{}: battle {what}: {x},{y} is outside mapped cells of {}",
                    scene.id, scene.world
                ));
            }
        }
    }
    Ok(())
}

/// A battle scene's process (#5421): the play mode, which alone runs combat, detection and
/// AI, with the benchmark holding the view through the free camera (`battle::drive`). The
/// player stands at `spot` (dropped from the first key's height, then put on the ground when
/// the battle is staged) with god mode on (`--god`'s state, `nvf_play::combat`); no message
/// boxes; actors on whatever `--benchmark-actors` says, living by their packages as in any
/// play run. Detection of the player and the HUD are switched off through the game's own
/// state once the scripts run (`battle::drive`): the stripped test aids are not used.
fn battle_args(args: &mut Args, key: path::Waypoint, spot: path::Spot) {
    args.play = true;
    args.menu = false;
    args.new_game = false;
    args.no_actors = false;
    // The play mode adds `all` itself when none are given (main.rs).
    args.npc_packages.clear();
    args.god = true;
    args.no_messages = true;
    // The sky keeps the scene's hour (the game clock still runs for the AI); the weather is
    // already held by `--weather`, which the job gives (a pin, sky.rs `pinned`).
    args.still_sky = true;
    args.pos = Some(format!("{},{},{}", spot.x, spot.y, key.z));
    args.heading = key.yaw;
    args.pitch = 0.0;
}

pub(crate) fn install(app: &mut App, job: Job, start: Instant) {
    crate::graphics::ensure_render_diagnostics(app);
    if let Some(workload) = job.torture {
        torture::install(app, workload);
    }
    let shared = job.scenes.len() > 1;
    let stored = job.stored;
    // The performance overlay over the plugin's (`perf_overlay::PerfOverlayPlugin`, built
    // before): nothing else sets it in a benchmark (the settings' overlay rows are not
    // registered, settings.rs `BENCHMARK_ABSENT`), so `--fps` and the INI change nothing.
    // Shown from the first frame: its pipelines are built and its readings filled during
    // loading and warm-up, and nothing switches inside the measured interval [design: #5086].
    app.insert_resource(crate::perf_overlay::FpsCounter {
        show: job.overlay,
        rows: OVERLAY_ROWS,
    });
    if job.overlay {
        info!("benchmark: performance overlay on (frame rate, frame-time graph)");
    } else {
        info!("benchmark: performance overlay off (--benchmark-overlay off)");
    }
    if let Some(quality) = &job.quality {
        // The preset files read again, as the game reads them (the driver checked them); the
        // rows are registered with no INI (main.rs, settings.rs
        // `register_for_benchmark_quality`), and the preset is applied once they stand, before
        // the run's smooth terrain is fixed, so its choice is this run's.
        let (files, _) = crate::quality::read_files(&quality.dir);
        let (presets, _) = crate::quality::build(&files);
        app.insert_resource(crate::quality::QualityPresets {
            dir: quality.dir.clone(),
            presets,
        })
        .add_systems(
            PostStartup,
            runtime::apply_quality
                .after(nvf_play::settings::apply_stored)
                .before(nvf_play::settings::fix_smooth_terrain),
        );
    }
    // The play mode adds the gate too (a battle scene's process, #5421): a plugin is added
    // once.
    if !app.is_plugin_added::<crate::pipeline_gate::PipelineGatePlugin>() {
        app.add_plugins(crate::pipeline_gate::PipelineGatePlugin);
    }
    let battle = job.battle();
    let sweep = job.sweep.clone();
    app.init_resource::<runtime::Captured>()
        .insert_resource(Runtime::new(job, start))
        .insert_resource(bevy::winit::WinitSettings::continuous());
    if battle {
        // The view goes to the free camera before the play mode's physics set puts it there
        // (`nvf_play::free_cam::fly`, after `control::place_camera`).
        app.add_systems(
            Update,
            (
                runtime::tick
                    .before(crate::fly::fly)
                    .before(nvf_play::PlaySet::Physics),
                battle::drive
                    .after(runtime::tick)
                    .before(nvf_play::PlaySet::Physics),
            ),
        );
    } else {
        app.add_systems(Update, runtime::tick.before(crate::fly::fly));
    }
    if let Some(request) = sweep {
        if request.measure {
            // Planned once warm-up is over, then measured row by row (sweep_run.rs).
            app.insert_resource(request);
            sweep_run::install(app);
        } else {
            // The plan from the rows as registered and read, then the process ends (sweep.rs).
            app.insert_resource(request).add_systems(
                PostStartup,
                sweep::print_plan.after(nvf_play::settings::apply_stored),
            );
        }
    } else if stored {
        // The rows as the INI left them, once read (settings.rs `register_for_benchmark`):
        // nothing in the run changes them after.
        app.add_systems(
            PostStartup,
            runtime::record_settings.after(nvf_play::settings::apply_stored),
        );
    }
    if shared {
        // The next scene goes in through door travel's reset: `enter_scene` switches the
        // worldspace and sends the travel, `world::travel` drops the loaded cells, and
        // streaming loads the scene's cells around the posed camera.
        app.add_message::<nvf_play::Travel>().add_systems(
            Update,
            (runtime::enter_scene, crate::world::travel)
                .chain()
                .after(runtime::tick)
                .before(crate::fly::fly)
                .before(crate::world::stream),
        );
    }
}

/// A job over the named suite's scenes, for tests.
#[cfg(test)]
fn test_job(selection: &str, process: Process) -> Job {
    let (scenes, builtin) = path::Suite::load(selection).unwrap();
    Job {
        preset: "enhanced".into(),
        builtin,
        ttw: is_ttw(selection),
        process,
        torture: None,
        scenes: scenes
            .into_iter()
            .map(|scene| SceneJob {
                report: PathBuf::from(format!(".enhanced-{}.json", scene.id)),
                scene,
                screenshot: None,
            })
            .collect(),
        lamp_shadows: None,
        clouds: false,
        stored: false,
        overlay: true,
        quality: None,
        skip_data_errors: false,
        sweep: None,
    }
}

/// A shared job over the stock suite's world routes: every stock scene but the battle, which
/// never shares a process (#5421), for tests.
#[cfg(test)]
fn shared_routes_job() -> Job {
    let mut job = test_job("all", Process::Shared);
    job.scenes.retain(|s| s.scene.battle.is_none());
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn ttw_is_opt_in_and_requires_both_active_masters() {
        let (stock, _) = path::Suite::load("all").unwrap();
        assert!(stock.iter().all(|scene| !is_ttw(&scene.id)));
        let (ttw, stock_only) = path::Suite::load("ttw").unwrap();
        assert_eq!(ttw.len(), 3);
        assert!(!stock_only);
        assert!(!ttw_loaded(&[
            "FalloutNV.esm".into(),
            "Fallout3.esm".into()
        ]));
        assert!(!ttw_loaded(&["TaleOfTwoWastelands.esm".into()]));
        assert!(ttw_loaded(&[
            "FALLOUT3.ESM".into(),
            "TaleOfTwoWastelands.esm".into()
        ]));
    }

    #[test]
    fn benchmark_cli_selects_its_own_mode_and_validates_presets() {
        let parse = |opts: &[&str]| {
            let line = std::iter::once("nvforever")
                .chain(opts.iter().copied())
                .map(String::from)
                .collect();
            Args::try_parse_from(crate::with_default_mode(line))
        };
        let args = parse(&["--benchmark=all", "--benchmark-presets", "vanilla,enhanced"]).unwrap();
        assert!(!args.play && !args.menu);
        assert_eq!(presets(&args).unwrap(), [Preset::Vanilla, Preset::Enhanced]);
        assert_eq!(args.benchmark_process, None);
        let duplicate = parse(&[
            "--benchmark",
            "all",
            "--benchmark-presets",
            "vanilla,vanilla",
        ])
        .unwrap();
        assert!(presets(&duplicate).is_err());
        assert!(parse(&["--benchmark", "all", "--auto-fly", "4000"]).is_err());
        assert!(
            !parse(&["--benchmark-compare", "left.json", "right.json"])
                .unwrap()
                .play
        );
        let shared = parse(&["--benchmark", "all", "--benchmark-process", "shared"]).unwrap();
        assert_eq!(shared.benchmark_process, Some(Process::Shared));
        // Without a mode on the line (the default mode adds --play, which --benchmark conflicts
        // with, and clap then drops the requirement), the option needs --benchmark.
        assert!(Args::try_parse_from(["nvforever", "--benchmark-process", "shared"]).is_err());
        assert!(parse(&["--benchmark", "all", "--benchmark-process", "warm"]).is_err());
        // #5090: the upload is asked for on a benchmark run only.
        assert!(parse(&["--benchmark", "all", "--benchmark-upload"]).unwrap().benchmark_upload);
        assert!(!parse(&["--benchmark", "all"]).unwrap().benchmark_upload);
        assert!(Args::try_parse_from(["nvforever", "--benchmark-upload"]).is_err());
        // The look's source: flags unless asked; stored needs --benchmark like the others.
        assert_eq!(args.benchmark_settings, None);
        let stored = parse(&["--benchmark", "all", "--benchmark-settings", "stored"]).unwrap();
        assert_eq!(stored.benchmark_settings, Some(SettingsSource::Stored));
        let flags = parse(&["--benchmark", "all", "--benchmark-settings=flags"]).unwrap();
        assert_eq!(flags.benchmark_settings, Some(SettingsSource::Flags));
        assert!(parse(&["--benchmark", "all", "--benchmark-settings", "ini"]).is_err());
        assert!(Args::try_parse_from(["nvforever", "--benchmark-settings", "stored"]).is_err());
        // #5086: the overlay is on unless asked off; the option needs --benchmark too.
        assert_eq!(args.benchmark_overlay, None);
        assert_eq!(args.benchmark_overlay.unwrap_or_default(), Overlay::On);
        let off = parse(&["--benchmark", "all", "--benchmark-overlay", "off"]).unwrap();
        assert_eq!(off.benchmark_overlay, Some(Overlay::Off));
        let on = parse(&["--benchmark", "all", "--benchmark-overlay=on"]).unwrap();
        assert_eq!(on.benchmark_overlay, Some(Overlay::On));
        assert!(parse(&["--benchmark", "all", "--benchmark-overlay", "graph"]).is_err());
        assert!(Args::try_parse_from(["nvforever", "--benchmark-overlay", "off"]).is_err());
    }

    /// #5085: `--benchmark-quality` takes one preset by the names the Quality row shows,
    /// `veryhigh` as `very-high`, and needs `--benchmark`.
    #[test]
    fn the_quality_option_names_the_presets_and_needs_a_benchmark() {
        let parse = |opts: &[&str]| {
            let line = std::iter::once("nvforever")
                .chain(opts.iter().copied())
                .map(String::from)
                .collect();
            Args::try_parse_from(crate::with_default_mode(line))
        };
        assert_eq!(parse(&["--benchmark", "all"]).unwrap().benchmark_quality, None);
        let very = parse(&["--benchmark", "all", "--benchmark-quality", "very-high"]).unwrap();
        let alias = parse(&["--benchmark", "all", "--benchmark-quality=veryhigh"]).unwrap();
        assert_eq!(very.benchmark_quality, Some(QualityArg::VeryHigh));
        assert_eq!(alias.benchmark_quality, very.benchmark_quality);
        assert!(parse(&["--benchmark", "all", "--benchmark-quality", "ultra"]).is_err());
        assert!(parse(&["--benchmark", "all", "--benchmark-quality", "low,high"]).is_err(), "one preset a run");
        assert!(Args::try_parse_from(["nvforever", "--benchmark-quality", "low"]).is_err());
        // Each value: its own name on the command line, and the Quality row's name and file
        // (quality.rs), so a renamed preset fails here.
        let all = [
            QualityArg::Low,
            QualityArg::Medium,
            QualityArg::High,
            QualityArg::VeryHigh,
            QualityArg::SteamDeck,
        ];
        for q in all {
            let parsed = parse(&["--benchmark", "all", "--benchmark-quality", q.arg()]).unwrap();
            assert_eq!(parsed.benchmark_quality, Some(q));
            assert_eq!(q.to_possible_value().unwrap().get_name(), q.arg());
        }
        let labels: Vec<&str> = all.iter().map(|q| q.label()).collect();
        let mut expected: Vec<&str> = crate::quality::PRESETS.iter().map(|(l, _)| *l).collect();
        expected.push(crate::quality::STEAM_DECK);
        assert_eq!(labels, expected);
        assert_eq!(QualityArg::SteamDeck.file(), QualityArg::High.file(), "made from High's file");
        for (q, (label, file)) in all.iter().zip(crate::quality::PRESETS) {
            assert_eq!(q.file(), (label, file));
        }
    }

    /// #5085: the driver refuses the preset with stored settings and with torture scenes, and
    /// one whose file is missing or sets no row, naming the file and the folder; else the
    /// job carries the preset's name and its folder to every scene process.
    #[test]
    fn the_driver_checks_the_quality_preset_before_anything_is_written() {
        let dir = std::env::temp_dir().join(format!("nvf-bench-quality-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        // Made-up preset files, not any install's values.
        std::fs::write(dir.join("LOW.INI"), "[Display]\nbDrawShadows=0\n[LOD]\nfLODFadeOutMultObjects=2\n").unwrap();
        std::fs::write(dir.join("high.ini"), "[Display]\nbDrawShadows=1\n[LOD]\nfLODFadeOutMultObjects=8\n").unwrap();
        assert_eq!(quality_job(None, true, true, &dir).unwrap(), None, "no preset asked: nothing checked");
        let stored = quality_job(Some(QualityArg::Low), true, false, &dir).unwrap_err();
        assert!(stored.contains("--benchmark-settings stored"), "{stored}");
        let torture = quality_job(Some(QualityArg::Low), false, true, &dir).unwrap_err();
        assert!(torture.contains("torture scenes"), "{torture}");
        let (low, problems) = quality_job(Some(QualityArg::Low), false, false, &dir).unwrap().unwrap();
        assert_eq!(low, QualityJob { label: "Low".into(), dir: dir.clone() });
        assert!(problems.is_empty(), "{problems:?}");
        let medium = quality_job(Some(QualityArg::Medium), false, false, &dir).unwrap_err();
        assert_eq!(medium, format!("--benchmark-quality medium: medium.ini not found in {}", dir.display()));
        let (deck, _) = quality_job(Some(QualityArg::SteamDeck), false, false, &dir).unwrap().unwrap();
        assert_eq!(deck.label, crate::quality::STEAM_DECK);
        std::fs::write(dir.join("VeryHigh.ini"), "; no key a preset maps\n[Display]\niMultiSample=8\n").unwrap();
        let empty = quality_job(Some(QualityArg::VeryHigh), false, false, &dir).unwrap_err();
        assert!(empty.starts_with("--benchmark-quality very-high: VeryHigh.ini in ") && empty.contains("sets no row"), "{empty}");
        std::fs::remove_file(dir.join("high.ini")).unwrap();
        let no_high = quality_job(Some(QualityArg::SteamDeck), false, false, &dir).unwrap_err();
        assert!(no_high.starts_with("--benchmark-quality steam-deck: high.ini not found in "), "{no_high}");
        assert!(no_high.ends_with("(the Steam Deck preset is made from High's file)"), "{no_high}");
        std::fs::remove_dir_all(dir).unwrap();
        // The job's payload carries the preset to the scene process; without one, as before.
        let mut job = test_job("all", Process::Shared);
        assert!(!serde_json::to_string(&job).unwrap().contains("quality"));
        job.quality = Some(low.clone());
        let decoded: Job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        assert_eq!(decoded.quality(), Some(&low));
    }

    /// The benchmark's overlay: the frame rate and the graph, which read the frame times, and
    /// no row that starts the usage sampler or reads the frame split (#5086).
    #[test]
    fn the_overlay_shows_the_frame_rate_and_graph_only() {
        let rows = OVERLAY_ROWS;
        assert!(rows.fps && rows.graph && rows.needs_frames());
        assert!(!(rows.split || rows.cpu || rows.gpu || rows.vram || rows.ram || rows.loaded || rows.upscale));
        assert_eq!(rows.low, crate::perf_overlay::Low::OnePercent);
        // The job carries the choice outside its payload, as `stored`: the driver passes the
        // command line on, and `receive` reads it there.
        let job = test_job("all", Process::Shared);
        assert!(job.overlay());
        let json = serde_json::to_string(&job).unwrap();
        assert!(!json.contains("overlay"));
    }

    #[test]
    fn shared_runs_batch_a_presets_world_routes_and_scale_the_deadline() {
        let (stock, _) = path::Suite::load("all").unwrap();
        assert_eq!(stock.len(), 8);
        assert_eq!(
            batches(&stock, Process::Fresh),
            [0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 6..7, 7..8]
        );
        // The seven world routes share one process; the battle, last, runs in its own.
        assert_eq!(batches(&stock, Process::Shared), [0..7, 7..8]);
        assert_eq!(batches(&stock[..1], Process::Shared), [Range { start: 0, end: 1 }]);
        assert!(batches(&[], Process::Shared).is_empty());
        assert_eq!(process_mode(Process::Shared, false, false, false), Process::Shared);
        assert_eq!(process_mode(Process::Shared, true, false, false), Process::Fresh);
        assert_eq!(process_mode(Process::Shared, false, true, false), Process::Fresh);
        assert_eq!(process_mode(Process::Shared, false, false, true), Process::Fresh);
        assert_eq!(process_mode(Process::Fresh, false, false, false), Process::Fresh);
        assert_eq!(batch_process(Process::Shared, 5), Process::Shared);
        assert_eq!(batch_process(Process::Shared, 1), Process::Fresh);
        assert_eq!(batch_process(Process::Fresh, 1), Process::Fresh);
        assert_eq!(deadline(1), Duration::from_secs(900));
        assert_eq!(deadline(5), Duration::from_secs(4500));
        // One process takes the stock suite's world routes through the job's payload; the
        // whole suite, battle and all, never shares one.
        let shared = shared_routes_job();
        assert!(shared.check(false).is_ok());
        assert!(shared.check(true).is_err());
        let decoded: Job = serde_json::from_slice(&serde_json::to_vec(&shared).unwrap()).unwrap();
        assert_eq!(decoded.scenes.len(), 7);
        assert_eq!(decoded.process, Process::Shared);
        assert!(test_job("all", Process::Shared).check(false).is_err());
        assert!(test_job("all", Process::Fresh).check(false).is_err());
        let battle = test_job("battle-goodsprings", Process::Fresh);
        assert!(battle.battle() && battle.check(false).is_ok() && battle.check(true).is_ok());
        let mut torture = test_job("all", Process::Shared);
        torture.torture = Some(torture::Workload::Overdraw);
        assert!(torture.check(false).is_err());
        torture.scenes.truncate(1);
        assert!(torture.check(false).is_ok());
    }

    #[test]
    fn scene_overrides_follow_the_scene_and_are_undone_for_the_next() {
        use crate::light_shadows::{LightShadowMode, LightShadows};
        let mut job = test_job("all", Process::Shared);
        let index = |id: &str| job.scenes.iter().position(|s| s.scene.id == id).unwrap();
        let (night, vista, day) = (
            index("strip-night"),
            index("hoover-vista"),
            index("goodsprings-day"),
        );
        let mut graphics = crate::graphics::Graphics::preset(Preset::Enhanced);
        graphics.volumetric_clouds = false;
        job.apply_graphics(&mut graphics);
        assert!(
            !graphics.volumetric_clouds,
            "the first scene, Goodsprings, has no override"
        );
        let mut lamps = LightShadows::of(LightShadowMode::Off);
        job.apply_scene(night, &mut graphics, &mut lamps);
        assert_eq!(lamps, LightShadows::of(LightShadowMode::Performance));
        assert!(!graphics.volumetric_clouds);
        job.apply_scene(vista, &mut graphics, &mut lamps);
        assert_eq!(lamps, LightShadows::of(LightShadowMode::Off));
        assert!(graphics.volumetric_clouds);
        job.apply_scene(day, &mut graphics, &mut lamps);
        assert!(!graphics.volumetric_clouds);
        // The command line's lamp shadows win on every scene.
        job.lamp_shadows = Some(LightShadowMode::Quality);
        job.apply_scene(night, &mut graphics, &mut lamps);
        assert_eq!(lamps, LightShadows::of(LightShadowMode::Quality));
        job.apply_scene(day, &mut graphics, &mut lamps);
        assert_eq!(lamps, LightShadows::of(LightShadowMode::Quality));
    }

    /// A benchmark starts its sun shadows as a `--play` run does (main.rs: on when a mode is
    /// given or `--play` without `--no-sun-shadows`, Performance only when asked), so where
    /// the INI has no Sun shadows row a stored run draws what the player's game draws.
    #[test]
    fn sun_shadows_start_as_in_the_play_mode() {
        use crate::shadow_rate::sun_shadows_start;
        use crate::shadow_rate::SunShadowMode::{Performance, Quality};
        // `--no-sun-shadows` with `--sun-shadows` is refused by the command line
        // (`conflicts_with`), so that pair is left out.
        for (no, given) in [
            (false, None),
            (false, Some(Performance)),
            (false, Some(Quality)),
            (true, None),
        ] {
            let start = sun_shadows_at_start(no, given);
            // A benchmark is not a --play run: its start goes through the mode alone, and
            // must come out as a --play run's with the same switches (main.rs's rule).
            assert_eq!(
                sun_shadows_start(start.is_some(), false, no),
                sun_shadows_start(given.is_some(), true, no),
                "--no-sun-shadows {no}, --sun-shadows {given:?}"
            );
            // Performance only when asked for, as main.rs's `performance_shadows`.
            assert_eq!(start == Some(Performance), given == Some(Performance));
        }
        assert_eq!(sun_shadows_at_start(false, None), Some(Quality));
    }

    #[test]
    fn stored_settings_leave_the_players_rows_standing_in_every_scene() {
        use crate::light_shadows::{LightShadowMode, LightShadows};
        let mut job = test_job("all", Process::Shared);
        job.stored = true;
        let index = |id: &str| job.scenes.iter().position(|s| s.scene.id == id).unwrap();
        let (night, vista) = (index("strip-night"), index("hoover-vista"));
        assert_eq!(job.lamp_shadows_for(night), None, "no night default over the stored row");
        assert!(!job.clouds_for(vista), "no Hoover Dam clouds over the stored row");
        let mut graphics = crate::graphics::Graphics::preset(Preset::Enhanced);
        graphics.volumetric_clouds = false;
        job.apply_graphics(&mut graphics);
        assert!(!graphics.volumetric_clouds);
        // The rows as the INI set them stay as they are, scene after scene.
        graphics.volumetric_clouds = true;
        let mut lamps = LightShadows::of(LightShadowMode::Quality);
        for scene in [night, vista, 0] {
            job.apply_scene(scene, &mut graphics, &mut lamps);
            assert!(graphics.volumetric_clouds);
            assert_eq!(lamps, LightShadows::of(LightShadowMode::Quality));
        }
        // A lamp shadow mode given on the command line still holds.
        job.lamp_shadows = Some(LightShadowMode::Performance);
        assert_eq!(job.lamp_shadows_for(night), Some(LightShadowMode::Performance));
        // The flags run keeps its own choices.
        job.stored = false;
        job.lamp_shadows = None;
        assert_eq!(job.lamp_shadows_for(night), Some(LightShadowMode::Performance));
        assert!(job.clouds_for(vista));
    }

    #[test]
    fn a_missing_ttw_load_order_skips_every_scene_of_the_job() {
        let dir = std::env::temp_dir().join(format!("nvf-bench-ttw-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut job = test_job("ttw", Process::Shared);
        for scene in &mut job.scenes {
            scene.report = dir.join(&scene.report);
        }
        assert!(job
            .skip_if_missing_ttw(&["Fallout3.esm".into(), "TaleOfTwoWastelands.esm".into()])
            .is_none());
        assert_eq!(
            job.skip_if_missing_ttw(&["FalloutNV.esm".into()]),
            Some(AppExit::Success)
        );
        for scene in &job.scenes {
            let skipped: Option<report::SceneReport> = report::read_json(&scene.report).unwrap();
            assert!(skipped.is_none());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #5421: a battle scene runs alone in a shared run, the world routes on either side of
    /// it sharing as asked; a job never holds a battle scene with another.
    #[test]
    fn battle_scenes_run_alone_and_world_routes_still_share() {
        let (stock, _) = path::Suite::load("all").unwrap();
        let routes: Vec<path::Scene> = stock.into_iter().filter(|s| s.battle.is_none()).collect();
        assert_eq!(routes.len(), 7);
        let battle = path::tests::battle_fixture();
        let mut scenes = routes[..2].to_vec();
        scenes.push(battle.clone());
        scenes.extend(routes[2..5].iter().cloned());
        scenes.push(battle.clone());
        assert_eq!(batches(&scenes, Process::Shared), [0..2, 2..3, 3..6, 6..7]);
        assert_eq!(batches(&scenes, Process::Fresh).len(), 7);
        assert_eq!(batches(&scenes[2..3], Process::Shared), [Range { start: 0, end: 1 }]);
        // Two battles in a row: each alone.
        assert_eq!(batches(&[battle.clone(), battle.clone()], Process::Shared), [0..1, 1..2]);
        let mut job = shared_routes_job();
        job.scenes[1].scene = battle.clone();
        assert!(!job.battle());
        assert!(job.check(false).is_err(), "a battle scene never shares");
        job.scenes.truncate(2);
        job.scenes.remove(0);
        job.process = Process::Fresh;
        assert!(job.battle());
        assert!(job.check(false).is_ok());
        assert!(job.check(true).is_ok(), "one scene: --benchmark-actors changes nothing");
        // Its payload carries the battle to the scene process.
        let decoded: Job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        assert_eq!(decoded.scenes[0].scene.battle, battle.battle);
        assert!(!test_job("all", Process::Shared).battle());
        assert!(!shared_routes_job().battle());
    }

    /// #5421: a battle scene's process is the play mode with god mode, no message boxes and
    /// actors (whatever --benchmark-actors says), the player at its spot.
    #[test]
    fn a_battle_job_runs_the_play_mode_with_the_player_out_of_the_picture() {
        let line = crate::with_default_mode(
            ["nvforever", "--benchmark", "battle-fixture", "--benchmark-job"]
                .into_iter()
                .map(String::from)
                .collect(),
        );
        let mut args = Args::try_parse_from(line).unwrap();
        assert!(!args.play && !args.god && !args.no_messages);
        args.no_actors = true;
        args.npc_packages = vec!["all".into()];
        let scene = path::tests::battle_fixture();
        let key = scene.waypoints[0];
        battle_args(&mut args, key, scene.player_spot().unwrap());
        assert!(args.play && !args.menu && !args.new_game);
        assert!(args.god && args.no_messages && args.still_sky);
        assert!(!args.no_actors && args.npc_packages.is_empty());
        assert_eq!(args.pos.as_deref(), Some("-69900,1500,9150"));
        assert_eq!(args.heading, key.yaw);
    }

    /// #5088: a scene-folder job writes a scene the load order cannot run as skipped, with
    /// its reason beside the capture for the driver; other jobs carry no such switch.
    #[test]
    fn a_scene_folder_job_writes_skipped_scenes_with_their_reason() {
        let dir = std::env::temp_dir().join(format!("nvf-bench-skip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut job = test_job("goodsprings-day", Process::Fresh);
        assert!(!serde_json::to_string(&job).unwrap().contains("skip_data_errors"));
        job.skip_data_errors = true;
        let decoded: Job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        assert!(decoded.skips_data_errors());
        for scene in &mut job.scenes {
            scene.report = dir.join(&scene.report);
        }
        assert_eq!(job.skip("goodsprings-day: no worldspace Elsewhere"), AppExit::Success);
        let scene = &job.scenes[0];
        let capture: Option<report::SceneReport> = report::read_json(&scene.report).unwrap();
        assert!(capture.is_none());
        let note = skip_note(&scene.report);
        assert_eq!(note.file_name().unwrap(), ".enhanced-goodsprings-day.skip");
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "no worldspace Elsewhere\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
