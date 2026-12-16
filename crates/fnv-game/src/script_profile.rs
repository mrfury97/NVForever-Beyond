//! The script profiler: where the frames' script time goes, by script, by engine function
//! and by the pair of the two, with the scripts' problems beside it.
//!
//! Off unless the environment asks for it: `NVF_SCRIPT_PROFILE=1` logs a report every
//! [`DEFAULT_SECONDS`] seconds (`NVF_SCRIPT_PROFILE_SECONDS` sets another), and a value
//! that is a path also writes the report there as JSON, replaced at each report, for
//! `tools/profile/script_profile.py`. Off, a script run and a function call cost one
//! `Option` test each.
//!
//! What it measures [design]:
//! - every script run (a block, a user-defined function, a lambda, an event handler, a
//!   delayed call, a Script Runner file, a console line): its total time, its own time
//!   (total less the runs and engine functions under it) and the VM statements it ran
//!   ([`crate::game::Game`]'s shared step count), counted on its unit (`<plugin>|<owner>`);
//! - every engine function a script calls, classic opcode or extender function: its total
//!   and own time (less the script runs it started, a SetStage's result script, a UDF);
//!   the own time of an engine function is the engine's cost, the place to optimise;
//! - each frame's total script time ([`ScriptProfile::frame`] marks the frames; the engine
//!   calls it once per frame before its scripts run);
//! - the problems a script has while it runs: script errors (the step budget among them),
//!   calls the engine skipped (functions not built), calls that failed.
//!
//! Script time here is the VM's: the engine's own bookkeeping around the runs (choosing
//! which scripts run, event queues) is not in it, and the frame profile's
//! `script::run_scripts` span holds both.

use crate::trace::EventKind;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A problem's kind, script and message.
type IssueKey = (IssueKind, Arc<str>, String);

/// The environment switch (`1`, or a path for the JSON report).
pub const ENV: &str = "NVF_SCRIPT_PROFILE";
/// Seconds between reports.
pub const ENV_SECONDS: &str = "NVF_SCRIPT_PROFILE_SECONDS";
pub const DEFAULT_SECONDS: f64 = 10.0;
/// Rows of each table in the log.
const TOP: usize = 15;
/// A single run this long is a hitch on its own [design: a quarter of a 60 Hz frame].
const HITCH: Duration = Duration::from_millis(4);
/// An engine function this slow per call, called at least [`SLOW_MIN_CALLS`] times, is
/// listed apart: one expensive call is a hotpath even when few scripts call it [design].
const SLOW_CALL: Duration = Duration::from_micros(50);
const SLOW_MIN_CALLS: u64 = 10;
/// A script run more often than this a frame is listed: the same handler or callback run
/// hundreds of times a frame costs more in overhead than in its lines [design].
const MANY_RUNS: f64 = 50.0;
/// Problems kept per window; the rest are counted only.
const MAX_ISSUES: usize = 4096;

/// Times and counts of one script or engine function.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Stat {
    /// Runs of the script, calls of the function.
    pub calls: u64,
    pub total_ns: u64,
    /// Total less the runs and functions under it.
    pub self_ns: u64,
    /// The longest single run or call.
    pub max_ns: u64,
    /// VM statements run by the script itself (not by the runs under it); 0 for functions.
    pub steps: u64,
    /// Runs or calls of at least [`HITCH`].
    pub hitches: u64,
}

impl Stat {
    fn add(&mut self, total: Duration, own: Duration, steps: u64) {
        let (t, o) = (nanos(total), nanos(own));
        self.calls += 1;
        self.total_ns += t;
        self.self_ns += o;
        self.max_ns = self.max_ns.max(t);
        self.steps += steps;
        if total >= HITCH {
            self.hitches += 1;
        }
    }
    fn merge(&mut self, o: &Stat) {
        self.calls += o.calls;
        self.total_ns += o.total_ns;
        self.self_ns += o.self_ns;
        self.max_ns = self.max_ns.max(o.max_ns);
        self.steps += o.steps;
        self.hitches += o.hitches;
    }
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// The kinds of problem counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// A script error stopped a run (the step budget, an error in strict code).
    ScriptError,
    /// The VM skipped a call or line it cannot run (a function not built).
    Skipped,
    /// An engine function reported a failure.
    CallFailed,
}

#[derive(Debug)]
struct Entry {
    id: u32,
    command: bool,
    start: Instant,
    /// Time of the runs and functions under it.
    child: Duration,
    /// The shared step count when a script run began; unused for functions.
    steps0: u64,
    /// Statements of the runs under it.
    child_steps: u64,
}

#[derive(Debug, Clone)]
struct Row {
    name: Arc<str>,
    window: Stat,
    session: Stat,
}

/// One frame's script time, for the window's average and worst frame.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct Frames {
    pub frames: u64,
    pub total_ns: u64,
    pub worst_ns: u64,
    /// Frames whose script time was at least 16.7 ms, a whole 60 Hz frame.
    pub over_frame: u64,
}

/// The profiler's state ([`crate::game::Game::script_profile`]).
#[derive(Debug)]
pub struct ScriptProfile {
    out: Option<PathBuf>,
    every: Duration,
    window_start: Instant,
    session_start: Instant,
    unit_ids: HashMap<Arc<str>, u32>,
    units: Vec<Row>,
    command_ids: HashMap<Box<str>, u32>,
    commands: Vec<Row>,
    /// (script, function) own time of the function.
    pairs: HashMap<(u32, u32), Stat>,
    stack: Vec<Entry>,
    current_frame: Duration,
    frames: Frames,
    session_frames: Frames,
    /// Problems by kind, script and message.
    issues: HashMap<IssueKey, u64>,
    issues_dropped: u64,
    /// Exits with nothing open, or entries left open at a frame's mark (a run that
    /// unwound); counted, never trusted.
    unbalanced: u64,
    reports: u64,
}

/// The shared handle: script runs hold it so a function's guard needs no borrow of the
/// game, and a nested run on a thread of its own reaches the same state.
pub type Shared = Arc<Mutex<ScriptProfile>>;

impl ScriptProfile {
    /// The profiler the environment asks for, none when it does not.
    pub fn from_env() -> Option<Shared> {
        let v = std::env::var(ENV).ok()?;
        let v = v.trim();
        if v.is_empty() || v == "0" {
            return None;
        }
        let out = (v != "1").then(|| PathBuf::from(v));
        let secs = std::env::var(ENV_SECONDS).ok().and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(DEFAULT_SECONDS);
        tracing::info!("script profile: on, a report every {secs} s{}", out.as_ref().map(|p| format!(", JSON to {}", p.display())).unwrap_or_default());
        Some(Arc::new(Mutex::new(ScriptProfile::new(out, Duration::from_secs_f64(secs)))))
    }

    pub fn new(out: Option<PathBuf>, every: Duration) -> Self {
        let now = Instant::now();
        ScriptProfile {
            out,
            every,
            window_start: now,
            session_start: now,
            unit_ids: HashMap::new(),
            units: Vec::new(),
            command_ids: HashMap::new(),
            commands: Vec::new(),
            pairs: HashMap::new(),
            stack: Vec::new(),
            current_frame: Duration::ZERO,
            frames: Frames::default(),
            session_frames: Frames::default(),
            issues: HashMap::new(),
            issues_dropped: 0,
            unbalanced: 0,
            reports: 0,
        }
    }

    fn unit_id(&mut self, key: &Arc<str>, label: impl FnOnce() -> String) -> u32 {
        if let Some(&id) = self.unit_ids.get(key) {
            return id;
        }
        let id = self.units.len() as u32;
        self.units.push(Row { name: Arc::from(label()), window: Stat::default(), session: Stat::default() });
        self.unit_ids.insert(key.clone(), id);
        id
    }

    fn command_id(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.command_ids.get(name) {
            return id;
        }
        let id = self.commands.len() as u32;
        self.commands.push(Row { name: Arc::from(name), window: Stat::default(), session: Stat::default() });
        self.command_ids.insert(name.into(), id);
        id
    }

    /// A script run of unit `key` begins; `label` names it in the report (asked once per
    /// unit); `steps` is the shared step count now.
    pub fn enter_run(&mut self, key: &Arc<str>, label: impl FnOnce() -> String, steps: u64) {
        let id = self.unit_id(key, label);
        self.stack.push(Entry { id, command: false, start: Instant::now(), child: Duration::ZERO, steps0: steps, child_steps: 0 });
    }

    /// The innermost run ended; `steps` is the shared step count now.
    pub fn exit_run(&mut self, steps: u64) {
        self.exit(false, steps);
    }

    /// An engine function called from a script begins.
    pub fn enter_command(&mut self, name: &str) {
        let id = self.command_id(name);
        self.stack.push(Entry { id, command: true, start: Instant::now(), child: Duration::ZERO, steps0: 0, child_steps: 0 });
    }

    pub fn exit_command(&mut self) {
        self.exit(true, 0);
    }

    fn exit(&mut self, command: bool, steps_now: u64) {
        let now = Instant::now();
        let Some(e) = self.stack.pop() else {
            self.unbalanced += 1;
            return;
        };
        if e.command != command {
            // An entry of the other kind left open: drop the pair, the times are lost.
            self.unbalanced += 1;
            return;
        }
        let total = now.saturating_duration_since(e.start);
        let own = total.saturating_sub(e.child);
        // A function's steps are those of the runs it started, passed up as such.
        let under = if command { e.child_steps } else { steps_now.saturating_sub(e.steps0) };
        if command {
            self.commands[e.id as usize].window.add(total, own, 0);
            if let Some(script) = self.stack.iter().rev().find(|x| !x.command) {
                self.pairs.entry((script.id, e.id)).or_default().add(total, own, 0);
            }
        } else {
            self.units[e.id as usize].window.add(total, own, under.saturating_sub(e.child_steps));
        }
        match self.stack.last_mut() {
            Some(parent) => {
                parent.child += total;
                parent.child_steps += under;
            }
            None => self.current_frame += total,
        }
    }

    /// A problem the game traced while a script ran.
    pub fn note_event(&mut self, kind: &EventKind) {
        let (k, unit, text) = match kind {
            EventKind::ScriptError { unit, error } => (IssueKind::ScriptError, unit.as_str(), error.as_str()),
            EventKind::Skipped { unit, what } => (IssueKind::Skipped, unit.as_str(), what.as_str()),
            EventKind::CallFailed { unit, name, error, .. } => {
                let text = format!("{name}: {error}");
                self.issue(IssueKind::CallFailed, unit, &text);
                return;
            }
            _ => return,
        };
        self.issue(k, unit, text);
    }

    fn issue(&mut self, kind: IssueKind, unit: &str, text: &str) {
        // The label the run got, when the unit ran under the profiler.
        let name = self.unit_ids.get(unit).map(|&id| self.units[id as usize].name.clone()).unwrap_or_else(|| Arc::from(unit));
        let text: String = text.chars().take(160).collect();
        let key = (kind, name, text);
        if let Some(n) = self.issues.get_mut(&key) {
            *n += 1;
        } else if self.issues.len() < MAX_ISSUES {
            self.issues.insert(key, 1);
        } else {
            self.issues_dropped += 1;
        }
    }

    /// A new frame begins: the last one's script time is counted, and a report is due
    /// every [`ScriptProfile::every`]. Returns the report's lines when one was made.
    pub fn frame(&mut self) -> Option<Vec<String>> {
        if !self.stack.is_empty() {
            self.unbalanced += self.stack.len() as u64;
            self.stack.clear();
        }
        let t = nanos(std::mem::take(&mut self.current_frame));
        for f in [&mut self.frames, &mut self.session_frames] {
            f.frames += 1;
            f.total_ns += t;
            f.worst_ns = f.worst_ns.max(t);
            if t >= 16_666_667 {
                f.over_frame += 1;
            }
        }
        (self.window_start.elapsed() >= self.every).then(|| self.report())
    }

    /// The report of the window since the last, logged and (with a path) written as
    /// JSON; the window then starts again. Returns the lines.
    pub fn report(&mut self) -> Vec<String> {
        let lines = self.lines();
        for l in &lines {
            tracing::info!("{l}");
        }
        if let Some(path) = self.out.clone() {
            match serde_json::to_vec_pretty(&self.json()) {
                Ok(bytes) => {
                    if let Err(e) = std::fs::write(&path, bytes) {
                        tracing::warn!("script profile: cannot write {}: {e}", path.display());
                    }
                }
                Err(e) => tracing::warn!("script profile: no JSON: {e}"),
            }
        }
        self.reset_window();
        self.reports += 1;
        lines
    }

    fn reset_window(&mut self) {
        for r in self.units.iter_mut().chain(self.commands.iter_mut()) {
            let w = std::mem::take(&mut r.window);
            r.session.merge(&w);
        }
        self.pairs.clear();
        self.issues.clear();
        self.issues_dropped = 0;
        self.frames = Frames::default();
        self.window_start = Instant::now();
    }

    /// The report's lines, every one starting `script profile:` for a log search.
    pub fn lines(&self) -> Vec<String> {
        let secs = self.window_start.elapsed().as_secs_f64();
        let f = &self.frames;
        let per_frame = |ns: u64| if f.frames == 0 { 0.0 } else { ns as f64 / 1e6 / f.frames as f64 };
        let mut out = vec![format!(
            "script profile: {secs:.1} s, {} frames: scripts {:.2} ms a frame on average, {:.2} ms the worst frame, {} frames over 16.7 ms{}",
            f.frames,
            per_frame(f.total_ns),
            f.worst_ns as f64 / 1e6,
            f.over_frame,
            if self.unbalanced > 0 { format!(" ({} runs did not close and are left out)", self.unbalanced) } else { String::new() },
        )];
        let row = |s: &Stat, name: &str, steps: bool| {
            let per_call = if s.calls == 0 { 0.0 } else { s.total_ns as f64 / 1e3 / s.calls as f64 };
            let calls = if f.frames == 0 { 0.0 } else { s.calls as f64 / f.frames as f64 };
            let mut t = format!(
                "{:7.3} ms/frame own, {:7.3} total, {calls:8.1}/frame, {per_call:8.1} us each, max {:6.2} ms",
                per_frame(s.self_ns),
                per_frame(s.total_ns),
                s.max_ns as f64 / 1e6
            );
            if steps {
                let st = if f.frames == 0 { 0.0 } else { s.steps as f64 / f.frames as f64 };
                let ns_step = if s.steps == 0 { 0.0 } else { s.self_ns as f64 / s.steps as f64 };
                t.push_str(&format!(", {st:8.0} statements/frame ({ns_step:.0} ns each)"));
            }
            format!("{t}  {name}")
        };
        let mut units: Vec<&Row> = self.units.iter().filter(|r| r.window.calls > 0).collect();
        units.sort_by(|a, b| b.window.self_ns.cmp(&a.window.self_ns).then(a.name.cmp(&b.name)));
        out.push(format!("script profile: scripts by their own time ({} ran):", units.len()));
        out.extend(units.iter().take(TOP).map(|r| format!("script profile:   {}", row(&r.window, &r.name, true))));
        let mut cmds: Vec<&Row> = self.commands.iter().filter(|r| r.window.calls > 0).collect();
        cmds.sort_by(|a, b| b.window.self_ns.cmp(&a.window.self_ns).then(a.name.cmp(&b.name)));
        out.push(format!("script profile: engine functions by their own time, the engine's hotpaths ({} called):", cmds.len()));
        out.extend(cmds.iter().take(TOP).map(|r| format!("script profile:   {}", row(&r.window, &r.name, false))));
        let mut pairs: Vec<(&(u32, u32), &Stat)> = self.pairs.iter().collect();
        pairs.sort_by(|a, b| b.1.self_ns.cmp(&a.1.self_ns).then(a.0.cmp(b.0)));
        out.push("script profile: which script calls them:".into());
        out.extend(pairs.iter().take(TOP).map(|((u, c), s)| format!("script profile:   {}", row(s, &format!("{} in {}", self.commands[*c as usize].name, self.units[*u as usize].name), false))));
        let mut slow: Vec<&Row> = self.commands.iter().filter(|r| r.window.calls >= SLOW_MIN_CALLS && r.window.self_ns / r.window.calls >= nanos(SLOW_CALL)).collect();
        slow.sort_by(|a, b| (b.window.self_ns / b.window.calls).cmp(&(a.window.self_ns / a.window.calls)).then(a.name.cmp(&b.name)));
        if !slow.is_empty() {
            out.push(format!("script profile: engine functions slow per call (at least {} us own, {SLOW_MIN_CALLS}+ calls):", SLOW_CALL.as_micros()));
            out.extend(slow.iter().take(TOP).map(|r| format!("script profile:   {}", row(&r.window, &r.name, false))));
        }
        let mut hitches: Vec<&Row> = self.units.iter().filter(|r| r.window.hitches > 0).collect();
        hitches.sort_by(|a, b| b.window.max_ns.cmp(&a.window.max_ns).then(a.name.cmp(&b.name)));
        if !hitches.is_empty() {
            out.push(format!("script profile: scripts with a run of {} ms or more:", HITCH.as_millis()));
            out.extend(hitches.iter().take(TOP).map(|r| format!("script profile:   {} runs that long, the longest {:.2} ms  {}", r.window.hitches, r.window.max_ns as f64 / 1e6, r.name)));
        }
        let mut many: Vec<&Row> = self.units.iter().filter(|r| f.frames > 0 && r.window.calls as f64 / f.frames as f64 > MANY_RUNS).collect();
        many.sort_by(|a, b| b.window.calls.cmp(&a.window.calls).then(a.name.cmp(&b.name)));
        if !many.is_empty() {
            out.push(format!("script profile: scripts run more than {MANY_RUNS:.0} times a frame:"));
            out.extend(many.iter().take(TOP).map(|r| format!("script profile:   {}", row(&r.window, &r.name, true))));
        }
        let mut issues: Vec<(&IssueKey, &u64)> = self.issues.iter().collect();
        issues.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        if !issues.is_empty() {
            out.push(format!("script profile: problems ({} kinds{}):", issues.len(), if self.issues_dropped > 0 { format!(", {} more not kept", self.issues_dropped) } else { String::new() }));
            out.extend(issues.iter().take(TOP * 2).map(|((k, u, t), n)| {
                let k = match k {
                    IssueKind::ScriptError => "error",
                    IssueKind::Skipped => "skipped",
                    IssueKind::CallFailed => "call failed",
                };
                format!("script profile:   {n:6}x {k}: {t}  in {u}")
            }));
        }
        out
    }

    /// The window and the session as JSON (`tools/profile/script_profile.py`).
    pub fn json(&self) -> serde_json::Value {
        let rows = |rows: &[Row]| -> Vec<serde_json::Value> {
            rows.iter().filter(|r| r.window.calls > 0 || r.session.calls > 0).map(|r| serde_json::json!({ "name": &*r.name, "window": r.window, "session": r.session })).collect()
        };
        let pairs: Vec<serde_json::Value> = self
            .pairs
            .iter()
            .map(|((u, c), s)| serde_json::json!({ "script": &*self.units[*u as usize].name, "function": &*self.commands[*c as usize].name, "window": s }))
            .collect();
        let issues: Vec<serde_json::Value> = self.issues.iter().map(|((k, u, t), n)| serde_json::json!({ "kind": k, "script": &**u, "text": t, "count": n })).collect();
        serde_json::json!({
            "format": 1,
            "report": self.reports + 1,
            "window_seconds": self.window_start.elapsed().as_secs_f64(),
            "session_seconds": self.session_start.elapsed().as_secs_f64(),
            "frames": self.frames,
            "session_frames": self.session_frames,
            "unbalanced": self.unbalanced,
            "scripts": rows(&self.units),
            "functions": rows(&self.commands),
            "pairs": pairs,
            "issues": issues,
            "issues_dropped": self.issues_dropped,
        })
    }
}

/// Times one engine function call while it lives ([`crate::game::Game`]'s hooks).
pub struct CommandGuard(Shared);

impl CommandGuard {
    pub fn enter(p: &Shared, name: &str) -> CommandGuard {
        lock(p).enter_command(name);
        CommandGuard(p.clone())
    }
}

impl Drop for CommandGuard {
    fn drop(&mut self) {
        lock(&self.0).exit_command();
    }
}

/// The state, also after a panic elsewhere left the lock poisoned.
pub fn lock(p: &Shared) -> std::sync::MutexGuard<'_, ScriptProfile> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Arc<str> {
        Arc::from(s)
    }

    #[test]
    fn own_time_and_statements_leave_out_what_ran_underneath() {
        let mut p = ScriptProfile::new(None, Duration::from_secs(3600));
        let (a, b) = (key("a.esp|SCPT 1"), key("b.esp|SCPT 2"));
        p.enter_run(&a, || "A".into(), 0);
        std::thread::sleep(Duration::from_millis(2));
        p.enter_command("call");
        p.enter_run(&b, || "B".into(), 10);
        std::thread::sleep(Duration::from_millis(5));
        p.exit_run(40);
        p.exit_command();
        p.exit_run(50);
        let ua = p.units[p.unit_ids[&a] as usize].window;
        let ub = p.units[p.unit_ids[&b] as usize].window;
        assert_eq!((ua.calls, ub.calls), (1, 1));
        assert_eq!(ub.steps, 30, "B ran statements 10 to 40");
        assert_eq!(ua.steps, 20, "A's own: 50 less B's 30");
        assert!(ua.total_ns >= ub.total_ns + 2_000_000, "{ua:?} {ub:?}");
        assert!(ua.self_ns + ub.total_ns <= ua.total_ns, "A's own time leaves B out: {ua:?} {ub:?}");
        let c = p.commands[p.command_ids["call"] as usize].window;
        assert!(c.self_ns < c.total_ns, "the function's own time leaves the run it started out: {c:?}");
        assert_eq!(p.pairs.len(), 1);
        assert!(p.stack.is_empty());
        assert!(ua.hitches == 1 && ub.hitches == 1, "both took 4 ms or more");
    }

    #[test]
    fn frames_count_only_outermost_runs_and_reports_name_the_hot_parts() {
        let mut p = ScriptProfile::new(None, Duration::from_secs(3600));
        let a = key("a.esp|SCPT 1");
        for _ in 0..3 {
            p.enter_run(&a, || "Hot (00000001) a.esp".into(), 0);
            p.enter_command("getav");
            p.exit_command();
            p.exit_run(5);
            assert!(p.frame().is_none(), "no report before the window ends");
        }
        assert_eq!(p.frames.frames, 3);
        p.note_event(&EventKind::ScriptError { unit: "a.esp|SCPT 1".into(), error: "step budget of 100000 statements exceeded".into() });
        p.note_event(&EventKind::ScriptError { unit: "a.esp|SCPT 1".into(), error: "step budget of 100000 statements exceeded".into() });
        let lines = p.report();
        assert!(lines.iter().all(|l| l.starts_with("script profile:")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("Hot (00000001) a.esp") && l.contains("1.0/frame")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("getav")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("2x error: step budget") && l.contains("Hot (00000001) a.esp")), "{lines:?}");
        // The window starts again; the session keeps the totals.
        assert_eq!(p.frames.frames, 0);
        assert_eq!(p.units[0].window.calls, 0);
        assert_eq!(p.units[0].session.calls, 3);
        assert!(p.issues.is_empty());
    }

    #[test]
    fn a_run_left_open_at_a_frame_is_dropped_and_counted() {
        let mut p = ScriptProfile::new(None, Duration::from_secs(3600));
        p.enter_run(&key("a.esp|SCPT 1"), || "A".into(), 0);
        p.enter_command("x");
        let _ = p.frame();
        assert!(p.stack.is_empty());
        assert_eq!(p.unbalanced, 2);
        p.exit_command();
        assert_eq!(p.unbalanced, 3, "an exit with nothing open is counted, not trusted");
    }

    #[test]
    fn json_report_lists_scripts_functions_pairs_and_problems() {
        let mut p = ScriptProfile::new(None, Duration::from_secs(3600));
        let a = key("a.esp|SCPT 1");
        p.enter_run(&a, || "A".into(), 0);
        p.enter_command("getav");
        p.exit_command();
        p.exit_run(3);
        p.note_event(&EventKind::Skipped { unit: "a.esp|SCPT 1".into(), what: "not built yet: Foo".into() });
        let j = p.json();
        assert_eq!(j["format"], 1);
        assert_eq!(j["scripts"][0]["name"], "A");
        assert_eq!(j["scripts"][0]["window"]["steps"], 3);
        assert_eq!(j["functions"][0]["name"], "getav");
        assert_eq!(j["pairs"][0]["function"], "getav");
        assert_eq!(j["issues"][0]["kind"], "skipped");
        assert_eq!(j["issues"][0]["count"], 1);
    }

    #[test]
    fn command_guard_times_through_the_shared_handle() {
        let s: Shared = Arc::new(Mutex::new(ScriptProfile::new(None, Duration::from_secs(3600))));
        lock(&s).enter_run(&key("a.esp|SCPT 1"), || "A".into(), 0);
        {
            let _g = CommandGuard::enter(&s, "getav");
        }
        lock(&s).exit_run(0);
        let p = lock(&s);
        assert_eq!(p.commands[0].window.calls, 1);
        assert!(p.stack.is_empty());
    }
}
