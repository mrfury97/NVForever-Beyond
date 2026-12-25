//! `--benchmark-upload` (#5090; docs/design/player-reports.md §3.4): after `benchmark
//! complete`, the finished report as an `nvf-benchmark/1` result, written to the reports
//! folder and sent once (`crate::reports::bench_upload` decides who may send it and where,
//! and sends it). Never fails the run: it prints one line saying what became of the result.
//!
//! The result is [`payload`] of the report: the run, and per preset and scene the
//! conditions and statistics as `benchmark.json` has them, the load and warm-up times, a
//! frame-time histogram in the session summary's buckets (`reports::summary::BUCKETS_MS`)
//! and the median of each GPU pass. Not the per-frame list or the raw GPU samples, nor the
//! route's camera keys. The conditions are hardware, driver and setting names and numbers,
//! and the plugins, each cut to its file name (a `--plugins` given with a path sends only
//! the name). A custom route's scene ids are the player's own text, limited by
//! `Scene::validate` to 1-48 characters of `a-z`, `0-9` and `-`. The whole text then goes
//! through the reports' redaction with the folders a session hides (the home folder, the
//! Data, game and NVForever folders, the `--mo2` folders: `reports::hide_folders`, set by
//! [`after_run`]).

use super::report::{Report, SceneReport};
use crate::reports::{bench_upload, summary};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What [`encode`] leaves out, in order, when a result is over the cap: the per-pass GPU
/// medians (the wall median stays). Nothing else is cut: the scenes of a run share one load
/// order, so its plugin list repeats and compresses to almost nothing after the first, and a
/// result of the largest suite (2 presets of 32 scenes) is some tens of KiB.
const CUT_NAMES: [&str; 1] = ["gpu_passes_ms"];

/// The `nvf-benchmark/1` document of a finished report (module notes).
pub(super) fn payload(report: &Report, install_id: &str, official: bool) -> Value {
    let presets: Vec<Value> = report
        .presets
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "overall": p.overall,
                "scenes": p.scenes.iter().map(scene).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "schema": bench_upload::SCHEMA,
        "install_id": install_id,
        // Made once per result: a result kept for a later start is resent as it was written,
        // so the server stores it once even when an earlier answer was lost (#5219 wire format).
        "result_id": uuid::Uuid::new_v4().to_string(),
        "build": {
            "version": report.engine_version,
            "revision": report.engine_revision,
            "official": official,
        },
        // No `suite_version` yet (#5421): whether the ingest server takes a field `nvf-benchmark/1`
        // does not name is not known here (its validator, in NVForever-Data, was not readable),
        // so it waits for that answer rather than risk a refused result. A stock run's scene
        // ids say its version meanwhile (path.rs `STOCK_SUITES`).
        "run": {
            "report_schema": report.schema_version,
            "route": if report.builtin { "builtin" } else { "custom" },
            "actors": report.actors,
            "weather_seed": report.weather_seed,
            "skipped": report.skipped,
        },
        "presets": presets,
    })
}

/// One scene's part of the result.
fn scene(s: &SceneReport) -> Value {
    let mut histogram = [0u64; summary::BUCKETS_MS.len()];
    for f in &s.frames {
        histogram[summary::bucket((f.duration_ns as f64 / 1e6) as f32)] += 1;
    }
    let mut passes: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for g in &s.gpu_samples {
        for (name, ms) in &g.passes_ms {
            passes.entry(name.as_str()).or_default().push(*ms);
        }
    }
    let passes: Map<String, Value> = passes
        .into_iter()
        .filter_map(|(name, ms)| median(ms).map(|m| (name.to_string(), json!(m))))
        .collect();
    let mut v = json!({
        "id": s.path.id,
        "conditions": s.conditions,
        "load_s": s.load_s,
        "warmup_s": s.warmup_s,
        "stats": s.stats,
        "histogram": histogram,
        "gpu_wall_ms": median(s.gpu_samples.iter().filter_map(|g| g.wall_ms).collect()),
        "gpu_passes_ms": passes,
    });
    // A plugin given with a path (`--plugins`) is sent by its file name, as the summary's
    // load order names plugins.
    v["conditions"]["plugins"] = json!(s.conditions.plugins.iter().map(|p| file_name(p)).collect::<Vec<_>>());
    if let Some(w) = &s.workload {
        v["workload"] = json!(w);
    }
    // No `battle` yet (#5421), for the reason `suite_version` waits (see `payload`): the
    // battle scene is in the default suite, so every stock upload would carry a field
    // `nvf-benchmark/1` does not name. The scene id says it was a battle meanwhile.
    v
}

/// The last part of a path, `\` and `/` alike (a Windows path read on any platform).
fn file_name(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

/// The median of finite values: the middle one, or the mean of the two middle ones.
fn median(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|v| v.is_finite());
    values.sort_by(f64::total_cmp);
    let n = values.len();
    (n > 0).then(|| (values[(n - 1) / 2] + values[n / 2]) / 2.0)
}

/// A result ready to write and send.
#[derive(Debug)]
pub(super) struct Encoded {
    /// The JSON as sent, before gzip (written to the reports folder).
    pub json: Vec<u8>,
    pub gz: Vec<u8>,
    /// What was left out to fit ([`CUT_NAMES`]), also listed in the document's `cut`.
    pub cut: Vec<&'static str>,
}

/// Every scene object of a result.
fn for_each_scene(v: &mut Value, mut f: impl FnMut(&mut Map<String, Value>)) {
    for p in v["presets"].as_array_mut().into_iter().flatten() {
        for s in p["scenes"].as_array_mut().into_iter().flatten() {
            if let Some(s) = s.as_object_mut() {
                f(s);
            }
        }
    }
}

/// `v` as redacted JSON and gzip within `cap` compressed bytes, leaving out [`CUT_NAMES`]
/// in order while it is over; an error saying so when it is over even then.
pub(super) fn encode(mut v: Value, cap: usize, redact: impl Fn(&str) -> String) -> Result<Encoded, String> {
    let cuts: [fn(&mut Value); 1] = [|v| {
        for_each_scene(v, |s| {
            s.remove("gpu_passes_ms");
        })
    }];
    let mut json = redact(&v.to_string()).into_bytes();
    let mut gz = crate::reports::upload::gzip(&json);
    let mut cut = Vec::new();
    for (name, f) in CUT_NAMES.into_iter().zip(cuts) {
        if gz.len() <= cap {
            break;
        }
        f(&mut v);
        cut.push(name);
        v["cut"] = json!(cut);
        json = redact(&v.to_string()).into_bytes();
        gz = crate::reports::upload::gzip(&json);
    }
    if gz.len() > cap {
        return Err(format!(
            "the result is too large to send: {} KiB compressed without the GPU passes, over the server's {} KiB",
            gz.len().div_ceil(1024),
            cap / 1024
        ));
    }
    Ok(Encoded { json, gz, cut })
}

/// `--benchmark-upload` after the report is written (module notes). `developer_data`:
/// `--data` / `NVFOREVER_DATA` was given; `data`: the run's Data folder and `mo2` its Mod
/// Organizer 2 folders, hidden in the result as a session summary hides them (the driver
/// never builds the reports' plugin, which sets them in a game).
pub(super) fn after_run(report: &Report, developer_data: bool, data: &Path, mo2: &[(PathBuf, &'static str)]) {
    eprintln!("{}", upload(report, developer_data, data, mo2));
}

/// The result of `report` for `install_id`, encoded with the folders a session hides set
/// first: one step, so no result is encoded without them.
fn encode_hidden(report: &Report, install_id: &str, data: &Path, mo2: &[(PathBuf, &'static str)]) -> Result<Encoded, String> {
    crate::reports::hide_folders(data, mo2);
    encode(payload(report, install_id, crate::reports::OFFICIAL_BUILD), bench_upload::MAX_COMPRESSED, crate::reports::redact)
}

fn upload(report: &Report, developer_data: bool, data: &Path, mo2: &[(PathBuf, &'static str)]) -> String {
    let not_sent = |why: String| format!("benchmark upload: not sent: {why}");
    let sender = match bench_upload::sender(developer_data) {
        Ok(s) => s,
        Err(why) => return not_sent(why),
    };
    let encoded = match encode_hidden(report, &sender.install_id, data, mo2) {
        Ok(e) => e,
        Err(why) => return not_sent(why),
    };
    let (pending, sent) = match bench_upload::folders() {
        Ok(f) => f,
        Err(why) => return not_sent(format!("the reports folder cannot be used: {why}")),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let keep_to = sender.keep_for_later.then_some(sender.endpoint.as_str());
    let file = match bench_upload::write_pending(&pending, &encoded.json, now, std::process::id(), keep_to) {
        Ok(f) => f,
        Err(why) => return not_sent(format!("the result could not be written: {why}")),
    };
    let attempt = bench_upload::send(&sender, &encoded.gz);
    let place = bench_upload::settle(&file, &sent, attempt.outcome, sender.keep_for_later);
    let line = bench_upload::line(&sender.endpoint, &attempt, &place);
    if encoded.cut.is_empty() {
        line
    } else {
        format!("{line} (left out to fit: {})", encoded.cut.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::super::report::{Conditions, Frame, GpuSample, PresetReport, Process, Stats};
    use super::*;

    fn scene_report(id_frames: &[u64], plugins: Vec<String>) -> SceneReport {
        let (scenes, _) = super::super::path::Suite::load("goodsprings-day").unwrap();
        let frame = |duration_ns| Frame {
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
        };
        let sample = |wall: f64, shadow: f64| GpuSample {
            recorded_elapsed_ns: 1,
            wall_ms: Some(wall),
            passes_ms: [("shadows".to_string(), shadow), ("main_opaque".to_string(), 2.0)].into_iter().collect(),
        };
        SceneReport {
            path: scenes[0].clone(),
            load_s: 3.0,
            warmup_s: 8.0,
            conditions: Conditions {
                cpu: Some("Some CPU".into()),
                adapter: Some("Some GPU".into()),
                backend: Some("Vulkan".into()),
                driver: Some("driver 1.2".into()),
                width_px: 1920,
                height_px: 1080,
                present_mode: "AutoNoVsync".into(),
                graphics: "vanilla".into(),
                sun_shadows: true,
                lamp_shadows: "Off".into(),
                upscaler_requested: "Off".into(),
                upscaler_drawn: None,
                msaa_samples: 4,
                fov_degrees: 75.0,
                stream_radius: 2,
                plugins,
                process: Process::Fresh,
                ordinal: 0,
                settings: None,
                no_stored_rows: false,
                overlay: true,
                quality: None,
            },
            stats: Stats::from_frames(id_frames.iter().copied()),
            frames: id_frames.iter().copied().map(frame).collect(),
            gpu_samples: vec![sample(5.0, 1.0), sample(7.0, 3.0), sample(6.0, 2.0)],
            workload: None,
            battle: None,
        }
    }

    fn report(scenes: Vec<SceneReport>) -> Report {
        Report {
            schema_version: super::super::report::SCHEMA_VERSION,
            engine_version: "0.9.0".into(),
            engine_revision: Some("abc1234".into()),
            revision_unavailable: None,
            builtin: true,
            actors: false,
            weather_seed: 42,
            suite_version: Some(super::super::path::STOCK_SUITE_VERSION),
            skipped: Vec::new(),
            scene_files: Vec::new(),
            build: None,
            presets: vec![PresetReport::new("vanilla".into(), scenes)],
        }
    }

    /// Frames of 5, 10, 14, 20, 30, 40, 60 and 120 ms: one in each bucket.
    const FRAMES: [u64; 8] = [5_000_000, 10_000_000, 14_000_000, 20_000_000, 30_000_000, 40_000_000, 60_000_000, 120_000_000];

    #[test]
    fn the_result_has_the_run_and_each_scene_but_no_frames() {
        let r = report(vec![scene_report(&FRAMES, vec!["FalloutNV.esm".into()])]);
        let v = payload(&r, "id-1", false);
        assert_eq!(v["schema"], "nvf-benchmark/1");
        assert_eq!(v["install_id"], "id-1");
        let id = v["result_id"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok(), "{id}");
        assert_ne!(payload(&r, "id-1", false)["result_id"], v["result_id"], "a new result, a new ID");
        assert_eq!(v["build"], json!({ "version": "0.9.0", "revision": "abc1234", "official": false }));
        assert_eq!(v["run"]["route"], "builtin");
        assert_eq!(v["run"]["weather_seed"], 42);
        assert_eq!(v["run"]["skipped"], json!([]));
        assert_eq!(v["presets"][0]["overall"]["frames"], 8);
        let s = &v["presets"][0]["scenes"][0];
        assert_eq!(s["id"], "goodsprings-day");
        assert_eq!((s["load_s"].as_f64(), s["warmup_s"].as_f64()), (Some(3.0), Some(8.0)));
        assert_eq!(s["conditions"]["adapter"], "Some GPU");
        assert_eq!(s["conditions"]["plugins"], json!(["FalloutNV.esm"]));
        assert_eq!(s["conditions"]["process"], "fresh");
        assert_eq!(s["conditions"]["overlay"], true, "#5086: whether the overlay was drawn");
        assert!(s["conditions"].get("quality").is_none(), "#5085: no quality preset, no field");
        assert_eq!(s["stats"]["frames"], 8);
        assert_eq!(s["gpu_wall_ms"], 6.0);
        assert_eq!(s["gpu_passes_ms"], json!({ "main_opaque": 2.0, "shadows": 2.0 }));
        assert!(s.get("frames").is_none() && s.get("gpu_samples").is_none() && s.get("path").is_none());
        let text = v.to_string();
        for raw in ["duration_ns", "recorded_elapsed_ns", "waypoints", "main_thread_ms"] {
            assert!(!text.contains(raw), "{raw} sent");
        }
    }

    /// #5085: the quality preset travels with the other conditions, with no code of its own:
    /// its name and rows, no folder.
    #[test]
    fn the_quality_preset_is_sent_with_the_conditions() {
        let mut scene = scene_report(&FRAMES, Vec::new());
        scene.conditions.quality = Some(super::super::report::QualityTier {
            preset: "Very High".into(),
            rows: [("sun-shadows".to_owned(), "Quality".to_owned())].into_iter().collect(),
        });
        let v = payload(&report(vec![scene]), "id-1", true);
        let q = &v["presets"][0]["scenes"][0]["conditions"]["quality"];
        assert_eq!(q, &json!({ "preset": "Very High", "rows": { "sun-shadows": "Quality" } }));
    }

    #[test]
    fn the_histogram_uses_the_session_buckets_and_counts_every_frame() {
        let r = report(vec![scene_report(&FRAMES, Vec::new())]);
        let v = payload(&r, "id-1", true);
        let h: Vec<u64> = v["presets"][0]["scenes"][0]["histogram"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect();
        assert_eq!(h.len(), summary::BUCKETS_MS.len());
        assert_eq!(h, [1u64; 8]);
        let many: Vec<u64> = (1..=1000).map(|i| i * 150_000).collect();
        let v = payload(&report(vec![scene_report(&many, Vec::new())]), "id-1", true);
        let h = &v["presets"][0]["scenes"][0]["histogram"];
        assert_eq!(h.as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).sum::<u64>(), 1000);
        assert_eq!(v["build"]["official"], true);
    }

    #[test]
    fn a_result_over_the_cap_is_cut_then_refused() {
        // Names that do not compress: a large load order, and many GPU passes.
        let plugins: Vec<String> = (0..400).map(|_| format!("{}.esp", uuid::Uuid::new_v4())).collect();
        let mut r = report(vec![scene_report(&FRAMES, plugins)]);
        let passes = &mut r.presets[0].scenes[0].gpu_samples[0].passes_ms;
        passes.extend((0..1000).map(|_| (uuid::Uuid::new_v4().to_string(), 1.0)));
        let whole = encode(payload(&r, "id-1", true), bench_upload::MAX_COMPRESSED, str::to_string).unwrap();
        assert!(whole.cut.is_empty(), "a usual result fits the server's cap");
        assert!(serde_json::from_slice::<Value>(&whole.json).unwrap().get("cut").is_none());
        let cap = whole.gz.len() / 2;
        let fitted = encode(payload(&r, "id-1", true), cap, str::to_string).unwrap();
        assert_eq!(fitted.cut, CUT_NAMES);
        assert!(fitted.gz.len() <= cap);
        let v: Value = serde_json::from_slice(&fitted.json).unwrap();
        assert_eq!(v["cut"], json!(CUT_NAMES));
        let s = &v["presets"][0]["scenes"][0];
        assert!(s.get("gpu_passes_ms").is_none() && s["gpu_wall_ms"].is_number(), "the wall median stays");
        assert_eq!(s["conditions"]["plugins"].as_array().map(Vec::len), Some(400));
        let err = encode(payload(&r, "id-1", true), 1024, str::to_string).unwrap_err();
        assert!(err.starts_with("the result is too large to send") && err.contains("over the server's 1 KiB"), "{err}");
    }

    #[test]
    fn the_text_is_redacted_as_a_session_is() {
        // The reports' own redaction with the folders a session hides (review round 1,
        // point 1), on a game folder outside the home folder.
        let data = PathBuf::from(if cfg!(windows) { r"Z:\NVF Games\Fallout New Vegas\Data" } else { "/opt/nvf-games/Fallout New Vegas/Data" });
        let folders = crate::reports::folders_to_hide(&data, None, &[]);
        let mut r = report(vec![scene_report(&FRAMES, Vec::new())]);
        r.skipped.push(format!("custom — {}", data.join("Custom.esp").display()));
        let e = encode(payload(&r, "id-1", true), bench_upload::MAX_COMPRESSED, |t| crate::reports::redact_with(t, &folders)).unwrap();
        let text = String::from_utf8(e.json).unwrap();
        assert!(!text.contains("NVF Games") && !text.contains("nvf-games"), "{text}");
        assert!(text.contains("<Data>"), "{text}");
    }

    /// Review round 2, point 6: the driver's own step sets the folders before it encodes.
    /// The only call of `hide_folders` in this test binary (the folders are set once per
    /// process), so dropping it from `encode_hidden` fails here.
    #[test]
    fn the_drivers_encoding_hides_the_session_folders() {
        let data = PathBuf::from(if cfg!(windows) { r"Z:\NVF Drive\Fallout New Vegas\Data" } else { "/opt/nvf-drive/Fallout New Vegas/Data" });
        let mut r = report(vec![scene_report(&FRAMES, Vec::new())]);
        r.skipped.push(format!("custom — {}", data.join("Custom.esp").display()));
        let e = encode_hidden(&r, "id-1", &data, &[]).unwrap();
        let text = String::from_utf8(e.json).unwrap();
        assert!(!text.contains("NVF Drive") && !text.contains("nvf-drive") && text.contains("<Data>"), "{text}");
        // Review round 4, point 4: the mark is the build's own, not the destination rule's
        // `ANY_BUILD_MAY_SEND`.
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["build"]["official"], crate::reports::OFFICIAL_BUILD);
    }

    #[test]
    fn a_plugin_given_with_a_path_is_sent_by_its_file_name() {
        let plugins = vec![r"C:\Users\Alex\mods\Mine.esp".to_string(), "/home/alex/mods/Other.esm".into(), "FalloutNV.esm".into()];
        let v = payload(&report(vec![scene_report(&FRAMES, plugins)]), "id-1", true);
        assert_eq!(v["presets"][0]["scenes"][0]["conditions"]["plugins"], json!(["Mine.esp", "Other.esm", "FalloutNV.esm"]));
        let text = v.to_string();
        assert!(!text.contains("Alex") && !text.contains("/home/alex"), "{text}");
    }

    #[test]
    fn an_older_report_gives_a_result_with_the_defaults() {
        let r = report(vec![scene_report(&FRAMES, Vec::new())]);
        let json = serde_json::to_string(&r).unwrap().replace(",\"process\":\"fresh\",\"ordinal\":0", "");
        assert!(!json.contains("ordinal") && !json.contains("skipped"));
        let old: Report = serde_json::from_str(&json).unwrap();
        let v = payload(&old, "id-1", false);
        let c = &v["presets"][0]["scenes"][0]["conditions"];
        assert_eq!((&c["process"], &c["ordinal"]), (&json!("fresh"), &json!(0)));
        assert_eq!(v["run"]["skipped"], json!([]));
        assert!(v["presets"][0]["scenes"][0].get("workload").is_none());
        assert!(v["presets"][0]["scenes"][0].get("battle").is_none());
    }

    /// #5421: a battle scene's staging stays out of the upload until the server is known to
    /// take a field `nvf-benchmark/1` does not name.
    #[test]
    fn a_battle_scene_holds_back_its_staging() {
        let mut scene = scene_report(&FRAMES, Vec::new());
        scene.battle = Some(super::super::report::BattleOutcome {
            sides: vec![super::super::report::BattleSide {
                base: "SideOneBase".into(),
                form: "0x00000F01".into(),
                asked: 25,
                placed: 25,
                standing_at_start: 25,
                standing_at_end: 9,
            }],
            fighters_digest: "00000000000000ff".into(),
            others_in_combat: 2,
        });
        let v = payload(&report(vec![scene]), "id-1", false);
        assert!(v["presets"][0]["scenes"][0].get("battle").is_none());
    }

    #[test]
    fn medians_of_gpu_passes() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(vec![f64::NAN, 1.0]), Some(1.0));
    }
}
