use super::path::Scene;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{BufReader, BufWriter, Write as _};
use std::path::Path;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub engine_version: String,
    pub engine_revision: Option<String>,
    pub revision_unavailable: Option<String>,
    pub builtin: bool,
    pub actors: bool,
    pub weather_seed: u64,
    /// The stock suite's version (path.rs `STOCK_SUITE_VERSION`) for a run of the stock suite
    /// or one of its scenes; absent for TTW, torture, scene files and the scene folder, and
    /// in reports written before the field (read through [`Report::suite_version`]) [design:
    /// #5421].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// The scene folder's files the run's scenes came from, by name only (`--benchmark
    /// custom` or a folder scene's id, #5088); empty for every other run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_files: Vec<String>,
    /// What built the engine that ran [design: #5089]. Absent in reports written before the
    /// field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildInfo>,
    pub presets: Vec<PresetReport>,
}

/// What built the engine that ran: who made it, from which commit and with which Cargo
/// profile, so results of official builds stay apart from those of local, modified or
/// unoptimised ones [design: #5089].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BuildInfo {
    /// `nvf_build::Provenance::label`: `official release`, `official nightly`, `fork build`
    /// or `local build`.
    pub provenance: String,
    /// The project's own release or nightly workflow made it (`Provenance::is_official`:
    /// `NVF_OFFICIAL_BUILD` and `NVF_BUILD_ORIGIN`, which `.github/workflows/build.yml` sets).
    /// Self-reported by build-time variables: a label, never proof (nvf-build, #4939).
    pub official: bool,
    /// `nvf_build::ORIGIN`: the repository whose workflow built it, or `source`.
    pub origin: String,
    /// The commit stamped into the executable when it was built (build.rs `commit_file`,
    /// #7894); absent when the build did not record one.
    pub commit: Option<String>,
    /// Cargo's `PROFILE` for the build script: `release` or `debug`, the profile the build's
    /// own profile inherits from [documented: The Cargo Book, "Environment variables Cargo
    /// sets for build scripts"]; `unknown` when not set.
    pub profile: String,
    /// Cargo's `OPT_LEVEL` for the engine crate (same source): `3` for `--release`, `1` for
    /// `cargo quick` and the dev profile (engine/Cargo.toml).
    pub opt_level: String,
    pub debug_assertions: bool,
    /// Files under `engine/`, `crates/` and the root Cargo files that differ from the commit
    /// (changed, or new and not ignored) in the engine's source checkout when the benchmark
    /// ran; absent when there is no checkout of the build's commit or git could not say.
    /// Whether the executable was built with them is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted_files: Option<usize>,
}

impl BuildInfo {
    /// An official release or nightly, optimised as `--release` builds it, with no
    /// uncommitted source known: the results that may stand beside other official ones.
    pub fn official_unmodified(&self) -> bool {
        self.official
            && self.profile == "release"
            && self.opt_level == "3"
            && !self.debug_assertions
            && self.uncommitted_files.unwrap_or(0) == 0
    }

    /// The summary's build line.
    fn line(&self) -> String {
        let mut parts = vec![escape(&self.provenance)];
        if self.origin != "source" && !self.official {
            parts.push(format!("from {}", escape(&self.origin)));
        }
        parts.push(self.commit.as_deref().map_or_else(
            || "commit not recorded".to_owned(),
            |c| format!("commit {}", escape(&c.chars().take(12).collect::<String>())),
        ));
        parts.push(format!(
            "{} profile (opt-level {}){}",
            escape(&self.profile),
            escape(&self.opt_level),
            if self.debug_assertions { ", debug assertions" } else { "" }
        ));
        match self.uncommitted_files {
            Some(0) => parts.push("source checkout clean".into()),
            Some(n) => parts.push(format!(
                "{n} uncommitted engine source file{} in the checkout",
                if n == 1 { "" } else { "s" }
            )),
            None => {}
        }
        let verdict = if self.official_unmodified() {
            "an official unmodified build"
        } else {
            "not an official unmodified build: keep these numbers apart from official results"
        };
        format!("Build: {} · {verdict}\n\n", parts.join(" · "))
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PresetReport {
    pub name: String,
    pub overall: Stats,
    pub scenes: Vec<SceneReport>,
}

impl PresetReport {
    pub fn new(name: String, scenes: Vec<SceneReport>) -> Self {
        let overall = Stats::from_frames(
            scenes
                .iter()
                .flat_map(|s| s.frames.iter().map(|f| f.duration_ns)),
        );
        Self {
            name,
            overall,
            scenes,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SceneReport {
    pub path: Scene,
    pub load_s: f64,
    pub warmup_s: f64,
    pub conditions: Conditions,
    pub stats: Stats,
    pub frames: Vec<Frame>,
    pub gpu_samples: Vec<GpuSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) workload: Option<super::torture::Descriptor>,
    /// A battle scene's staging and how it stood (#5421). Absent for every other scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battle: Option<BattleOutcome>,
}

/// What a battle scene staged and how its sides stood over the measured frames [design:
/// #5421]. The staging (the bases, `asked`, `placed` and `fighters_digest`) is the same in
/// every run of the same scene file and load order; the standing counts are the fight's
/// outcome, which varies with frame pacing, and are never a reason to refuse a comparison.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BattleOutcome {
    pub sides: Vec<BattleSide>,
    /// A digest of the placed fighters in order: each one's reference and base FormID
    /// (FNV-1a 64, hex). Equal digests: the same fighters with the same references, so the
    /// same carried items (leveled picks follow the reference, `fnv_sim::leveled`).
    pub fighters_digest: String,
    /// Actors not placed by the battle that were in a combat state when measuring ended.
    pub others_in_combat: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BattleSide {
    /// As the scene names it.
    pub base: String,
    /// The base it resolved to, `0x…` in the load order.
    pub form: String,
    pub asked: u32,
    pub placed: u32,
    /// Alive when measuring started and when it ended.
    pub standing_at_start: u32,
    pub standing_at_end: u32,
}

impl BattleOutcome {
    /// Whether two runs staged the same fighters: the same bases, counts asked and placed,
    /// and digest. Standing counts are not compared.
    pub fn same_staging(&self, other: &BattleOutcome) -> bool {
        let staging = |o: &BattleOutcome| {
            o.sides
                .iter()
                .map(|s| (s.base.clone(), s.form.clone(), s.asked, s.placed))
                .collect::<Vec<_>>()
        };
        self.fighters_digest == other.fighters_digest && staging(self) == staging(other)
    }

    /// Standing at the end of placed, per side: `12/25 · 17/25`.
    fn standing_at_end(&self) -> String {
        self.sides
            .iter()
            .map(|s| format!("{}/{}", s.standing_at_end, s.placed))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// [`BattleOutcome::fighters_digest`] of fighters as (reference, base) FormIDs, in order.
pub fn fighters_digest(fighters: impl IntoIterator<Item = (u32, u32)>) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for (reference, base) in fighters {
        for byte in reference.to_le_bytes().into_iter().chain(base.to_le_bytes()) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
    }
    format!("{hash:016x}")
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct Conditions {
    pub cpu: Option<String>,
    pub adapter: Option<String>,
    pub backend: Option<String>,
    pub driver: Option<String>,
    pub width_px: u32,
    pub height_px: u32,
    pub present_mode: String,
    pub graphics: String,
    pub sun_shadows: bool,
    pub lamp_shadows: String,
    pub upscaler_requested: String,
    pub upscaler_drawn: Option<String>,
    pub msaa_samples: u32,
    pub fov_degrees: f32,
    pub stream_radius: i32,
    pub plugins: Vec<String>,
    /// How the scene's engine process was shared; reports written before the field
    /// existed were all `fresh`.
    #[serde(default)]
    pub process: Process,
    /// The scene's place among the scenes its process ran (0: the first).
    #[serde(default)]
    pub ordinal: usize,
    /// With `--benchmark-settings stored`: every Graphics and Display row the run read from
    /// `NVForever.ini`, as the INI keeps it (key, text). Absent: the presets and the command
    /// line alone (`flags`, as every report written before the field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, String>>,
    /// With stored settings: `NVForever.ini` held none of the rows (no file, an empty one, one
    /// without them), so `settings` are the rows as a fresh install has them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_stored_rows: bool,
    /// The performance overlay's frame rate row and frame-time graph were drawn over the
    /// measured frames (`--benchmark-overlay`, on by default) [design: #5086]. Reports written
    /// before the field load as `false` (drawn without it, unless `--fps` was given), so they
    /// do not compare with runs that draw it.
    #[serde(default)]
    pub overlay: bool,
    /// With `--benchmark-quality`: the install's quality preset applied over the look, and
    /// its rows as drawn [design: #5085]. Absent: no preset (as every report written before
    /// the field), so such reports still compare with runs without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityTier>,
}

/// A quality preset as a run applied it (`--benchmark-quality`): its name as the settings'
/// Quality row shows it ("Very High") and each of its rows as the INI would keep it (key,
/// text), a row kept from the command line with the command line's state. No folder: the
/// game folder's path is not part of the conditions.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct QualityTier {
    pub preset: String,
    pub rows: BTreeMap<String, String>,
}

/// `--benchmark-process`: one engine process per scene (`fresh`), or one per preset for
/// its world routes (`shared`).
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Process {
    #[default]
    Fresh,
    Shared,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Frame {
    pub duration_ns: u64,
    pub main_thread_ms: Option<f32>,
    /// The part of `main_thread_ms` between two runs of the main schedule: the render
    /// thread handoff, extraction and window events. Absent in reports written before this
    /// field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_wait_ms: Option<f32>,
    pub render_thread_ms: Option<f32>,
    pub surface_wait_ms: Option<f32>,
    pub loaded_cells: usize,
    pub entities: usize,
    pub vram_used_mib: Option<u64>,
    pub vram_budget_mib: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physics_step_ms: Option<f64>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GpuSample {
    pub recorded_elapsed_ns: u64,
    pub wall_ms: Option<f64>,
    pub passes_ms: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Stats {
    pub frames: usize,
    pub duration_s: f64,
    pub mean_ms: f64,
    pub avg_fps: Option<f64>,
    pub median_ms: f64,
    pub median_fps: Option<f64>,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub low_1_ms: f64,
    pub low_1_fps: Option<f64>,
    pub low_0_1_ms: f64,
    pub low_0_1_fps: Option<f64>,
    pub min_ms: f64,
    pub max_ms: f64,
    pub hitches_over_33_3_ms: usize,
    pub hitches_over_50_ms: usize,
}

impl Stats {
    pub fn from_frames(frames: impl IntoIterator<Item = u64>) -> Self {
        let mut times: Vec<_> = frames.into_iter().collect();
        times.sort_unstable();
        let n = times.len();
        let ms = |ns: u64| ns as f64 / 1_000_000.0;
        let total = |ns: &[u64]| ns.iter().map(|&v| u128::from(v)).sum::<u128>() as f64;
        let mean = |ns: &[u64]| total(ns) / (ns.len().max(1) as f64 * 1_000_000.0);
        let fps = |ms: f64| (ms > 0.0).then_some(1_000.0 / ms);
        let rank = |p: usize| {
            times
                .get((n * p).div_ceil(100).saturating_sub(1))
                .copied()
                .map_or(0.0, ms)
        };
        let tail = |per: usize| mean(&times[n - (n / per).max(1).min(n)..]);
        let mean_ms = mean(&times);
        let median_ms = if n == 0 {
            0.0
        } else {
            (ms(times[(n - 1) / 2]) + ms(times[n / 2])) / 2.0
        };
        let low_1_ms = tail(100);
        let low_0_1_ms = tail(1000);
        Self {
            frames: n,
            duration_s: total(&times) / 1e9,
            mean_ms,
            avg_fps: fps(mean_ms),
            median_ms,
            median_fps: fps(median_ms),
            p95_ms: rank(95),
            p99_ms: rank(99),
            low_1_ms,
            low_1_fps: fps(low_1_ms),
            low_0_1_ms,
            low_0_1_fps: fps(low_0_1_ms),
            min_ms: times.first().copied().map_or(0.0, ms),
            max_ms: times.last().copied().map_or(0.0, ms),
            hitches_over_33_3_ms: n - times.partition_point(|&v| v <= 33_300_000),
            hitches_over_50_ms: n - times.partition_point(|&v| v <= 50_000_000),
        }
    }
}

fn num(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |n| format!("{n:.2}"))
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\n', '\r'], " ")
}

impl Report {
    /// The stock suite's version the run measured: the field, else, for a report written
    /// before it, version 1 when it is a stock run (`builtin`) whose every scene is one of
    /// version 1's (torture reports are `builtin` too, and their ids are not); none for every
    /// other run.
    pub fn suite_version(&self) -> Option<u32> {
        if self.suite_version.is_some() {
            return self.suite_version;
        }
        let v1 = super::path::STOCK_SUITES[0];
        let stock = self.builtin
            && self
                .presets
                .iter()
                .flat_map(|p| &p.scenes)
                .all(|s| v1.contains(&s.path.id.as_str()));
        stock.then_some(1)
    }

    /// The summary's list of the plugins the scenes ran with, in load order and by file name
    /// (a `--plugins` given with a path is named as the upload names it) [design: #5089]. One
    /// list when every scene had the same; else where to find each scene's.
    fn plugins_line(&self) -> String {
        let mut lists = self
            .presets
            .iter()
            .flat_map(|p| &p.scenes)
            .map(|s| &s.conditions.plugins);
        let Some(first) = lists.next() else {
            return String::new();
        };
        if lists.any(|l| l != first) {
            return "\nPlugins: they differ between scenes (each scene's load order is listed in benchmark.json)\n".into();
        }
        let names: Vec<String> = first
            .iter()
            .map(|p| escape(p.rsplit(['/', '\\']).next().unwrap_or(p)))
            .collect();
        format!(
            "\nPlugins ({}, in load order): {}\n",
            names.len(),
            if names.is_empty() { "none".into() } else { names.join(", ") }
        )
    }

    pub fn markdown(&self) -> String {
        let suite = self
            .suite_version()
            .map_or_else(String::new, |v| format!(" · stock suite {v}"));
        let mut out = format!(
            "# NVForever benchmark\n\nEngine {} ({}) · actors {}{suite}\n\n{}",
            escape(&self.engine_version),
            escape(
                self.engine_revision
                    .as_deref()
                    .unwrap_or("revision unavailable")
            ),
            if self.actors { "on" } else { "off" },
            self.build.as_ref().map_or_else(String::new, BuildInfo::line)
        );
        if !self.scene_files.is_empty() {
            let files: Vec<String> = self.scene_files.iter().map(|f| escape(f)).collect();
            let _ = writeln!(out, "Scenes from the scene folder: {}\n", files.join(", "));
        }
        for reason in &self.skipped {
            let _ = writeln!(out, "Skipped {}.\n", escape(reason));
        }
        if self.presets.is_empty() {
            return out;
        }
        out.push_str("| Preset | Scene | Frames | Seconds | Avg FPS | Median FPS | p95 ms | p99 ms | 1% low FPS | 0.1% low FPS | >33.3 ms | >50 ms | Load s | Warmup s |\n");
        out.push_str("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for p in &self.presets {
            let rows = std::iter::once(("Overall", &p.overall, None)).chain(
                p.scenes
                    .iter()
                    .map(|s| (s.path.id.as_str(), &s.stats, Some((s.load_s, s.warmup_s)))),
            );
            for (name, s, times) in rows {
                let (load, warmup) = times.map_or((None, None), |(l, w)| (Some(l), Some(w)));
                let _ = writeln!(out, "| {} | {} | {} | {:.2} | {} | {} | {:.2} | {:.2} | {} | {} | {} | {} | {} | {} |",
                    escape(&p.name), escape(name), s.frames, s.duration_s, num(s.avg_fps), num(s.median_fps),
                    s.p95_ms, s.p99_ms, num(s.low_1_fps), num(s.low_0_1_fps), s.hitches_over_33_3_ms, s.hitches_over_50_ms, num(load), num(warmup));
            }
        }
        if self.presets.len() > 1 {
            out.push_str("\n## Average FPS by preset\n\n| Scene |");
            for p in &self.presets {
                let _ = write!(out, " {} |", escape(&p.name));
            }
            out.push_str("\n| --- |");
            for _ in &self.presets {
                out.push_str(" ---: |");
            }
            out.push_str("\n| Overall |");
            for p in &self.presets {
                let _ = write!(out, " {} |", num(p.overall.avg_fps));
            }
            out.push('\n');
            for (i, scene) in self.presets[0].scenes.iter().enumerate() {
                let _ = write!(out, "| {} |", escape(&scene.path.id));
                for p in &self.presets {
                    let _ = write!(out, " {} |", num(p.scenes[i].stats.avg_fps));
                }
                out.push('\n');
            }
        }
        out.push_str("\n## Engine timings and memory\n\n| Preset | Scene | Main ms | Extract wait ms | Render ms | GPU wall ms | GPU samples | Peak cells | Peak entities | Peak VRAM MiB | Upscaler |\n");
        out.push_str("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
        for preset in &self.presets {
            for scene in &preset.scenes {
                let main = average(
                    scene
                        .frames
                        .iter()
                        .filter_map(|f| f.main_thread_ms.map(f64::from)),
                );
                let extract = average(
                    scene
                        .frames
                        .iter()
                        .filter_map(|f| f.extract_wait_ms.map(f64::from)),
                );
                let render = average(
                    scene
                        .frames
                        .iter()
                        .filter_map(|f| f.render_thread_ms.map(f64::from)),
                );
                let gpu = average(scene.gpu_samples.iter().filter_map(|g| g.wall_ms));
                let cells = scene
                    .frames
                    .iter()
                    .map(|f| f.loaded_cells)
                    .max()
                    .unwrap_or(0);
                let entities = scene.frames.iter().map(|f| f.entities).max().unwrap_or(0);
                let vram = scene
                    .frames
                    .iter()
                    .filter_map(|f| f.vram_used_mib)
                    .max()
                    .map_or_else(|| "—".into(), |v| v.to_string());
                let upscaler = &scene.conditions;
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | {} | {} | {cells} | {entities} | {vram} | {} |",
                    escape(&preset.name),
                    escape(&scene.path.id),
                    num(main),
                    num(extract),
                    num(render),
                    num(gpu),
                    scene.gpu_samples.len(),
                    escape(
                        upscaler
                            .upscaler_drawn
                            .as_deref()
                            .unwrap_or(&upscaler.upscaler_requested)
                    )
                );
            }
        }
        let workloads = self.presets.iter().flat_map(|p| {
            p.scenes
                .iter()
                .filter_map(move |s| s.workload.as_ref().map(|w| (p, s, w)))
        });
        if workloads.clone().next().is_some() {
            out.push_str("\n## Procedural workloads\n\n| Preset | Scene | Mesh instances | Rigs | Lights | Shadow lights | Blended layers | Bodies | Mean physics step ms |\n");
            out.push_str("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
            for (preset, scene, w) in workloads {
                let step = average(scene.frames.iter().filter_map(|f| f.physics_step_ms));
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    escape(&preset.name),
                    escape(&scene.path.id),
                    w.instances,
                    w.skinned_rigs,
                    w.point_lights,
                    w.shadow_lights,
                    w.transparent_layers,
                    w.dynamic_bodies,
                    num(step)
                );
            }
        }
        let battles = self.presets.iter().flat_map(|p| {
            p.scenes
                .iter()
                .filter_map(move |s| s.battle.as_ref().map(|b| (p, s, b)))
        });
        if battles.clone().next().is_some() {
            out.push_str("\n## Battles\n\nBattle scenes always have actors (`--benchmark-actors` is for the other routes). Standing: alive when measuring started and when it ended.\n\n| Preset | Scene | Side | Base | Placed | Standing at start | Standing at end |\n");
            out.push_str("| --- | --- | ---: | --- | ---: | ---: | ---: |\n");
            for (preset, scene, b) in battles {
                for (i, side) in b.sides.iter().enumerate() {
                    let _ = writeln!(
                        out,
                        "| {} | {} | {} | {} | {} of {} | {} | {} |",
                        escape(&preset.name),
                        escape(&scene.path.id),
                        i + 1,
                        escape(&side.base),
                        side.placed,
                        side.asked,
                        side.standing_at_start,
                        side.standing_at_end
                    );
                }
                let _ = writeln!(
                    out,
                    "| {} | {} | — | others in combat at the end | {} | — | — |",
                    escape(&preset.name),
                    escape(&scene.path.id),
                    b.others_in_combat
                );
            }
        }
        if let Some(scene) = self.presets.first().and_then(|p| p.scenes.first()) {
            let c = &scene.conditions;
            let _ = writeln!(
                out,
                "\n{} · {} ({}) · {} × {} · {}",
                escape(c.cpu.as_deref().unwrap_or("CPU unavailable")),
                escape(c.adapter.as_deref().unwrap_or("adapter unavailable")),
                escape(c.backend.as_deref().unwrap_or("backend unavailable")),
                c.width_px,
                c.height_px,
                escape(&c.present_mode)
            );
            out.push_str(&self.plugins_line());
            match (&c.settings, c.no_stored_rows) {
                (Some(rows), false) => {
                    let _ = writeln!(
                        out,
                        "\nSettings: {} stored graphics and display rows of NVForever.ini (listed in benchmark.json)",
                        rows.len()
                    );
                }
                (Some(rows), true) => {
                    let _ = writeln!(
                        out,
                        "\nSettings: a fresh install's: NVForever.ini holds none of the {} graphics and display rows (listed in benchmark.json)",
                        rows.len()
                    );
                }
                (None, _) => {}
            }
            if let Some(q) = &c.quality {
                let _ = writeln!(
                    out,
                    "\nQuality: {} (the quality preset's {} rows over the look, listed in benchmark.json)",
                    escape(&q.preset),
                    q.rows.len()
                );
            }
            if !c.overlay {
                out.push_str("
Drawn without the performance overlay (--benchmark-overlay off).
");
            }
        }
        out
    }

    pub fn compare(&self, after: &Report) -> Result<String, String> {
        if self.schema_version != SCHEMA_VERSION || after.schema_version != SCHEMA_VERSION {
            return Err("unsupported benchmark report schema".into());
        }
        // Before every other check: two stock versions also differ in their scene sets, and
        // this says why. Strict for a single scene too, though its route may be unchanged
        // [design: #5421].
        if let (Some(a), Some(b)) = (self.suite_version(), after.suite_version()) {
            if a != b {
                return Err(format!(
                    "benchmark reports come from different versions of the stock suite ({a} and {b}): their scenes differ, so compare runs of the same version"
                ));
            }
        }
        if !self.skipped.is_empty() || !after.skipped.is_empty() {
            return Err("benchmark reports contain skipped scenes".into());
        }
        if (self.builtin, self.actors, self.weather_seed)
            != (after.builtin, after.actors, after.weather_seed)
            || self.presets.len() != after.presets.len()
            || self.presets.is_empty()
        {
            return Err("benchmark reports have different run conditions or preset sets".into());
        }
        let mut outcomes: Vec<(String, String, String, String)> = Vec::new();
        let mut out = String::from("| Preset | Scene | Before FPS | After FPS | Δ FPS | Δ FPS % | Δ p99 ms | Δ 1% low FPS | Δ 0.1% low FPS |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for before in &self.presets {
            let next = after
                .presets
                .iter()
                .find(|p| p.name == before.name)
                .ok_or("benchmark preset missing from second report")?;
            if before.scenes.len() != next.scenes.len() || before.scenes.is_empty() {
                return Err(format!("{} has different scene sets", before.name));
            }
            let mut row = |name, a: &Stats, b: &Stats| {
                let delta = |a: Option<f64>, b| a.zip(b).map(|(a, b)| b - a);
                let percent = a.avg_fps.zip(b.avg_fps).map(|(a, b)| (b / a - 1.0) * 100.0);
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | {} | {:+.2} | {} | {} |",
                    escape(&before.name),
                    escape(name),
                    num(a.avg_fps),
                    num(b.avg_fps),
                    num(delta(a.avg_fps, b.avg_fps)),
                    num(percent),
                    b.p99_ms - a.p99_ms,
                    num(delta(a.low_1_fps, b.low_1_fps)),
                    num(delta(a.low_0_1_fps, b.low_0_1_fps))
                );
            };
            row("Overall", &before.overall, &next.overall);
            for a in &before.scenes {
                let b = next
                    .scenes
                    .iter()
                    .find(|b| a.path.id == b.path.id)
                    .ok_or("benchmark scene missing from second report")?;
                if a.path == b.path && a.workload == b.workload && a.conditions.overlay != b.conditions.overlay {
                    return Err(format!(
                        "{} / {}: one report drew the performance overlay and the other did not (reports from before #5086 load as without it; --benchmark-overlay off draws without it)",
                        before.name, a.path.id
                    ));
                }
                if a.path == b.path && a.workload == b.workload && a.conditions.quality != b.conditions.quality {
                    let name = |q: &Option<QualityTier>| {
                        q.as_ref().map_or("none (no --benchmark-quality)", |q| q.preset.as_str()).to_owned()
                    };
                    let (qa, qb) = (name(&a.conditions.quality), name(&b.conditions.quality));
                    return Err(if qa == qb {
                        format!(
                            "{} / {}: the same quality preset ({qa}) with other rows (an edited preset file, or a row kept from the command line)",
                            before.name, a.path.id
                        )
                    } else {
                        format!("{} / {}: quality {qa} against {qb}", before.name, a.path.id)
                    });
                }
                if a.path != b.path || a.conditions != b.conditions || a.workload != b.workload {
                    return Err(format!(
                        "{} / {} has different paths or conditions",
                        before.name, a.path.id
                    ));
                }
                // The same scene staged other fighters (a changed load order, a base that now
                // resolves elsewhere): not the same load. The outcome alone never refuses.
                match (&a.battle, &b.battle) {
                    (Some(x), Some(y)) if !x.same_staging(y) => {
                        return Err(format!(
                            "{} / {}: the battle staged other fighters (sides, counts placed or fighters digest differ)",
                            before.name, a.path.id
                        ));
                    }
                    (Some(_), None) | (None, Some(_)) => {
                        return Err(format!(
                            "{} / {}: only one report has the battle's staging",
                            before.name, a.path.id
                        ));
                    }
                    _ => {}
                }
                row(&a.path.id, &a.stats, &b.stats);
                if let (Some(x), Some(y)) = (&a.battle, &b.battle) {
                    outcomes.push((before.name.clone(), a.path.id.clone(), x.standing_at_end(), y.standing_at_end()));
                }
            }
        }
        if !outcomes.is_empty() {
            out.push_str("\nBattle outcomes (standing at the end of placed, per side; they vary from run to run and are not compared):\n\n| Preset | Scene | Before | After |\n| --- | --- | --- | --- |\n");
            for (preset, scene, x, y) in outcomes {
                let _ = writeln!(out, "| {} | {} | {x} | {y} |", escape(&preset), escape(&scene));
            }
        }
        Ok(out)
    }
}

fn average(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0u32), |(sum, n), v| (sum + v, n + 1));
    (count > 0).then(|| sum / f64::from(count))
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_reader(BufReader::new(file)).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn writer(path: &Path) -> Result<BufWriter<std::fs::File>, String> {
    fnv_install::guard_write(path, None).map_err(|e| e.to_string())?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(BufWriter::new)
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let mut out = writer(path)?;
    serde_json::to_writer(&mut out, value).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(out)
        .and_then(|_| out.flush())
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(presets: &[&str], duration_ns: u64) -> Report {
        let (scenes, builtin) = super::super::path::Suite::load("goodsprings-day").unwrap();
        let scene = &scenes[0];
        Report {
            schema_version: SCHEMA_VERSION,
            engine_version: "test".into(),
            engine_revision: None,
            revision_unavailable: Some("test".into()),
            builtin,
            actors: false,
            weather_seed: 42,
            suite_version: Some(super::super::path::STOCK_SUITE_VERSION),
            skipped: Vec::new(),
            scene_files: Vec::new(),
            build: None,
            presets: presets
                .iter()
                .map(|name| {
                    PresetReport::new(
                        (*name).into(),
                        vec![SceneReport {
                            path: scene.clone(),
                            load_s: 3.0,
                            warmup_s: 8.0,
                            conditions: Conditions {
                                cpu: None,
                                adapter: Some("GPU | fixture".into()),
                                backend: Some("Vulkan".into()),
                                driver: None,
                                width_px: 1920,
                                height_px: 1080,
                                present_mode: "AutoNoVsync".into(),
                                graphics: (*name).into(),
                                sun_shadows: true,
                                lamp_shadows: "Off".into(),
                                upscaler_requested: "Off".into(),
                                upscaler_drawn: None,
                                msaa_samples: 4,
                                fov_degrees: 75.0,
                                stream_radius: 2,
                                plugins: vec!["FalloutNV.esm".into()],
                                process: Process::Fresh,
                                ordinal: 0,
                                settings: None,
                                no_stored_rows: false,
                                overlay: true,
                                quality: None,
                            },
                            stats: Stats::from_frames([duration_ns]),
                            frames: vec![Frame {
                                duration_ns,
                                main_thread_ms: Some(1.0),
                                extract_wait_ms: None,
                                render_thread_ms: None,
                                surface_wait_ms: None,
                                loaded_cells: 25,
                                entities: 250,
                                vram_used_mib: None,
                                vram_budget_mib: None,
                                physics_step_ms: None,
                            }],
                            gpu_samples: Vec::new(),
                            workload: None,
                            battle: None,
                        }],
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn percentiles_and_slowest_tails_have_distinct_meanings() {
        let stats = Stats::from_frames((1..=2000).rev().map(|i| i * 1_000_000));
        assert_eq!(stats.frames, 2000);
        assert_eq!(stats.duration_s, 2001.0);
        assert_eq!(
            (stats.median_ms, stats.p95_ms, stats.p99_ms),
            (1000.5, 1900.0, 1980.0)
        );
        assert_eq!(stats.low_1_ms, 1990.5);
        assert_eq!(stats.low_0_1_ms, 1999.5);
        assert_eq!(stats.low_1_fps, Some(1000.0 / 1990.5));
        assert_eq!(stats.low_0_1_fps, Some(1000.0 / 1999.5));
        assert_eq!((stats.min_ms, stats.max_ms), (1.0, 2000.0));
        assert_eq!(
            (stats.hitches_over_33_3_ms, stats.hitches_over_50_ms),
            (1967, 1950)
        );
        let edge = Stats::from_frames([1, 33_300_000, 50_000_000, 50_000_001]);
        assert_eq!((edge.hitches_over_33_3_ms, edge.hitches_over_50_ms), (2, 1));
        assert_eq!(edge.low_0_1_ms, edge.max_ms);
    }

    #[test]
    fn json_roundtrips_raw_frames_and_markdown_compares_presets() {
        let report = fixture(&["vanilla", "enhanced"], 10_000_000);
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"schema_version\":1"));
        let decoded: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.presets[0].scenes[0].frames[0].duration_ns,
            10_000_000
        );
        assert_eq!(decoded.presets[1].overall.avg_fps, Some(100.0));
        assert_eq!(report.markdown(), decoded.markdown());
        assert!(report.markdown().contains("| Scene | vanilla | enhanced |"));
        assert!(report
            .markdown()
            .contains("| goodsprings-day | 100.00 | 100.00 |"));
    }

    #[test]
    fn compare_matches_presets_by_name_and_checks_path_and_conditions() {
        let before = fixture(&["vanilla", "enhanced"], 10_000_000);
        let mut after = fixture(&["enhanced", "vanilla"], 20_000_000);
        let diff = before.compare(&after).unwrap();
        assert!(diff
            .contains("| vanilla | goodsprings-day | 100.00 | 50.00 | -50.00 | -50.00 | +10.00 |"));
        after.presets[0].scenes[0].conditions.width_px /= 2;
        assert!(before
            .compare(&after)
            .unwrap_err()
            .contains("different paths or conditions"));
    }

    #[test]
    fn process_round_trips_old_reports_load_as_fresh_and_modes_never_compare() {
        let fresh = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&fresh).unwrap();
        assert!(json.contains("\"process\":\"fresh\",\"ordinal\":0"));
        let old = json.replace(",\"process\":\"fresh\",\"ordinal\":0", "");
        assert!(!old.contains("process"));
        let decoded: Report = serde_json::from_str(&old).unwrap();
        let conditions = &decoded.presets[0].scenes[0].conditions;
        assert_eq!(
            (conditions.process, conditions.ordinal),
            (Process::Fresh, 0)
        );
        let mut shared = fixture(&["vanilla"], 10_000_000);
        shared.presets[0].scenes[0].conditions.process = Process::Shared;
        let json = serde_json::to_string(&shared).unwrap();
        assert!(json.contains("\"process\":\"shared\""));
        let decoded: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.presets[0].scenes[0].conditions.process,
            Process::Shared
        );
        assert!(fresh
            .compare(&shared)
            .unwrap_err()
            .contains("different paths or conditions"));
        let mut later = fixture(&["vanilla"], 10_000_000);
        later.presets[0].scenes[0].conditions.ordinal = 1;
        assert!(fresh.compare(&later).is_err());
    }

    #[test]
    fn stored_settings_round_trip_old_reports_load_without_and_never_compare_with_flags() {
        let flags = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&flags).unwrap();
        assert!(!json.contains("\"settings\""), "a flags run's report is as before");
        let mut stored = fixture(&["vanilla"], 10_000_000);
        let rows: BTreeMap<String, String> = [("anti-aliasing", "Off"), ("bloom", "1")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        stored.presets[0].scenes[0].conditions.settings = Some(rows.clone());
        let json = serde_json::to_string(&stored).unwrap();
        assert!(json.contains("\"settings\":{\"anti-aliasing\":\"Off\",\"bloom\":\"1\"}"));
        let decoded: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.presets[0].scenes[0].conditions.settings.as_ref(),
            Some(&rows)
        );
        assert!(stored
            .markdown()
            .contains("Settings: 2 stored graphics and display rows"));
        assert!(!flags.markdown().contains("Settings:"));
        // A report written before the field loads as a flags run.
        let old: Report = serde_json::from_str(&serde_json::to_string(&flags).unwrap()).unwrap();
        assert_eq!(old.presets[0].scenes[0].conditions.settings, None);
        assert!(flags
            .compare(&stored)
            .unwrap_err()
            .contains("different paths or conditions"));
        let mut other = fixture(&["vanilla"], 10_000_000);
        let mut changed = rows.clone();
        changed.insert("anti-aliasing".into(), "4x".into());
        other.presets[0].scenes[0].conditions.settings = Some(changed);
        assert!(stored.compare(&other).is_err(), "different stored rows");
        let mut same = fixture(&["vanilla"], 20_000_000);
        same.presets[0].scenes[0].conditions.settings = Some(rows.clone());
        assert!(stored.compare(&same).is_ok());
        // No stored rows: a fresh install's, said so, and never compared with stored ones.
        assert!(!serde_json::to_string(&stored).unwrap().contains("no_stored_rows"));
        let fresh_install = |duration_ns| {
            let mut report = fixture(&["vanilla"], duration_ns);
            report.presets[0].scenes[0].conditions.settings = Some(rows.clone());
            report.presets[0].scenes[0].conditions.no_stored_rows = true;
            report
        };
        let fresh = fresh_install(10_000_000);
        assert!(serde_json::to_string(&fresh)
            .unwrap()
            .contains("\"no_stored_rows\":true"));
        assert!(fresh.markdown().contains(
            "Settings: a fresh install's: NVForever.ini holds none of the 2 graphics and display rows"
        ));
        assert!(stored.compare(&fresh).is_err());
        // A missing file and one without the rows give the same conditions: they compare.
        assert!(fresh.compare(&fresh_install(20_000_000)).is_ok());
    }

    /// #5086: the overlay is recorded, an older report loads as drawn without it, and runs
    /// with and without it never compare.
    #[test]
    fn overlay_round_trips_old_reports_load_without_and_never_compare_across() {
        let with = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&with).unwrap();
        assert!(json.contains("\"overlay\":true"));
        assert!(!with.markdown().contains("performance overlay"), "the default says nothing");
        let old = json.replace(",\"overlay\":true", "");
        assert!(!old.contains("overlay"));
        let old: Report = serde_json::from_str(&old).unwrap();
        assert!(!old.presets[0].scenes[0].conditions.overlay);
        let mut without = fixture(&["vanilla"], 20_000_000);
        without.presets[0].scenes[0].conditions.overlay = false;
        assert!(serde_json::to_string(&without).unwrap().contains("\"overlay\":false"));
        assert!(without
            .markdown()
            .contains("
Drawn without the performance overlay (--benchmark-overlay off).
"));
        for (a, b) in [(&with, &without), (&without, &with), (&with, &old)] {
            assert!(a
                .compare(b)
                .unwrap_err()
                .contains("one report drew the performance overlay and the other did not"));
        }
        assert!(without.compare(&old).is_ok(), "both drawn without it");
        assert!(with.compare(&fixture(&["vanilla"], 20_000_000)).is_ok());
    }

    /// #5085: the quality preset is recorded with its rows, an older report loads as without
    /// one, the summary names it, and reports of different presets (or of none) never
    /// compare, each said so.
    #[test]
    fn quality_round_trips_old_reports_load_without_and_different_presets_never_compare() {
        let tier = |preset: &str, shadows: &str| QualityTier {
            preset: preset.into(),
            rows: [("sun-shadows", shadows), ("glow", "0")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        };
        let with = |t: QualityTier, duration_ns| {
            let mut report = fixture(&["vanilla"], duration_ns);
            report.presets[0].scenes[0].conditions.quality = Some(t);
            report
        };
        let none = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&none).unwrap();
        assert!(!json.contains("quality"), "a run without a preset writes no field");
        let old: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(old.presets[0].scenes[0].conditions.quality, None);
        assert!(!none.markdown().contains("Quality:"));
        let low = with(tier("Low", "Off"), 10_000_000);
        let json = serde_json::to_string(&low).unwrap();
        assert!(json.contains("\"quality\":{\"preset\":\"Low\",\"rows\":{\"glow\":\"0\",\"sun-shadows\":\"Off\"}}"), "{json}");
        let decoded: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.presets[0].scenes[0].conditions.quality, Some(tier("Low", "Off")));
        assert!(low
            .markdown()
            .contains("\nQuality: Low (the quality preset's 2 rows over the look, listed in benchmark.json)\n"));
        let high = with(tier("High", "Quality"), 20_000_000);
        assert_eq!(low.compare(&high).unwrap_err(), "vanilla / goodsprings-day: quality Low against High");
        assert_eq!(
            low.compare(&none).unwrap_err(),
            "vanilla / goodsprings-day: quality Low against none (no --benchmark-quality)"
        );
        assert!(none.compare(&low).unwrap_err().contains("quality none (no --benchmark-quality) against Low"));
        assert!(low
            .compare(&with(tier("Low", "Quality"), 20_000_000))
            .unwrap_err()
            .contains("the same quality preset (Low) with other rows"));
        assert!(low.compare(&with(tier("Low", "Off"), 20_000_000)).is_ok());
    }

    fn battle_report(standing_end: [u32; 2], digest: &str, duration_ns: u64) -> Report {
        let mut report = fixture(&["vanilla"], duration_ns);
        let scene = &mut report.presets[0].scenes[0];
        scene.path = super::super::path::tests::battle_fixture();
        let side = |base: &str, form: &str, end| BattleSide {
            base: base.into(),
            form: form.into(),
            asked: 25,
            placed: 25,
            standing_at_start: 25,
            standing_at_end: end,
        };
        scene.battle = Some(BattleOutcome {
            sides: vec![side("SideOneBase", "0x00000F01", standing_end[0]), side("0x00ABCDEF", "0x00ABCDEF", standing_end[1])],
            fighters_digest: digest.into(),
            others_in_combat: 3,
        });
        report
    }

    /// #5421: the battle descriptor round-trips, the summary has a Battles table, and compare
    /// refuses other staging but never another outcome.
    #[test]
    fn battles_are_reported_and_compare_refuses_other_staging_not_other_outcomes() {
        let plain = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("battle"), "a scene without a battle writes none");
        assert!(!plain.markdown().contains("## Battles"));
        let digest = fighters_digest([(0xFF00_0001, 0xF01), (0xFF00_0002, 0xF01)]);
        assert_eq!(digest.len(), 16);
        assert_ne!(digest, fighters_digest([(0xFF00_0002, 0xF01), (0xFF00_0001, 0xF01)]), "order counts");
        assert_eq!(digest, fighters_digest([(0xFF00_0001, 0xF01), (0xFF00_0002, 0xF01)]));
        let a = battle_report([17, 12], &digest, 10_000_000);
        let json = serde_json::to_string(&a).unwrap();
        assert!(json.contains("\"fighters_digest\""), "{json}");
        let decoded: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.presets[0].scenes[0].battle, a.presets[0].scenes[0].battle);
        let md = a.markdown();
        assert!(md.contains("## Battles"), "{md}");
        assert!(md.contains("| vanilla | battle-fixture | 1 | SideOneBase | 25 of 25 | 25 | 17 |"), "{md}");
        assert!(md.contains("| vanilla | battle-fixture | — | others in combat at the end | 3 | — | — |"), "{md}");
        // Another outcome compares, and the outcomes are printed beside the rows.
        let b = battle_report([9, 20], &digest, 20_000_000);
        let diff = a.compare(&b).unwrap();
        assert!(diff.contains("| vanilla | battle-fixture | 17/25 · 12/25 | 9/25 · 20/25 |"), "{diff}");
        // Other staging never compares.
        let other = battle_report([17, 12], &fighters_digest([(1, 2)]), 10_000_000);
        assert!(a.compare(&other).unwrap_err().contains("the battle staged other fighters"));
        let mut fewer = battle_report([17, 12], &digest, 10_000_000);
        fewer.presets[0].scenes[0].battle.as_mut().unwrap().sides[1].placed = 24;
        assert!(a.compare(&fewer).unwrap_err().contains("the battle staged other fighters"));
        let mut elsewhere = battle_report([17, 12], &digest, 10_000_000);
        elsewhere.presets[0].scenes[0].battle.as_mut().unwrap().sides[0].form = "0x00000F02".into();
        assert!(a.compare(&elsewhere).is_err());
        let mut missing = battle_report([17, 12], &digest, 10_000_000);
        missing.presets[0].scenes[0].battle = None;
        assert!(a.compare(&missing).unwrap_err().contains("only one report has the battle's staging"));
        // Another battle in the scene file is another path.
        let mut moved = battle_report([17, 12], &digest, 10_000_000);
        moved.presets[0].scenes[0].path.battle.as_mut().unwrap().sides[0].x += 100.0;
        assert!(a.compare(&moved).unwrap_err().contains("different paths or conditions"));
    }

    /// #5421: the stock suite's version is recorded and named in the summary; a stock report
    /// from before the field reads as version 1, a torture or custom one as none; reports of
    /// two versions never compare, said before the scene sets are.
    #[test]
    fn the_stock_suite_version_is_recorded_and_versions_never_compare() {
        let v2 = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&v2).unwrap();
        assert!(json.contains("\"suite_version\":2"), "{json}");
        assert_eq!(v2.suite_version(), Some(2));
        assert!(v2.markdown().contains(" · actors off · stock suite 2\n"), "{}", v2.markdown());
        // A report written before the field: a stock run of version 1's scenes.
        let old: Report = serde_json::from_str(&json.replace(",\"suite_version\":2", "")).unwrap();
        assert_eq!((old.suite_version, old.suite_version()), (None, Some(1)));
        assert!(old.markdown().contains(" · stock suite 1\n"));
        // An old torture report is `builtin` too, but its scenes are no stock suite's.
        let mut torture = fixture(&["vanilla"], 10_000_000);
        torture.suite_version = None;
        torture.presets[0].scenes[0].path.id = "overdraw".into();
        assert_eq!(torture.suite_version(), None);
        assert!(!torture.markdown().contains("stock suite"));
        let mut custom = fixture(&["vanilla"], 10_000_000);
        custom.builtin = false;
        custom.suite_version = None;
        assert_eq!(custom.suite_version(), None);
        // A v1 single scene against the same scene in v2: refused, though the route is the same.
        assert_eq!(
            old.compare(&v2).unwrap_err(),
            "benchmark reports come from different versions of the stock suite (1 and 2): their scenes differ, so compare runs of the same version"
        );
        assert!(v2.compare(&old).unwrap_err().contains("(2 and 1)"));
        // The version is said before the scene sets: a v1 report of five scenes against a v2
        // one of eight.
        let mut five = fixture(&["vanilla"], 10_000_000);
        five.suite_version = None;
        let scene = serde_json::to_string(&five.presets[0].scenes[0]).unwrap();
        five.presets[0].scenes = (0..5).map(|_| serde_json::from_str(&scene).unwrap()).collect();
        let mut eight = fixture(&["vanilla"], 10_000_000);
        eight.presets[0].scenes = (0..8).map(|_| serde_json::from_str(&scene).unwrap()).collect();
        let refused = five.compare(&eight).unwrap_err();
        assert!(refused.starts_with("benchmark reports come from different versions"), "{refused}");
        // The same version compares; without the version line the scene sets would refuse.
        let mut eight_v2 = fixture(&["vanilla"], 20_000_000);
        eight_v2.presets[0].scenes = (0..8).map(|_| serde_json::from_str(&scene).unwrap()).collect();
        five.suite_version = Some(2);
        assert_eq!(five.compare(&eight_v2).unwrap_err(), "vanilla has different scene sets");
        assert!(v2.compare(&fixture(&["vanilla"], 20_000_000)).is_ok());
    }

    /// #5088: a scene-folder run names its files (names only) in the report and the summary;
    /// other runs write no field.
    #[test]
    fn a_scene_folder_run_names_its_files() {
        let plain = fixture(&["vanilla"], 10_000_000);
        assert!(!serde_json::to_string(&plain).unwrap().contains("scene_files"));
        assert!(!plain.markdown().contains("scene folder"));
        let mut custom = fixture(&["vanilla"], 10_000_000);
        custom.builtin = false;
        custom.suite_version = None;
        custom.scene_files = vec!["a-route.toml".into(), "b|odd.json".into()];
        custom.skipped = vec!["vanilla-far-view — no worldspace Elsewhere".into()];
        let json = serde_json::to_string(&custom).unwrap();
        assert!(json.contains("\"scene_files\":[\"a-route.toml\",\"b|odd.json\"]"), "{json}");
        let back: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(back.scene_files, custom.scene_files);
        let md = custom.markdown();
        assert!(md.contains("Scenes from the scene folder: a-route.toml, b\\|odd.json\n"), "{md}");
        assert!(md.contains("Skipped vanilla-far-view — no worldspace Elsewhere."), "{md}");
        assert!(custom.compare(&custom).unwrap_err().contains("skipped scenes"));
    }

    /// A made-up official release's build: optimised, from the project's workflow.
    fn official_build() -> BuildInfo {
        BuildInfo {
            provenance: "official release".into(),
            official: true,
            origin: "LootJunkieAzza/NVForever".into(),
            commit: Some("0123456789abcdef0123456789abcdef01234567".into()),
            profile: "release".into(),
            opt_level: "3".into(),
            debug_assertions: false,
            uncommitted_files: None,
        }
    }

    /// #5089: the report records what built the engine, the summary names it and says
    /// whether it is an official unmodified build; reports from before the field still load.
    #[test]
    fn the_build_is_recorded_and_modified_builds_are_marked() {
        let old = fixture(&["vanilla"], 10_000_000);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("\"build\""), "{json}");
        assert!(!old.markdown().contains("Build:"));
        assert_eq!(serde_json::from_str::<Report>(&json).unwrap().build, None);

        let mut release = fixture(&["vanilla"], 10_000_000);
        release.build = Some(official_build());
        let json = serde_json::to_string(&release).unwrap();
        assert!(json.contains("\"official\":true"), "{json}");
        assert!(!json.contains("uncommitted_files"), "absent when not known: {json}");
        let back: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(back.build, release.build);
        assert!(release.build.as_ref().unwrap().official_unmodified());
        let md = release.markdown();
        assert!(
            md.contains("Build: official release · commit 0123456789ab · release profile (opt-level 3) · an official unmodified build\n"),
            "{md}"
        );

        // Each of these keeps a build apart from official results.
        type Change = fn(&mut BuildInfo);
        let modified: [(&str, Change); 5] = [
            ("local", |b| {
                b.provenance = "local build".into();
                b.official = false;
                b.origin = "source".into();
            }),
            ("fork", |b| {
                b.provenance = "fork build".into();
                b.official = false;
                b.origin = "someone/nvforever".into();
            }),
            ("quick", |b| b.opt_level = "1".into()),
            ("debug", |b| {
                b.profile = "debug".into();
                b.debug_assertions = true;
            }),
            ("dirty", |b| b.uncommitted_files = Some(3)),
        ];
        for (name, change) in modified {
            let mut b = official_build();
            change(&mut b);
            assert!(!b.official_unmodified(), "{name}");
            assert!(
                b.line().contains("not an official unmodified build: keep these numbers apart from official results"),
                "{name}: {}",
                b.line()
            );
        }
        let mut local = official_build();
        local.provenance = "local build".into();
        local.official = false;
        local.origin = "source".into();
        local.commit = None;
        local.uncommitted_files = Some(1);
        assert_eq!(
            local.line(),
            "Build: local build · commit not recorded · release profile (opt-level 3) · 1 uncommitted engine source file in the checkout · not an official unmodified build: keep these numbers apart from official results\n\n"
        );
        local.uncommitted_files = Some(0);
        assert!(local.line().contains(" · source checkout clean · "), "{}", local.line());
        let mut fork = official_build();
        fork.provenance = "fork build".into();
        fork.official = false;
        fork.origin = "someone/nvforever".into();
        assert!(fork.line().starts_with("Build: fork build · from someone/nvforever · commit "), "{}", fork.line());
    }

    /// #5089: the summary (which the launcher's results view shows) lists the plugins the
    /// scenes ran with, in load order and by file name.
    #[test]
    fn the_summary_lists_the_plugins() {
        let mut report = fixture(&["vanilla", "enhanced"], 10_000_000);
        assert!(report.markdown().contains("\nPlugins (1, in load order): FalloutNV.esm\n"));
        let order = vec![
            "FalloutNV.esm".to_string(),
            r"C:\mods\Made Up.esp".into(),
            "/home/someone/mods/Other|Odd.esm".into(),
        ];
        for p in &mut report.presets {
            for s in &mut p.scenes {
                s.conditions.plugins = order.clone();
            }
        }
        let md = report.markdown();
        assert!(md.contains("\nPlugins (3, in load order): FalloutNV.esm, Made Up.esp, Other\\|Odd.esm\n"), "{md}");
        // The full paths stay in benchmark.json, as before.
        assert!(serde_json::to_string(&report).unwrap().contains("Made Up.esp"));
        report.presets[1].scenes[0].conditions.plugins.pop();
        assert!(report.markdown().contains("\nPlugins: they differ between scenes"));
        for p in &mut report.presets {
            for s in &mut p.scenes {
                s.conditions.plugins.clear();
            }
        }
        assert!(report.markdown().contains("\nPlugins (0, in load order): none\n"));
    }
}
