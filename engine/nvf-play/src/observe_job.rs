//! Test aid `NVF_PLAY_TEST_OBSERVE=<job.steps.json>`: an AI observer session of the
//! original game, run in ours (#8759). The job is the file `tools/capture/observe.py jobs`
//! writes for the capture plugin, unchanged; `fnv_game::observe_job` runs it with the
//! plugin's own runner, here inside `--play`, one runner tick per frame where the
//! console's lines run (as `crate::query_job`), so the probes answer from the game with
//! its AI, physics, navmeshes and animation. The lines written are the plugin's:
//! `observe.py report` reads the file as it reads a capture of the original
//! (docs/spec-notes/ai-observer.md §16).
//!
//! - `NVF_PLAY_TEST_OBSERVE_OUT=<file>`: the output, one JSON line per event, flushed as
//!   written (a run cut off leaves the lines so far, as a capture does); never inside the
//!   game folder (`fnv_install::guard_write`). Default: `<job name>.jsonl` in the working
//!   folder.
//! - `NVF_PLAY_TEST_OBSERVE_AT=<seconds>`: when the job starts on the world aids' clock
//!   (`crate::pause::AidTime::world_secs`); default 3, so the start cell has settled.
//! - With `NVF_PLAY_TEST_START_FOS=<save.fos>` (the run starts where the original's save
//!   stands, nvforever's fos_start.rs), the save's state goes in before the job's first
//!   tick, as for `NVF_PLAY_TEST_QUERIES` (`crate::query_job::give_save`): the campaign's
//!   save in the original and the same file here. What could not be applied is the
//!   output's `save` line (`{"kind": "save", ...}`), so a comparison can see what the two
//!   starts do not share.
//! - A `console` step's line goes to the console as a line of `NVF_PLAY_TEST_CONSOLE`
//!   does, followed by `close` (`crate::console::feed_observe_job`): the console opens,
//!   runs it and closes. The job goes on meanwhile; its own `frames` step after a
//!   console line is the wait [design].
//! - No job tick while the world is loading: the original runs no game loop under a
//!   loading screen either [hypothesis: nvf_capture's ticks come from the main loop].
//!
//! The run quits once the job has ended. Log lines: `observe job: <name> from <file>`,
//! `observe job: <name>: observing <label>`, `observe job: <name>: <label>: <n> samples
//! (<reason>)`, `observe job: <name>: ended, <n> lines written to <file>`, and at exit
//! `observe job: <name>: stopped before its end (<n> lines)` when time ran out.

use bevy::prelude::*;
use fnv_game::observe_job::SessionJob;
use fnv_game::Game;
use std::io::Write;
use std::path::PathBuf;

/// Seconds on the world aids' clock before the job starts when `_AT` is not given.
const DEFAULT_AT: f32 = 3.0;

/// A session job read from `NVF_PLAY_TEST_OBSERVE`.
pub struct ObserveJob {
    job: SessionJob,
    at: f32,
    out: PathBuf,
    file: Option<std::io::BufWriter<std::fs::File>>,
    lines: usize,
    /// The save whose state goes in before the first tick (`NVF_PLAY_TEST_START_FOS`).
    save: Option<PathBuf>,
    /// Console lines the job asked for, not yet handed to the console
    /// (`crate::console::feed_observe_job`).
    pub console_asked: Vec<String>,
    /// The job is over (ended, or its output could not be written); the run may end.
    pub finished: bool,
    /// The output could not be written: the run ends with an error code.
    pub write_failed: bool,
}

impl ObserveJob {
    /// The job of the test aid, if set; a job that cannot be read is logged and run as
    /// none.
    pub fn from_env() -> Option<ObserveJob> {
        let path = PathBuf::from(std::env::var_os("NVF_PLAY_TEST_OBSERVE").filter(|v| !v.is_empty())?);
        let job = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| SessionJob::parse(&t));
        let job = match job {
            Ok(j) => j,
            Err(e) => {
                warn!("NVF_PLAY_TEST_OBSERVE {}: {e}", path.display());
                return None;
            }
        };
        let at = match std::env::var("NVF_PLAY_TEST_OBSERVE_AT") {
            Ok(v) => v.trim().parse::<f32>().ok().filter(|s| *s >= 0.0).unwrap_or_else(|| {
                warn!("NVF_PLAY_TEST_OBSERVE_AT={v}: expected seconds; {DEFAULT_AT} instead");
                DEFAULT_AT
            }),
            Err(_) => DEFAULT_AT,
        };
        let out = std::env::var_os("NVF_PLAY_TEST_OBSERVE_OUT").filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(format!("{}.jsonl", job.name())), PathBuf::from);
        info!("observe job: {} from {}, starting at {at} s", job.name(), path.display());
        let mut job = ObserveJob::new(job, at, out);
        job.save = std::env::var_os("NVF_PLAY_TEST_START_FOS").filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(job)
    }

    pub fn new(job: SessionJob, at: f32, out: PathBuf) -> ObserveJob {
        ObserveJob { job, at, out, file: None, lines: 0, save: None, console_asked: Vec::new(), finished: false, write_failed: false }
    }

    /// One frame of the job if it is due (`world_secs` on the world aids' clock, none
    /// while the world is loading). True when the runner ticked.
    pub fn frame(&mut self, game: &mut Game<'_>, world_secs: Option<f32>, loading: bool) -> bool {
        if self.finished || loading || world_secs.is_none_or(|w| w < self.at) {
            return false;
        }
        let mut lines = Vec::new();
        if let Some(path) = self.save.take() {
            let mut notes = crate::query_job::give_save(game, &path, &format!("observe job: {}", self.job.name()));
            notes["kind"] = serde_json::json!("save");
            lines.push(notes);
        }
        let asked = &mut self.console_asked;
        lines.extend(self.job.tick(game, &mut |_, line| {
            asked.push(line.to_string());
            Ok(())
        }));
        for l in &lines {
            match l["kind"].as_str() {
                Some("observing") => info!("observe job: {}: observing {}", self.job.name(), l["label"]),
                Some("observed") => info!("observe job: {}: {}: {} samples ({})", self.job.name(), l["label"], l["samples"], l["reason"].as_str().unwrap_or("?")),
                Some("error") => warn!("observe job: {}: step {}: {}", self.job.name(), l["step"], l["error"].as_str().unwrap_or("?")),
                _ => {}
            }
        }
        if let Err(e) = self.write(&lines) {
            warn!("observe job: {}: {}: {e}", self.job.name(), self.out.display());
            self.write_failed = true;
            self.finished = true;
            return true;
        }
        if self.job.finished() {
            self.finished = true;
            info!("observe job: {}: ended, {} lines written to {}", self.job.name(), self.lines, self.out.display());
        }
        true
    }

    fn write(&mut self, lines: &[serde_json::Value]) -> Result<(), String> {
        if lines.is_empty() {
            return Ok(());
        }
        if self.file.is_none() {
            fnv_install::guard_write(&self.out, None).map_err(|e| e.to_string())?;
            self.file = Some(std::io::BufWriter::new(std::fs::File::create(&self.out).map_err(|e| e.to_string())?));
        }
        let f = self.file.as_mut().expect("opened above");
        for l in lines {
            writeln!(f, "{l}").map_err(|e| e.to_string())?;
        }
        self.lines += lines.len();
        f.flush().map_err(|e| e.to_string())
    }
}

/// The job is done: the run ends (a test aid drives it), with an error code when its
/// output could not be written.
pub fn exit_when_done(script: Res<crate::script::ScriptState>, mut exit: MessageWriter<AppExit>, mut told: Local<bool>) {
    let Some(job) = script.observe_job.as_ref().filter(|j| j.finished) else { return };
    if !*told {
        *told = true;
        if job.write_failed {
            warn!("observe job: done, its output not written; quitting with an error");
            exit.write(AppExit::error());
        } else {
            info!("observe job: done, quitting");
            exit.write(AppExit::Success);
        }
    }
}

/// At exit: a job that did not end says how far it got (its lines so far are on disk).
pub fn report(mut exit: MessageReader<AppExit>, script: Res<crate::script::ScriptState>) {
    if exit.read().next().is_none() {
        return;
    }
    if let Some(j) = script.observe_job.as_ref().filter(|j| !j.finished) {
        warn!("observe job: {}: stopped before its end ({} lines)", j.job.name(), j.lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = r#"{"format": "fnv.capture.steps/1", "name": "t", "steps": [{"frames": 1}]}"#;

    #[test]
    fn output_that_cannot_be_written_ends_the_job_marked() {
        let out = std::env::temp_dir().join(format!("nvf-observe-job-missing-{}", std::process::id())).join("no-such-folder").join("t.jsonl");
        let mut job = ObserveJob::new(SessionJob::parse(JOB).unwrap(), 0.0, out);
        assert!(job.write(&[serde_json::json!({"kind": "start"})]).is_err());
        assert_eq!(job.lines, 0);
    }

    #[test]
    fn lines_are_written_one_a_row_and_counted() {
        let dir = std::env::temp_dir().join(format!("nvf-observe-job-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("t.jsonl");
        let mut job = ObserveJob::new(SessionJob::parse(JOB).unwrap(), 0.0, out.clone());
        job.write(&[serde_json::json!({"kind": "start"}), serde_json::json!({"kind": "end", "steps": 1})]).unwrap();
        job.write(&[]).unwrap();
        assert_eq!(job.lines, 2);
        let text = std::fs::read_to_string(&out).unwrap();
        let kinds: Vec<String> = text.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["start", "end"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
