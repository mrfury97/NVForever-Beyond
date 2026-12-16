//! Which batches of which round a frame records (docs/design/rtgi-live.md "Rounds") [design], from
//! plain values: a round takes one light and all the room's points once, in an order frozen at its
//! start; a light accepted meanwhile waits for the next round, which takes the latest one. The
//! entry's light is the first round, done before the room is shown.

use nvf_rtgi::V3;
use std::ops::Range;

/// Batches a frame records at the most, whatever the budget says (the prototype's `MOST_BATCHES`).
pub(super) const MOST_BATCHES: u32 = 8;
/// [design] GPU milliseconds a real frame gives a round's batches. A room settled gives none.
pub(super) const BUDGET_MS: f32 = 1.0;
/// [hypothesis: the prototype's cave, about 1.27 ms for a batch of 512 points of 512 rays on the
/// RTX 5070 Ti, rt REPORT.md] Nanoseconds of the GPU a ray, before shadow rays; each lamp a hit may
/// reach adds an eighth. Taken until the device's timestamps say better.
const NS_A_RAY: f32 = 4.0;

/// The rounds of a room, by the light's revision: 0 is the entry's.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Rounds {
    batches: u32,
    /// The round on, or the last; 0 the entry's.
    pub(super) number: u64,
    /// The next batch of the round on.
    next: Option<u32>,
    /// The light of the round on, or of the last.
    pub(super) revision: u64,
}

/// A frame's part of a round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Turn {
    /// It begins the round: its order is set now.
    pub(super) first: bool,
    pub(super) batches: Range<u32>,
    /// It ends the round.
    pub(super) last: bool,
}

impl Rounds {
    /// Of a room whose points take `batches` batches, its entry's light done.
    pub(super) fn new(batches: u32) -> Rounds {
        Rounds { batches, ..Rounds::default() }
    }

    /// No round is on: another light may be written and the batches may change.
    pub(super) fn between(&self) -> bool {
        self.next.is_none()
    }

    /// Of another batch size (between rounds only).
    pub(super) fn set_batches(&mut self, batches: u32) {
        debug_assert!(self.between());
        self.batches = batches;
    }

    /// At most `budget` batches (one at the least), all of one round, which takes the `latest`
    /// light where it begins; none while the last round had the latest light.
    pub(super) fn turn(&mut self, latest: u64, budget: u32) -> Option<Turn> {
        if self.next.is_none() && self.revision == latest {
            return None;
        }
        let first = self.next.is_none();
        if first {
            self.number += 1;
            self.revision = latest;
        }
        let from = self.next.unwrap_or(0);
        let to = from.saturating_add(budget.max(1)).min(self.batches.max(1));
        self.next = (to < self.batches).then_some(to);
        Some(Turn { first, batches: from..to, last: self.next.is_none() })
    }
}

/// The points, the nearest to `eye` first; equals in their own order.
pub(super) fn nearest(points: &[V3], eye: V3) -> Vec<u32> {
    let mut keys: Vec<(u32, u32)> = points.iter().enumerate().map(|(i, p)| ((*p - eye).dot(*p - eye).to_bits(), i as u32)).collect();
    keys.sort_unstable();
    keys.into_iter().map(|k| k.1).collect()
}

/// The GPU milliseconds of a batch of `points` points of `rays` rays where a hit may reach `lamps`
/// lamps at the most, before the device says (an estimate).
pub(super) fn estimate_ms(points: u32, rays: u32, lamps: u32) -> f32 {
    points as f32 * rays as f32 * NS_A_RAY * (1.0 + lamps as f32 / 8.0) * 1e-6
}

/// Batches of a frame within `budget` GPU milliseconds, a batch taking `batch_ms`: one at the
/// least, [`MOST_BATCHES`] at the most; one of a time that is no number or not above 0.
pub(super) fn batches_within(budget: f32, batch_ms: f32) -> u32 {
    if !(batch_ms.is_finite() && batch_ms > 0.0) {
        return 1;
    }
    let n = (budget / batch_ms).floor();
    if n.is_finite() { (n as u32).clamp(1, MOST_BATCHES) } else { 1 }
}

/// A frame's batches: by the time measured for the workload; while a device with timestamps has not
/// measured it yet, one (a workload that changed starts small); without them, by the estimate.
pub(super) fn per_frame(measured: Option<f32>, timed: bool, estimate: f32) -> u32 {
    match measured {
        Some(ms) => batches_within(BUDGET_MS, ms),
        None if timed => 1,
        None => batches_within(BUDGET_MS, estimate),
    }
}

/// The fewest points a batch is asked for.
pub(super) const LEAST_POINTS: u32 = 32;

/// Where one batch of `points` points takes `batch_ms`, longer than half as much again as the budget:
/// half as many (not below [`LEAST_POINTS`]), so that a slow device's frames stay within it and no
/// dispatch runs long.
pub(super) fn smaller(points: u32, batch_ms: f32) -> Option<u32> {
    smaller_at(points, batch_ms, 1.5)
}

/// [`smaller`] at another threshold, in parts of the budget.
pub(super) fn smaller_at(points: u32, batch_ms: f32, at: f32) -> Option<u32> {
    (batch_ms > at * BUDGET_MS && points > LEAST_POINTS).then(|| (points / 2).max(LEAST_POINTS))
}

impl Rounds {
    /// The round on given up unfinished (the transient lane refused in it): none is on, and the
    /// light it had counts as done (the caller says what is due after).
    pub(super) fn abandon(&mut self) {
        self.next = None;
    }
}

/// The transient lane (8L's small variant, `NVF_PLAY_DEBUG_RTGI_LIVE_TRANSIENT=1`) [design]: the
/// Pip-Boy light's bounce in whole rounds, a batch a real frame, only in a room of at most this
/// many batches (at its making and after any change of points a batch).
pub(super) const LANE_BATCHES: u32 = 4;

/// Whether a room of `points` points in `batches` batches of up to `per` takes the lane; the
/// refusal's reason if not.
pub(super) fn lane_admits(points: u32, batches: u32, per: u32) -> Result<(), String> {
    if batches <= LANE_BATCHES {
        Ok(())
    } else {
        Err(format!("{points} points in {batches} batches of up to {per}, more than {LANE_BATCHES}"))
    }
}

/// [design, 8L §4] The estimate a lane room's first batch is sized to: headroom under the budget
/// for a frame that is measured only after it ran.
pub(super) const FIRST_MS: f32 = 0.8;

/// The lane's first batch size, asked `per` a batch: the largest whose estimate (`rays` rays,
/// `lamps` lamps a hit may reach, the Pip-Boy light's counted) is within [`FIRST_MS`], at least
/// [`LEAST_POINTS`], never more than `per`. Where the room then takes more than [`LANE_BATCHES`],
/// the lane is refused ([`lane_admits`]).
pub(super) fn lane_first_points(per: u32, rays: u32, lamps: u32) -> u32 {
    let one = estimate_ms(1, rays, lamps);
    let fit = if one > 0.0 && one.is_finite() { (FIRST_MS / one).floor().min(u32::MAX as f32) as u32 } else { per };
    fit.max(LEAST_POINTS).min(per)
}

/// Whether a room of `points` points takes the lane, its batches counted at its standard size
/// (8a2's, as its points were made: up to 512 a batch), whatever size the lane's batches have.
pub(super) fn lane_admits_at(points: u32, standard: u32) -> Result<(), String> {
    lane_admits(points, points.div_ceil(standard.max(1)), standard)
}

/// The lane's next batch size from a measure of the workload's batch (`count` points took `ms`):
/// as many as [`FIRST_MS`] holds at that rate, at least [`LEAST_POINTS`], never more than the
/// room's `standard` size. A measure alone grows it; the estimate never does. None of a measure
/// that is no time.
pub(super) fn lane_next_points(standard: u32, count: u32, ms: f32) -> Option<u32> {
    if !(ms.is_finite() && ms > 0.0) || count == 0 {
        return None;
    }
    let fit = (FIRST_MS / (ms / count as f32)).floor();
    let fit = if fit.is_finite() { fit.min(u32::MAX as f32) as u32 } else { standard };
    Some(fit.max(LEAST_POINTS).min(standard.max(LEAST_POINTS)))
}

/// [design, the 8L cost fix plan C] The GPU milliseconds a full-lane batch is sized to at the speed
/// the entry measured: half the budget, a margin for a batch run inside a frame beside its work.
pub(super) const SHARE_MS: f32 = 0.5;

/// The full lane's batch size from the entry's measured speed, `ns` GPU nanoseconds a primary ray
/// in a light whose hits reach `lamps_then` lamps at the most, for `rays` rays and `lamps` lamps
/// now (each lamp an eighth more, as [`estimate_ms`] counts them): the points within [`SHARE_MS`],
/// at least [`LEAST_POINTS`], at most `cap` (the dispatch's hard limit, which wins); none of a
/// speed that is no time.
pub(super) fn measured_points(ns: f64, lamps_then: u32, rays: u32, lamps: u32, cap: u32) -> Option<u32> {
    let lamp = |l: u32| 1.0 + f64::from(l) / 8.0;
    let one = ns * f64::from(rays) * lamp(lamps) / lamp(lamps_then) * 1e-6;
    if !(one.is_finite() && one > 0.0) {
        return None;
    }
    let fit = (f64::from(SHARE_MS) / one).floor().min(f64::from(u32::MAX)) as u32;
    Some(fit.max(LEAST_POINTS).min(cap).max(1))
}

/// [design] Milliseconds under which a batch of [`LEAST_POINTS`] points or more is no measure of
/// it: a pass's beginning timestamp is written once all earlier work on the queue is done, and a
/// batch that ran alongside the frame before's last work (its own frame's first pass) shows only
/// the part of it after that work, down to a microsecond [observed: rtgi-live-torch at 154ac43b5,
/// 0.001 ms for batches of 223 and 295 points beside 0.185 ms for 512].
pub(super) const FLOOR_MS: f32 = 0.01;

/// Whether a batch of `count` points measured `ms` is a measure of it: above 0, and not under
/// [`FLOOR_MS`] for [`LEAST_POINTS`] points or more. One that is not counts as a frame without a
/// timestamp and moves no batch size.
pub(super) fn plausible(count: u32, ms: f32) -> bool {
    ms.is_finite() && ms > 0.0 && (count < LEAST_POINTS || ms >= FLOOR_MS)
}

/// What a batch's measured milliseconds (raw, never averaged) ask of the lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sample {
    /// Within the budget.
    Fine,
    /// Over it: this many points a batch before the next round.
    Fewer(u32),
    /// Over it at [`LEAST_POINTS`]: the lane refused for the visit.
    Refuse,
}

/// The lane's rule for a batch of `per` points a batch that took `ms`: over [`BUDGET_MS`] it halves
/// the points (not below [`LEAST_POINTS`]); over it at the least it refuses.
pub(super) fn lane_sample(per: u32, ms: f32) -> Sample {
    match smaller_at(per, ms, 1.0) {
        Some(p) => Sample::Fewer(p),
        None if ms > BUDGET_MS => Sample::Refuse,
        None => Sample::Fine,
    }
}

/// 8a2's batch request, kept while the full lane has its own (8L): the request as asked (before the
/// dispatch caps, which the Pip-Boy light's lamp may lower), asked again once the lane is idle or
/// refused; a request asked again and refused (its bytes not admitted) stays kept, tried again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct StaticRequest {
    saved: Option<u32>,
    refused: bool,
}

impl StaticRequest {
    /// The lane takes the room over while 8a2 asks `asked`: kept (a request kept already stays);
    /// the request kept.
    pub(super) fn keep(&mut self, asked: u32) -> u32 {
        *self.saved.get_or_insert(asked)
    }

    pub(super) fn kept(&self) -> Option<u32> {
        self.saved
    }

    /// The request to ask again, the room asking `asked` now; none where nothing is kept, or where
    /// it is asked already (then it is let go).
    pub(super) fn due(&mut self, asked: u32) -> Option<u32> {
        match self.saved {
            Some(back) if back == asked => {
                *self = StaticRequest::default();
                None
            }
            s => s,
        }
    }

    /// Asked again: done lets it go; refused keeps it for another try. Whether the refusal is to be
    /// said (the first of a run).
    pub(super) fn answered(&mut self, done: bool) -> bool {
        if done {
            *self = StaticRequest::default();
            false
        } else {
            !std::mem::replace(&mut self.refused, true)
        }
    }
}

/// A room's batch requests as 8a2's request goes through them: the request as asked (before the
/// dispatch caps), and another asked (its bytes admitted first; the points a batch and the batches
/// it gives, or why not).
pub(super) trait Batches {
    fn asked(&self) -> u32;
    fn ask(&mut self, points: u32) -> Result<(u32, u32), String>;
}

/// The full lane's takeover: `first` asked for its batches where the room's request is another
/// (the request, not the size the caps leave now: a cap the Pip-Boy light's lamp lowered to `first`
/// would rise again with a later light and grow the batches in the episode); 8a2's request kept as
/// it was asked. None where the request is `first` already.
pub(super) fn take_over_request(req: &mut StaticRequest, b: &mut impl Batches, first: u32) -> Option<Result<(u32, u32), String>> {
    let asked = b.asked();
    if first == asked {
        return None;
    }
    let done = b.ask(first);
    if done.is_ok() {
        req.keep(asked);
    }
    Some(done)
}

/// A give-back's answer: the size asked, how it went (points a batch and batches, or why not), and
/// whether a refusal is to be said.
pub(super) type GivenBack = (u32, Result<(u32, u32), String>, bool);

/// 8a2's request asked again where one is kept and the room asks another: what was asked, how it
/// went, and whether a refusal is to be said; a refusal keeps it for the next try.
pub(super) fn give_back_request(req: &mut StaticRequest, b: &mut impl Batches) -> Option<GivenBack> {
    let back = req.due(b.asked())?;
    let done = b.ask(back);
    let say = req.answered(done.is_ok());
    Some((back, done, say))
}

/// What a batch's measure is enforced as: the small variant's rule as it is; for the full lane
/// (`full`) nothing, its batch timestamps diagnostics alone (its gate line and verdict judge them,
/// its guard on whole frames paces and refuses it: [`super::guard`]).
pub(super) fn enforced(full: bool, sample: Sample) -> Sample {
    if full { Sample::Fine } else { sample }
}

/// An overrun measured and not yet acted on: what it asks, the batch's points, its milliseconds and
/// its frame.
pub(super) type Over = (Sample, u32, f32, u32);

/// Overruns latched until acted on, whatever resolves with or after them: a refusal over anything,
/// the fewest points over more; a sample within the budget changes nothing.
pub(super) fn latch(was: Option<Over>, now: Over) -> Option<Over> {
    let rank = |s: Sample| match s {
        Sample::Refuse => 0,
        Sample::Fewer(p) => 1 + p,
        Sample::Fine => u32::MAX,
    };
    if now.0 != Sample::Fine && was.is_none_or(|o| rank(now.0) < rank(o.0)) {
        Some(now)
    } else {
        was
    }
}

/// The lane's books of a visit's active frames (each a frame that recorded a batch), for its gate
/// line: every frame counts, the first and those before any change of points.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Gate {
    /// Each frame's id and GPU milliseconds as measured.
    pub(super) spans: Vec<(u32, f32)>,
    /// Frames without a timestamp: no slot free, a map failed, or not read back by the verdict.
    pub(super) missing: Vec<u32>,
}

impl Gate {
    pub(super) fn record(&mut self, frame: u32, ms: Option<f32>) {
        match ms {
            Some(ms) => self.spans.push((frame, ms)),
            None => self.missing.push(frame),
        }
    }

    pub(super) fn active(&self) -> usize {
        self.spans.len() + self.missing.len()
    }

    /// The frames over the budget.
    pub(super) fn over(&self) -> Vec<(u32, f32)> {
        self.spans.iter().copied().filter(|s| s.1 > BUDGET_MS).collect()
    }

    /// No frame without a timestamp, none over the budget, and at least one measured.
    pub(super) fn passed(&self) -> bool {
        self.missing.is_empty() && self.over().is_empty() && !self.spans.is_empty()
    }

    /// The gate line's words, after `PASS: ` or `FAIL: `.
    pub(super) fn text(&self) -> String {
        let mut ms: Vec<f64> = self.spans.iter().map(|s| f64::from(s.1)).collect();
        ms.sort_by(f64::total_cmp);
        let (p95, most) = (super::check::percentile(&ms, 0.95), super::check::percentile(&ms, 1.0));
        let over = self.over();
        let mut s = format!(
            "{}: {} active frames, GPU max {most:.3} ms, p95 {p95:.3} ms, {} without a timestamp, {} over {BUDGET_MS:.1} ms",
            if self.passed() { "PASS" } else { "FAIL" },
            self.active(),
            self.missing.len(),
            over.len()
        );
        if !over.is_empty() {
            let named: Vec<String> = over.iter().map(|(f, ms)| format!("frame {f} ({ms:.3} ms)")).collect();
            s += &format!(": {}", named.join(", "));
        }
        if !self.missing.is_empty() {
            let named: Vec<String> = self.missing.iter().map(|f| format!("frame {f}")).collect();
            s += &format!("; without a timestamp: {}", named.join(", "));
        }
        s
    }
}

/// [design, 8L §2 and its S2b revision] The full lane's default near ring, in batches
/// (`NVF_PLAY_DEBUG_RTGI_LIVE_RING` sets another).
pub(super) const RING_BATCHES: u32 = 4;
/// [design, 8L §2] The ring's key quantises the distance to the light's axis to this many units.
const RING_STEP: f32 = 16.0;
/// [design, 8L §2: the falloff `1 - d²/r²` is 25 % there] The part of its range the light's axis
/// is held to be long.
const AXIS: f32 = 0.87;

/// Where the Pip-Boy light was when its light was accepted: the near ring's centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TorchPose {
    pub(super) at: V3,
    /// A spot's facing (a unit vector); none of a point light.
    pub(super) facing: Option<V3>,
    pub(super) range: f32,
}

/// The points by nearness to the light: the distance to its axis (`[at, at + 0.87 range facing]`)
/// in steps of [`RING_STEP`], then the distance to the eye, then the id; the first `k` of them
/// (all of them where `k` is not less than their number), nearest first.
pub(super) fn torch_nearest(points: &[V3], pose: &TorchPose, eye: V3, k: usize) -> Vec<u32> {
    let length = AXIS * pose.range.max(0.0);
    let key = |i: usize, p: V3| {
        let rel = p - pose.at;
        let t = pose.facing.map_or(0.0, |f| rel.dot(f).clamp(0.0, length));
        let foot = pose.at + pose.facing.map_or(V3::ZERO, |f| f * t);
        let axis = ((p - foot).length() / RING_STEP).floor();
        let axis = if axis.is_finite() { axis.clamp(0.0, u32::MAX as f32) as u32 } else { u32::MAX };
        let eye = (p - eye).dot(p - eye);
        let eye = if eye.is_finite() { eye.to_bits() } else { u32::MAX };
        ((u64::from(axis) << 32) | u64::from(eye), i as u32)
    };
    let mut keys: Vec<(u64, u32)> = points.iter().enumerate().map(|(i, p)| key(i, *p)).collect();
    let k = k.min(keys.len());
    if k < keys.len() && k > 0 {
        keys.select_nth_unstable(k - 1);
    }
    keys.truncate(k);
    keys.sort_unstable();
    keys.into_iter().map(|k| k.1).collect()
}

/// Where the full lane is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LanePhase {
    /// No light with the Pip-Boy light since the last closing: 8a2's rounds as they are.
    #[default]
    Idle,
    /// Lights with the Pip-Boy light: the near ring and the far sweep.
    Episode,
    /// A light without it after them: every point the episode touched solved again in it.
    Closing,
}

/// A sweep's books, from the light that began it to the frame that left no point stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SweepBooks {
    /// The light that began it.
    pub(super) light: u64,
    pub(super) frames: u32,
    /// The passes of the cursor when it began.
    pub(super) passes: u32,
    /// Lights accepted while it was on, of which turns accepted while far points were left.
    pub(super) lights: u32,
    pub(super) turned: u32,
    /// Far points committed after the first such turn.
    pub(super) served: u32,
}

/// What a light accepted did to the lane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LaneAccepted {
    /// It began an episode (the first light with the Pip-Boy light since a closing).
    pub(super) began: bool,
    /// It came during an unfinished sweep: the far points still stale for the light before it,
    /// the cursor and the passes, all as they were before it was applied.
    pub(super) during: Option<(usize, usize, u32)>,
    /// It began a closing attempt: the points to solve again, and whether that is the whole room.
    pub(super) closing: Option<(usize, bool)>,
    /// The closing attempt is the first since the episode (the lane went into its closing with
    /// it), not a static light's again during one.
    pub(super) entered_closing: bool,
    /// A sweep left unfinished by the closing.
    pub(super) unfinished: Option<SweepBooks>,
    /// A closing with nothing to solve: the lane idle again at once.
    pub(super) nothing: bool,
}

/// A light to accept.
#[derive(Clone, Debug, Default)]
pub(super) struct LaneLight {
    pub(super) revision: u64,
    pub(super) torch: bool,
    /// A turn of the Pip-Boy light.
    pub(super) turned: bool,
    /// The room's own light changed in it (or a round of 8a2 was given up for it).
    pub(super) room_changed: bool,
    /// Its near ring, nearest first (none without the Pip-Boy light).
    pub(super) ring: Vec<u32>,
}

/// A frame's batch as proposed: nothing of the lane changes until it is committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Proposal {
    /// The whole permutation the order table takes.
    pub(super) order: Vec<u32>,
    slot: Vec<u32>,
    /// The points the batch solves: the order's first `min(batch, points)`, filler included.
    pub(super) dispatched: Vec<u32>,
    /// Of them, picked from the ring, from the far set, and for the closing.
    pub(super) ring: u32,
    pub(super) far: u32,
    pub(super) closing: u32,
    ring_at: usize,
    cursor: usize,
    passes: u32,
    closing_at: usize,
}

/// What a commit finished.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Committed {
    /// The ring of the light became whole in it.
    pub(super) ring_done: bool,
    /// The sweep ended in it: no point stale for the latest light.
    pub(super) sweep_done: Option<SweepBooks>,
    /// The closing ended in it.
    pub(super) closing_done: bool,
}

/// The full lane's books (8L, `NVF_PLAY_DEBUG_RTGI_LIVE_TRANSIENT=full`) [design], plain values: a
/// batch a real frame, the order table a full permutation each frame. While lights with the
/// Pip-Boy light come, the near ring of the latest (restarted with each) takes three parts of a
/// batch and a far sweep the fourth; the sweep's cursor never goes back: it is carried across every
/// light of the episode, and spends its share only on points outside the whole current ring that are
/// stale for the latest light, a lap a frame at the most. A light without it then begins a closing:
/// every point the episode touched (the whole room where the room's light changed or a round of
/// 8a2 was given up) solved again in it, in each closing attempt again.
#[derive(Clone, Debug, Default)]
pub(super) struct Lane {
    order: Vec<u32>,
    slot: Vec<u32>,
    /// The light each point was last solved in by the lane.
    rev: Vec<u64>,
    pub(super) latest: u64,
    pub(super) torch: bool,
    in_ring: Vec<bool>,
    pub(super) ring: Vec<u32>,
    ring_at: usize,
    pub(super) ring_left: usize,
    pub(super) far_left: usize,
    /// The sweep's order, frozen at the episode's beginning.
    sweep: Vec<u32>,
    pub(super) cursor: usize,
    pub(super) passes: u32,
    /// Every point solved in a light with the Pip-Boy light since the episode began.
    episode: Vec<bool>,
    /// Every point solved since the last seed (the episode's beginning, each closing attempt's).
    pub(super) since_seed: Vec<bool>,
    pub(super) phase: LanePhase,
    /// The closing attempt's points, in the sweep's order, and how far it is.
    closing: Vec<u32>,
    closing_at: usize,
    pub(super) must: Vec<bool>,
    /// The room's light changed in the episode, or a round of 8a2 was given up for it: the closing
    /// solves the whole room.
    pub(super) whole: bool,
    pub(super) sweep_books: Option<SweepBooks>,
    turned_seen: bool,
}

impl Lane {
    /// Of a room of `n` points.
    pub(super) fn new(n: u32) -> Lane {
        let n = n as usize;
        Lane {
            order: (0..n as u32).collect(),
            slot: (0..n as u32).collect(),
            rev: vec![0; n],
            in_ring: vec![false; n],
            sweep: (0..n as u32).collect(),
            episode: vec![false; n],
            since_seed: vec![false; n],
            must: vec![false; n],
            ..Lane::default()
        }
    }

    pub(super) fn points(&self) -> usize {
        self.order.len()
    }

    /// A light accepted (at a frame's beginning: every batch before it submitted). `sweep` gives
    /// the sweep's order where it begins an episode.
    pub(super) fn accept(&mut self, light: LaneLight, sweep: impl FnOnce() -> Vec<u32>) -> LaneAccepted {
        let mut out = LaneAccepted::default();
        let n = self.points();
        for i in std::mem::take(&mut self.ring) {
            self.in_ring[i as usize] = false;
        }
        (self.ring_at, self.ring_left) = (0, 0);
        if !light.torch {
            if self.phase == LanePhase::Idle {
                return out;
            }
            self.whole |= light.room_changed;
            (self.latest, self.torch, self.far_left) = (light.revision, false, 0);
            out.unfinished = self.sweep_books.take();
            self.turned_seen = false;
            let whole = self.whole;
            self.closing = self.sweep.iter().copied().filter(|i| whole || self.episode[*i as usize]).collect();
            self.must.fill(false);
            for i in &self.closing {
                self.must[*i as usize] = true;
            }
            self.since_seed.fill(false);
            self.closing_at = 0;
            if self.closing.is_empty() {
                self.phase = LanePhase::Idle;
                out.nothing = true;
            } else {
                out.entered_closing = self.phase != LanePhase::Closing;
                self.phase = LanePhase::Closing;
                out.closing = Some((self.closing.len(), whole));
            }
            return out;
        }
        match self.phase {
            LanePhase::Idle => {
                let order = sweep();
                // A sweep order that is no permutation of the points: theirs, as they are.
                self.sweep = if order.len() == n { order } else { (0..n as u32).collect() };
                (self.cursor, self.passes, self.phase, out.began) = (0, 0, LanePhase::Episode, true);
                // The union and the repair of a closing not yet settled are kept.
                self.since_seed.fill(false);
                self.whole |= light.room_changed;
            }
            LanePhase::Closing => {
                // The closing given up: the episode goes on, all it touched kept.
                self.phase = LanePhase::Episode;
                (self.closing, self.closing_at) = (Vec::new(), 0);
                self.whole |= light.room_changed;
            }
            LanePhase::Episode => {
                self.whole |= light.room_changed;
                if self.sweep_books.is_some() {
                    out.during = Some((self.far_left, self.cursor, self.passes));
                }
            }
        }
        self.latest = light.revision;
        self.torch = true;
        // A light newer than any before: every point is stale for it.
        self.ring = light.ring.into_iter().filter(|i| (*i as usize) < n).collect();
        for i in &self.ring {
            self.in_ring[*i as usize] = true;
        }
        self.ring_left = self.in_ring.iter().filter(|r| **r).count();
        self.far_left = n - self.ring_left;
        match self.sweep_books.as_mut() {
            None => self.sweep_books = Some(SweepBooks { light: light.revision, passes: self.passes, ..SweepBooks::default() }),
            Some(b) => {
                b.lights += 1;
                if light.turned && out.during.is_some_and(|d| d.0 > 0) {
                    b.turned += 1;
                    self.turned_seen = true;
                }
            }
        }
        out
    }

    /// Whether the lane has a batch to propose ([`Lane::propose`] gives one exactly then).
    pub(super) fn has_work(&self) -> bool {
        self.points() > 0
            && match self.phase {
                LanePhase::Idle => false,
                LanePhase::Episode => self.ring_left > 0 || self.far_left > 0,
                LanePhase::Closing => self.closing_at < self.closing.len(),
            }
    }

    /// The next frame's batch of `per` points at the most, worked out on copies; none where the
    /// lane has nothing to do.
    pub(super) fn propose(&self, per: u32) -> Option<Proposal> {
        let n = self.points();
        let c = (per as usize).min(n);
        if c == 0 {
            return None;
        }
        let mut picked: Vec<u32> = Vec::with_capacity(c);
        let (mut ring_at, mut cursor, mut passes, mut closing_at) = (self.ring_at, self.cursor, self.passes, self.closing_at);
        let (mut ring, mut far, mut closing) = (0, 0, 0);
        match self.phase {
            LanePhase::Idle => return None,
            LanePhase::Closing => {
                let to = (closing_at + c).min(self.closing.len());
                picked.extend_from_slice(&self.closing[closing_at..to]);
                closing = (to - closing_at) as u32;
                closing_at = to;
            }
            LanePhase::Episode => {
                if self.ring_left == 0 && self.far_left == 0 {
                    return None;
                }
                let quota = if self.far_left > 0 { c.div_ceil(4) } else { 0 };
                let stale = |i: u32| self.rev[i as usize] != self.latest;
                let take_ring = |want: usize, picked: &mut Vec<u32>, ring_at: &mut usize| {
                    let mut got = 0;
                    while got < want && *ring_at < self.ring.len() {
                        let i = self.ring[*ring_at];
                        *ring_at += 1;
                        if stale(i) {
                            picked.push(i);
                            got += 1;
                        }
                    }
                    got
                };
                ring = take_ring(self.ring_left.min(c - quota), &mut picked, &mut ring_at);
                // The far share, and what the ring leaves of its own; a lap at the most.
                let want = (c - ring).min(self.far_left);
                let mut steps = 0;
                while far < want && steps < n {
                    let i = self.sweep[cursor];
                    (cursor, steps) = (cursor + 1, steps + 1);
                    if cursor == n {
                        (cursor, passes) = (0, passes + 1);
                    }
                    if !self.in_ring[i as usize] && stale(i) {
                        picked.push(i);
                        far += 1;
                    }
                }
                // What the far set leaves goes back to the ring.
                ring += take_ring((c - ring - far).min(self.ring_left - ring), &mut picked, &mut ring_at);
            }
        }
        let (mut order, mut slot) = (self.order.clone(), self.slot.clone());
        for (j, &i) in picked.iter().enumerate() {
            let at = slot[i as usize] as usize;
            order.swap(j, at);
            slot[order[at] as usize] = at as u32;
            slot[i as usize] = j as u32;
        }
        let dispatched = order[..c].to_vec();
        Some(Proposal { order, slot, dispatched, ring: ring as u32, far: far as u32, closing, ring_at, cursor, passes, closing_at })
    }

    /// The batch proposed was uploaded and encoded: the books take it, filler too.
    pub(super) fn commit(&mut self, p: Proposal) -> Committed {
        let mut out = Committed::default();
        let ring_was = self.ring_left;
        for &i in &p.dispatched {
            let i = i as usize;
            if self.phase == LanePhase::Episode && self.rev[i] != self.latest {
                if self.in_ring[i] {
                    self.ring_left -= 1;
                } else {
                    self.far_left -= 1;
                }
            }
            self.rev[i] = self.latest;
            self.since_seed[i] = true;
            self.episode[i] |= self.torch;
        }
        (self.order, self.slot) = (p.order, p.slot);
        (self.ring_at, self.cursor, self.passes, self.closing_at) = (p.ring_at, p.cursor, p.passes, p.closing_at);
        if let Some(b) = self.sweep_books.as_mut() {
            b.frames += 1;
            if self.turned_seen {
                b.served += p.far;
            }
        }
        match self.phase {
            LanePhase::Episode => {
                out.ring_done = ring_was > 0 && self.ring_left == 0;
                if self.ring_left == 0 && self.far_left == 0 {
                    out.sweep_done = self.sweep_books.take();
                    self.turned_seen = false;
                }
            }
            LanePhase::Closing if self.closing_at >= self.closing.len() => {
                // Idle; the union and the repair kept until the closing's check settles it.
                out.closing_done = true;
                self.phase = LanePhase::Idle;
            }
            _ => {}
        }
        out
    }

    /// A closing's check passed (or none was asked for), or a whole round of 8a2 repairs the room:
    /// the episode's union and its repair forgotten.
    pub(super) fn settle(&mut self) {
        self.episode.fill(false);
        self.whole = false;
    }

    /// The ring's points as a mask (for its check).
    pub(super) fn ring_mask(&self) -> Vec<bool> {
        self.in_ring.clone()
    }
}
