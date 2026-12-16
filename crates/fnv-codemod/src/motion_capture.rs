//! Record and replay of motion-tier calls (docs/design/code-mods-0.4-animation.md
//! §6.8, §17).
//!
//! While a capture runs, every `on-motion-prepare` and `on-pose-finalize`
//! call is kept with its input, the answers the engine gave the mod's
//! host calls during it (rays, sweeps, rig reads: [`TapeHost`]) and a digest
//! of its validated result. A replay loads the same package without a game,
//! feeds the calls back in order with the same answers, and compares each
//! result's digest: a mod whose output depends only on its input (its
//! per-actor state travels in the input) reproduces the capture exactly.
//!
//! Not on the tape: the gameplay tier, which a replay does not run beyond
//! the mod's load; the instance's own memory from before the capture began
//! (a fresh instance replays it); package files, read again from the
//! package.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase4a::{
    ActorFrameIn, ActorPost, Phase4aAction, Phase4aHost, RigBalance, RigBodyState, RigInfo,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

/// Format version of a capture file.
pub const CAPTURE_VERSION: u32 = 1;

/// Calls kept in one capture at most (about a minute of two stages at 60
/// frames a second for a few mods); later calls are not kept.
pub const MAX_CAPTURED_CALLS: usize = 20_000;

/// An answer the engine gave a host call during a captured call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    RigInfo(Option<RigInfo>),
    RigStates(Option<Vec<RigBodyState>>),
    RigBalance(Option<RigBalance>),
    MotionLoad(Option<f32>),
    DebugShown(Option<bool>),
}

/// What a captured call sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CallInput {
    Prepare(Vec<ActorFrameIn>),
    Finalize(Vec<ActorPost>),
}

/// One captured call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CapturedCall {
    pub mod_id: String,
    pub dt: f32,
    pub input: CallInput,
    pub answers: Vec<Answer>,
    /// [`digest`] of the call's validated result, or of its error.
    pub outcome: u64,
}

/// A capture: its calls in the order they were made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Capture {
    pub version: u32,
    pub calls: Vec<CapturedCall>,
}

impl Capture {
    pub fn new() -> Self {
        Self {
            version: CAPTURE_VERSION,
            calls: Vec::new(),
        }
    }

    /// The capture as bytes (postcard).
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(postcard::to_allocvec(self)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> anyhow::Result<Self> {
        let c: Capture = postcard::from_bytes(bytes)?;
        anyhow::ensure!(
            c.version == CAPTURE_VERSION,
            "capture format {} (this build reads {CAPTURE_VERSION})",
            c.version
        );
        Ok(c)
    }
}

/// FNV-1a over a value's `Debug` text: equal for equal results (floats print
/// exactly as they round-trip) within one build.
pub fn digest(value: &impl std::fmt::Debug) -> u64 {
    let text = format!("{value:?}");
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Default)]
struct Tape {
    recording: bool,
    recorded: Vec<Answer>,
    replaying: bool,
    queued: VecDeque<Answer>,
    /// Host calls in a replay that found no matching answer.
    missed: usize,
}

/// The engine's motion host with a tape: passes everything through to the
/// engine (`inner`) and, while recording, keeps the answers of the calls a
/// replay needs; while replaying, gives the taped answers back in order
/// instead. Package reads always go to `inner`.
pub struct TapeHost {
    inner: Arc<dyn Phase4aHost>,
    tape: Mutex<Tape>,
}

impl TapeHost {
    pub fn new(inner: Arc<dyn Phase4aHost>) -> Self {
        Self {
            inner,
            tape: Mutex::new(Tape::default()),
        }
    }

    fn tape(&self) -> std::sync::MutexGuard<'_, Tape> {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start keeping answers for one call.
    pub fn begin_recording(&self) {
        let mut t = self.tape();
        t.recording = true;
        t.recorded.clear();
    }

    /// Stop keeping answers; the call's answers.
    pub fn end_recording(&self) -> Vec<Answer> {
        let mut t = self.tape();
        t.recording = false;
        std::mem::take(&mut t.recorded)
    }

    /// Answer the next call's host calls from `answers`.
    pub fn begin_replay(&self, answers: Vec<Answer>) {
        let mut t = self.tape();
        t.replaying = true;
        t.queued = answers.into();
    }

    /// Stop replaying; host calls that found no answer, and answers left over.
    pub fn end_replay(&self) -> (usize, usize) {
        let mut t = self.tape();
        t.replaying = false;
        let left = t.queued.len();
        t.queued.clear();
        (std::mem::take(&mut t.missed), left)
    }

    fn answer<T>(
        &self,
        live: impl FnOnce() -> T,
        wrap: fn(T) -> Answer,
        unwrap: fn(Answer) -> Option<T>,
        missing: impl FnOnce() -> T,
    ) -> T
    where
        T: Clone,
    {
        {
            let mut t = self.tape();
            if t.replaying {
                return match t.queued.pop_front().and_then(unwrap) {
                    Some(v) => v,
                    None => {
                        t.missed += 1;
                        missing()
                    }
                };
            }
        }
        let v = live();
        let mut t = self.tape();
        if t.recording {
            t.recorded.push(wrap(v.clone()));
        }
        v
    }
}

impl Phase4aHost for TapeHost {
    fn apply_actions(&self, actions: &[Phase4aAction]) {
        self.inner.apply_actions(actions);
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        self.inner.drain_finished_handles()
    }

    fn read_package_file(&self, mod_id: &str, path: &str) -> Result<Vec<u8>, String> {
        self.inner.read_package_file(mod_id, path)
    }

    fn read_cache_file(&self, mod_id: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.inner.read_cache_file(mod_id, name)
    }

    fn write_cache_file(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.write_cache_file(mod_id, name, bytes)
    }

    fn read_game_clip(&self, path: &str) -> Result<crate::phase4a::GameClip, String> {
        self.inner.read_game_clip(path)
    }

    fn rig_info(&self, actor: u32) -> Option<RigInfo> {
        self.answer(
            || self.inner.rig_info(actor),
            Answer::RigInfo,
            |a| match a {
                Answer::RigInfo(v) => Some(v),
                _ => None,
            },
            || None,
        )
    }

    fn rig_body_states(&self, actor: u32) -> Option<Vec<RigBodyState>> {
        self.answer(
            || self.inner.rig_body_states(actor),
            Answer::RigStates,
            |a| match a {
                Answer::RigStates(v) => Some(v),
                _ => None,
            },
            || None,
        )
    }

    fn rig_balance(&self, actor: u32) -> Option<RigBalance> {
        self.answer(
            || self.inner.rig_balance(actor),
            Answer::RigBalance,
            |a| match a {
                Answer::RigBalance(v) => Some(v),
                _ => None,
            },
            || None,
        )
    }

    fn motion_load(&self, mod_id: &str) -> Option<f32> {
        self.answer(
            || self.inner.motion_load(mod_id),
            Answer::MotionLoad,
            |a| match a {
                Answer::MotionLoad(v) => Some(v),
                _ => None,
            },
            || None,
        )
    }

    fn debug_shown(&self) -> Option<bool> {
        self.answer(
            || self.inner.debug_shown(),
            Answer::DebugShown,
            |a| match a {
                Answer::DebugShown(v) => Some(v),
                _ => None,
            },
            || None,
        )
    }
}

/// A motion host for a replay: package files from the package's folder and
/// the mod's cache files from `cache` (the engine's, so a replay finds what
/// the game built), nothing else.
pub struct PackageFiles {
    pub root: std::path::PathBuf,
    pub cache: Option<crate::mod_cache::ModCache>,
}

impl Phase4aHost for PackageFiles {
    fn apply_actions(&self, _actions: &[Phase4aAction]) {}

    fn read_package_file(&self, _mod_id: &str, path: &str) -> Result<Vec<u8>, String> {
        crate::phase4a::validate_package_path(path)?;
        let full = self.root.join(path.replace('\\', "/"));
        let meta = std::fs::metadata(&full).map_err(|e| e.to_string())?;
        if meta.len() > crate::phase4a::MAX_PACKAGE_FILE_BYTES as u64 {
            return Err("file too large".into());
        }
        std::fs::read(&full).map_err(|e| e.to_string())
    }

    fn read_cache_file(&self, mod_id: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.cache
            .as_ref()
            .ok_or("no cache folder")?
            .read(mod_id, name)
    }

    fn write_cache_file(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.cache
            .as_ref()
            .ok_or("no cache folder")?
            .write(mod_id, name, bytes)
    }
}

/// How a replay went.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ReplayReport {
    pub calls: usize,
    pub matched: usize,
    /// Indexes of the calls whose result differed, the first 32.
    pub differed: Vec<usize>,
    pub differed_total: usize,
    /// Calls for a mod the replay did not load.
    pub skipped: usize,
    /// Host calls with no taped answer, and taped answers not asked for.
    pub missed_answers: usize,
    pub unused_answers: usize,
    /// Time in the mod's calls, microseconds.
    pub micros: u128,
}

impl ReplayReport {
    pub fn reproduced(&self) -> bool {
        self.calls > 0 && self.matched == self.calls - self.skipped && self.skipped == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Live;
    impl Phase4aHost for Live {
        fn apply_actions(&self, _actions: &[Phase4aAction]) {}
        fn motion_load(&self, _mod_id: &str) -> Option<f32> {
            Some(0.25)
        }
        fn debug_shown(&self) -> Option<bool> {
            Some(true)
        }
    }

    #[test]
    fn answers_are_taped_and_given_back_in_order() {
        let tape = TapeHost::new(Arc::new(Live));
        assert_eq!(tape.debug_shown(), Some(true), "passes through");
        tape.begin_recording();
        let shown = tape.debug_shown();
        let load = tape.motion_load("m");
        let answers = tape.end_recording();
        assert_eq!(answers, vec![Answer::DebugShown(shown), Answer::MotionLoad(load)]);
        tape.begin_replay(answers);
        assert_eq!(tape.debug_shown(), Some(true));
        // Asked in another order than taped: no answer, counted.
        assert_eq!(tape.rig_info(7), None);
        assert_eq!(tape.end_replay(), (1, 0));
    }

    #[test]
    fn captures_round_trip_and_check_their_version() {
        let mut c = Capture::new();
        c.calls.push(CapturedCall {
            mod_id: "m".into(),
            dt: 1.0 / 60.0,
            input: CallInput::Prepare(vec![ActorFrameIn {
                actor: 7,
                state: vec![1, 2],
                ..Default::default()
            }]),
            answers: vec![Answer::RigInfo(None)],
            outcome: digest(&(1, "x")),
        });
        let bytes = c.to_bytes().unwrap();
        assert_eq!(Capture::from_bytes(&bytes).unwrap(), c);
        let mut old = c.clone();
        old.version = 0;
        assert!(Capture::from_bytes(&old.to_bytes().unwrap()).is_err());
        assert_ne!(digest(&1.0f32), digest(&1.000_000_1f32));
    }
}
