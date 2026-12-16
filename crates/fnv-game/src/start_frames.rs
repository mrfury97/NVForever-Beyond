//! What the start menu's frames before a game cost, and where they are while they run
//! ([`crate::game::Game::came_through_start_menu_within`], #6102).
//!
//! Those frames run every mod's `MenuMode 1013` blocks (and MenuMode blocks for any menu)
//! many times inside one engine frame, before a save is read. A mod list's script that
//! never returned there froze the load with nothing in the log to say which [observed:
//! a player's 0.9.1 log, 2026-12-06, the last line the start menu's UI sync]. So the
//! slowest scripts are counted and [`StartFramesProgress`] tells a watchdog on another
//! thread which script is running. The frames end on the game's state, not on the clock
//! (#7900): a time limit cut them short on a slow machine and left mods out of MCM's list.

use fnv_sim::FormId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The script the start menu's frames are running, for a watchdog on another thread.
#[derive(Debug, Clone)]
pub struct Running {
    /// The frame, from 1.
    pub frame: u32,
    /// The script's FormID.
    pub script: FormId,
    /// Its editor ID, FormID and plugin, for the log.
    pub label: Arc<str>,
    /// When it started.
    pub since: Instant,
}

/// Where the start menu's frames are: the script running, none between scripts. Shared
/// with a watchdog thread; the frames write it once per script they run.
#[derive(Debug, Default)]
pub struct StartFramesProgress {
    running: Mutex<Option<Running>>,
}

impl StartFramesProgress {
    /// The script running now, none between scripts.
    pub fn running(&self) -> Option<Running> {
        self.running.lock().map(|r| r.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    pub(crate) fn set(&self, now: Option<Running>) {
        match self.running.lock() {
            Ok(mut r) => *r = now,
            Err(e) => *e.into_inner() = now,
        }
    }
}

/// What the start menu's frames did.
#[derive(Debug, Clone, Default)]
pub struct StartFramesReport {
    /// Frames run: the frames asked for, more while a MenuMode instance that started late
    /// had not run its frames ([`crate::game::Game::came_through_start_menu_within`]).
    pub ran: u32,
    /// Frames asked for.
    pub asked: u32,
    /// The time they took.
    pub elapsed: Duration,
    /// They took longer than the watchdog's limit. Nothing was cut short: the caller
    /// warns, so the machine's slowness shows in the log and the player reports (#7900).
    pub over_limit: bool,
    /// The MenuMode instances still running that had not run their frames when the most
    /// frames ([`MOST_FRAMES_FACTOR`]) ran out, for the log; empty when every one had.
    pub unfinished: Vec<String>,
    /// The scripts that took longest over all the frames, slowest first, at most
    /// [`SLOWEST_KEPT`]: FormID, label ([`Running::label`]), total time.
    pub slowest: Vec<(FormId, Arc<str>, Duration)>,
}

/// The most start-menu frames, as a multiple of the frames asked for: a quest started
/// during them gets its frames as long as it starts within these [design: a frame count,
/// not a time, so every machine runs the same frames, #7900].
pub const MOST_FRAMES_FACTOR: u32 = 4;

/// How many of the slowest scripts a report names.
pub const SLOWEST_KEPT: usize = 5;

/// The time each script took over the frames.
#[derive(Debug, Default)]
pub(crate) struct ScriptTimes {
    times: HashMap<FormId, (Arc<str>, Duration)>,
}

impl ScriptTimes {
    pub(crate) fn add(&mut self, script: FormId, label: &Arc<str>, took: Duration) {
        self.times.entry(script).or_insert_with(|| (label.clone(), Duration::ZERO)).1 += took;
    }

    /// The slowest, slowest first, then by FormID.
    pub(crate) fn slowest(self) -> Vec<(FormId, Arc<str>, Duration)> {
        let mut all: Vec<_> = self.times.into_iter().map(|(s, (k, d))| (s, k, d)).collect();
        all.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        all.truncate(SLOWEST_KEPT);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slowest_first_and_capped() {
        let mut t = ScriptTimes::default();
        let k: Arc<str> = Arc::from("a.esp|q");
        for i in 0..8u32 {
            t.add(FormId(i), &k, Duration::from_millis(u64::from(i)));
        }
        t.add(FormId(1), &k, Duration::from_millis(100));
        let s = t.slowest();
        assert_eq!(s.len(), SLOWEST_KEPT);
        assert_eq!(s[0].0, FormId(1));
        assert_eq!(s[0].2, Duration::from_millis(101));
        assert_eq!(s[1].0, FormId(7));
    }

    #[test]
    fn progress_set_and_cleared() {
        let p = StartFramesProgress::default();
        assert!(p.running().is_none());
        p.set(Some(Running { frame: 3, script: FormId(0x0100_0800), label: Arc::from("q (01000800) in m.esp"), since: Instant::now() }));
        assert_eq!(p.running().map(|r| (r.frame, r.script)), Some((3, FormId(0x0100_0800))));
        p.set(None);
        assert!(p.running().is_none());
    }
}
