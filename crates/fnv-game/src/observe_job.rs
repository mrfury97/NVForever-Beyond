//! Capture jobs of the original game, run in NVForever (#8759).
//!
//! An AI observer session (tools/capture/observe.py, docs/spec-notes/ai-observer.md) is a
//! `fnv.capture.steps/1` job: console lines, waits, remembered numbers and an `observe`
//! step that samples every actor through runtime-compiled probe scripts. The capture
//! plugin nvf_capture runs it in the original. Here the same job runs in ours, through
//! the plugin's own job runner (`nvf_capture::runner`, which asks a `Host` for everything
//! and knows nothing of either game) with [`Game`] as the host: the probes run in our
//! script engine and answer from our AI, and the lines written are the plugin's, so
//! `observe.py report` makes one `fnv.observe.timeline/1` from either game.
//!
//! What the two sides share by construction: the job, its steps' order, one step or
//! sample check per game loop (ours: per frame), the output lines. What is ours to get
//! right, and so what a comparison measures: every function a probe calls, the actors'
//! behaviour, and which events are raised when.
//!
//! Not the same [design]:
//! - screenshots are not taken (`screenshot` steps and `shots` give an error line);
//! - the End and Home keys of an attended run are not read: a job starts at once;
//! - an event is heard where `Game::dispatch_event` raises it; events the engine does
//!   not raise yet are simply absent from our side's lines.

use crate::game::{canonical_event_name, Game, RunCtx};
use fnv_script::vm::{XKey, XVal};
use nvf_capture::runner::{Event, EventSpec, Heard, Host, Job, Runner, Shot, Value, PLUGIN_VERSION};
use serde_json::{json, Value as Json};

/// How deep an array's elements are followed (the plugin's limit is of this order; a
/// probe returns text, so this only bounds a query that hands back an array).
const ARRAY_DEPTH: u32 = 4;

/// Runs a console line of the job (`{"console": "tgm"}`): the caller's, because the
/// engine's console knows commands (`coc`, `tgm`) the headless game does not.
pub type Console<'c, 'a> = dyn FnMut(&mut Game<'a>, &str) -> Result<(), String> + 'c;

/// One job being run.
pub struct SessionJob {
    runner: Runner,
    job: Option<Job>,
    name: String,
    finished: bool,
}

impl SessionJob {
    /// A job from its file's text.
    pub fn parse(text: &str) -> Result<SessionJob, String> {
        let job = Job::parse(text)?;
        let mut runner = Runner::new(PLUGIN_VERSION, 0, 0);
        runner.set_auto_start(Some(0));
        Ok(SessionJob { runner, name: job.name.clone(), job: Some(job), finished: false })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The job has ended (or was aborted); no further line comes.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// One game loop: the output lines it made, in order (each one line of the job's
    /// `.jsonl`). The first call announces the job; its first line says which game ran it.
    pub fn tick<'a>(&mut self, g: &mut Game<'a>, console: &mut Console<'_, 'a>) -> Vec<Json> {
        if self.finished {
            return Vec::new();
        }
        let mut lines = Vec::new();
        let mut host = GameHost { g, console };
        let events = match self.job.take() {
            Some(job) => {
                lines.push(json!({"kind": "host", "game": "nvforever", "version": env!("CARGO_PKG_VERSION")}));
                let mut ev = self.runner.game_loaded(vec![job], &mut host);
                ev.extend(self.runner.tick(&mut host));
                ev
            }
            None => self.runner.tick(&mut host),
        };
        for e in events {
            match e {
                Event::Output { line, .. } => lines.push(line),
                Event::Finished { .. } | Event::Aborted { .. } | Event::AllDone => self.finished = true,
            }
        }
        if self.finished {
            g.event_taps.clear();
            g.tapped.clear();
        }
        lines
    }
}

struct GameHost<'g, 'a, 'c, 'd> {
    g: &'g mut Game<'a>,
    console: &'c mut Console<'d, 'a>,
}

impl Host for GameHost<'_, '_, '_, '_> {
    fn script(&mut self, text: &str) -> Result<Value, String> {
        let v = self.g.run_query_cached(text, RunCtx::default(), Vec::new())?;
        Ok(value_of(self.g, &v, 0))
    }

    fn console(&mut self, line: &str) -> Result<(), String> {
        (self.console)(self.g, line)
    }

    fn key_down(&mut self, _scancode: u32) -> bool {
        false
    }

    fn show(&mut self, _text: &str) {}

    fn screenshot(&mut self, _stem: &str) -> Result<Shot, String> {
        Err("no screenshot is taken in NVForever".into())
    }

    fn listen(&mut self, events: &[EventSpec]) -> Result<(), String> {
        self.g.event_taps = events.iter().map(|e| (canonical_event_name(&e.name), e.probe.clone())).collect();
        self.g.tapped.clear();
        self.g.tapped_lost = 0;
        Ok(())
    }

    fn heard(&mut self) -> (Vec<Heard>, u32) {
        let heard = std::mem::take(&mut self.g.tapped);
        let lost = std::mem::take(&mut self.g.tapped_lost);
        (heard.into_iter().map(|(k, v)| (k, v.map(|v| value_of(self.g, &v, 0)))).collect(), lost)
    }

    fn unlisten(&mut self) {
        self.g.event_taps.clear();
    }
}

/// A script's result as the plugin hands it to the runner: a form as the text
/// GetFormIDString gives (eight hex digits, no reference as nothing), an array as its
/// elements in key order (a list when its keys are 0, 1, 2, …, else a map).
fn value_of(g: &Game<'_>, v: &XVal, depth: u32) -> Value {
    match v {
        XVal::Num(n) => Value::Number(*n),
        XVal::Str(s) => Value::Text(s.clone()),
        XVal::Ref(0) => Value::Nothing,
        XVal::Ref(r) => Value::Form(format!("{r:08X}")),
        XVal::Array(id) => {
            let Some(a) = g.ext.array(*id).filter(|_| depth < ARRAY_DEPTH) else { return Value::Nothing };
            let list = a.entries.iter().enumerate().all(|(i, (k, _))| matches!(k, XKey::Num(n) if *n == i as f64));
            if list {
                Value::List(a.entries.iter().map(|(_, e)| value_of(g, e, depth + 1)).collect())
            } else {
                Value::Map(
                    a.entries
                        .iter()
                        .map(|(k, e)| {
                            let key = match k {
                                XKey::Num(n) => fnv_script::vm::number_text(*n),
                                XKey::Str(s) => s.clone(),
                            };
                            (key, value_of(g, e, depth + 1))
                        })
                        .collect(),
                )
            }
        }
    }
}
