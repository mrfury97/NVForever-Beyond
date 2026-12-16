//! Pause-session pipeline wait [design: pause.rs, nvforever/pipeline_gate.rs].
//! Rendering continues under the menu; simulation resumes only after fresh, quiet
//! render samples or the loading screen's real-time cap. Streaming is not gated here.
//! While the wait runs, [`GraphicsResume::progress`] says how far it is, for the pause
//! menu's status line (#6638): pipelines ready of those asked for since the change, the
//! last quiet frames once none are left, or the time against the cap while no render
//! frame has given a count since Continue.

use crate::loading::{PIPELINE_CAP_SECS, SETTLE_FRAMES, SETTLE_SECS};
use bevy::prelude::*;

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    frame: u32,
    pending: u32,
    asked: u32,
}

#[derive(Debug)]
struct Wait {
    since: f64,
    /// The render frame of the sample current at the request: a later one is fresh.
    start_frame: u32,
    last: Sample,
    quiet: Option<(f64, u32)>,
    /// The highest fill shown so far, so the bar never runs back.
    fill: f32,
    /// When Continue/Esc was pressed again during the wait.
    nudged: Option<f64>,
}

/// Real seconds the status line acknowledges a Continue/Esc pressed during the wait.
pub const NUDGE_SECS: f64 = 2.0;

/// Renderer-independent bridge and pause-session latch [design: this module].
#[derive(Resource, Debug, Default)]
pub struct GraphicsResume {
    sample: Sample,
    changed: bool,
    wait: Option<Wait>,
    /// Pipelines ready (asked less pending) when this session's first change was latched:
    /// the count the progress starts from.
    base: Option<u32>,
}

/// Where a resume wait is [design: this module].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Pipelines still to be ready: `done` of the `total` asked for since the change.
    Compiling { done: u32, total: u32 },
    /// None left: the last quiet render frames before the release.
    Settling,
    /// No render frame has given a count since the request: real seconds against the cap.
    Waiting { elapsed: f64, cap: f64 },
}

/// What the pause menu shows of a resume wait.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    /// 0.0..=1.0, never lower than an earlier fill of the same wait.
    pub fill: f32,
    /// Continue/Esc was pressed again within [`NUDGE_SECS`].
    pub nudged: bool,
}

#[derive(Debug, PartialEq)]
pub struct Completion {
    pub waited: f64,
    pub pending: u32,
    pub capped: bool,
}

impl GraphicsResume {
    /// Publish a completed render frame, including shadows and total requests.
    pub fn sample(&mut self, frame: u32, pending: u32, asked: u32) {
        self.sample = Sample { frame, pending, asked };
    }

    /// Latch an effective setting change. The settings caller limits this to a pause.
    pub fn changed(&mut self) {
        self.changed = true;
        let s = self.sample;
        self.base.get_or_insert(s.asked.saturating_sub(s.pending));
        if let Some(wait) = &mut self.wait {
            wait.last = self.sample;
            wait.quiet = None;
        }
    }

    pub fn pending(&self) -> bool {
        self.wait.is_some()
    }

    /// True means unchanged: release immediately. Repeated requests keep the first cap.
    pub fn request(&mut self, now: f64) -> bool {
        if !self.changed {
            return true;
        }
        let s = self.sample;
        self.wait.get_or_insert(Wait { since: now, start_frame: s.frame, last: s, quiet: None, fill: 0.0, nudged: None });
        false
    }

    /// Continue/Esc pressed again while the wait runs: the status line says so for a while.
    /// False (and nothing kept) when no wait runs.
    pub fn nudge(&mut self, now: f64) -> bool {
        let Some(wait) = &mut self.wait else { return false };
        wait.nudged = Some(now);
        true
    }

    /// The wait's progress at `now`, `None` when no wait runs.
    pub fn progress(&self, now: f64) -> Option<Progress> {
        let wait = self.wait.as_ref()?;
        let (stage, raw) = self.stage(wait, now);
        Some(Progress { stage, fill: raw.max(wait.fill), nudged: wait.nudged.is_some_and(|t| (0.0..NUDGE_SECS).contains(&(now - t))) })
    }

    fn stage(&self, wait: &Wait, now: f64) -> (Stage, f32) {
        let s = self.sample;
        if s.pending > 0 {
            // Ready since the change (a count that went down, a renderer restarted, counts as
            // none), and the pending ones on top: those the wait is for.
            let done = s.asked.saturating_sub(s.pending).saturating_sub(self.base.unwrap_or(0));
            let total = done.saturating_add(s.pending);
            (Stage::Compiling { done, total }, done as f32 / total as f32)
        } else if s.frame != wait.start_frame {
            (Stage::Settling, 1.0)
        } else {
            let elapsed = (now - wait.since).max(0.0);
            (Stage::Waiting { elapsed, cap: PIPELINE_CAP_SECS }, (elapsed / PIPELINE_CAP_SECS).clamp(0.0, 1.0) as f32)
        }
    }

    pub fn poll(&mut self, now: f64) -> Option<Completion> {
        if let Some(p) = self.progress(now) {
            self.wait.as_mut()?.fill = p.fill;
        }
        let wait = self.wait.as_mut()?;
        let waited = now - wait.since;
        let capped = waited >= PIPELINE_CAP_SECS;
        let sample = self.sample;
        let mut ready = false;
        if sample.frame != wait.last.frame {
            // A request can arrive and finish between main-world samples. Count it as
            // activity even when the current pending count is zero [design].
            if sample.pending != 0 || sample.asked != wait.last.asked {
                wait.quiet = None;
            } else {
                let (since, frame) = *wait.quiet.get_or_insert((now, sample.frame));
                ready = now - since >= SETTLE_SECS && sample.frame.wrapping_sub(frame) >= SETTLE_FRAMES;
            }
            wait.last = sample;
        }
        if !ready && !capped {
            return None;
        }
        self.reset();
        Some(Completion { waited, pending: sample.pending, capped: capped && !ready })
    }

    /// The player chose something else while the wait ran: drop the wait, keep the latch,
    /// so a later Continue waits again (with a new cap) if pipelines are still busy.
    pub fn cancel(&mut self) {
        self.wait = None;
    }

    /// A load, quit or menu closure ends this pause session, retaining the latest sample.
    pub fn reset(&mut self) {
        self.changed = false;
        self.wait = None;
        self.base = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_is_immediate_and_repeated_requests_keep_the_cap() {
        let mut resume = GraphicsResume::default();
        assert!(resume.request(1.0));
        resume.changed();
        assert!(!resume.request(2.0));
        assert!(!resume.request(10.0));
        assert!(resume.poll(16.9).is_none());
        assert_eq!(resume.poll(17.0), Some(Completion { waited: 15.0, pending: 0, capped: true }));
        assert!(resume.request(18.0));
    }

    #[test]
    fn stale_zero_and_late_requests_cannot_release_the_menu() {
        let mut resume = GraphicsResume::default();
        resume.sample(10, 0, 20);
        resume.changed();
        resume.request(1.0);
        assert!(resume.poll(2.0).is_none(), "the old zero is not a fresh frame");
        resume.sample(11, 0, 20);
        assert!(resume.poll(2.0).is_none());
        resume.sample(14, 2, 22);
        assert!(resume.poll(2.5).is_none(), "late work resets settling");
        resume.sample(15, 0, 22);
        assert!(resume.poll(2.6).is_none());
        resume.sample(18, 0, 23);
        assert!(resume.poll(3.0).is_none(), "new requests matter even if already ready");
        resume.sample(19, 0, 23);
        assert!(resume.poll(3.1).is_none());
        resume.sample(21, 0, 23);
        assert!(resume.poll(3.5).is_none(), "three render frames are required");
        resume.sample(22, 0, 23);
        assert_eq!(resume.poll(3.6), Some(Completion { waited: 2.6, pending: 0, capped: false }));
        assert!(resume.poll(4.0).is_none(), "only one completion");
    }

    #[test]
    fn a_change_restarts_settling_and_closure_discards_the_session() {
        let mut resume = GraphicsResume::default();
        resume.changed();
        resume.request(1.0);
        resume.sample(1, 0, 0);
        resume.poll(1.1);
        resume.changed();
        resume.sample(4, 0, 0);
        assert!(resume.poll(1.5).is_none());
        resume.sample(7, 0, 0);
        assert!(resume.poll(1.6).is_none(), "quiet time starts after the change");
        resume.reset();
        assert!(!resume.pending());
        assert!(resume.request(2.0));
        resume.changed();
        resume.request(3.0);
        resume.sample(8, 5, 5);
        assert_eq!(resume.poll(18.0), Some(Completion { waited: 15.0, pending: 5, capped: true }));
    }

    #[test]
    fn a_cancelled_wait_keeps_the_latch_and_a_new_request_starts_a_new_cap() {
        let mut resume = GraphicsResume::default();
        resume.changed();
        assert!(!resume.request(1.0));
        resume.cancel();
        assert!(!resume.pending());
        assert!(resume.poll(30.0).is_none(), "nothing to release after a cancel");
        assert!(!resume.request(40.0), "the change is still latched");
        resume.sample(3, 2, 2);
        assert!(resume.poll(54.9).is_none(), "the cap counts from the new request");
        assert_eq!(resume.poll(55.0), Some(Completion { waited: 15.0, pending: 2, capped: true }));
    }

    fn stage(resume: &GraphicsResume, now: f64) -> Stage {
        resume.progress(now).unwrap().stage
    }

    #[test]
    fn progress_counts_pipelines_since_the_change_and_never_runs_back() {
        let mut resume = GraphicsResume::default();
        // 40 pipelines were ready before the change; it asks for 10 more.
        resume.sample(5, 0, 40);
        resume.changed();
        assert!(resume.progress(0.0).is_none(), "no wait, nothing to show");
        resume.sample(6, 10, 50);
        assert!(!resume.request(1.0));
        assert_eq!(stage(&resume, 1.0), Stage::Compiling { done: 0, total: 10 });
        assert_eq!(resume.progress(1.0).unwrap().fill, 0.0);
        resume.sample(7, 4, 50);
        assert!(resume.poll(1.2).is_none());
        let p = resume.progress(1.2).unwrap();
        assert_eq!(p.stage, Stage::Compiling { done: 6, total: 10 });
        assert!((p.fill - 0.6).abs() < 1e-6);
        // Late pipelines grow the total; the bar holds where it was.
        resume.sample(8, 14, 60);
        assert!(resume.poll(1.3).is_none());
        let p = resume.progress(1.3).unwrap();
        assert_eq!(p.stage, Stage::Compiling { done: 6, total: 20 });
        assert!((p.fill - 0.6).abs() < 1e-6, "monotonic: {}", p.fill);
        resume.sample(9, 2, 60);
        assert!(resume.poll(1.4).is_none());
        let p = resume.progress(1.4).unwrap();
        assert_eq!(p.stage, Stage::Compiling { done: 18, total: 20 });
        assert!((p.fill - 0.9).abs() < 1e-6);
        // None left: settling, full, then the release.
        resume.sample(10, 0, 60);
        assert!(resume.poll(1.5).is_none());
        assert_eq!(resume.progress(1.5).unwrap(), Progress { stage: Stage::Settling, fill: 1.0, nudged: false });
        resume.sample(13, 0, 60);
        assert!(resume.poll(1.8).is_some());
        assert!(resume.progress(1.8).is_none(), "released: the line goes");
    }

    #[test]
    fn progress_without_a_count_shows_time_against_the_cap() {
        let mut resume = GraphicsResume::default();
        resume.sample(3, 0, 12);
        resume.changed();
        resume.request(10.0);
        // The zero is from before the request: no count yet.
        let p = resume.progress(13.0).unwrap();
        assert_eq!(p.stage, Stage::Waiting { elapsed: 3.0, cap: PIPELINE_CAP_SECS });
        assert!((p.fill - (3.0 / PIPELINE_CAP_SECS) as f32).abs() < 1e-6);
        assert!(resume.poll(13.0).is_none());
        // The first fresh frame starts settling.
        resume.sample(4, 0, 12);
        assert_eq!(stage(&resume, 13.1), Stage::Settling);
        // A fresh count's fill below the time's: the bar holds.
        resume.sample(5, 9, 21);
        assert!(resume.poll(13.2).is_none());
        let p = resume.progress(13.2).unwrap();
        assert_eq!(p.stage, Stage::Compiling { done: 0, total: 9 });
        assert!(p.fill > 0.19, "kept from the time: {}", p.fill);
    }

    #[test]
    fn a_nudge_shows_for_a_while_and_cancel_or_reset_clear_the_progress() {
        let mut resume = GraphicsResume::default();
        assert!(!resume.nudge(0.0), "no wait: nothing to acknowledge");
        resume.changed();
        resume.sample(1, 3, 3);
        resume.request(1.0);
        assert!(!resume.progress(1.0).unwrap().nudged);
        assert!(resume.nudge(2.0));
        assert!(resume.progress(2.5).unwrap().nudged);
        assert!(!resume.progress(2.0 + NUDGE_SECS).unwrap().nudged, "gone after a while");
        resume.cancel();
        assert!(resume.progress(3.0).is_none());
        // A new wait after the cancel starts its bar and acknowledgement afresh, and the
        // count still runs from the first change.
        resume.sample(2, 1, 3);
        resume.request(4.0);
        assert_eq!(resume.progress(4.0).unwrap(), Progress { stage: Stage::Compiling { done: 2, total: 3 }, fill: 2.0 / 3.0, nudged: false });
        resume.reset();
        assert!(resume.progress(4.0).is_none());
        // The next session counts from its own change.
        resume.changed();
        resume.sample(3, 2, 4);
        resume.request(5.0);
        assert_eq!(stage(&resume, 5.0), Stage::Compiling { done: 0, total: 2 });
    }
}
