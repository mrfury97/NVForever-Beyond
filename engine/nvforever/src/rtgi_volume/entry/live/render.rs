//! The render world's part of the live updates (docs/design/rtgi-live.md "In the render world"): the
//! rooms the entry kept, owned here; the points of the visit's room made beside its volume's texture
//! on a gated worker as soon as both are there, and taken on here; and one system at the beginning of
//! the render graph, before the cameras, that records a frame's batches of a round into the frame's
//! encoder. Each batch is a compute pass of its own, ended before any camera samples the texture;
//! wgpu puts the writes between the last frame's reads and this one's. A settled room records nothing
//! and sends nothing. Generated frames (DLSS Frame Generation) do not run the render graph: they
//! schedule no batches.

use super::super::device::{gate, Link};
use super::super::visit::{Phase, SOLVED};
use super::check::{row, unpadded, LaneBooks, LaneCheck, LaneVerdict, Verdict, SEED, TEXEL};
use super::guard::{offer, Act, Frozen, Guard, GuardSummary, Offer, WindowCost, MOST_PACE, REFUSE_WINDOWS};
use super::rounds::{enforced, estimate_ms, lane_admits_at, lane_first_points, lane_next_points, measured_points, lane_sample, latch, give_back_request, take_over_request, Batches, StaticRequest, nearest, per_frame, plausible, smaller, torch_nearest, Gate, Lane, LaneLight, LanePhase, Over, Rounds, Sample, BUDGET_MS, FLOOR_MS};
use super::stamps::StampRing;
use super::watch::{Change, Torch};
use super::{lines, torch_taken, Count, LiveCounts, LiveLight, Owned, RealFrame, Relit, RoomShown, Status};
use crate::rtgi_volume::gpu::{Held, RtgiGpu};
use crate::rtgi_volume::plan::Key;
use crate::rtgi_volume::{Charge, Did, Place, RtgiCounts, RtgiRequest};
use bevy::core_pipeline::schedule::camera_driver;
use bevy::diagnostic::FrameCount;
use bevy::prelude::*;
use bevy::render::render_resource::TextureId;
use bevy::render::renderer::{render_system, RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::{Extract, ExtractSchedule, Render, RenderSystems};
use nvf_rtgi::{SolvedVolume, V3};
use nvf_rtgi_live::{scoped, Budget, Config, Kernel, Live, Relight, Reservation, Target};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Instant;

/// The camera has moved this far since the points' order was made: the next round makes another (the
/// prototype's).
const MOVED: f32 = 64.0;
/// Of the device's timestamps, the share a new measure has in a batch's milliseconds.
const NEWER: f32 = 0.3;
/// Frames before a light that was refused (the budget, a device error) is tried again.
pub(super) const RETRY_FRAMES: u32 = 60;
/// Seconds of a window line: what the room did in them.
const WINDOW: f32 = 20.0;
/// 8L: seconds after the transient lane's closing round in which it counts the batches (a window
/// fixed at the closing, never started again by a batch).
const QUIET: f32 = 20.0;
/// 8L: frames the gate line waits for its last read backs at the most; any still out count as
/// frames without a timestamp.
pub(super) const DRAIN_FRAMES: u32 = 60;

/// A line said for each batch or each light of an episode: only with the lines aid
/// (`NVF_PLAY_DEBUG_RTGI_LIVE_LINES=1`, [`lines`]); what it stands for happens either way.
macro_rules! lane_line {
    ($($arg:tt)*) => {
        if lines() {
            info!($($arg)*);
        }
    };
}

/// The device's side (device.rs) puts the [`Link`] in the render world.
pub(super) fn add(app: &mut SubApp, checks: bool, pace: f32, transient: bool, full: Option<u32>) {
    app.insert_resource(Aids { checks, pace, transient, full }).init_resource::<LiveNow>().init_resource::<LiveGpu>().init_resource::<LaneFrame>();
    app.add_systems(ExtractSchedule, extract);
    app.add_systems(RenderGraph, run.in_set(RenderGraphSystems::Begin).before(camera_driver));
    app.add_systems(Render, guard_frame.in_set(RenderSystems::Render).after(render_system));
}

/// What the live updates did in this render frame, for the systems after the render system: a
/// batch of the transient lane encoded (either variant; 8a2's rounds are not the lane's), and the
/// full lane's episode frame.
#[derive(Resource, Default)]
pub(super) struct LaneFrame {
    pub(super) batch: bool,
    episode: Option<EpisodeFrame>,
}

/// Which path a frame's batch went by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Path {
    /// 8a2's rounds (a static light, the lane off or idle).
    Round,
    /// The small variant of the transient lane.
    Small,
    /// The full lane.
    Full,
}

impl LaneFrame {
    /// A batch went by `path`: the frame is a lane batch's where it is the lane's.
    pub(super) fn dispatched(&mut self, path: Path) {
        self.batch |= path != Path::Round;
    }
}

/// A frame of a full lane's episode: whose, the lane epoch it dispatched in (taken before the
/// dispatch: a closing moves the epoch on), whether the lane dispatched in it, and whether a
/// closing ended in it (the episode's guard frozen with that epoch).
#[derive(Clone, Copy, Debug)]
struct EpisodeFrame {
    place: Place,
    epoch: u32,
    dispatched: bool,
    closed: bool,
}

/// 8L: an episode's guard summary, frozen with its epoch, handed to that epoch's gate line (a
/// closing's drain, said with it); said at once where none waits for it.
fn attach(f: &mut Full, at: &str, (epoch, summary): Frozen) {
    match f.closes.iter_mut().filter_map(|c| c.drain.as_mut()).find(|d| d.epoch == epoch) {
        Some(d) => d.guard = Some(summary),
        None => info!("{at}: transient guard: {}", summary.text()),
    }
}

/// 8L, the full lane's guard, after the render system (the frame's graph submitted and presented):
/// the time since the last rendered frame, as a sample of the episode's guard tagged with whether
/// the lane dispatched in this frame and with the epoch it dispatched in ([`super::guard`]); a pace
/// change said, a refusal handed to the next frame's run (where the room's refusal path is); the
/// episode's summary frozen with its epoch at its closing, and said with that epoch's gate line.
fn guard_frame(mut gpu: ResMut<LiveGpu>, frame: Res<LaneFrame>, mut last: Local<Option<Instant>>) {
    let now = Instant::now();
    let d = last.replace(now).map(|t| now.duration_since(t).as_secs_f32() * 1e3);
    let Some(e) = frame.episode else { return };
    let Some(room) = gpu.room.as_mut().filter(|r| r.place == e.place) else { return };
    let at = room.at();
    if let Some(f) = room.lane.full.as_mut() {
        guard_on(f, &at, e, d);
    }
}

/// An episode frame's sample in the full lane's guard: a summary of an earlier epoch it froze, and
/// the episode's own where a closing ended in the frame, handed to their epoch's drain; a pace
/// change said; a refusal kept for the next frame's run.
fn guard_on(f: &mut Full, at: &str, e: EpisodeFrame, d: Option<f32>) {
    let (act, frozen) = f.guard.sample(e.epoch, d, e.dispatched);
    if let Some(z) = frozen {
        attach(f, at, z);
    }
    match act {
        Act::Keep => {}
        Act::Pace { from, to, cost } => info!("{at}: transient guard: a batch every {to} frames (was {from}): {}", cost.text()),
        Act::Refuse(cost) => f.refuse_due = Some(cost),
    }
    if e.closed {
        if let Some(z) = f.guard.end() {
            attach(f, at, z);
        }
    }
}

/// A travel (the room let go): the episode's guard frozen; of a close's epoch, handed to that
/// close's drain; else back, for the room's own drain or to be said at once.
fn freeze_on_travel(full: Option<&mut Full>, at: &str) -> Option<Frozen> {
    let f = full?;
    let z = f.guard.end()?;
    if f.closes.iter().any(|c| c.drain.as_ref().is_some_and(|d| d.epoch == z.0)) {
        attach(f, at, z);
        None
    } else {
        Some(z)
    }
}

/// The test aids: the check, and seconds between two batches (0: none).
#[derive(Resource)]
struct Aids {
    checks: bool,
    pace: f32,
    /// 8L's transient lane asked for (the small variant, or the full one).
    transient: bool,
    /// The full lane, its near ring in batches.
    full: Option<u32>,
}

/// Of the main world in this frame.
#[derive(Resource, Default)]
struct LiveNow {
    status: Status,
    latest: Option<Arc<Relit>>,
    eye: Option<V3>,
    frame: u32,
    /// The real frame's id as `Update` read it (8L's lines; the extracted count without its aids).
    real: u32,
    /// The entry's volume, for the check and the transient lane's restore alone.
    volume: Option<Arc<SolvedVolume>>,
    /// The Pip-Boy bounce switch: off, and its presses ([`super::torch_taken`]).
    bounce: (bool, u32),
}

fn extract(
    mut now: ResMut<LiveNow>,
    aids: Res<Aids>,
    light: Extract<Option<Res<LiveLight>>>,
    request: Extract<Option<Res<RtgiRequest>>>,
    camera: Extract<Query<&GlobalTransform, crate::fly::WorldCamera>>,
    frame: Extract<Option<Res<FrameCount>>>,
    real: Extract<Option<Res<RealFrame>>>,
) {
    let Some(light) = light.as_deref() else { return };
    let volume = request.as_deref().filter(|_| aids.checks || aids.transient).and_then(|r| r.solved.as_ref()).map(|s| s.volume.clone());
    let eye = camera.single().ok().map(|c| V3(c.translation().to_array()));
    let frame = frame.as_deref().map_or(0, |f| f.0);
    *now = LiveNow { status: light.status, latest: light.latest.clone(), eye, frame, real: real.as_deref().map_or(frame, |r| r.id), volume, bounce: (light.lane.off, light.lane.gen) };
}

/// A room's batches as 8a2's request goes through them ([`Batches`]): its request as asked, and
/// another set between rounds (bytes admitted first).
struct RoomBatches<'a> {
    room: &'a mut LiveRoom,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    budget: &'a Budget,
    workload: &'a mut u32,
}

impl Batches for RoomBatches<'_> {
    fn asked(&self) -> u32 {
        self.room.live.as_ref().map_or(0, Live::asked_points)
    }

    fn ask(&mut self, points: u32) -> Result<(u32, u32), String> {
        self.room.set_points(points, self.device, self.queue, self.budget, self.workload)
    }
}

/// What has a visit's place.
pub(super) trait Placed {
    fn place(&self) -> Place;
}

/// The rooms handed over and not yet the visit's: each waits for its visit's volume, and goes (given
/// up as it is dropped) once its visit is over or has the stock light.
pub(super) struct Handoffs<T> {
    pending: Vec<T>,
}

impl<T> Default for Handoffs<T> {
    fn default() -> Self {
        Handoffs { pending: Vec::new() }
    }
}

impl<T: Placed> Handoffs<T> {
    /// With `new` ones: those of no current visit (or one that has the stock light) out, to be
    /// dropped; and the one of `held`, the place whose live texture is bound, if there is one.
    pub(super) fn step(&mut self, new: impl IntoIterator<Item = T>, visit: Option<(Place, Phase)>, held: Option<Place>) -> (Option<T>, Vec<T>) {
        self.pending.extend(new);
        let here = visit.filter(|v| v.1 != Phase::Stock).map(|v| v.0);
        let (keep, gone): (Vec<T>, Vec<T>) = std::mem::take(&mut self.pending).into_iter().partition(|o| Some(o.place()) == here);
        self.pending = keep;
        let taken = self.pending.iter().position(|o| Some(o.place()) == held).map(|i| self.pending.swap_remove(i));
        (taken, gone)
    }
}

/// The light the room goes by in this frame: one that closed an episode by the bounce switch is
/// held (`kept`) from the frame it is seen until the room has it, so that a refused upload of it is
/// retried before any later light with the Pip-Boy light (one published after a quick off and on
/// never overwrites it); a newer light without it closes the episode as well and takes the held
/// one's place (a held one that stays refused never blocks it); else the latest.
pub(super) fn pick(kept: &mut Option<Arc<Relit>>, latest: Option<&Arc<Relit>>, place: Place, light: u64) -> Option<Arc<Relit>> {
    if let Some(r) = latest.filter(|r| r.place == place && r.revision > light && !r.torch && (r.why == Change::Torch(Torch::SwitchedOff) || kept.is_some())) {
        if kept.as_ref().is_none_or(|k| k.revision < r.revision) {
            *kept = Some(r.clone());
        }
    }
    if kept.as_ref().is_some_and(|k| k.place != place || k.revision <= light) {
        *kept = None;
    }
    kept.clone().or_else(|| latest.cloned())
}

/// Whether a light is for the room of `place` and newer than the one it has (`light`); one it
/// refused (`refused`, with the frame it was refused in) is tried again [`RETRY_FRAMES`] later, so a
/// switch the budget once could not take is not left out for good.
pub(super) fn newer(relit: &Relit, place: Place, light: u64, refused: Option<(u64, u32)>, frame: u32) -> bool {
    relit.place == place && relit.revision > light && refused.is_none_or(|(r, at)| relit.revision > r || frame.wrapping_sub(at) >= RETRY_FRAMES)
}

/// The timestamps of a frame's `n` batches: the first pass writes the beginning, the last the end, one
/// between them neither, and so has none (wgpu refuses writes with no index).
pub(super) fn stamp_at(i: u32, n: u32) -> Option<(bool, bool)> {
    let (first, last) = (i == 0, i + 1 == n);
    (first || last).then_some((first, last))
}

/// The request of a visit's solved volume.
fn solved(place: Place) -> Key {
    Key { place, revision: SOLVED, solved: true }
}

/// Whether a room is still the visit's: its visit the current one and not the stock light's, and the
/// texture bound its own (the solved request's, made for live writes, the same texture).
pub(super) fn keeps(room: Place, visit: Option<(Place, Phase)>, held: Option<(Key, bool, bool)>) -> bool {
    visit.is_some_and(|v| v.0 == room && v.1 != Phase::Stock) && held.is_some_and(|(key, live, same)| key == solved(room) && live && same)
}

#[derive(Resource, Default)]
struct LiveGpu {
    handoffs: Handoffs<Owned>,
    room: Option<LiveRoom>,
    /// The device's timestamps: not asked yet, or none to be had.
    stamps: Option<Option<Stamps>>,
    /// Counts the rooms' workloads: a measure of another is not taken.
    workload: u32,
    /// 8L: the transient lane's timestamps, a slot a frame; not asked yet, or none to be had.
    lane_stamps: Option<Option<StampRing<LaneTag>>>,
    /// 8L: visits let go with lane frames not yet read back, drained before their gate line.
    departing: Vec<Departing>,
    /// 8L, the full lane: the checks' verdicts back from their threads.
    verdicts: Option<Verdicts>,
}

/// 8L: where the checks' verdicts are sent, and where the render world takes them.
type Verdicts = (mpsc::Sender<LaneResult>, Mutex<mpsc::Receiver<LaneResult>>);

/// 8L, the full lane: how a check of it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CheckStatus {
    Pass,
    Fail,
    Incomplete,
    /// The check aid was not asked for.
    NotAsked,
}

impl CheckStatus {
    fn text(self) -> &'static str {
        match self {
            CheckStatus::Pass => "PASS",
            CheckStatus::Fail => "FAIL",
            CheckStatus::Incomplete => "INCOMPLETE",
            CheckStatus::NotAsked => "not asked",
        }
    }

    /// Passed, or not asked for.
    fn fine(self) -> bool {
        matches!(self, CheckStatus::Pass | CheckStatus::NotAsked)
    }
}

/// A check's verdict sent back to the render world.
#[derive(Clone, Copy, Debug)]
pub(super) struct LaneResult {
    place: Place,
    check: LaneCheck,
    status: CheckStatus,
}

/// 8L, the full lane of a room beyond its plain books ([`Lane`]).
#[derive(Debug)]
struct Full {
    ring_batches: u32,
    lane: Lane,
    /// A seed is due before the next dispatch (the episode's beginning, each closing attempt's);
    /// one was written for the books since.
    seed_due: bool,
    seeded: bool,
    /// The episode's ring check was taken; of which light, and its verdict once back.
    ring_checked: bool,
    ring: Option<(u64, Option<CheckStatus>)>,
    /// A ring whose check waits for the one readback (an earlier one still on its way): taken once
    /// it is free, while the light is still the ring's.
    ring_due: Option<u64>,
    /// A round of 8a2 was given up for the episode (or for a light that was then refused).
    abandoned: bool,
    /// The room's own light revision the texture holds outside the episode's points, as the
    /// episode began (none: not known to be whole, the closing solves the whole room).
    base: Option<u64>,
    /// A closing done whose check is awaited before 8a2 may take the room again (its light).
    awaiting: Option<u64>,
    /// 8a2's batch request, kept while the lane has its own (from its takeover until it is idle or
    /// refused, and until it is asked again).
    static_req: StaticRequest,
    /// The light whose first batch is still to be said, and the frame it was accepted in.
    first: Option<(u64, u32)>,
    /// The light whose refused order upload was said.
    upload_said: Option<u64>,
    /// The closing attempt on: its light and its frames so far.
    closing: Option<(u64, u32)>,
    /// Closings done whose verdicts wait, each with its own frozen gate and window.
    closes: Vec<Close>,
    /// The budget guard on whole frames, its pace kept for the visit; a refusal it asked for, acted
    /// on at the next frame's run.
    guard: Guard,
    refuse_due: Option<WindowCost>,
}

/// 8L, the full lane: a closing done, waiting for its verdict.
#[derive(Debug)]
struct Close {
    light: u64,
    /// The light of its episode's ring check, while that is awaited.
    ring_light: Option<u64>,
    v: Pending,
    /// Its frames' timestamps, frozen at the closing (their own epoch), drained.
    drain: Option<Departing>,
    /// Its fixed window: when it opened, and the batches in it so far.
    opened: Instant,
    batches: u32,
}

impl Full {
    fn new(ring_batches: u32, points: u32) -> Full {
        Full {
            ring_batches,
            lane: Lane::new(points),
            seed_due: false,
            seeded: false,
            ring_checked: false,
            ring: None,
            ring_due: None,
            abandoned: false,
            base: None,
            awaiting: None,
            static_req: StaticRequest::default(),
            first: None,
            upload_said: None,
            closing: None,
            closes: Vec::new(),
            guard: Guard::default(),
            refuse_due: None,
        }
    }
}

/// 8L: a gate line's numbers: active frames, those measured, those over the budget, the most
/// milliseconds measured, and those without a measure (no slot, a failed map, or a measure under
/// the floor: a batch that ran beside the frame before's last work).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GateSummary {
    pub(super) active: usize,
    pub(super) measured: usize,
    pub(super) over: usize,
    pub(super) most: f32,
    pub(super) missing: usize,
}

impl GateSummary {
    pub(super) fn of(g: &Gate) -> GateSummary {
        GateSummary { active: g.active(), measured: g.spans.len(), over: g.over().len(), most: g.spans.iter().map(|s| s.1).fold(0.0, f32::max), missing: g.missing.len() }
    }
}

/// 8L, the full lane: a verdict waiting for its closing check (and its episode's ring check), its
/// gate (the timestamps drained) and its fixed quiet window.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pending {
    pub(super) check: Option<CheckStatus>,
    /// The ring check, once back (none and not awaited: never taken).
    pub(super) ring: Option<CheckStatus>,
    pub(super) ring_awaited: bool,
    /// The gate's summary once its timestamps are drained.
    pub(super) gate: Option<GateSummary>,
    pub(super) quiet: Option<u32>,
}

/// 8L: a visit let go (a travel, its volume unbound) whose lane frames are still to be read back:
/// its gate line, marked incomplete, once they are or after [`DRAIN_FRAMES`].
#[derive(Debug)]
pub(super) struct Departing {
    pub(super) at: String,
    pub(super) place: Place,
    pub(super) epoch: u32,
    pub(super) gate: Gate,
    pub(super) waited: u32,
    /// Its closing round was done (the gate line was due): a whole verdict, not an incomplete one.
    pub(super) closed: bool,
    /// 8L, the full lane: the guard's summary of the same epoch, said after the gate line.
    pub(super) guard: Option<GuardSummary>,
}

impl Departing {
    /// A frame on: what was read back of it taken in; its line once nothing of it is out (or after
    /// [`DRAIN_FRAMES`], what is still out counted as frames without a timestamp): done.
    pub(super) fn step(&mut self, polled: &[(LaneTag, Option<f32>)], out: &[LaneTag]) -> bool {
        let ours = |t: &LaneTag| t.place == self.place && t.epoch == self.epoch;
        for (t, ms) in polled.iter().filter(|p| ours(&p.0)) {
            self.gate.record(t.frame, ms.filter(|ms| plausible(t.count, *ms)));
        }
        let left: Vec<&LaneTag> = out.iter().filter(|t| ours(t)).collect();
        if !left.is_empty() && self.waited < DRAIN_FRAMES {
            self.waited += 1;
            return false;
        }
        for t in left {
            self.gate.record(t.frame, None);
        }
        if self.closed {
            info!("{}: transient gate: {}", self.at, self.gate.text());
        } else {
            info!("{}: transient gate: INCOMPLETE (the visit was let go before its closing round): {}", self.at, self.gate.text());
        }
        if let Some(s) = self.guard {
            let incomplete = if self.closed { "" } else { "INCOMPLETE (the visit was let go before its closing): " };
            info!("{}: transient guard: {incomplete}{}", self.at, s.text());
        }
        true
    }
}

/// Whose a lane timestamp is: the visit, the real frame, the batch's points and workload, the
/// round and light, and the gate it counts in.
#[derive(Clone, Copy, Debug)]
pub(super) struct LaneTag {
    pub(super) place: Place,
    pub(super) frame: u32,
    pub(super) per: u32,
    /// The points the batch had (the round's last may have fewer than `per`).
    pub(super) count: u32,
    pub(super) workload: u32,
    pub(super) round: u64,
    pub(super) light: u64,
    pub(super) epoch: u32,
    /// The full lane's batch: its points from the ring, the far set and the closing (none of a
    /// round's batch).
    pub(super) full: Option<[u32; 3]>,
}

/// 8L: the transient lane of a room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LaneState {
    /// Not asked for: 8a2 as it is.
    #[default]
    Off,
    On,
    /// Refused for the visit: 8a2 as it is from then on, the Pip-Boy light left out.
    Refused,
}

/// 8L: the transient lane's books of a room.
#[derive(Debug, Default)]
struct LaneRoom {
    state: LaneState,
    /// Rounds begun in a light with the Pip-Boy light since the last closing round.
    torch_rounds: u32,
    /// The texture holds texels of a light with the Pip-Boy light.
    texture_torch: bool,
    /// The texture holds the entry's volume again, re-uploaded at a refusal, no round since.
    restored: bool,
    /// An overrun measured and not yet acted on (latched): what it asks, the batch's points, its
    /// milliseconds and frame.
    over: Option<Over>,
    /// The room's standard batch size (8a2's, as its points were made; lower where a light's
    /// rebind caps it): the lane's admission counts batches at it, and its growth stops there.
    standard: u32,
    /// The next batch size a measure within the budget asks for, the size measured, and its time.
    resize: Option<(u32, u32, f32)>,
    gate: Gate,
    epoch: u32,
    /// The gate line is due: frames waited for its read backs.
    gate_due: Option<u32>,
    /// The fixed window after a closing round: when it began, and the batches in it.
    quiet: Option<(Instant, u32)>,
    /// The full lane (`NVF_PLAY_DEBUG_RTGI_LIVE_TRANSIENT=full`), from the room's points on.
    full: Option<Full>,
}

impl LaneRoom {
    /// `n` batches dispatched, of any path: counted in the small variant's window and in each
    /// full-lane close's window still open.
    fn count_batches(&mut self, n: u32) {
        if let Some(q) = self.quiet.as_mut() {
            q.1 += n;
        }
        for c in self.full.iter_mut().flat_map(|f| f.closes.iter_mut()).filter(|c| c.v.quiet.is_none() && c.opened.elapsed().as_secs_f32() < QUIET) {
            c.batches += n;
        }
    }

    /// An overrun latched: a refusal over anything, the fewest points over more.
    fn latch(&mut self, sample: Sample, per: u32, ms: f32, frame: u32) {
        self.over = latch(self.over, (sample, per, ms, frame));
    }
}

/// What the worker made of a room's points, the room back, and the texture's allowance that the
/// worker's view of it carried. Dropped unclaimed (sent, and the room let go before it was taken),
/// its driver objects go under the gate and its allowances once the work submitted so far is done;
/// then the room is given up.
struct Made {
    owned: Option<Owned>,
    live: Option<Result<(Live, Reservation), String>>,
    charge: Option<Charge>,
    ms: f64,
}

impl Drop for Made {
    fn drop(&mut self) {
        let (live, charge) = (self.live.take(), self.charge.take());
        if let Some(owned) = self.owned.as_ref() {
            let _gate = gate();
            let held = live.map(|l| l.map(|(live, held)| (held, live)));
            match held {
                Some(Ok((held, live))) => {
                    owned.queue.on_submitted_work_done(move || drop((held, charge)));
                    drop(live);
                }
                _ => owned.queue.on_submitted_work_done(move || drop(charge)),
            }
        }
    }
}

/// A visit's room on the GPU, its points and its rounds.
struct LiveRoom {
    /// Made on the worker once the kernel is there.
    live: Option<Live>,
    making: Option<Mutex<mpsc::Receiver<Made>>>,
    /// Its buffers' bytes, admitted before they were made; another light's, and other batches'.
    buffers: Option<Reservation>,
    light_buffers: Option<Reservation>,
    batch_buffers: Option<Reservation>,
    reading: Option<Reading>,
    rounds: Rounds,
    /// The light in the light's buffer (0 the entry's), whether it is the entry's, its most lamps of
    /// a cell, and the frame it was accepted in; the last refused and when.
    light: u64,
    as_entry: bool,
    lamps: u32,
    accepted: u32,
    refused: Option<(u64, u32)>,
    /// Where the points' order is from.
    from: Option<V3>,
    round: Option<Round>,
    /// The round on was seeded for the check.
    seeded: bool,
    /// The texture's allowance, held as long as the room's bind group holds the texture.
    charge: Option<Charge>,
    /// The frame fewer points a batch were last refused in.
    shrink_refused: Option<u32>,
    /// A batch's GPU milliseconds as measured for this workload, and the workload's number.
    batch_ms: Option<f32>,
    workload: u32,
    /// When the last batch was recorded, for the pace aid.
    last_batch: Option<Instant>,
    window: Window,
    /// The light in the light's buffer has the Pip-Boy light (8L).
    torch: bool,
    /// Its room's own light revision (8L's full lane; [`Relit::room_rev`]).
    room_rev: u64,
    /// A light that closed an episode by the bounce switch, held until the room has it ([`pick`]).
    closing_light: Option<Arc<Relit>>,
    /// For the debug line ([`publish`]): the lights taken in the visit, the batches of the second
    /// on and when it began, those of the last whole second, when it was last written.
    lights_taken: u32,
    second: (Instant, u32),
    per_second: u32,
    shown_at: Option<Instant>,
    lane: LaneRoom,
    place: Place,
    texture: TextureId,
    queue: wgpu::Queue,
    /// The room for the RT effects (rt_shadows.rs): not a share of it, so that it goes with
    /// `owned` alone.
    effects: std::sync::Weak<nvf_rtgi_live::Room>,
    /// The room taken apart for the RT effects' own structure (rt_shadows/split.rs), where it was.
    /// Its taking apart, started as the render world takes the room (after the entry's result was
    /// handed on), stopped when the room is let go.
    parts: Option<crate::rt_shadows::split::PartsWork>,
    /// Last: given up after the room's own buffers are dropped. None while the worker has it.
    owned: Option<Owned>,
}

/// What a room did since its last window line ([`WINDOW`] seconds): its batches and rounds, the
/// lights it took, and of the transient lane the rings and sweeps done and the frames paced.
#[derive(Clone, Copy, Debug)]
struct Window {
    since: Instant,
    batches: u32,
    rounds: u32,
    lights: u32,
    rings: u32,
    sweeps: u32,
    paced: u32,
}

impl Window {
    fn new() -> Window {
        Window { since: Instant::now(), batches: 0, rounds: 0, lights: 0, rings: 0, sweeps: 0, paced: 0 }
    }
}

/// The round on: when its first batch was recorded, its batches and frames so far.
#[derive(Clone, Copy, Debug)]
struct Round {
    began: Instant,
    batches: u32,
    frames: u32,
}

/// The points beside the texture, on the entry's kind of worker: their words made outside the gate,
/// the buffers made and filled under it; their bytes and the upload's staging admitted first, the
/// staging's let go once the first submit after it is done, all of it so on a failure.
fn build(owned: &Owned, device: &wgpu::Device, kernel: Arc<Kernel>, view: &wgpu::TextureView, budget: &Budget) -> Result<(Live, Reservation), String> {
    let kept = owned.kept();
    let config = Config { emission: owned.emission, emission_gain: crate::dev_aids::rtgi_emission_gain(), ..Config::default() };
    let groups = {
        let _gate = gate();
        device.limits().max_compute_workgroups_per_dimension
    };
    let [bytes, staged] = Live::estimate(kept.room(), kept.points(), kept.light(), &config, groups, Target::Texture);
    let buffers = budget.reserve("live buffers", bytes).map_err(|e| e.to_string())?;
    let upload = budget.reserve("live upload", staged).map_err(|e| e.to_string())?;
    let made = Live::texture_gated(device, kernel, kept.room().clone(), kept.points(), kept.light(), &config, view, &gate);
    let _gate = gate();
    match made {
        Ok(live) => {
            owned.queue.on_submitted_work_done(move || drop(upload));
            Ok((live, buffers))
        }
        Err(why) => {
            owned.queue.on_submitted_work_done(move || drop((upload, buffers)));
            Err(why)
        }
    }
}

impl LiveRoom {
    fn new(mut owned: Owned, texture: TextureId, transient: bool) -> LiveRoom {
        let lamps = owned.kept().light().most_lamps();
        // The RT effects' parts (their aid alone), from inputs moved to their worker (let go when it
        // is done) and the room's per-triangle map, shared with the bounce light.
        let parts = owned.effects.take().map(|inputs| crate::rt_shadows::split::start(inputs, owned.kept().primitive_shared(), owned.kept().room().view().opaque));
        LiveRoom {
            live: None,
            making: None,
            buffers: None,
            light_buffers: None,
            batch_buffers: None,
            reading: None,
            rounds: Rounds::default(),
            light: 0,
            as_entry: true,
            lamps,
            accepted: 0,
            refused: None,
            from: None,
            round: None,
            seeded: false,
            charge: None,
            shrink_refused: None,
            batch_ms: None,
            workload: 0,
            last_batch: None,
            window: Window::new(),
            torch: false,
            room_rev: 0,
            closing_light: None,
            lights_taken: 0,
            second: (Instant::now(), 0),
            per_second: 0,
            shown_at: None,
            lane: LaneRoom { state: if transient { LaneState::On } else { LaneState::Off }, ..LaneRoom::default() },
            place: owned.place,
            texture,
            queue: owned.queue.clone(),
            effects: Arc::downgrade(owned.kept().room()),
            parts,
            owned: Some(owned),
        }
    }

    fn at(&self) -> String {
        format!("rtgi live: {:08X} visit {}", self.place.cell, self.place.travels)
    }

    fn owned(&self) -> &Owned {
        self.owned.as_ref().expect("back from the worker")
    }

    /// The room goes to a worker that makes its points; it comes back with them ([`LiveRoom::made`]).
    /// Dropped meanwhile, the worker gives it up there.
    fn begin(&mut self, kernel: Arc<Kernel>, held: &Held, device: &wgpu::Device, budget: &Budget) -> Result<(), String> {
        let owned = self.owned.take().expect("not at the worker");
        // The view goes with the texture's allowance: the worker may outlive the room's hold on it.
        let (view, charge, device, budget) = ((**held.texture()).clone(), held.charge(), device.clone(), budget.clone());
        let (send, recv) = mpsc::channel();
        let work = move || {
            let start = Instant::now();
            let live = build(&owned, &device, kernel, &view, &budget);
            // Perhaps the last hold of the texture: let go under the gate, before Made (which takes
            // it too) is sent.
            {
                let _gate = gate();
                drop(view);
            }
            // Sent or not (nobody waits any more), a result not taken retires itself (Made's drop).
            let _ = send.send(Made { owned: Some(owned), live: Some(live), charge, ms: start.elapsed().as_secs_f64() * 1e3 });
        };
        std::thread::Builder::new().name("rtgi live points".into()).spawn(work).map_err(|e| format!("no thread: {e}"))?;
        self.making = Some(Mutex::new(recv));
        Ok(())
    }

    /// What the worker made, once it is there: taken on with what the render thread spent on it.
    fn made(&mut self, covered: bool, workload: &mut u32) -> Option<Result<(), String>> {
        let made = self.making.as_ref()?.lock().unwrap_or_else(PoisonError::into_inner).try_recv();
        let made = match made {
            Ok(made) => made,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => return Some(Err("the points' worker ended without them".into())),
        };
        let mut made = made;
        let start = Instant::now();
        self.making = None;
        (self.owned, self.charge) = (made.owned.take(), made.charge.take());
        let (live, buffers) = match made.live.take().expect("made once") {
            Ok(done) => done,
            Err(why) => return Some(Err(why)),
        };
        self.rounds = Rounds::new(live.batches());
        info!(
            "{}: ready{}: {} points in {} batches of up to {}, {:.1} ms of a worker, {:.2} ms of the render thread",
            self.at(),
            if covered { " under the screen" } else { "" },
            live.points(),
            live.batches(),
            live.batch_points(),
            made.ms,
            start.elapsed().as_secs_f64() * 1e3
        );
        (self.live, self.buffers) = (Some(live), Some(buffers));
        self.measure_again(workload);
        Some(Ok(()))
    }

    /// Another workload: what was measured is not of it; until it is measured again, a batch a frame.
    fn measure_again(&mut self, workload: &mut u32) {
        *workload = workload.wrapping_add(1);
        (self.workload, self.batch_ms) = (*workload, None);
    }

    /// Another light, between rounds: written into its buffer, or new buffers for it once their
    /// bytes and their staging are admitted (the old ones' allowance and the staging's let go when
    /// the GPU is done with them; so too all of it on a failure).
    fn relight(&mut self, relit: &Relit, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32) -> Result<(), String> {
        let live = self.live.as_mut().expect("made");
        // An in-place write is staged by the queue: its bytes are admitted and held to its submit.
        let write = budget.reserve("live writes", relit.light.bytes()).map_err(|e| e.to_string())?;
        let relight = live.update_light(queue, &relit.light);
        if relight == Relight::Written {
            queue.on_submitted_work_done(move || drop(write));
        } else {
            drop(write);
        }
        if let Relight::Rebind { bytes, .. } = relight {
            let held = budget.reserve("live light", bytes).map_err(|e| e.to_string())?;
            let upload = budget.reserve("live light upload", bytes).map_err(|e| e.to_string())?;
            let _gate = gate();
            if let Err(why) = live.rebind(device, &relit.light) {
                queue.on_submitted_work_done(move || drop((held, upload)));
                return Err(why);
            }
            let old = self.light_buffers.replace(held);
            queue.on_submitted_work_done(move || drop((upload, old)));
            self.rounds.set_batches(live.batches());
        }
        if relit.light.most_lamps() != self.lamps {
            self.measure_again(workload);
        }
        (self.light, self.as_entry, self.lamps, self.accepted, self.torch, self.room_rev) = (relit.revision, relit.as_entry, relit.light.most_lamps(), relit.frame, relit.torch, relit.room_rev);
        Ok(())
    }

    /// Between rounds, where one batch alone takes longer than the budget: fewer points a batch.
    fn shrink(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32) -> Result<(), String> {
        let Some(live) = self.live.as_mut() else { return Ok(()) };
        // Half the points a batch has (after the dispatch caps), not half of what it asked for.
        let Some(points) = self.batch_ms.and_then(|ms| smaller(live.batch_points(), ms)) else { return Ok(()) };
        // Said as measured: another workload forgets it.
        let ms = self.batch_ms.unwrap_or_default();
        let (per, batches) = self.set_points(points, device, queue, budget, workload)?;
        info!("{}: a batch took {ms:.2} ms, more than the budget: {per} points a batch from now on, {batches} batches", self.at());
        Ok(())
    }

    /// 8L, the room's points made with the lane on: the lane's cap at the room's standard size
    /// (8a2's), then the first batch size (the largest whose estimate, the Pip-Boy light's lamp
    /// counted, is within the first frame's target); a refusal of either refuses the lane.
    #[allow(clippy::too_many_arguments)]
    fn lane_ready(&mut self, link: &Link, held: &Held, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32, volume: Option<&SolvedVolume>, full: Option<u32>) {
        let live = self.live.as_ref().expect("made");
        let (per, points, rays) = (live.batch_points(), live.points(), self.owned().rays);
        self.lane.standard = per;
        // The full lane takes a room of any size: its guard on whole frames governs it.
        self.lane.full = full.map(|ring| Full::new(ring, points));
        if full.is_some() {
            // The full lane sizes its batches when it takes the room over (an episode's beginning);
            // 8a2's rounds keep their size until then.
            return;
        }
        if let Err(why) = lane_admits_at(points, per) {
            return self.refuse_lane(&why, link, held, queue, budget, volume);
        }
        // Sized to the first frame's target by the estimate; measures move it from then on.
        let first = lane_first_points(per, rays, self.lamps + 1);
        if first < per {
            match self.set_points(first, device, queue, budget, workload) {
                Ok((now, batches)) => info!("{}: transient: the first batch size {now} points ({batches} batches; standard {per}), {:.2} ms estimated", self.at(), estimate_ms(now, rays, self.lamps + 1)),
                Err(why) => self.refuse_lane(&format!("the first batch size refused, {why}"), link, held, queue, budget, volume),
            }
        }
    }

    /// 8L, the full lane, between rounds: at its takeover (`begins`: a light with the Pip-Boy light
    /// beginning an episode) its batches sized from the speed the entry measured (the points within
    /// [`super::rounds::SHARE_MS`], up to the dispatch's hard limit), else to the first frame's
    /// target by the estimate; 8a2's size kept; once idle and no closing's check awaited, 8a2's size
    /// back.
    #[allow(clippy::too_many_arguments)]
    fn full_size(&mut self, begins: bool, link: &Link, held: &Held, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32, volume: Option<&SolvedVolume>) {
        let Some(f) = self.lane.full.as_ref() else { return };
        let per = self.live.as_ref().expect("made").batch_points();
        let rays = self.owned().rays;
        if begins {
            // The light in the buffer has the Pip-Boy light: its lamp is counted in `lamps`.
            let cap = self.live.as_ref().expect("made").capped(u32::MAX);
            let rate = self.owned().kept().rate();
            let measured = rate.and_then(|r| measured_points(r.ns_a_ray(), r.lamps, rays, self.lamps, cap));
            let first = measured.unwrap_or_else(|| lane_first_points(per, rays, self.lamps));
            // 8a2's request as asked (the Pip-Boy light's lamp may have lowered its cap), or the one
            // still kept from an earlier episode: what the takeover keeps (take_over_request).
            let kept = f.static_req.kept().unwrap_or_else(|| self.live.as_ref().expect("made").asked_points());
            let lamps = self.lamps;
            let from = move |now: u32| match (measured, rate) {
                (Some(_), Some(r)) => format!("from the entry's measured {:.4} ns a ray ({} of {} passes timed), {:.2} ms at it", r.ns_a_ray(), r.passes, r.of, r.ns_a_ray() * f64::from(now) * f64::from(rays) * 1e-6),
                _ => format!("{:.2} ms estimated (no measure from the entry)", estimate_ms(now, rays, lamps)),
            };
            let mut req = f.static_req;
            let done = take_over_request(&mut req, &mut RoomBatches { room: &mut *self, device, queue, budget, workload: &mut *workload }, first);
            if let Some(f) = self.lane.full.as_mut() {
                f.static_req = req;
            }
            match done {
                None => info!("{}: transient: the lane's batch size {per} points, 8a2's request already, {}", self.at(), from(per)),
                Some(Ok((now, batches))) => info!("{}: transient: the lane's batch size {now} points ({batches} batches; 8a2's {kept}), {}", self.at(), from(now)),
                Some(Err(why)) => self.refuse_lane(&format!("the first batch size refused, {why}"), link, held, queue, budget, volume),
            }
        } else if f.lane.phase == LanePhase::Idle && f.awaiting.is_none() {
            self.give_back(device, queue, budget, workload);
        }
    }

    /// Between rounds: `points` a batch; the points a batch and the batches it gives.
    fn set_points(&mut self, points: u32, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32) -> Result<(u32, u32), String> {
        let live = self.live.as_mut().expect("made");
        // The uniforms, a slot a batch of the size the dispatch caps leave, and their staging, let
        // go once uploaded.
        let bytes = 256 * u64::from(live.points().div_ceil(live.capped(points)));
        let held = budget.reserve("live batches", bytes).map_err(|e| e.to_string())?;
        let upload = budget.reserve("live batches upload", bytes).map_err(|e| e.to_string())?;
        let _gate = gate();
        if let Err(why) = live.set_points(device, points) {
            queue.on_submitted_work_done(move || drop((held, upload)));
            return Err(why);
        }
        let old = self.batch_buffers.replace(held);
        queue.on_submitted_work_done(move || drop((old, upload)));
        let (per, batches) = (live.batch_points(), live.batches());
        self.rounds.set_batches(batches);
        self.measure_again(workload);
        Ok((per, batches))
    }

    /// 8L: the transient lane refused for the visit, for `why`: the main world told to leave the
    /// Pip-Boy light out; a round on given up; where the texture holds texels of the Pip-Boy light
    /// or of a round given up, the entry's volume re-uploaded before any further dispatch; 8a2's
    /// rounds set to what the texture holds now, so that no turn of a light with the Pip-Boy light
    /// writes over it and a static light other than the entry's is lit again; the gate line due.
    fn refuse_lane(&mut self, why: &str, link: &Link, held: &Held, queue: &wgpu::Queue, budget: &Budget, volume: Option<&SolvedVolume>) {
        self.lane.state = LaneState::Refused;
        self.lane.over = None;
        {
            let mut s = link.lock();
            s.lane_refused = Some(self.place);
            if !self.rounds.between() {
                s.round_on = None;
            }
        }
        let at = self.at();
        let mut given_up = false;
        if let Some(f) = self.lane.full.as_mut() {
            // An episode or a closing on has no close of its own yet: its one verdict now. A
            // closing done keeps its own, printed once it is in.
            if f.lane.phase != LanePhase::Idle {
                warn!("{at}: transient verdict: FAIL: the lane refused (light {})", self.light);
            }
            if let Some((_, s)) = f.guard.end() {
                info!("{at}: transient guard (the lane refused): {}", s.text());
            }
            // A round of 8a2 given up for the lane left part of the atlas in another light.
            given_up = f.abandoned;
            let (points, closes, static_req) = (f.lane.points() as u32, std::mem::take(&mut f.closes), f.static_req);
            *f = Full::new(f.ring_batches, points);
            (f.closes, f.static_req) = (closes, static_req);
            s_clear_sweep(link, self.place);
        }
        let dirty = self.lane.texture_torch || given_up || !self.rounds.between();
        self.rounds.abandon();
        self.round = None;
        let restored = dirty.then(|| restore(held, queue, budget, volume));
        let done_with = self.torch || self.as_entry;
        self.rounds.revision = match &restored {
            None => self.rounds.revision,
            Some(Ok(())) if done_with => self.light,
            Some(Err(_)) if self.torch => self.light,
            Some(_) => u64::MAX,
        };
        self.lane.restored = matches!(restored, Some(Ok(())));
        if self.lane.restored {
            self.lane.texture_torch = false;
        }
        let said = match restored {
            None => String::new(),
            Some(Ok(())) => "; the entry's volume re-uploaded".into(),
            Some(Err(e)) => format!("; the entry's volume not re-uploaded ({e}): a round of the static light writes it again"),
        };
        warn!("{}: transient lane refused for this visit: {why}{said}", self.at());
        if self.lane.gate.active() > 0 {
            self.lane.gate_due.get_or_insert(0);
        }
    }

    /// 8L, the full lane, between rounds, idle or refused: 8a2's request asked again where one is
    /// kept and differs from the room's; refused (its bytes not admitted), kept for the next try.
    fn give_back(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, workload: &mut u32) {
        let Some(per) = self.live.as_ref().map(Live::batch_points) else { return };
        let Some(mut req) = self.lane.full.as_ref().map(|f| f.static_req) else { return };
        let done = give_back_request(&mut req, &mut RoomBatches { room: &mut *self, device, queue, budget, workload: &mut *workload });
        if let Some(f) = self.lane.full.as_mut() {
            f.static_req = req;
        }
        match done {
            Some((_, Ok((now, _)), _)) => info!("{}: transient: 8a2's batch size {now} points again", self.at()),
            Some((back, Err(why), true)) => warn!("{}: transient: 8a2's batch size {back} not set again ({why}); {per} points a batch meanwhile, tried again between rounds", self.at()),
            _ => {}
        }
    }

    /// 8L: the gate line, the lane's frames still out counted as frames without a timestamp.
    fn gate_line(&mut self, out: &[LaneTag]) {
        for t in out.iter().filter(|t| t.place == self.place && t.epoch == self.lane.epoch) {
            self.lane.gate.record(t.frame, None);
        }
        if self.lane.gate.active() > 0 {
            info!("{}: transient gate: {}", self.at(), self.lane.gate.text());
        }
        (self.lane.gate, self.lane.gate_due) = (Gate::default(), None);
        self.lane.epoch = self.lane.epoch.wrapping_add(1);
    }



    /// 8L, the full lane: a light accepted (relit, at the frame's beginning) taken into its books:
    /// the near ring for the light's pose, the sweep's order where an episode begins; its lines.
    /// `base`: the room's own light revision the texture held before, where 8a2's last round had
    /// the room's light (none otherwise).
    fn full_accept(&mut self, relit: &Relit, base: Option<u64>, eye: Option<V3>, link: &Link) {
        let at = self.at();
        let (place, light) = (self.place, self.light);
        let Some(f) = self.lane.full.as_mut() else { return };
        let Some(owned) = self.owned.as_ref() else { return };
        let positions = owned.kept().points().positions();
        let per = self.live.as_ref().map_or(1, Live::batch_points);
        let k = (f.ring_batches as usize).saturating_mul(per as usize);
        let start = Instant::now();
        let pose = relit.pose.filter(|_| relit.torch);
        let eye = eye.or(pose.map(|p| p.at)).unwrap_or(V3::ZERO);
        let ring = pose.map(|p| torch_nearest(positions, &p, eye, k)).unwrap_or_default();
        if relit.torch && f.lane.phase == LanePhase::Idle {
            f.base = base;
        }
        // The room's own light is not the one the texture holds outside the episode's points (a
        // static change, even one a later light replaced in packing), or 8a2's round was given up.
        // The given-up mark stays until a repair: a whole 8a2 round or a closing that passed.
        let dirty = f.base != Some(relit.room_rev) || f.abandoned;
        if relit.torch && f.ring_due.take().is_some() {
            // The ring's check waited for the readback, and its light is gone: the next ring's.
            f.ring_checked = false;
        }
        let turned = relit.why == Change::Torch(Torch::Turned);
        let n = positions.len();
        let got = f.lane.accept(LaneLight { revision: relit.revision, torch: relit.torch, turned, room_changed: dirty, ring }, || pose.map_or_else(|| (0..n as u32).collect(), |p| torch_nearest(positions, &p, eye, n)));
        let ms = start.elapsed().as_secs_f64() * 1e3;
        let whole = if f.lane.whole { ", the closing sweep to solve the whole room" } else { "" };
        if relit.torch {
            f.first = Some((light, relit.frame));
            f.upload_said = None;
            if got.began {
                f.guard.begin(false);
                (f.seed_due, f.seeded, f.ring_checked, f.ring, f.ring_due) = (true, false, false, None, None);
                info!("{at}: transient: episode begins with light {light}: ring {} ids, far set {} points{whole}, ordered in {ms:.2} ms", f.lane.ring.len(), f.lane.far_left);
            } else if let Some((left, cursor, pass)) = got.during {
                lane_line!("{at}: transient: light {light} ({}) during the sweep: {left} far points left, cursor {cursor} of {n}, pass {pass}; the ring starts again ({} ids), ordered in {ms:.2} ms", relit.why.text(), f.lane.ring.len());
            } else if f.closing.take().is_some() {
                info!("{at}: transient: light {light}: the closing sweep given up, the episode goes on: ring {} ids, far set {} points{whole}", f.lane.ring.len(), f.lane.far_left);
            } else {
                lane_line!("{at}: transient: light {light}: the ring starts again ({} ids), far set {} points, ordered in {ms:.2} ms", f.lane.ring.len(), f.lane.far_left);
            }
            return;
        }
        if let Some(b) = got.unfinished {
            info!("{at}: transient: the sweep begun at light {} left unfinished by light {light} after {} frames", b.light, b.frames);
        }
        if let Some((touched, whole)) = got.closing {
            // The closing's first batch goes at once on the way into it alone: a static light
            // again during it keeps its pace.
            if got.entered_closing {
                f.guard.begin(true);
            }
            (f.seed_due, f.seeded, f.closing) = (true, false, Some((light, 0)));
            info!("{at}: transient: closing sweep begins: {touched} touched points, light {light}{}", if whole { " (the whole room: the room's light changed, or a round of 8a2 was given up)" } else { "" });
            s_clear_sweep(link, place);
        } else if got.nothing {
            // Nothing was written in the episode: the texture still holds 8a2's last round.
            f.closing = None;
            f.lane.settle();
            self.rounds.revision = light;
            info!("{at}: transient: light {light}: nothing touched, no closing sweep");
            if let Some((_, s)) = f.guard.end() {
                info!("{at}: transient guard (light {light}, nothing touched): {}", s.text());
            }
            s_clear_sweep(link, place);
        }
    }
}

/// 8L: the turn aid's far sweep no longer open for `place`.
fn s_clear_sweep(link: &Link, place: Place) {
    let mut s = link.lock();
    if s.sweep_open.is_some_and(|o| o.0 == place) {
        s.sweep_open = None;
    }
}

/// 8L: the entry's packed volume written into the texture again (it has `COPY_DST`), its staging
/// admitted and held to its submit.
fn restore(held: &Held, queue: &wgpu::Queue, budget: &Budget, volume: Option<&SolvedVolume>) -> Result<(), String> {
    let v = volume.ok_or("no entry volume")?;
    let size = held.raw().size();
    let bytes = u64::from(size.width) * u64::from(size.height) * u64::from(size.depth_or_array_layers) * TEXEL as u64;
    if v.rgba16f_le.len() as u64 != bytes {
        return Err(format!("{} bytes for a texture of {bytes}", v.rgba16f_le.len()));
    }
    let write = budget.reserve("live restore", bytes).map_err(|e| e.to_string())?;
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * TEXEL as u32), rows_per_image: Some(size.height) };
    queue.write_texture(held.raw().as_image_copy(), &v.rgba16f_le, layout, size);
    queue.on_submitted_work_done(move || drop(write));
    Ok(())
}

/// Its allowances outlive the work submitted so far; a readback still on its way has no result.
impl Drop for LiveRoom {
    fn drop(&mut self) {
        let held = (self.buffers.take(), self.light_buffers.take(), self.batch_buffers.take(), self.reading.take().map(|r| r.held), self.charge.take());
        if held.3.is_some() {
            warn!("rtgi live: check: {:08X} visit {}: INCOMPLETE (the room was let go before its readback)", self.place.cell, self.place.travels);
        }
        let _gate = gate();
        self.queue.on_submitted_work_done(move || drop(held));
    }
}

/// The device's timestamps around a frame's batches, read back without waiting.
struct Stamps {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Nanoseconds a tick.
    period: f32,
    state: Stamp,
}

enum Stamp {
    Free,
    /// Of a frame of `n` batches of a workload, in a submit of the frame before.
    Copied(u32, u32),
    Mapping(u32, u32, Arc<Mutex<Option<bool>>>),
}

impl Stamps {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Stamps> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        scoped(device, "the live updates' timestamps", || Stamps {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("rtgi_live_stamps"), ty: wgpu::QueryType::Timestamp, count: 2 }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_stamps"), size: 16, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
            read: device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_stamps_read"), size: 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false }),
            period: queue.get_timestamp_period(),
            state: Stamp::Free,
        })
        .ok()
    }

    /// A step on: a batch's milliseconds and its workload, once a frame's are there.
    fn poll(&mut self) -> Option<(f32, u32)> {
        match &self.state {
            Stamp::Free => None,
            Stamp::Copied(n, w) => {
                let done = Arc::new(Mutex::new(None));
                let set = done.clone();
                self.read.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
                self.state = Stamp::Mapping(*n, *w, done);
                None
            }
            Stamp::Mapping(n, w, done) => {
                let ok = (*done.lock().unwrap_or_else(PoisonError::into_inner))?;
                let (n, w) = (*n, *w);
                let mut ticks = None;
                if ok {
                    ticks = self.read.get_mapped_range(..).ok().map(|b| [0, 8].map(|i| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"))));
                    self.read.unmap();
                }
                self.state = Stamp::Free;
                let [a, b] = ticks?;
                (b > a).then(|| ((b - a) as f32 * self.period * 1e-6 / n.max(1) as f32, w))
            }
        }
    }

    fn free(&self) -> bool {
        matches!(self.state, Stamp::Free)
    }

    /// Of batch `i` of `n`: none for one between the first and the last ([`stamp_at`]).
    fn writes(&self, i: u32, n: u32) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let (first, last) = stamp_at(i, n)?;
        Some(wgpu::ComputePassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: first.then_some(0), end_of_pass_write_index: last.then_some(1) })
    }

    fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder, n: u32, workload: u32) {
        encoder.resolve_query_set(&self.set, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, 16);
        self.state = Stamp::Copied(n, workload);
    }
}

/// The texture's bytes and the kernel's words, as read back.
type Copies = Result<(Vec<u8>, Vec<u8>), String>;

/// The check's copies of a round: the texture and the kernel's words of what it did not write.
struct Reading {
    round: u64,
    as_entry: bool,
    /// 8L: the round's light had the Pip-Boy light (said in the check's line).
    torch: bool,
    /// 8L, the full lane: its books, for a check of its coverage.
    books: Option<LaneBooks>,
    atlas: [u32; 3],
    texture: wgpu::Buffer,
    words: wgpu::Buffer,
    mapping: Option<Arc<(AtomicUsize, AtomicBool)>>,
    held: Reservation,
}

impl Reading {
    /// Copied after the round's last batch, in the same encoder.
    fn copy(room: &LiveRoom, held: &Held, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, budget: &Budget) -> Result<Reading, String> {
        let live = room.live.as_ref().expect("made");
        let size = held.raw().size();
        let atlas = [size.width, size.height, size.depth_or_array_layers];
        let bytes = u64::from(row(atlas)) * u64::from(atlas[1]) * u64::from(atlas[2]);
        let reserved = budget.reserve("live readback", bytes + live.out().size()).map_err(|e| e.to_string())?;
        let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
        let (texture, words) = scoped(device, "the check's copies", || {
            let texture = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_check"), size: bytes, usage, mapped_at_creation: false });
            let words = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_check_words"), size: live.out().size(), usage, mapped_at_creation: false });
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row(atlas)), rows_per_image: Some(atlas[1]) };
            encoder.copy_texture_to_buffer(held.raw().as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &texture, layout }, size);
            encoder.copy_buffer_to_buffer(live.out(), 0, &words, 0, live.out().size());
            (texture, words)
        })?;
        Ok(Reading { round: room.rounds.number, as_entry: room.as_entry, torch: room.torch, books: None, atlas, texture, words, mapping: None, held: reserved })
    }

    /// A step on (the copies were submitted with the frame before): the bytes once both are mapped.
    fn step(&mut self) -> Option<Copies> {
        let Some(m) = &self.mapping else {
            let m = Arc::new((AtomicUsize::new(2), AtomicBool::new(false)));
            for buffer in [&self.texture, &self.words] {
                let m = m.clone();
                buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                    if r.is_err() {
                        m.1.store(true, Ordering::Relaxed);
                    }
                    m.0.fetch_sub(1, Ordering::Release);
                });
            }
            self.mapping = Some(m);
            return None;
        };
        if m.0.load(Ordering::Acquire) > 0 {
            return None;
        }
        if m.1.load(Ordering::Relaxed) {
            return Some(Err("a copy could not be mapped".into()));
        }
        let read = |b: &wgpu::Buffer| {
            let bytes = b.get_mapped_range(..).ok().map(|v| v.to_vec());
            b.unmap();
            bytes
        };
        Some(read(&self.texture).zip(read(&self.words)).ok_or_else(|| "a copy could not be read".into()))
    }
}

/// The check of a round on a thread of its own, with the bytes alone: its line.
#[allow(clippy::too_many_arguments)]
fn judge(at: String, round: u64, as_entry: bool, torch: bool, atlas: [u32; 3], copy: Vec<u8>, words: Vec<u8>, volume: Option<Arc<SolvedVolume>>, counts: LiveCounts) {
    let label = at.clone();
    let with = if torch { " (the Pip-Boy light in it)" } else { "" };
    let work = move || {
        let verdict = volume.ok_or_else(|| "no entry volume to hold it against".to_string()).and_then(|v| {
            let points = v.points().map_err(|e| e.to_string())?;
            let texels: Vec<[u32; 3]> = points.iter().map(|p| p.texel).collect();
            let got = unpadded(&copy, atlas).ok_or("the copy is no texture")?;
            let words: Vec<u32> = words.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            Verdict::of(&got, &v.rgba16f_le, &texels, v.slab_step(), atlas, &words, as_entry)
        });
        counts.add(Count::Readbacks, 1);
        match verdict {
            Ok(v) => info!("rtgi live: check: {at} round {round}{with}: {}", v.text()),
            Err(why) => warn!("rtgi live: check: {at} round {round}{with}: INCOMPLETE ({why})"),
        }
    };
    if let Err(e) = std::thread::Builder::new().name("rtgi live check".into()).spawn(work) {
        warn!("rtgi live: check: {label} round {round}: INCOMPLETE (no thread: {e})");
    }
}

/// The words a check's line names a lane check by.
fn lane_label(check: LaneCheck) -> String {
    match check {
        LaneCheck::Ring { light } => format!("ring (light {light})"),
        LaneCheck::Closing { light } => format!("closing (light {light})"),
    }
}

/// 8L, the full lane: a check of its books on a thread of its own, its line, and its verdict sent
/// back to the render world.
#[allow(clippy::too_many_arguments)]
fn judge_lane(at: String, place: Place, as_entry: bool, books: LaneBooks, atlas: [u32; 3], copy: Vec<u8>, words: Vec<u8>, volume: Option<Arc<SolvedVolume>>, counts: LiveCounts, send: mpsc::Sender<LaneResult>) {
    let what = lane_label(books.check);
    let check = books.check;
    let (label, fallback) = (at.clone(), send.clone());
    let work = move || {
        let verdict = volume.ok_or_else(|| "no entry volume to hold it against".to_string()).and_then(|v| {
            let points = v.points().map_err(|e| e.to_string())?;
            let texels: Vec<[u32; 3]> = points.iter().map(|p| p.texel).collect();
            let got = unpadded(&copy, atlas).ok_or("the copy is no texture")?;
            let words: Vec<u32> = words.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            LaneVerdict::of(&got, &v.rgba16f_le, &texels, v.slab_step(), atlas, &words, &books, as_entry)
        });
        counts.add(Count::Readbacks, 1);
        let status = match verdict {
            Ok(v) => {
                info!("rtgi live: check: {at} {what}: {}", v.text());
                if v.passed() { CheckStatus::Pass } else { CheckStatus::Fail }
            }
            Err(why) => {
                warn!("rtgi live: check: {at} {what}: INCOMPLETE ({why})");
                CheckStatus::Incomplete
            }
        };
        let _ = send.send(LaneResult { place, check, status });
    };
    if let Err(e) = std::thread::Builder::new().name("rtgi live check".into()).spawn(work) {
        warn!("rtgi live: check: {label} {}: INCOMPLETE (no thread: {e})", lane_label(check));
        let _ = fallback.send(LaneResult { place, check, status: CheckStatus::Incomplete });
    }
}

#[allow(clippy::too_many_arguments)]
fn run(mut gpu: ResMut<LiveGpu>, now: Res<LiveNow>, state: Res<RtgiGpu>, link: Res<Link>, aids: Res<Aids>, rtgi: Res<RtgiCounts>, (device, queue): (Res<RenderDevice>, Res<RenderQueue>), mut frame: ResMut<LaneFrame>, mut share: Option<ResMut<crate::rt_shadows::RoomShare>>, mut ctx: RenderContext) {
    let g = &mut *gpu;
    *frame = LaneFrame::default();
    let (device, queue) = (device.wgpu_device(), &**queue);
    let (new, budget, counts) = {
        let mut s = link.lock();
        (std::mem::take(&mut s.kept), s.budget.clone(), s.counts.clone())
    };
    let held = state.held.as_ref();
    let visit = now.status.visit;
    // 8L: the lane's timestamps read back once a frame, whatever room there is.
    let (polled, out) = match g.lane_stamps.as_mut().and_then(Option::as_mut) {
        Some(ring) => {
            let polled = ring.poll();
            (polled, ring.in_flight(|_| true))
        }
        None => (Vec::new(), Vec::new()),
    };
    if let Some(r) = g.room.as_mut().filter(|r| !keeps(r.place, visit, held.map(|h| (h.key, h.live(), h.raw().id() == r.texture)))) {
        info!("{}: let go after {} rounds{} (the visit ended, or its volume is not bound any more)", r.at(), r.rounds.number, if r.rounds.between() { "" } else { ", the last unfinished" });
        let (place, epoch) = (r.place, r.lane.epoch);
        let at = r.at();
        // The guard's summary, of a close's epoch given to its drain, of the room's to its own.
        let mut frozen = freeze_on_travel(r.lane.full.as_mut(), &at);
        // Its frames read back in this very frame count too (they are in `polled`, out of the ring).
        let ours = |t: &LaneTag| t.place == place && t.epoch == epoch;
        if r.lane.state != LaneState::Off && (r.lane.gate.active() > 0 || out.iter().any(ours) || polled.iter().any(|p| ours(&p.0))) {
            let guard = frozen.take_if(|z| z.0 == epoch).map(|z| z.1);
            g.departing.push(Departing { at: r.at(), place, epoch, gate: std::mem::take(&mut r.lane.gate), waited: 0, closed: r.lane.gate_due.is_some(), guard });
        }
        // 8L, the full lane: the episode's guard frozen with its epoch, said with that epoch's gate
        // line (or at once, where none is drained); each close's verdict once, incomplete; its
        // gate line still drained.
        if let Some((_, s)) = frozen {
            info!("{at}: transient guard: INCOMPLETE (the visit was let go before its closing): {}", s.text());
        }
        let closes = r.lane.full.as_mut().map(|f| std::mem::take(&mut f.closes)).unwrap_or_default();
        for c in closes {
            warn!("{}: transient verdict: INCOMPLETE: the visit was let go before its verdict was in (light {})", r.at(), c.light);
            g.departing.extend(c.drain);
        }
        g.room = None;
        {
            let mut s = link.lock();
            (s.round_on, s.shown) = (None, None);
        }
    }
    g.departing.retain_mut(|d| !d.step(&polled, &out));
    let bound = held.filter(|h| h.live() && h.key == solved(h.key.place) && g.room.is_none()).map(|h| h.key.place);
    let (taken, gone) = g.handoffs.step(new, visit, bound);
    for o in gone {
        info!("rtgi live: {:08X} visit {}: its kept room given up unused (the visit ended, or has the stock light)", o.place.cell, o.place.travels);
    }
    if let (Some(owned), Some(h)) = (taken, held) {
        g.room = Some(LiveRoom::new(owned, h.raw().id(), aids.transient));
    }
    // 8L, the full lane: the checks' verdicts back.
    let results: Vec<LaneResult> = g.verdicts.as_ref().map(|(_, r)| r.lock().unwrap_or_else(PoisonError::into_inner).try_iter().collect()).unwrap_or_default();
    let send = aids.full.is_some().then(|| {
        let (send, _) = g.verdicts.get_or_insert_with(|| {
            let (s, r) = mpsc::channel();
            (s, Mutex::new(r))
        });
        send.clone()
    });
    // The RT effects (rt_shadows.rs, behind their aid alone): the visit's room, for their bindings.
    // Published once the live updates made their buffers (their reservations first: the effects never
    // take the budget the visit's live updates need).
    if let Some(share) = share.as_deref_mut() {
        let made = g.room.as_ref().filter(|r| r.live.is_some());
        share.room = made.map(|r| (r.place, r.effects.clone()));
        share.parts = made.and_then(|r| r.parts.as_ref().map(|w| w.slot.clone()));
        share.budget = Some(budget.clone());
    }
    let (Some(room), Some(held)) = (g.room.as_mut(), held) else { return };
    if room.lane.state != LaneState::Off {
        lane_step(room, &polled, &out, &results, &link, held, queue, &budget, now.volume.as_deref());
    }
    // 8L, the full lane: a refusal its guard asked for, by the refusal path (the closing's restore,
    // the entry's volume where the texture is dirty, 8a2's repairs), 8a2's batch size back.
    if let Some(cost) = room.lane.full.as_mut().and_then(|f| f.refuse_due.take()).filter(|_| room.lane.state == LaneState::On && room.live.is_some()) {
        let why = format!("its guard: a batch cost its frame more than {BUDGET_MS:.1} ms at a batch every {MOST_PACE} frames in {REFUSE_WINDOWS} windows running ({})", cost.text());
        room.refuse_lane(&why, &link, held, queue, &budget, now.volume.as_deref());
        room.give_back(device, queue, &budget, &mut g.workload);
    }
    if let Some(Some(t)) = g.stamps.as_mut() {
        if let Some((ms, _)) = t.poll().filter(|m| m.1 == room.workload) {
            room.batch_ms = Some(room.batch_ms.map_or(ms, |was| was + NEWER * (ms - was)));
        }
    }
    if let Some(step) = room.reading.as_mut().and_then(Reading::step) {
        let r = room.reading.take().expect("there is one");
        let at = format!("{:08X} visit {}", room.place.cell, room.place.travels);
        match (step, r.books.zip(send)) {
            (Ok((copy, words)), Some((books, send))) => judge_lane(at, room.place, r.as_entry, books, r.atlas, copy, words, now.volume.clone(), counts.clone(), send),
            (Err(why), Some((books, send))) => {
                warn!("rtgi live: check: {at} {}: INCOMPLETE ({why})", lane_label(books.check));
                let _ = send.send(LaneResult { place: room.place, check: books.check, status: CheckStatus::Incomplete });
            }
            (Ok((copy, words)), None) => judge(at, r.round, r.as_entry, r.torch, r.atlas, copy, words, now.volume.clone(), counts.clone()),
            (Err(why), None) => warn!("rtgi live: check: {at} round {}: INCOMPLETE ({why})", r.round),
        }
    }
    if room.live.is_none() {
        let covered = visit.is_some_and(|v| v.1 == Phase::Published);
        let failed = if room.making.is_some() {
            let made = room.made(covered, &mut g.workload);
            if made.as_ref().is_some_and(Result::is_ok) {
                link.lock().quiet_since.get_or_insert_with(Instant::now);
                if room.lane.state == LaneState::On {
                    room.lane_ready(&link, held, device, queue, &budget, &mut g.workload, now.volume.as_deref(), aids.full);
                }
            }
            made.and_then(Result::err)
        } else {
            match link.lock().texture_kernel.clone() {
                None => None,
                Some(Ok(kernel)) => room.begin(kernel, held, device, &budget).err(),
                Some(Err(why)) => Some(format!("the kernel: {why}")),
            }
        };
        if let Some(why) = failed {
            warn!("{}: refused, {why}; the entry's light stays, no live updates in this visit", room.at());
            if let Some(share) = share.as_deref_mut() {
                (share.room, share.refused, share.parts) = (None, Some((room.place, why)), None);
            }
            g.room = None;
        }
        return;
    }
    window(room);
    publish(room, &link);
    // Paused: under the screen, F8 off, not lit.
    if !now.status.write {
        return;
    }
    // 8L, the full lane: a light with the Pip-Boy light does not wait for 8a2's round on: the
    // round is given up, and the closing sweep solves the whole room again.
    let full = room.lane.state == LaneState::On && room.lane.full.is_some();
    let mut given_up = false;
    // The light this frame goes by: a switch's closing light held until the room has it.
    let relit_now = pick(&mut room.closing_light, now.latest.as_ref(), room.place, room.light);
    if full && !room.rounds.between() {
        if let Some(relit) = relit_now.as_ref().filter(|r| r.torch && torch_taken(true, r.gen, now.bounce.0, now.bounce.1) && newer(r, room.place, room.light, room.refused, now.frame)) {
            info!("{}: transient: round {} (light {}) given up for light {}, the Pip-Boy light's; the closing sweep is to solve the whole room", room.at(), room.rounds.number, room.rounds.revision, relit.revision);
            room.rounds.abandon();
            room.round = None;
            link.lock().round_on = None;
            given_up = true;
            if let Some(f) = room.lane.full.as_mut() {
                f.abandoned = true;
            }
        }
    }
    if room.rounds.between() {
        // 8L: once the lane is refused, a light with the Pip-Boy light is no more taken.
        // ... nor one the Pip-Boy bounce switch was pressed after (off, or off and on again).
        let newer = relit_now.as_ref().filter(|r| newer(r, room.place, room.light, room.refused, now.frame) && !(room.lane.state == LaneState::Refused && r.torch) && torch_taken(r.torch, r.gen, now.bounce.0, now.bounce.1));
        if let Some(relit) = newer {
            let base = (room.rounds.revision == room.light).then_some(room.room_rev);
            match room.relight(relit, device, queue, &budget, &mut g.workload) {
                Ok(()) => {
                    room.refused = None;
                    room.window.lights += 1;
                    room.lights_taken += 1;
                    let begins = relit.torch && room.lane.full.as_ref().is_some_and(|f| f.lane.phase == LanePhase::Idle);
                    if full && begins {
                        room.full_size(true, &link, held, device, queue, &budget, &mut g.workload, now.volume.as_deref());
                    }
                    if full && room.lane.state == LaneState::On {
                        room.full_accept(relit, base, now.eye, &link);
                    }
                    // 8L: the texture is the entry's volume again (a refusal's re-upload): the
                    // entry's light needs no round.
                    if room.lane.restored && relit.as_entry && !relit.torch {
                        room.rounds.revision = room.light;
                    }
                }
                Err(why) => {
                    if room.refused.is_none_or(|r| r.0 != relit.revision) {
                        warn!("{}: light {} is refused, {why}; light {} stays, and it is tried again every {RETRY_FRAMES} frames", room.at(), relit.revision, room.light);
                    }
                    room.refused = Some((relit.revision, now.frame));
                    // 8L: the round given up for it is not left half done: a whole round of the
                    // light that stays is due (the given-up mark kept for a later takeover).
                    if given_up {
                        room.rounds.revision = u64::MAX;
                    }
                }
            }
        }
        // Before a round that is due, where one batch alone took too long: fewer points a batch; a
        // refusal is tried again before a later round, not every frame.
        if full && room.lane.state == LaneState::On {
            room.full_size(false, &link, held, device, queue, &budget, &mut g.workload, now.volume.as_deref());
        }
        // 8L, the full lane refused: 8a2's request, where its give-back was refused, tried again.
        if room.lane.state == LaneState::Refused {
            room.give_back(device, queue, &budget, &mut g.workload);
        }
        let due = room.rounds.revision != room.light;
        let idle = room.lane.full.as_ref().is_none_or(|f| f.lane.phase == LanePhase::Idle);
        if room.lane.state == LaneState::On {
            // 8L: an overrun latched, acted on before the next round: fewer points a batch, and the
            // lane refused where the room then takes more than its batches.
            if let Some((Sample::Fewer(points), ..)) = room.lane.over {
                match room.set_points(points, device, queue, &budget, &mut g.workload) {
                    Ok((per, batches)) => {
                        let (_, was, ms, frame) = room.lane.over.take().expect("latched");
                        info!("{}: transient: a batch of {was} points took {ms:.3} ms in frame {frame}, more than {BUDGET_MS:.1} ms: {per} points a batch from now on, {batches} batches", room.at());
                        room.lane.resize = None;
                    }
                    Err(why) => room.refuse_lane(&format!("fewer points a batch refused, {why}"), &link, held, queue, &budget, now.volume.as_deref()),
                }
            } else if let Some((next, was, ms)) = room.lane.resize.take().filter(|_| !full) {
                // A measure within the budget: the size it holds at the first frame's target.
                let per = room.live.as_ref().expect("made").batch_points();
                if next != per {
                    match room.set_points(next, device, queue, &budget, &mut g.workload) {
                        Ok((now_per, _)) => info!("{}: transient: batch size {per} -> {now_per} from a measured {ms:.3} ms (a batch of {was})", room.at()),
                        Err(why) => room.refuse_lane(&format!("another batch size refused, {why}"), &link, held, queue, &budget, now.volume.as_deref()),
                    }
                }
            }
            // A light's rebind may cap the batch below what was asked: the standard size with it.
            let live = room.live.as_ref().expect("made");
            if live.batch_points() < live.asked_points() {
                room.lane.standard = room.lane.standard.min(live.batch_points());
            }
            if let (LaneState::On, false, Err(why)) = (room.lane.state, full, lane_admits_at(live.points(), room.lane.standard)) {
                room.refuse_lane(&format!("after a change of the batches, {why}"), &link, held, queue, &budget, now.volume.as_deref());
            }
        }
        // 8a2's own rule for its rounds: with the lane off or refused, and the full lane's idle
        // rounds of a static light (its episodes keep the lane's rule).
        if (room.lane.state != LaneState::On || (full && idle)) && due && room.shrink_refused.is_none_or(|at| now.frame.wrapping_sub(at) >= RETRY_FRAMES) {
            match room.shrink(device, queue, &budget, &mut g.workload) {
                Ok(()) => room.shrink_refused = None,
                Err(why) => {
                    if room.shrink_refused.is_none() {
                        warn!("{}: fewer points a batch refused, {why}; tried again before a round {RETRY_FRAMES} frames on", room.at());
                    }
                    room.shrink_refused = Some(now.frame);
                }
            }
        }
    }
    if full {
        ring_copy(room, held, device, &mut ctx, &budget);
    }
    // 8L, the full lane: an episode frame, a sample of its guard whether it dispatches or not.
    let busy = full && room.lane.full.as_ref().is_some_and(|f| f.lane.phase != LanePhase::Idle);
    if busy {
        frame.episode = Some(EpisodeFrame { place: room.place, epoch: room.lane.epoch, dispatched: false, closed: false });
    }
    if aids.pace > 0.0 && room.last_batch.is_some_and(|t| t.elapsed().as_secs_f32() < aids.pace) {
        return;
    }
    if room.lane.state == LaneState::Refused && room.torch {
        return;
    }
    // 8L: the small variant's rounds take the lane's timing; the full lane's own dispatches below,
    // its idle rounds of a static light 8a2's.
    let lane = room.lane.state == LaneState::On && !full;
    if (lane || busy) && g.lane_stamps.is_none() {
        g.lane_stamps = Some(StampRing::new(device, queue, "rtgi_live_lane_stamps").map_err(|why| warn!("{}: transient: no timestamps ({why}); every active frame is one without", room.at())).ok());
    }
    if !lane && g.stamps.is_none() {
        g.stamps = Some(Stamps::new(device, queue));
    }
    if busy {
        // Its guard's pacing and probes: the dispatch alone is held back (the light was taken, the
        // checks polled, the timestamps drained above), and only where there is a batch to hold:
        // work to do, and no closing's seed waiting for the readback.
        // The order upload's bytes are admitted before the guard is asked: a batch that could not
        // go this frame takes no probe and is not counted as held back.
        let reading = room.reading.is_some();
        let words = room.live.as_ref().map_or(0, |l| 4 * u64::from(l.points()));
        let at = room.at();
        let Some(f) = room.lane.full.as_mut() else { return };
        let closing = f.lane.phase == LanePhase::Closing;
        let ready = f.lane.has_work() && !(aids.checks && closing && f.seed_due && reading);
        let write = match offer(&mut f.guard, ready, closing, || budget.reserve("live writes", words).map_err(|e| e.to_string())) {
            Offer::Nothing => return,
            Offer::Held => {
                room.window.paced += 1;
                return;
            }
            Offer::Refused(why) => {
                if f.upload_said != Some(f.lane.latest) {
                    f.upload_said = Some(f.lane.latest);
                    warn!("{at}: transient: order upload refused ({why}); nothing dispatched, tried next frame");
                }
                return;
            }
            Offer::Go(write) => write,
        };
        let stamps = g.lane_stamps.as_mut().and_then(Option::as_mut);
        let to = Dispatch { held, device, queue, budget: &budget, checks: aids.checks, frame: now.real, link: &link, counts: &counts, rtgi: &rtgi };
        if let Some(closed) = full_dispatch(room, write, stamps, &mut ctx, &to) {
            frame.dispatched(Path::Full);
            if let Some(e) = frame.episode.as_mut() {
                (e.dispatched, e.closed) = (true, closed.is_some());
            }
        }
        return;
    }
    // A closing's check awaited: 8a2 takes the room only once it says the room is whole (or not).
    if full && room.lane.full.as_ref().is_some_and(|f| f.awaiting.is_some()) {
        return;
    }
    let timed = matches!(g.stamps, Some(Some(_)));
    let live = room.live.as_ref().expect("made");
    let estimate = estimate_ms(live.batch_points(), room.owned().rays, room.lamps);
    // 8L: a batch a real frame, gated on its own raw span.
    let budget_batches = if aids.pace > 0.0 || lane { 1 } else { per_frame(room.batch_ms, timed, estimate) };
    let Some(turn) = room.rounds.turn(room.light, budget_batches) else { return };
    if turn.first {
        // The order and the seed are staged by the queue: admitted, and held to their submit; an order
        // the budget refuses stays the last one.
        let words = 4 * u64::from(live.points());
        let staged = |what| budget.reserve(what, words).ok();
        if let Some(eye) = now.eye.filter(|eye| room.from.is_none_or(|from| (*eye - from).dot(*eye - from) > MOVED * MOVED)) {
            if let Some(write) = staged("live writes") {
                if let Err(why) = live.set_order(queue, &nearest(room.owned().kept().points().positions(), eye)) {
                    error!("{}: {why}; no live updates in this visit", room.at());
                    g.room = None;
                    // As any room let go: what the main world was told of it goes with it (#8342).
                    let mut s = link.lock();
                    (s.round_on, s.shown) = (None, None);
                    return;
                }
                queue.on_submitted_work_done(move || drop(write));
                room.from = Some(eye);
            }
        }
        // The check: every word set to a mark the kernel never writes, so that a point left out shows.
        let seed = (aids.checks && room.reading.is_none()).then(|| staged("live check seed")).flatten();
        room.seeded = seed.is_some();
        if let Some(write) = seed {
            let words: Vec<u8> = (0..live.points()).flat_map(|_| SEED.to_le_bytes()).collect();
            queue.write_buffer(live.out(), 0, &words);
            queue.on_submitted_work_done(move || drop(write));
        }
        room.round = Some(Round { began: Instant::now(), batches: 0, frames: 0 });
        info!("{}: round {} begins: light {}, {} batches", room.at(), room.rounds.number, room.light, live.batches());
    }
    let n = turn.batches.end - turn.batches.start;
    let encoder = ctx.command_encoder();
    if lane {
        // Registered before the dispatch: a frame with no slot is one without a timestamp.
        let count = live.batch_points().min(live.points().saturating_sub(turn.batches.start * live.batch_points()));
        let tag = LaneTag { place: room.place, frame: now.real, per: live.batch_points(), count, workload: room.workload, round: room.rounds.number, light: room.light, epoch: room.lane.epoch, full: None };
        let ring = g.lane_stamps.as_mut().and_then(Option::as_mut);
        match ring.and_then(|r| r.take().map(move |slot| (r, slot))) {
            Some((ring, slot)) => {
                live.encode(encoder, turn.batches.start, Some(ring.writes(slot, true, true)));
                ring.resolve(encoder, slot, tag);
            }
            None => {
                live.encode(encoder, turn.batches.start, None);
                room.lane.gate.record(now.real, None);
                lane_line!("{}: transient: frame {}: a batch of {} points (round {}, light {}), GPU no timestamp (no slot free)", room.at(), now.real, tag.per, tag.round, tag.light);
            }
        }
        if room.torch {
            room.lane.texture_torch = true;
            room.lane.torch_rounds += u32::from(turn.first);
        }
    } else {
        let stamps = g.stamps.as_mut().and_then(Option::as_mut).filter(|s| s.free());
        for (i, batch) in turn.batches.clone().enumerate() {
            live.encode(encoder, batch, stamps.as_ref().and_then(|s| s.writes(i as u32, n)));
        }
        if let Some(s) = stamps {
            s.resolve(encoder, n, room.workload);
        }
    }
    frame.dispatched(if lane { Path::Small } else { Path::Round });
    // 8L: any write ends a re-upload's standing, and counts in the window after a closing round
    // (8a2's batches after a refusal too). Nothing of it with the lane off.
    room.lane.restored = false;
    room.lane.count_batches(n);
    counts.add(Count::Batches, u64::from(n));
    rtgi.add(Did::Dispatch, u64::from(n));
    room.window.batches += n;
    room.second.1 += n;
    room.last_batch = Some(Instant::now());
    let round = room.round.as_mut().expect("begun");
    (round.batches, round.frames) = (round.batches + n, round.frames + 1);
    {
        let mut s = link.lock();
        s.quiet_since = Some(Instant::now());
        s.round_on = (!turn.last).then_some((room.place, room.rounds.number));
    }
    if !turn.last {
        return;
    }
    let round = room.round.take().expect("begun");
    counts.add(Count::Rounds, 1);
    // 8L: a whole round in the room's light: no round given up is left to repair.
    if let Some(f) = room.lane.full.as_mut() {
        f.abandoned = false;
    }
    room.window.rounds += 1;
    let gpu_ms = room.batch_ms.map_or_else(|| format!("{estimate:.2} ms a batch estimated"), |ms| format!("{ms:.2} ms a batch measured"));
    let what = now.latest.as_ref().filter(|r| r.revision == room.light).map_or(String::new(), |r| format!(" ({}, {} lamps)", r.why.text(), r.lamps));
    info!(
        "{}: round {}: light {}{}{what}, {} points in {} batches over {} frames, {:.1} ms from its first batch to its last, GPU {gpu_ms}; {} frames after the light was accepted",
        room.at(),
        room.rounds.number,
        room.light,
        if room.as_entry { " (the entry's)" } else { "" },
        live.points(),
        round.batches,
        round.frames,
        round.began.elapsed().as_secs_f64() * 1e3,
        // The same frame count the light's acceptance took (Update's where 8L's aids keep it).
        now.real.wrapping_sub(room.accepted)
    );
    if room.lane.state != LaneState::Off {
        info!(
            "{}: transient: round {} (light {}, {} the Pip-Boy light) done in frame {}: {} batches over {} frames",
            room.at(),
            room.rounds.number,
            room.light,
            if room.torch { "with" } else { "without" },
            now.real,
            round.batches,
            round.frames
        );
        if !room.torch {
            room.lane.texture_torch = false;
            // The closing round: the gate line once its frames are read back, and the fixed quiet window.
            if std::mem::take(&mut room.lane.torch_rounds) > 0 {
                room.lane.gate_due.get_or_insert(0);
                room.lane.quiet.get_or_insert((Instant::now(), 0));
            }
        }
    }
    if !aids.checks {
        return;
    }
    if !room.seeded {
        warn!("rtgi live: check: {:08X} visit {} round {}: INCOMPLETE (a readback before it was still on its way as it began)", room.place.cell, room.place.travels, room.rounds.number);
        return;
    }
    match Reading::copy(room, held, device, ctx.command_encoder(), &budget) {
        Ok(r) => room.reading = Some(r),
        Err(why) => warn!("rtgi live: check: {:08X} visit {} round {}: INCOMPLETE ({why})", room.place.cell, room.place.travels, room.rounds.number),
    }
}

/// 8L, once a frame with the lane asked for (paused or not): its timestamps read back, each frame's
/// line and its count in the gate; any overrun latched, a refusal acted on at once; the gate line
/// once due and its frames are read back; the quiet window's line once it is over.
#[allow(clippy::too_many_arguments)]
fn lane_step(room: &mut LiveRoom, polled: &[(LaneTag, Option<f32>)], out: &[LaneTag], results: &[LaneResult], link: &Link, held: &Held, queue: &wgpu::Queue, budget: &Budget, volume: Option<&SolvedVolume>) {
    let place = room.place;
    for r in results.iter().filter(|r| r.place == place) {
        full_result(room, r.check, r.status);
    }
    {
        for &(tag, ms) in polled {
            if tag.place != room.place {
                continue;
            }
            if lines() {
                let span = match ms {
                    None => "no timestamp (its read back failed)".to_string(),
                    Some(m) if !plausible(tag.count, m) => format!("{m:.3} ms, no measure of it (under {FLOOR_MS} ms for {} points: it ran beside earlier work): counted without a timestamp", tag.count),
                    Some(m) => format!("{m:.3} ms"),
                };
                match tag.full {
                    Some([r, f, c]) => lane_line!("{}: transient: frame {}: a batch of {} points (light {}: {r} ring, {f} far, {c} closing), GPU {span}", room.at(), tag.frame, tag.count, tag.light),
                    None => lane_line!("{}: transient: frame {}: a batch of {} points (round {}, light {}), GPU {span}", room.at(), tag.frame, tag.count, tag.round, tag.light),
                }
            }
            // An implausible measure counts as none, and moves nothing.
            let ms = ms.filter(|m| plausible(tag.count, *m));
            if tag.epoch == room.lane.epoch {
                room.lane.gate.record(tag.frame, ms);
            }
            if let (Some(ms), LaneState::On) = (ms, room.lane.state) {
                let small = room.lane.full.is_none();
                // A measure of another workload says nothing of the points a batch now, unless it
                // was already the fewest. The full lane's are diagnostics alone: its guard on whole
                // frames paces and refuses it, never one sample (the gate still counts them).
                let sample = enforced(!small, lane_sample(tag.per, ms));
                if sample == Sample::Refuse || tag.workload == room.workload {
                    room.lane.latch(sample, tag.per, ms, tag.frame);
                }
                // Within the budget, of this workload: the size the measure holds (growth from a
                // measure alone; an overrun latched outranks it).
                if small && sample == Sample::Fine && tag.workload == room.workload {
                    room.lane.resize = lane_next_points(room.lane.standard, tag.count, ms).map(|next| (next, tag.count, ms));
                }
            }
        }
    }
    let out: Vec<LaneTag> = out.iter().copied().filter(|t| t.place == room.place).collect();
    if let (LaneState::On, Some((Sample::Refuse, per, ms, frame))) = (room.lane.state, room.lane.over) {
        room.refuse_lane(&format!("a batch of {per} points took {ms:.3} ms of GPU in frame {frame}, more than {BUDGET_MS:.1} ms"), link, held, queue, budget, volume);
    }
    if let Some(waited) = room.lane.gate_due {
        let epoch = room.lane.epoch;
        if !out.iter().any(|t| t.epoch == epoch) || waited >= DRAIN_FRAMES {
            room.gate_line(&out);
        } else {
            room.lane.gate_due = Some(waited + 1);
        }
    }
    if let Some((since, batches)) = room.lane.quiet.filter(|q| q.0.elapsed().as_secs_f32() >= QUIET) {
        info!("{}: transient: in the {QUIET:.0} s after the closing round ({:.1} s): {batches} batches", room.at(), since.elapsed().as_secs_f32());
        room.lane.quiet = None;
    }
    let at = room.at();
    if let Some(f) = room.lane.full.as_mut() {
        for c in &mut f.closes {
            if c.drain.as_mut().is_some_and(|d| d.step(polled, &out)) {
                c.v.gate = c.drain.take().map(|d| GateSummary::of(&d.gate));
            }
            if c.v.quiet.is_none() && c.opened.elapsed().as_secs_f32() >= QUIET {
                info!("{at}: transient: the {QUIET:.0} s after the closing sweep (light {}): {} batches", c.light, c.batches);
                c.v.quiet = Some(c.batches);
            }
        }
        f.closes.retain(|c| match verdict_line(c.v) {
            Some(line) => {
                info!("{at}: transient verdict: {line} (light {})", c.light);
                false
            }
            None => true,
        });
    }
}

/// 8L, the full lane: a check's verdict back, matched by its light: a ring's to its episode and to
/// the closes that wait for it; a closing's to its close, and, while 8a2 is held for it, the
/// room's: a PASS settles the union and gives 8a2 the room in that light; anything else leaves a
/// whole round of 8a2 due (or, in a new episode, the next closing to solve the whole room).
fn full_result(room: &mut LiveRoom, check: LaneCheck, status: CheckStatus) {
    let at = room.at();
    let (light, phase) = (room.light, room.lane.full.as_ref().map(|f| f.lane.phase));
    let Some(f) = room.lane.full.as_mut() else { return };
    match check {
        LaneCheck::Ring { light: of } => {
            if let Some((_, s)) = f.ring.as_mut().filter(|r| r.0 == of) {
                *s = Some(status);
            }
            for c in f.closes.iter_mut().filter(|c| c.ring_light == Some(of)) {
                (c.v.ring, c.v.ring_awaited, c.ring_light) = (Some(status), false, None);
            }
        }
        LaneCheck::Closing { light: of } => {
            for c in f.closes.iter_mut().filter(|c| c.light == of) {
                c.v.check = Some(status);
            }
            if f.awaiting != Some(of) {
                return;
            }
            f.awaiting = None;
            let idle = phase == Some(LanePhase::Idle);
            match (status == CheckStatus::Pass, idle) {
                (true, true) => {
                    f.lane.settle();
                    f.abandoned = false;
                    if light == of {
                        room.rounds.revision = of;
                    }
                }
                // A new episode began: the union stays (more work, never less).
                (true, false) => {}
                (false, true) => {
                    f.lane.settle();
                    info!("{at}: transient: the closing of light {of} not passed ({}): a whole round of 8a2 solves the room again", status.text());
                }
                (false, false) => f.lane.whole = true,
            }
        }
    }
}

/// 8L, the full lane: a ring's check waiting for the one readback, taken once that is free and
/// while the ring's light is still the lane's (its books as they are then: every point dispatched
/// since the seed, the ring's points).
fn ring_copy(room: &mut LiveRoom, held: &Held, device: &wgpu::Device, ctx: &mut RenderContext, budget: &Budget) {
    let Some(f) = room.lane.full.as_ref() else { return };
    let Some(light) = f.ring_due.filter(|l| *l == f.lane.latest && f.lane.phase == LanePhase::Episode && room.reading.is_none()) else { return };
    let books = LaneBooks { check: LaneCheck::Ring { light }, written: f.lane.since_seed.clone(), must: f.lane.ring_mask() };
    let at = room.at();
    let copied = Reading::copy(room, held, device, ctx.command_encoder(), budget);
    let f = room.lane.full.as_mut().expect("there is one");
    f.ring_due = None;
    match copied {
        Ok(mut r) => {
            r.books = Some(books);
            f.ring = Some((light, None));
            room.reading = Some(r);
        }
        Err(why) => {
            warn!("rtgi live: check: {} ring (light {light}): INCOMPLETE ({why})", &at["rtgi live: ".len()..]);
            f.ring = Some((light, Some(CheckStatus::Incomplete)));
        }
    }
}

/// 8L, the full lane: the verdict's words once its closing check, its gate and its quiet window
/// are all in (and its episode's ring check, where one was taken). The budget: FAIL on any measured
/// frame over 1.0 ms; INCONCLUSIVE where none is over but some active frame has no measure (a batch
/// first in its frame can run beside the frame before's last work, and its beginning timestamp
/// then lands late: the gate is not loosened for it); PASS only with every frame measured and none
/// over. The verdict: FAIL on a check not passed (or not asked for), a batch in the window or the
/// budget failed; INCONCLUSIVE where only the budget is; PASS otherwise.
pub(super) fn verdict_line(v: Pending) -> Option<String> {
    let (Some(check), Some(g), Some(quiet)) = (v.check, v.gate, v.quiet) else { return None };
    if v.ring_awaited {
        return None;
    }
    let ring = v.ring.unwrap_or(if check == CheckStatus::NotAsked { CheckStatus::NotAsked } else { CheckStatus::Incomplete });
    let budget = if g.over > 0 {
        "FAIL"
    } else if g.missing > 0 || g.measured == 0 {
        "INCONCLUSIVE"
    } else {
        "PASS"
    };
    let verdict = if !ring.fine() || !check.fine() || quiet > 0 || budget == "FAIL" { "FAIL" } else { budget };
    Some(format!(
        "{verdict}: ring check {}, closing check {}, budget {budget} ({} of {} without a measure, {} over {BUDGET_MS:.1} ms, max {:.3} ms), quiet {quiet} batches",
        ring.text(),
        check.text(),
        g.missing,
        g.active,
        g.over,
        g.most
    ))
}

/// 8L, the full lane: what a frame's dispatch goes by.
struct Dispatch<'a> {
    held: &'a Held,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    budget: &'a Budget,
    checks: bool,
    frame: u32,
    link: &'a Link,
    counts: &'a LiveCounts,
    rtgi: &'a RtgiCounts,
}

/// 8L, the full lane, a frame with work (between submitted frames: the last frame's batches saw
/// their order): one batch of the lane's proposal; none dispatched (nothing to do, a readback in
/// the way, a refused upload), or one, and the light of the closing it ended. Its order uploaded
/// (`write`, its staging admitted by the caller before the guard was asked), the seed written where one is due, the batch encoded with a timestamp
/// slot registered before it; then, and only then, the books commit it (a refused upload changes
/// nothing, tried next frame). Its lines: the light's first batch, the ring done, the sweep done, the closing done
/// (its check, the gate due, the fixed quiet window, 8a2's rounds set to the static light).
fn full_dispatch(room: &mut LiveRoom, write: Reservation, stamps: Option<&mut StampRing<LaneTag>>, ctx: &mut RenderContext, to: &Dispatch) -> Option<Option<u64>> {
    let at = room.at();
    let (place, frame) = (room.place, to.frame);
    let live = room.live.as_ref().expect("made");
    let f = room.lane.full.as_mut()?;
    let closing = f.lane.phase == LanePhase::Closing;
    // A closing's check takes the one readback: it waits for one still on its way.
    if to.checks && closing && f.seed_due && room.reading.is_some() {
        return None;
    }
    let p = f.lane.propose(live.batch_points())?;
    let words = 4 * u64::from(live.points());
    // The upload's bytes were admitted before the guard was asked (`write`).
    let uploaded = live.set_order(to.queue, &p.order).map(|()| write);
    let write = match uploaded {
        Ok(w) => w,
        Err(why) => {
            if f.upload_said != Some(f.lane.latest) {
                f.upload_said = Some(f.lane.latest);
                warn!("{at}: transient: order upload refused ({why}); nothing dispatched, tried next frame");
            }
            return None;
        }
    };
    to.queue.on_submitted_work_done(move || drop(write));
    if std::mem::take(&mut f.seed_due) {
        // The check: every word set to a mark the kernel never writes, before the first batch.
        f.seeded = to.checks
            && to.budget.reserve("live check seed", words).ok().is_some_and(|write| {
                let seed: Vec<u8> = (0..live.points()).flat_map(|_| SEED.to_le_bytes()).collect();
                to.queue.write_buffer(live.out(), 0, &seed);
                to.queue.on_submitted_work_done(move || drop(write));
                true
            });
    }
    let per = live.batch_points();
    let tag = LaneTag { place, frame, per, count: p.dispatched.len() as u32, workload: room.workload, round: room.rounds.number, light: f.lane.latest, epoch: room.lane.epoch, full: Some([p.ring, p.far, p.closing]) };
    let encoder = ctx.command_encoder();
    match stamps.and_then(|r| r.take().map(move |slot| (r, slot))) {
        Some((ring, slot)) => {
            live.encode(encoder, 0, Some(ring.writes(slot, true, true)));
            ring.resolve(encoder, slot, tag);
        }
        None => {
            live.encode(encoder, 0, None);
            room.lane.gate.record(frame, None);
            lane_line!("{at}: transient: frame {frame}: a batch of {per} points (light {}: {} ring, {} far, {} closing), GPU no timestamp (no slot free)", tag.light, p.ring, p.far, p.closing);
        }
    }
    room.lane.texture_torch |= f.lane.torch;
    let (ring_n, far_n, far_set) = (p.ring, p.far, f.lane.far_left);
    let done = f.lane.commit(p);
    let n = f.lane.points();
    // Any write ends a re-upload's standing and counts in every open window.
    room.lane.restored = false;
    room.lane.count_batches(1);
    let f = room.lane.full.as_mut()?;
    to.counts.add(Count::Batches, 1);
    to.rtgi.add(Did::Dispatch, 1);
    room.window.batches += 1;
    room.second.1 += 1;
    room.last_batch = Some(Instant::now());
    // 8a2's next round makes its own order again.
    room.from = None;
    to.link.lock().quiet_since = Some(Instant::now());
    if let Some(c) = f.closing.as_mut() {
        c.1 += 1;
    }
    let light = f.lane.latest;
    if let Some((_, accepted)) = f.first.filter(|x| x.0 == light && f.lane.torch) {
        f.first = None;
        lane_line!(
            "{at}: transient: light {light} (accepted in frame {accepted}) first batch in frame {frame}, {} frames after: {ring_n} ring points, {far_n} far points; ring {} ids, far set {far_set} points",
            frame.wrapping_sub(accepted),
            f.lane.ring.len()
        );
    }
    let mut books = None;
    let mut closed = None;
    if done.ring_done {
        room.window.rings += 1;
        lane_line!("{at}: transient: ring of light {light} done in frame {frame}{}", if f.lane.far_left > 0 { format!("; the far sweep unfinished: {} far points left, cursor {} of {n}", f.lane.far_left, f.lane.cursor) } else { String::new() });
        if f.lane.far_left > 0 {
            to.link.lock().sweep_open = Some((place, f.lane.far_left, f.lane.cursor, n));
        }
        if to.checks && !std::mem::replace(&mut f.ring_checked, true) {
            if f.seeded {
                // Copied at the end of this dispatch where the one readback is free, else once it is.
                f.ring_due = Some(light);
            } else {
                warn!("rtgi live: check: {} ring (light {light}): INCOMPLETE (no seed before the episode's first batch)", &at["rtgi live: ".len()..]);
                f.ring = Some((light, Some(CheckStatus::Incomplete)));
            }
        }
    }
    if let Some(b) = done.sweep_done {
        room.window.sweeps += 1;
        lane_line!(
            "{at}: transient: sweep done in frame {frame}: every point at light {light}, {} frames, {} passes, {} lights during it of which {} turned, {} far points served after the first turn",
            b.frames,
            f.lane.passes - b.passes,
            b.lights,
            b.turned,
            b.served
        );
        s_clear_sweep(to.link, place);
    }
    if done.closing_done {
        let (light, frames) = f.closing.take().unwrap_or((light, 0));
        closed = Some(light);
        let touched = f.lane.must.iter().filter(|m| **m).count();
        info!("{at}: transient: closing sweep done in frame {frame}: {touched} points in {frames} frames");
        let check = if !to.checks {
            Some(CheckStatus::NotAsked)
        } else if f.seeded && room.reading.is_none() {
            books = Some(LaneBooks { check: LaneCheck::Closing { light }, written: f.lane.since_seed.clone(), must: f.lane.must.clone() });
            None
        } else {
            warn!("rtgi live: check: {} closing (light {light}): INCOMPLETE (no seed before its first batch, or a readback still on its way)", &at["rtgi live: ".len()..]);
            Some(CheckStatus::Incomplete)
        };
        // Its own verdict: its episode's ring check, its frames' timestamps frozen in an epoch of
        // their own, its own fixed window.
        let (ring, ring_light) = match f.ring {
            Some((l, None)) => (None, Some(l)),
            Some((_, s)) => (s, None),
            None => (None, None),
        };
        let drain = Departing { at: at.clone(), place, epoch: room.lane.epoch, gate: std::mem::take(&mut room.lane.gate), waited: 0, closed: true, guard: None };
        room.lane.epoch = room.lane.epoch.wrapping_add(1);
        let v = Pending { check, ring, ring_awaited: ring_light.is_some(), gate: None, quiet: None };
        f.closes.push(Close { light, ring_light, v, drain: Some(drain), opened: Instant::now(), batches: 0 });
        room.lane.texture_torch = false;
        match check {
            // Checked: 8a2 waits for its verdict before taking the room in its light.
            None => f.awaiting = Some(light),
            // Not asked: the books say every point is in the static light again.
            Some(CheckStatus::NotAsked) => {
                f.lane.settle();
                f.abandoned = false;
                room.rounds.revision = room.light;
            }
            // No check to be had: a whole round of 8a2 solves the room again.
            Some(_) => f.lane.settle(),
        }
        s_clear_sweep(to.link, place);
    }
    if let Some(books) = books {
        let what = lane_label(books.check);
        match Reading::copy(room, to.held, to.device, ctx.command_encoder(), to.budget) {
            Ok(mut r) => {
                r.books = Some(books);
                room.reading = Some(r);
            }
            Err(why) => {
                warn!("rtgi live: check: {} {what}: INCOMPLETE ({why})", &at["rtgi live: ".len()..]);
                full_result(room, books.check, CheckStatus::Incomplete);
            }
        }
    }
    // The ring's snapshot on its completing dispatch, the readback free.
    ring_copy(room, to.held, to.device, ctx, to.budget);
    Some(closed)
}

/// Seconds between two snapshots of the room for the debug line.
const SHOWN_SECS: f32 = 0.25;

/// The room for the debug line (entry.rs `debug_line`), every [`SHOWN_SECS`]: its batches, the
/// round on, the transient lane's state, lights taken, batches in the last whole second and pace.
fn publish(room: &mut LiveRoom, link: &Link) {
    if room.second.0.elapsed().as_secs_f32() >= 1.0 {
        (room.per_second, room.second) = (room.second.1, (Instant::now(), 0));
    }
    if room.shown_at.is_some_and(|t| t.elapsed().as_secs_f32() < SHOWN_SECS) {
        return;
    }
    room.shown_at = Some(Instant::now());
    let Some(live) = room.live.as_ref() else { return };
    let lane = match (room.lane.state, room.lane.full.as_ref()) {
        (LaneState::Off, _) => "off",
        (LaneState::Refused, _) => "refused",
        (LaneState::On, None) => "small variant",
        (LaneState::On, Some(f)) => match f.lane.phase {
            LanePhase::Idle => "idle",
            LanePhase::Episode => "episode",
            LanePhase::Closing => "closing",
        },
    };
    let pace = room.lane.full.as_ref().map_or(1, |f| f.guard.pace);
    let round = (!room.rounds.between()).then_some(room.rounds.number);
    let shown = RoomShown { place: room.place, points: live.points(), per: live.batch_points(), batches: live.batches(), round, lane, lights: room.lights_taken, per_second: room.per_second, pace };
    link.lock().shown = Some(shown);
}

/// Every [`WINDOW`] seconds a line of what the room did in them (its batches and rounds, the lights
/// it took; of the transient lane the rings and sweeps done and the frames paced): with the lines
/// aid off, what a player's log says of an episode.
fn window(room: &mut LiveRoom) {
    let w = room.window;
    if w.since.elapsed().as_secs_f32() >= WINDOW {
        info!("{}: the last {WINDOW:.0} s: {} batches, {} rounds, {} lights taken, {} rings done, {} sweeps done, {} frames paced", room.at(), w.batches, w.rounds, w.lights, w.rings, w.sweeps, w.paced);
        room.window = Window::new();
    }
}

#[cfg(test)]
mod guard_tests {
    //! The full lane's guard summaries through the render world's own hand-over ([`guard_on`],
    //! [`freeze_on_travel`]): each to its epoch's drain.

    use super::*;

    fn place() -> Place {
        Place { cell: 0x0010_4C7A, travels: 0, game: Some(7) }
    }

    fn frame(epoch: u32, closed: bool) -> EpisodeFrame {
        EpisodeFrame { place: place(), epoch, dispatched: true, closed }
    }

    /// A closing done, as the dispatch pushes it: its drain of the epoch before the dispatch moved
    /// it on, no summary yet.
    fn close(epoch: u32, light: u64) -> Close {
        let drain = Departing { at: String::new(), place: place(), epoch, gate: Gate::default(), waited: 0, closed: true, guard: None };
        Close { light, ring_light: None, v: Pending::default(), drain: Some(drain), opened: Instant::now(), batches: 0 }
    }

    fn tag(frame: u32, epoch: u32) -> LaneTag {
        LaneTag { place: place(), frame, per: 64, count: 64, workload: 1, round: 0, light: 1, epoch, full: Some([64, 0, 0]) }
    }

    fn summary(c: &Close) -> Option<u32> {
        c.drain.as_ref().and_then(|d| d.guard).map(|s| s.frames)
    }

    /// Two closings pending with late stamps, then a travel: each closing's summary reaches its own
    /// drain at its closing frame (the epoch taken before the dispatch), the episode on is frozen
    /// for the room's own drain, and the late stamps go to their epochs' gates.
    #[test]
    fn the_guard_summaries_reach_their_drains() {
        let mut f = Full::new(1, 100);
        for _ in 0..10 {
            guard_on(&mut f, "", frame(0, false), Some(10.0));
        }
        f.closes.push(close(0, 2));
        guard_on(&mut f, "", frame(0, true), Some(10.0));
        for _ in 0..5 {
            guard_on(&mut f, "", frame(1, false), Some(10.0));
        }
        f.closes.push(close(1, 4));
        guard_on(&mut f, "", frame(1, true), Some(10.0));
        for _ in 0..3 {
            guard_on(&mut f, "", frame(2, false), Some(10.0));
        }
        assert_eq!((summary(&f.closes[0]), summary(&f.closes[1])), (Some(11), Some(6)), "each closing's own, at its closing frame");
        let z = freeze_on_travel(Some(&mut f), "").expect("the episode on, for the room's own drain");
        assert_eq!((z.0, z.1.frames), (2, 3));
        assert_eq!((summary(&f.closes[0]), summary(&f.closes[1])), (Some(11), Some(6)), "the travel takes nothing of theirs");
        let mut drains: Vec<Departing> = std::mem::take(&mut f.closes).into_iter().filter_map(|c| c.drain).collect();
        let out = [tag(30, 0), tag(31, 1)];
        assert!(drains.iter_mut().all(|d| !d.step(&[], &out)), "both wait for their late stamps");
        let polled = [(tag(30, 0), Some(0.2)), (tag(31, 1), Some(0.3))];
        assert!(drains.iter_mut().all(|d| d.step(&polled, &[])));
        assert_eq!((drains[0].gate.spans.clone(), drains[1].gate.spans.clone()), (vec![(30, 0.2)], vec![(31, 0.3)]));
        assert_eq!(drains.iter().map(|d| d.guard.map(|s| s.frames)).collect::<Vec<_>>(), vec![Some(11), Some(6)]);
    }

    /// A summary frozen by a sample of another epoch, and one frozen at a travel, go to a pending
    /// drain of their epoch where there is one.
    #[test]
    fn a_frozen_summary_finds_its_drain() {
        let mut f = Full::new(1, 100);
        for _ in 0..4 {
            guard_on(&mut f, "", frame(0, false), Some(10.0));
        }
        f.closes.push(close(0, 2));
        guard_on(&mut f, "", frame(1, false), Some(10.0));
        assert_eq!(summary(&f.closes[0]), Some(4), "frozen by the next epoch's sample");
        f.closes.push(close(1, 3));
        assert_eq!(freeze_on_travel(Some(&mut f), ""), None, "its epoch's drain took it");
        assert_eq!(summary(&f.closes[1]), Some(1));
        assert_eq!(freeze_on_travel(Some(&mut f), ""), None, "nothing since");
        assert_eq!(freeze_on_travel(None, ""), None);
    }
}
