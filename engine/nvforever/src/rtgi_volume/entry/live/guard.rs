//! 8L's full lane: its budget guard on whole frames (fork plan "8L cost fix", revision 1) [design],
//! from plain values. The per-batch timestamps are diagnostics only (the gate line and the verdict
//! keep judging them); what paces or refuses the lane is what a batch costs the frame it ran in.
//!
//! The signal: the render world's time between two rendered frames, taken after the render system
//! (`d`), each frame tagged with whether the lane dispatched a batch in it. Only frames of an
//! episode count (the lane at work: its ring, its sweep, its closing). In windows of
//! [`WINDOW_FRAMES`] such frames, a batch's cost is the median `d` of the frames with a batch less
//! the median of those without, taken only where each side has [`SIDE`] frames or more (else the
//! window is inconclusive and moves nothing). A frame without a batch comes of the lane's own pacing,
//! of a probe (at a batch a frame, every [`PROBE_EVERY`]th frame of an episode is held back), or of a
//! frame the lane had nothing to do in. Two conclusive windows running over [`BUDGET_MS`] pace the
//! lane a step (a batch every 1, 2, then 4 frames); two under [`UNDER_MS`] while paced step it back;
//! at a batch every 4 frames, three running over refuse it for the visit. Inconclusive windows
//! neither count nor break a run. A frame pinned by vsync shows no cost: nothing is done, and that is
//! right (the cadence held). The first batch of an episode and of a closing is never held back (its
//! latency stays within three real frames); the lights within an episode (each turn) are taken, and
//! the latest goes at the next frame the pace allows; in a closing sweep no batch is held back once
//! [`CLOSING_SPACING`] frames have passed since the last. Only a frame with a batch to dispatch can
//! be held back. An episode's summary is frozen with the lane epoch its samples were of, and goes
//! with that epoch's gate line.

use super::rounds::BUDGET_MS;

/// Episode frames of a window.
pub(super) const WINDOW_FRAMES: usize = 64;
/// Frames each side of a window needs (with a batch, without) for the window to be conclusive.
pub(super) const SIDE: usize = 6;
/// At a batch a frame, every this many frames of an episode one is held back as a probe.
pub(super) const PROBE_EVERY: u32 = 8;
/// The most frames between two batches the guard paces to.
pub(super) const MOST_PACE: u32 = 4;
/// In a closing sweep, the guard holds no batch back once this many frames passed since the last.
pub(super) const CLOSING_SPACING: u32 = 4;
/// Under this cost (half the budget), a window counts towards stepping the pace back.
pub(super) const UNDER_MS: f32 = BUDGET_MS / 2.0;
/// Conclusive windows running: over the budget to pace up, under half of it to pace down, over it
/// at the most pace to refuse.
pub(super) const UP_WINDOWS: u32 = 2;
pub(super) const DOWN_WINDOWS: u32 = 2;
pub(super) const REFUSE_WINDOWS: u32 = 3;

/// A conclusive window: the medians of the frames with a batch and without, and how many each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WindowCost {
    pub(super) batch_ms: f32,
    pub(super) other_ms: f32,
    pub(super) batches: usize,
    pub(super) others: usize,
}

impl WindowCost {
    /// What a batch costs its frame.
    pub(super) fn cost(&self) -> f32 {
        self.batch_ms - self.other_ms
    }

    /// The cost spread over the window's frames: what the lane cost a frame on average.
    pub(super) fn duty(&self) -> f32 {
        let all = (self.batches + self.others).max(1) as f32;
        self.cost() * self.batches as f32 / all
    }

    pub(super) fn text(&self) -> String {
        format!(
            "frames with a batch {:.3} ms (median of {}), without {:.3} ms (median of {}): {:.3} ms a batch, {:.3} ms a frame duty-weighted",
            self.batch_ms,
            self.batches,
            self.other_ms,
            self.others,
            self.cost(),
            self.duty()
        )
    }
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// A window's cost, of its frames' `d` (milliseconds) and whether each had a batch; none where a
/// side has fewer than [`SIDE`] frames.
pub(super) fn window_cost(frames: &[(f32, bool)]) -> Option<WindowCost> {
    let side = |batch: bool| frames.iter().filter(|f| f.1 == batch).map(|f| f.0).collect::<Vec<f32>>();
    let (with, without) = (side(true), side(false));
    if with.len() < SIDE || without.len() < SIDE {
        return None;
    }
    let (batches, others) = (with.len(), without.len());
    Some(WindowCost { batch_ms: median(with), other_ms: median(without), batches, others })
}

/// What a window asks of the lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Act {
    Keep,
    /// Another pace (frames between two batches): the window that decided it.
    Pace { from: u32, to: u32, cost: WindowCost },
    /// The lane refused for the visit.
    Refuse(WindowCost),
}

/// An episode's guard, frozen at its end (its closing, a travel, the lane refused).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct GuardSummary {
    pub(super) frames: u32,
    pub(super) windows: u32,
    pub(super) conclusive: u32,
    /// Frames the guard held a batch back in.
    pub(super) held: u32,
    pub(super) ups: u32,
    pub(super) downs: u32,
    /// The pace at its end.
    pub(super) pace: u32,
    pub(super) last: Option<WindowCost>,
}

impl GuardSummary {
    pub(super) fn text(&self) -> String {
        let last = self.last.map_or_else(|| "no conclusive window".to_string(), |c| format!("the last conclusive window: {}", c.text()));
        format!(
            "{} frames, {} windows of {WINDOW_FRAMES} ({} conclusive), a batch every {} frames at its end ({} steps up, {} down), {} frames held back; {last}",
            self.frames, self.windows, self.conclusive, self.pace, self.ups, self.downs, self.held
        )
    }
}

/// An episode's summary frozen at its end, with the lane epoch its samples were of.
pub(super) type Frozen = (u32, GuardSummary);

/// The guard of a room's full lane: its pace, kept across the visit's episodes; the episode's window.
#[derive(Clone, Debug)]
pub(super) struct Guard {
    /// Frames between two batches: 1, 2 or [`MOST_PACE`].
    pub(super) pace: u32,
    /// Episode frames since the last batch (counted at each frame's sample).
    since: u32,
    /// At a batch a frame: a probe is due (taken at the next frame with a batch to hold back).
    probe_due: bool,
    /// A first batch is due, of the phase it began (`true` a closing's, `false` an episode's):
    /// never held back in that phase. A closing given up before its first batch leaves none for the
    /// episode that goes on.
    first_due: Option<bool>,
    /// The lane epoch the episode's samples are of (none: no sample since the last summary).
    epoch: Option<u32>,
    window: Vec<(f32, bool)>,
    over: u32,
    under: u32,
    sum: GuardSummary,
}

impl Default for Guard {
    fn default() -> Guard {
        Guard { pace: 1, since: u32::MAX, probe_due: false, first_due: None, epoch: None, window: Vec::with_capacity(WINDOW_FRAMES), over: 0, under: 0, sum: GuardSummary::default() }
    }
}

impl Guard {
    /// An episode (`closing` false) or a closing begins: its first batch is due, and never held
    /// back while that phase lasts. The lights within an episode (each turn of the Pip-Boy light)
    /// are not: the latest goes at the next frame the pace allows.
    pub(super) fn begin(&mut self, closing: bool) {
        self.first_due = Some(closing);
    }

    /// Whether this frame's batch is held back, asked only where the lane has a batch to dispatch
    /// (a frame with nothing to do is an ordinary frame without one, and neither takes a probe nor
    /// counts as held back): never a first batch due in this phase ([`Guard::begin`]), never in a closing
    /// (`closing`) once [`CLOSING_SPACING`] frames have passed since the last batch; paced, while
    /// fewer than `pace` frames have; at a batch a frame, a probe that is due.
    pub(super) fn skip(&mut self, closing: bool) -> bool {
        if self.first_due == Some(closing) {
            return false;
        }
        let since = self.since.saturating_add(1);
        if closing && since >= CLOSING_SPACING {
            return false;
        }
        let held = if self.pace > 1 { since < self.pace } else { self.probe_due };
        if held {
            self.probe_due = false;
            self.sum.held += 1;
        }
        held
    }

    /// An episode frame after it was rendered, of the lane epoch it dispatched in (`epoch`): `d`
    /// its time since the frame before (none: no frame before), and whether the lane dispatched a
    /// batch in it. What the window asks; and the summary of an earlier epoch's samples, frozen
    /// where this one is of another.
    pub(super) fn sample(&mut self, epoch: u32, d: Option<f32>, dispatched: bool) -> (Act, Option<Frozen>) {
        let frozen = if self.epoch.is_some_and(|e| e != epoch) { self.end() } else { None };
        self.epoch = Some(epoch);
        (self.step(d, dispatched), frozen)
    }

    fn step(&mut self, d: Option<f32>, dispatched: bool) -> Act {
        self.sum.frames += 1;
        self.since = if dispatched { 0 } else { self.since.saturating_add(1) };
        if dispatched {
            self.first_due = None;
        }
        if self.pace == 1 && self.sum.frames.is_multiple_of(PROBE_EVERY) {
            self.probe_due = true;
        }
        if let Some(d) = d.filter(|d| d.is_finite() && *d >= 0.0) {
            self.window.push((d, dispatched));
        }
        if self.window.len() < WINDOW_FRAMES {
            return Act::Keep;
        }
        let cost = window_cost(&self.window);
        self.window.clear();
        self.sum.windows += 1;
        let Some(c) = cost else { return Act::Keep };
        self.sum.conclusive += 1;
        self.sum.last = Some(c);
        if c.cost() > BUDGET_MS {
            (self.over, self.under) = (self.over + 1, 0);
        } else if c.cost() < UNDER_MS {
            (self.over, self.under) = (0, self.under + 1);
        } else {
            (self.over, self.under) = (0, 0);
        }
        if self.pace >= MOST_PACE && self.over >= REFUSE_WINDOWS {
            return Act::Refuse(c);
        }
        if self.pace < MOST_PACE && self.over >= UP_WINDOWS {
            self.sum.ups += 1;
            return self.set(self.pace * 2, c);
        }
        if self.pace > 1 && self.under >= DOWN_WINDOWS {
            self.sum.downs += 1;
            return self.set(self.pace / 2, c);
        }
        Act::Keep
    }

    fn set(&mut self, to: u32, cost: WindowCost) -> Act {
        let from = std::mem::replace(&mut self.pace, to.clamp(1, MOST_PACE));
        (self.over, self.under, self.probe_due) = (0, 0, false);
        Act::Pace { from, to: self.pace, cost }
    }

    /// Frames of an episode counted since its last summary.
    #[cfg(test)]
    pub(super) fn counted(&self) -> bool {
        self.epoch.is_some()
    }

    /// The episode over: its summary frozen with its epoch (none without a sample since the last);
    /// a window not full and the runs of windows forgotten, the pace kept for the visit's next
    /// episode, a first batch due kept.
    pub(super) fn end(&mut self) -> Option<Frozen> {
        let epoch = self.epoch.take()?;
        let s = GuardSummary { pace: self.pace, ..self.sum };
        (self.sum, self.over, self.under, self.since, self.probe_due) = (GuardSummary::default(), 0, 0, u32::MAX, false);
        self.window.clear();
        Some((epoch, s))
    }
}

/// A frame's batch as offered to the guard.
#[derive(Debug, PartialEq)]
pub(super) enum Offer<R, E> {
    /// Nothing to dispatch: an ordinary frame without a batch.
    Nothing,
    /// The upload's bytes not admitted: no batch this frame, and none held back.
    Refused(E),
    /// Held back by the guard (the admitted bytes let go).
    Held,
    /// Dispatched, with the upload's admitted bytes.
    Go(R),
}

/// The full lane's batch of a frame: where there is one to dispatch (`ready`), its order upload's
/// bytes admitted first (`admit`), and only then the guard asked ([`Guard::skip`]): a frame whose
/// batch could not go anyway neither takes a probe nor counts as held back.
pub(super) fn offer<R, E>(guard: &mut Guard, ready: bool, closing: bool, admit: impl FnOnce() -> Result<R, E>) -> Offer<R, E> {
    if !ready {
        return Offer::Nothing;
    }
    let admitted = match admit() {
        Ok(r) => r,
        Err(e) => return Offer::Refused(e),
    };
    if guard.skip(closing) { Offer::Held } else { Offer::Go(admitted) }
}
