//! Live updates of the bounce light in play (#3009, docs/design/rtgi-live.md) [design], an
//! engineering choice, not the original game's, and a home-grown one: after a room is lit on its
//! entry, a lamp switched, moved or recoloured lights it again on the GPU, written into the volume's
//! texture in place; nothing is done while the room is settled. **Off unless asked for**: on with the
//! entry's developer aid (`NVF_PLAY_DEBUG_RTGI_ENTRY=1`), `NVF_PLAY_DEBUG_RTGI_LIVE=0` leaves the
//! entry's light alone for comparison. With the entry off nothing here exists.
//!
//! The way: the device's answer apart from the entry's (device.rs `live_writes`, a refusal takes the
//! live updates away alone); the entry's thread keeps its room (`WgpuWaves::keeping`) and hands it to
//! the render world alone ([`Owned`]), which owns it and gives it up through `Kept::retire`; the
//! texture made with the usages the kernel needs (5b's `RtgiRequest::written_live`); in the main
//! world each frame the light walked and held against the last accepted ([`watch`]), an accepted one
//! packed off the frame and handed on ([`Relit`]); in the render world one system before the cameras
//! ([`render`]) that writes rounds of it ([`rounds`]); the test aid's readback ([`check`]).

use super::visit::Phase;
use super::{Entry, INTERIOR};
use crate::rtgi_collect::assemble::light_of;
use crate::rtgi_collect::capture::{CaptureLimits, LightSeen, Lighting};
use crate::rtgi_volume::{Place, RtgiRequest};
use bevy::camera::visibility::VisibilitySystems;
use bevy::diagnostic::FrameCount;
use bevy::prelude::*;
use bevy::tasks::{futures::check_ready, AsyncComputeTaskPool, Task};
use nvf_rtgi::V3;
use nvf_rtgi_live::{Kept, PackedLight};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use watch::{Change, Clock, Torch, TorchWatch, Watch};

mod check;
mod frame_gpu;
mod guard;
mod render;
mod rounds;
mod stamps;
mod watch;

/// The live updates' switch (on with the entry's, `0` off); the test aids: the check, and a lamp
/// switched off and on again.
const AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE";
const CHECK_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_CHECK";
const LAMP_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_LAMP";
/// Test aid: seconds between two batches of a round (a round made to last, for a travel in it).
const PACE_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_PACE";
/// Test aid: `<cell>`: once, the travel the console's `coc <cell>` makes, as soon as a round has
/// recorded its first batch and is unfinished (a travel in the middle of a round).
const TRAVEL_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_TRAVEL";
/// 8L's transient lane [design]: `1` puts the real Pip-Boy light in the live light (never the
/// entry's), the small variant: whole rounds a batch a real frame, in rooms of at most four
/// batches; `full` the full lane: a near ring, a far sweep and a closing sweep, a batch a real
/// frame, in rooms of any size.
const TRANSIENT_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_TRANSIENT";
/// Test aid: `<batches>` (an integer, 1 and more): the full lane's near ring, in batches (default
/// [`rounds::RING_BATCHES`]).
const RING_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_RING";
/// Test aid: `<x>` (0 < x <= 4): the Pip-Boy light's bounce scaled, its colour times x before packing.
const GAIN_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_GAIN";
/// Test aid: `<on>[:<off>]`: the real Pip-Boy light switched on, and off, those seconds after the
/// first visit is shown lit (once a run; with the lane off too, for a matched control run).
const TORCH_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_TORCH";
/// Test aid: `<deg/s>[@<start>[+<secs>]]`: the player turned (default for 1 s, from the torch aid's
/// switch-on, else from the first visit shown lit).
const TURN_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_TORCH_TURN";
/// Test aid: `1`: a whole-frame GPU interval of every real frame in a 30 s window (5 s before the
/// torch aid's switch-on to 25 s after; else the first 30 s shown lit), in both arms of a comparison.
const FRAME_GPU_AID: &str = "NVF_PLAY_DEBUG_RTGI_FRAME_GPU";
/// With the transient lane on, the play-test key that switches the Pip-Boy bounce alone off and on
/// (F8 switches the whole bounce light). F7: F9 is the game's Quick Load by default (its
/// `QuickLoad` binding, scan code 0x43), F10 the developer menu, F12 the screenshot.
const BOUNCE: KeyCode = KeyCode::F7;
const BOUNCE_NAME: &str = "F7";
/// Test aid: `1`: the lines said for each batch and each light of an episode (the batch lines of
/// both lanes, the full lane's first batch, ring done, during the sweep, the ring starting again,
/// sweep done, and the main world's acceptance of a turned, moved, rested or re-powered Pip-Boy
/// light). Without it they are not said: a line costs the render thread about half a millisecond
/// [observed: VM 4080 SUPER, diag-2026-11-27 RESULT.md], and they came about 1.7 a frame in an
/// episode. What they stand for still happens; the per-window line counts it.
const LINES_AID: &str = "NVF_PLAY_DEBUG_RTGI_LIVE_LINES";

/// [`TRAVEL_AID`]'s cell, until it has travelled.
#[derive(Resource)]
struct TravelAid(Option<String>);

/// With the entry's aid on: on unless its own says `0`.
pub(super) fn wanted() -> bool {
    crate::dev_aids::var(AID).as_deref() != Some("0")
}

fn checks() -> bool {
    crate::dev_aids::var(CHECK_AID).as_deref() == Some("1")
}

/// [`LINES_AID`], read once.
pub(super) fn lines() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::dev_aids::var(LINES_AID).as_deref() == Some("1"))
}

/// Whether a light's acceptance line is said: always, but for the frequent changes of the Pip-Boy
/// light (turned, moved, rested, its power), which only with [`LINES_AID`] (`lines`). A lamp that
/// came or went, the Pip-Boy light's coming and going, and the entry's light again stay said.
fn acceptance_said(why: Change, as_entry: bool, lines: bool) -> bool {
    lines || as_entry || !matches!(why, Change::Torch(Torch::Turned | Torch::Moved | Torch::Rested | Torch::Power))
}

/// A room the entry kept for live updates ([`Kept`]), on its way to the render world and owned
/// there. Dropped anywhere (refused, late, of a visit travelled away from, at a normal exit), it is
/// given up through `Kept::retire` under the device's gate: its driver objects dropped there, its
/// reservations once the work submitted so far is done. The exit that hands the process over (DLSS's)
/// skips the render world's teardown, and what it holds goes with the process.
pub(super) struct Owned {
    pub(super) place: Place,
    /// The entry's emission and rays, which every round keeps.
    pub(super) emission: f32,
    pub(super) rays: u32,
    kept: Option<Kept>,
    queue: wgpu::Queue,
    /// The room taken apart for the RT effects' own structure (rt_shadows/split.rs), where their aid
    /// asked for it and it was; the bounce light reads nothing of it.
    pub(super) effects: Option<crate::rt_shadows::split::PartsInputs>,
}

impl Owned {
    pub(super) fn new(place: Place, emission: f32, rays: u32, kept: Kept, queue: wgpu::Queue) -> Owned {
        Owned { place, emission, rays, kept: Some(kept), queue, effects: None }
    }

    pub(super) fn kept(&self) -> &Kept {
        self.kept.as_ref().expect("held up to its drop")
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some(kept) = self.kept.take() {
            kept.retire(&self.queue, super::device::gate);
        }
    }
}

impl render::Placed for Owned {
    fn place(&self) -> Place {
        self.place
    }
}

/// A light the main world accepted for a visit, packed for the kernel off the frame.
#[derive(Debug)]
pub(super) struct Relit {
    place: Place,
    /// From 1, rising; 0 is the entry's light.
    revision: u64,
    light: PackedLight,
    lamps: usize,
    /// Within [`watch::PART`] of the entry's light: its round gives the entry's volume again.
    as_entry: bool,
    why: Change,
    /// The frame it was accepted in.
    frame: u32,
    /// The Pip-Boy light is in it (8L's transient lane alone).
    torch: bool,
    /// Where the Pip-Boy light was (8L's full lane: its near ring).
    pose: Option<rounds::TorchPose>,
    /// The room's own light's revision: one more each time the room's watch accepts (carried
    /// through packing, so a queued light replaced by a newer one never loses a static change).
    room_rev: u64,
    /// The Pip-Boy bounce switch's presses when it was accepted ([`torch_taken`]).
    gen: u32,
}

/// What live updates did in the run, both worlds: rounds, batches, lights accepted, readbacks.
#[derive(Clone, Default)]
pub(super) struct LiveCounts(Arc<[AtomicU64; 4]>);

#[derive(Clone, Copy)]
enum Count {
    Rounds,
    Batches,
    Lights,
    Readbacks,
}

impl LiveCounts {
    fn add(&self, what: Count, n: u64) {
        self.0[what as usize].fetch_add(n, Ordering::Relaxed);
    }

    fn all(&self) -> [u64; 4] {
        std::array::from_fn(|i| self.0[i].load(Ordering::Relaxed))
    }
}

/// What the render world goes by, of the visit in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Status {
    /// The visit and its phase.
    pub(super) visit: Option<(Place, Phase)>,
    /// Lit, the screen down, F8 on, the request one whose texture is written live: rounds may be
    /// recorded. F8 off pauses them (the volume is not shown; the next round on its return takes
    /// the latest light).
    pub(super) write: bool,
}

/// The visit's state for the render world: rounds are written for a lit visit, the screen down, its
/// request one whose texture is written live (and its light watched), F8 on.
fn status(visit: Option<(Place, Phase)>, screen: bool, ours: bool, off: bool) -> Status {
    Status { visit, write: visit.is_some_and(|v| v.1 == Phase::Lit) && !screen && ours && !off }
}

/// The test aid [`LAMP_AID`]: `<off>[:<on>]`, seconds after the visit is shown lit at which the
/// lamp nearest the camera is put out of sight, and back; once a run, in the first visit shown lit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LampAid {
    off: f32,
    on: Option<f32>,
}

fn lamp_aid(value: &str) -> Option<LampAid> {
    let seconds = |v: &str| v.trim().parse::<f32>().ok().filter(|s| s.is_finite() && *s >= 0.0);
    let mut parts = value.split(':');
    let off = seconds(parts.next()?)?;
    let on = match parts.next() {
        Some(v) => Some(seconds(v).filter(|on| *on > off)?),
        None => None,
    };
    parts.next().is_none().then_some(LampAid { off, on })
}

/// The lamp aid's, kept across visits: it switches once a run.
#[derive(Debug, Default)]
struct Away {
    /// The lamp out of sight, while it is.
    lamp: Option<Entity>,
    off_done: bool,
    on_done: bool,
}

/// An accepted light: what it is, and the frame it was accepted in.
struct Accepted {
    light: nvf_rtgi::LightState,
    revision: u64,
    why: Change,
    as_entry: bool,
    lamps: usize,
    frame: u32,
    torch: bool,
    pose: Option<rounds::TorchPose>,
    room_rev: u64,
    gen: u32,
}

/// An accepted light on its way to the kernel's words.
struct Packing {
    task: Task<Result<PackedLight, String>>,
    of: Accepted,
}

impl Packing {
    fn start(mut of: Accepted) -> Packing {
        let light = std::mem::take(&mut of.light);
        Packing { task: AsyncComputeTaskPool::get().spawn(async move { PackedLight::of(&light) }), of }
    }
}

/// Main world: the light of the visit, watched.
#[derive(Resource, Default)]
pub(super) struct LiveLight {
    visit: Option<Place>,
    watch: Option<Watch>,
    revision: u64,
    packing: Option<Packing>,
    /// The lights accepted while another was packed, packed next in turn: the latest, and before
    /// it any light the bounce switch closed an episode with ([`enqueue`]). A task at work is
    /// never dropped for a newer light, so that a light that keeps changing still reaches the GPU.
    queued: VecDeque<Accepted>,
    latest: Option<Arc<Relit>>,
    pub(super) status: Status,
    clock: Clock,
    /// When the visit was first shown lit.
    shown: Option<Instant>,
    /// A frame's walk was refused: said once a visit.
    refused: bool,
    aid: Option<LampAid>,
    away: Away,
    /// The transient lane's switch and gain, kept across visits; the Pip-Boy light as watched.
    lane: Lane,
    torch: TorchWatch,
    /// More than one Pip-Boy light in a frame: said once a visit.
    torches_said: bool,
    /// The room's own light's revision (0 the entry's): see [`Relit::room_rev`].
    room_rev: u64,
}

/// [`TRANSIENT_AID`], [`GAIN_AID`] and [`RING_AID`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Lane {
    on: bool,
    gain: f32,
    /// The full lane, and its ring in batches.
    full: bool,
    ring: u32,
    /// The Pip-Boy bounce switched off ([`BOUNCE`]), and its presses, kept across visits.
    off: bool,
    gen: u32,
}

impl LiveLight {
    /// The light the entry of `place` is solved in, as the capture read it in this frame: the first
    /// accepted one. Nothing is accepted before the visit is shown lit.
    pub(super) fn entered(&mut self, place: Place, light: LightSeen) {
        *self = LiveLight { visit: Some(place), watch: Some(Watch::new(light, self.clock.epoch)), clock: self.clock, aid: self.aid, away: std::mem::take(&mut self.away), lane: self.lane, ..LiveLight::default() };
    }
}

pub(super) fn add(app: &mut App) {
    let aid = crate::dev_aids::var(LAMP_AID).filter(|v| !v.trim().is_empty());
    let parsed = aid.as_deref().and_then(lamp_aid);
    match (&aid, parsed) {
        (Some(v), None) => error!("rtgi live: {LAMP_AID}={v}: not <seconds>[:<later seconds>]; no lamp is switched"),
        (Some(_), Some(a)) => info!("rtgi live: test aid {LAMP_AID}: once, the lamp nearest the camera out of sight {} s after the first visit is shown lit{}", a.off, a.on.map_or(String::new(), |on| format!(", back at {on} s"))),
        _ => {}
    }
    if checks() {
        info!("rtgi live: test aid {CHECK_AID}: each round read back and held against the entry's volume");
    }
    if lines() {
        info!("rtgi live: test aid {LINES_AID}: the lines of each batch and each light of an episode said");
    }
    info!("rtgi live: on: a lamp switched, moved or recoloured lights the room again on the GPU; nothing is done while it is settled");
    let lane = lane_aids();
    let update = update_aids();
    app.insert_resource(LiveLight { aid: parsed, lane, ..default() }).add_systems(Last, (watch_light.after(super::uncovered), report));
    // F7, a developer's key: only in a build with the aids.
    if lane.on && crate::dev_aids::ON {
        info!("rtgi live: {BOUNCE_NAME} switches the Pip-Boy bounce off and on");
        app.add_systems(Update, bounce_key);
    }
    let frame_gpu = update.frame_gpu;
    if lane.on || update.torch.is_some() || update.turn.is_some() || frame_gpu {
        app.insert_resource(UpdateAids { full: lane.full, ..update }).init_resource::<RealFrame>().add_systems(Update, in_update.after(nvf_play::PlaySet::Input).before(nvf_play::PlaySet::Physics));
    }
    if let Some(cell) = crate::dev_aids::var(TRAVEL_AID).filter(|v| !v.trim().is_empty()) {
        info!("rtgi live: test aid {TRAVEL_AID}: once, to {cell} as soon as a round has recorded its first batch and is unfinished");
        app.insert_resource(TravelAid(Some(cell.trim().to_string()))).add_systems(Update, travel_in_round);
    }
    if parsed.is_some() {
        use VisibilitySystems::{CheckVisibility, VisibilityPropagate};
        app.add_systems(PostUpdate, (switch_lamp.before(VisibilityPropagate), keep_away.after(VisibilityPropagate).before(CheckVisibility)));
    }
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        let pace = crate::dev_aids::var(PACE_AID).and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(0.0);
        if pace > 0.0 {
            info!("rtgi live: test aid {PACE_AID}: a batch every {pace} s at the most");
        }
        render::add(render_app, checks(), pace, lane.on, lane.full.then_some(lane.ring));
        if frame_gpu {
            frame_gpu::add(render_app);
        }
    }
}

/// The world's things a frame's watch reads.
#[derive(bevy::ecs::system::SystemParam)]
struct World<'w> {
    streamer: Option<Res<'w, crate::world::Streamer>>,
    loading: Option<Res<'w, nvf_play::loading::Loading>>,
    staged: Option<Res<'w, nvf_play::seamless::Staged>>,
    intro: Option<Res<'w, nvf_play::intro::Intro>>,
    request: Option<Res<'w, RtgiRequest>>,
    sky: Option<Res<'w, crate::sky::SkyState>>,
    time: Res<'w, Time<Real>>,
    frame: Option<Res<'w, FrameCount>>,
    /// With 8L's aids: the real frame's id as `Update` read it, the one their lines carry.
    real: Option<Res<'w, RealFrame>>,
}

/// In `Last`, after the visit's steps and the loading screen's look: the visit's state for the
/// render world; while rounds may be written, the light of this frame held against the last
/// accepted, an accepted one packed on a task; a packed one handed on.
fn watch_light(mut live: ResMut<LiveLight>, entry: Res<Entry>, world: World, lighting: Lighting) {
    let live = &mut *live;
    let visit = entry.visits.visit().map(|v| (v.place, v.phase));
    if visit.map(|v| v.0) != live.visit {
        *live = LiveLight { clock: live.clock, aid: live.aid, away: std::mem::take(&mut live.away), lane: live.lane, ..LiveLight::default() };
    }
    let epoch = live.clock.step(world.sky.as_deref().map(|s| s.hour));
    let screen = world.loading.as_deref().is_some_and(|l| l.starting() || l.travelling())
        || world.staged.as_deref().is_some_and(|s| s.holds_world())
        || world.intro.as_deref().is_some_and(|i| i.holds_game() && !i.playing_script_film());
    let place = visit.map(|v| v.0);
    let ours = world.request.as_deref().is_some_and(|r| Some(r.place) == place && r.live());
    let ours = ours && live.watch.is_some();
    live.status = status(visit, screen, ours, entry.off());
    // Shown lit, F8 or not: the lamp aid's clock.
    if status(visit, screen, ours, false).write && live.shown.is_none() {
        live.shown = Some(Instant::now());
    }
    let frame = world.real.as_deref().map_or_else(|| world.frame.as_deref().map_or(0, |f| f.0), |r| r.id);
    if let (Some(p), Some(place)) = (&mut live.packing, place) {
        if let Some(packed) = check_ready(&mut p.task) {
            let Accepted { revision, why, as_entry, lamps, frame: at, torch, pose, room_rev, gen, .. } = live.packing.take().expect("there is one").of;
            match packed {
                // A light with the Pip-Boy light accepted before a press of its switch: not handed on.
                Ok(_) if !torch_taken(torch, gen, live.lane.off, live.lane.gen) => info!("rtgi live: {:08X} visit {}: light {revision} not handed on: the Pip-Boy bounce was switched after it was accepted", place.cell, place.travels),
                Ok(light) => live.latest = Some(Arc::new(Relit { place, revision, light, lamps, as_entry, why, frame: at, torch, pose, room_rev, gen })),
                Err(e) => warn!("rtgi live: {:08X} visit {}: light {revision} is refused: {e}; the one before stays", place.cell, place.travels),
            }
            live.packing = live.queued.pop_front().map(Packing::start);
        }
    }
    if !live.status.write {
        return;
    }
    let (Some(place), Some(root)) = (place, world.streamer.as_deref().and_then(|s| s.loaded.get(&INTERIOR))) else { return };
    let now = match lighting.seen(*root, CaptureLimits::default().lamps) {
        Ok(now) => now,
        Err(why) => {
            if !std::mem::replace(&mut live.refused, true) {
                warn!("rtgi live: {:08X} visit {}: the light is not read ({why}); the last accepted stays", place.cell, place.travels);
            }
            return;
        }
    };
    let watch = live.watch.as_mut().expect("lit with a watch");
    let dt = world.time.delta_secs();
    let why = watch.frame(now, dt, epoch);
    // 8L: the Pip-Boy light, on a watch of its own; the room's never sees it.
    let torch_why = if live.lane.on {
        let refused = entry.link.lock().lane_refused == Some(place);
        match torch_rule(refused, live.lane.off) {
            TorchRule::Refused => live.torch.leave_out(),
            TorchRule::SwitchedOff => live.torch.switch_off(),
            TorchRule::Watched => {
                live.torch.switch_on(live.lane.gen);
                match lighting.torch() {
                    Ok((torch, count)) => {
                        if count > 1 && !std::mem::replace(&mut live.torches_said, true) {
                            info!("rtgi live: {:08X} visit {}: {count} Pip-Boy lights in frame {frame}: the first is taken", place.cell, place.travels);
                        }
                        live.torch.frame(torch, dt)
                    }
                    Err(_) => None,
                }
            }
        }
    } else {
        None
    };
    live.room_rev += u64::from(why.is_some());
    let Some(why) = torch_why.map(Change::Torch).or(why) else { return };
    live.revision += 1;
    entry.link.lock().counts.add(Count::Lights, 1);
    let watch = live.watch.as_ref().expect("lit with a watch");
    let accepted = watch.accepted();
    let gain = live.lane.gain;
    let pose = live.torch.accepted().map(|t| rounds::TorchPose { at: V3(t.position), facing: t.cone.map(|c| V3(c.0)), range: t.range });
    let torch = live.torch.accepted().map(|mut t| {
        t.display = t.display.map(|c| c * gain);
        t
    });
    let (lamps, as_entry) = (accepted.lamps.len() + usize::from(torch.is_some()), lane_as_entry(watch.as_entry(), torch.is_some()));
    let (light, _) = light_of(accepted.ambient, accepted.lamps.iter().map(|r| r.lamp).chain(torch).collect(), accepted.directionals.clone());
    if acceptance_said(why, as_entry, lines()) {
        info!("rtgi live: {:08X} visit {}: light {} accepted in frame {frame}: {}, {lamps} lamps{}", place.cell, place.travels, live.revision, why.text(), if as_entry { ", the entry's light again" } else { "" });
    }
    let accepted = Accepted { light, revision: live.revision, why, as_entry, lamps, frame, torch: torch.is_some(), pose, room_rev: live.room_rev, gen: live.lane.gen };
    if live.packing.is_some() {
        enqueue(&mut live.queued, accepted, |a| a.why == Change::Torch(Torch::SwitchedOff));
    } else {
        live.packing = Some(Packing::start(accepted));
    }
}

/// [`LAMP_AID`]: before the propagation, which then sees what the game says of a lamp that comes
/// back. The lamp nearest the camera at the time, of the accepted light.
fn switch_lamp(mut live: ResMut<LiveLight>, camera: Query<&GlobalTransform, crate::fly::WorldCamera>, mut of_game: Query<&mut Visibility>) {
    let live = &mut *live;
    let (Some(aid), Some(shown), Some(place)) = (live.aid, live.shown, live.visit) else { return };
    let secs = shown.elapsed().as_secs_f32();
    if !live.away.off_done && secs >= aid.off {
        live.away.off_done = true;
        let eye = camera.single().map_or(Vec3::ZERO, GlobalTransform::translation);
        let off = |r: &crate::rtgi_collect::capture::LampRow| Vec3::from(r.lamp.position).distance(eye);
        let nearest = live.watch.as_ref().and_then(|w| w.accepted().lamps.iter().min_by(|a, b| off(a).total_cmp(&off(b))).copied());
        match nearest {
            Some(r) => {
                info!("rtgi live: test aid {LAMP_AID}: {:08X} visit {}: lamp {} out of sight {secs:.2} s after the visit was shown lit ({:.0} units off, range {:.0})", place.cell, place.travels, r.entity, off(&r), r.lamp.range);
                live.away.lamp = Some(r.entity);
            }
            None => error!("rtgi live: test aid {LAMP_AID}: {:08X} visit {}: no lamp shines", place.cell, place.travels),
        }
    }
    if let (Some(on), false, true) = (aid.on, live.away.on_done, live.away.off_done) {
        if secs >= on {
            live.away.on_done = true;
            if let Some(lamp) = live.away.lamp.take() {
                info!("rtgi live: test aid {LAMP_AID}: {:08X} visit {}: lamp {lamp} back {secs:.2} s after the visit was shown lit", place.cell, place.travels);
                // Propagated again as the game has it.
                if let Ok(mut v) = of_game.get_mut(lamp) {
                    v.set_changed();
                }
            }
        }
    }
}

/// The lamp that is away is out of sight after each propagation, whatever the game says of it: its
/// light, direct and bounced, goes.
fn keep_away(live: Res<LiveLight>, mut inherited: Query<&mut InheritedVisibility>) {
    if let Some(mut seen) = live.away.lamp.and_then(|l| inherited.get_mut(l).ok()) {
        seen.set_if_neq(InheritedVisibility::HIDDEN);
    }
}

/// [`TRAVEL_AID`]: the console's travel, once, while the render world says a round is on after its
/// first batch.
fn travel_in_round(mut aid: ResMut<TravelAid>, entry: Res<Entry>, sim: Option<Res<nvf_play::sim::SimState>>, play: Option<Res<nvf_play::PlayWorld>>, mut travel: MessageWriter<nvf_play::loading::TravelRequest>) {
    let (Some(cell), Some(sim), Some(play)) = (aid.0.as_deref(), sim, play) else { return };
    let Some((place, round)) = entry.link.lock().round_on else { return };
    match nvf_play::console::coc(&sim, &play.0, cell) {
        Ok((t, name)) => {
            info!("rtgi live: test aid {TRAVEL_AID}: {:08X} visit {}: round {round} on after its first batch: travelling to {name}", place.cell, place.travels);
            travel.write(nvf_play::loading::TravelRequest(t));
        }
        Err(why) => error!("rtgi live: test aid {TRAVEL_AID}: {why}"),
    }
    aid.0 = None;
}

/// The run's last line of it: what both worlds did, and for how long before the exit no batch was
/// recorded (since the first room's points were made, where none was).
fn report(mut exit: MessageReader<AppExit>, entry: Res<Entry>) {
    if exit.read().last().is_none() {
        return;
    }
    let (counts, quiet) = {
        let s = entry.link.lock();
        (s.counts.all(), s.quiet_since)
    };
    let [rounds, batches, lights, readbacks] = counts;
    let quiet = quiet.map_or_else(|| "no room's points made".to_string(), |q| format!("quiet for the last {:.1} s", q.elapsed().as_secs_f64()));
    info!("rtgi live: in this run {lights} lights accepted, {rounds} rounds, {batches} batches, {readbacks} readbacks; {quiet}");
}

/// A light of the transient lane gives the entry's volume again: the room's light is the entry's and
/// the Pip-Boy light is not in it.
fn lane_as_entry(room_as_entry: bool, torch: bool) -> bool {
    room_as_entry && !torch
}

/// The render world's live room as the debug line shows it (entry.rs `debug_line`), written there a
/// few times a second: its cell, points, batch size and batches, the round on, and of the
/// transient lane its state, the lights taken in the visit, the batches in the last second and
/// its guard's pace.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RoomShown {
    pub(super) place: Place,
    pub(super) points: u32,
    pub(super) per: u32,
    pub(super) batches: u32,
    pub(super) round: Option<u64>,
    pub(super) lane: &'static str,
    pub(super) lights: u32,
    pub(super) per_second: u32,
    pub(super) pace: u32,
}

/// The main world's part of the debug line: the transient lane asked for, its bounce switched off
/// ([`BOUNCE`]), the gain aid where it is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BounceShown {
    pub(super) lane: bool,
    pub(super) off: bool,
    pub(super) gain: Option<f32>,
}

impl LiveLight {
    pub(super) fn bounce_shown(&self) -> BounceShown {
        BounceShown { lane: self.lane.on, off: self.lane.off, gain: (self.lane.gain != 1.0).then_some(self.lane.gain) }
    }
}

/// [`TRANSIENT_AID`] and [`GAIN_AID`], read once, each said once.
fn lane_aids() -> Lane {
    // The aid where it is set; else the full lane with the Ray-traced bounce light row (rt_settings.rs).
    let aid = crate::dev_aids::var(TRANSIENT_AID);
    let by = if aid.is_some() { format!("test aid {TRANSIENT_AID}") } else { "the Ray-traced bounce light row".to_string() };
    let asked = aid.or_else(|| crate::rt_settings::choice().bounce.then(|| "full".to_string()));
    let full = asked.as_deref() == Some("full");
    let on = full || asked.as_deref() == Some("1");
    let gain = match crate::dev_aids::var(GAIN_AID).filter(|v| !v.trim().is_empty()) {
        // The look's gain (rt_settings.rs `LOOKS`: Pronounced's), else the bounce as it is; none
        // under Physical lighting, whose gain on the whole bounce scales the Pip-Boy light's too
        // (rt_settings.rs `base_of`).
        None => {
            let g = crate::rt_settings::tuning().map_or(1.0, |t| t.gain);
            if g != 1.0 {
                info!("rtgi live: the bounce light look: the Pip-Boy light's bounce x {g}");
            }
            g
        }
        Some(v) => match gain_aid(&v) {
            Some(x) => {
                info!("rtgi live: test aid {GAIN_AID}: the Pip-Boy light's bounce x {x}");
                x
            }
            None => {
                error!("rtgi live: {GAIN_AID}={v}: not a number above 0 and at most 4; the bounce as it is");
                1.0
            }
        },
    };
    let ring = match crate::dev_aids::var(RING_AID).filter(|v| !v.trim().is_empty()) {
        None => rounds::RING_BATCHES,
        Some(v) => match ring_aid(&v) {
            Some(r) => {
                info!("rtgi live: test aid {RING_AID}: the full lane's near ring {r} batches");
                r
            }
            None => {
                error!("rtgi live: {RING_AID}={v}: not a whole number of batches, 1 and more; the ring {} batches", rounds::RING_BATCHES);
                rounds::RING_BATCHES
            }
        },
    };
    if full {
        info!("rtgi live: {by}: the full transient lane on: the Pip-Boy light in the live light (never the entry's), a near ring of {ring} batches, a far sweep and a closing sweep, a batch a real frame, paced by its guard on whole frames (a batch costing its frame more than {} ms), in rooms of any size", rounds::BUDGET_MS);
    } else if on {
        info!("rtgi live: {by}: the transient lane on: the Pip-Boy light in the live light (never the entry's), whole rounds a batch a real frame, in rooms of at most {} batches, a batch within {} ms of GPU", rounds::LANE_BATCHES, rounds::BUDGET_MS);
    }
    Lane { on, gain, full, ring, off: false, gen: 0 }
}

/// Whether a light is taken under the Pip-Boy bounce switch (`off`, after `gen` presses): one
/// without the Pip-Boy light always; one with it only while the bounce is on and the switch was not
/// pressed since it was accepted (`light_gen`), so that a light packed or published before a press
/// never begins or goes on with an episode after it. Held both where the main world publishes and
/// where the render world takes a light.
fn torch_taken(torch: bool, light_gen: u32, off: bool, gen: u32) -> bool {
    !torch || (!off && light_gen == gen)
}

/// A light accepted while another packs, queued after the ones waiting: the last waiting one is
/// replaced by it unless it closes an episode by the switch (`closes`), which is kept, so that a
/// quick off and on again still closes the episode before the next begins.
fn enqueue<T>(queue: &mut VecDeque<T>, new: T, closes: impl Fn(&T) -> bool) {
    if queue.back().is_some_and(|b| !closes(b)) {
        queue.pop_back();
    }
    queue.push_back(new);
}

/// What a frame does with the Pip-Boy light: left out for good where the lane was refused for the
/// visit, left out while its bounce is switched off ([`BOUNCE`]), else watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TorchRule {
    Refused,
    SwitchedOff,
    Watched,
}

fn torch_rule(refused: bool, off: bool) -> TorchRule {
    if refused {
        TorchRule::Refused
    } else if off {
        TorchRule::SwitchedOff
    } else {
        TorchRule::Watched
    }
}

/// [`BOUNCE`]: the Pip-Boy bounce off or on, kept across visits. Off, the Pip-Boy light is left
/// out of the live light (as for a refused lane): an episode on ends with the light without it, by
/// its closing sweep, and none begins; 8a2's rounds of the room's lamps go on. On again, its next
/// frame with the light begins an episode.
fn bounce_key(keys: Option<Res<ButtonInput<KeyCode>>>, mut live: ResMut<LiveLight>) {
    if !keys.is_some_and(|k| k.just_pressed(BOUNCE)) {
        return;
    }
    live.lane.off = !live.lane.off;
    live.lane.gen = live.lane.gen.wrapping_add(1);
    info!("rtgi live: {BOUNCE_NAME}: the Pip-Boy bounce {}", if live.lane.off { "off" } else { "on" });
}

fn ring_aid(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok().filter(|r| *r >= 1)
}

fn gain_aid(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|x| x.is_finite() && *x > 0.0 && *x <= 4.0)
}

/// [`TURN_AID`]: degrees a second, from when (seconds after the first visit is shown lit; none:
/// the torch aid's switch-on, else 0), for how long.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TurnAid {
    rate: f32,
    start: Option<f32>,
    secs: f32,
}

fn turn_aid(value: &str) -> Option<TurnAid> {
    let number = |v: &str| v.trim().parse::<f32>().ok().filter(|x| x.is_finite());
    let (rate, rest) = value.split_once('@').map_or((value, None), |(r, t)| (r, Some(t)));
    let rate = number(rate).filter(|r| *r != 0.0)?;
    let (start, secs) = match rest {
        None => (None, 1.0),
        Some(t) => {
            let (start, secs) = t.split_once('+').map_or((t, None), |(a, b)| (a, Some(b)));
            let start = number(start).filter(|s| *s >= 0.0)?;
            let secs = match secs {
                Some(b) => number(b).filter(|s| *s > 0.0)?,
                None => 1.0,
            };
            (Some(start), secs)
        }
    };
    Some(TurnAid { rate, start, secs })
}

/// Where a real frame is in [`FRAME_GPU_AID`]'s window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum GpuWindow {
    #[default]
    Before,
    In,
    After,
}

/// The window at `secs` after the first visit was shown lit (none: not yet): 5 s before the torch
/// aid's switch-on to 25 s after, else the first 30 s.
fn gpu_window(secs: Option<f32>, torch_on: Option<f32>) -> GpuWindow {
    let Some(secs) = secs else { return GpuWindow::Before };
    let (start, end) = torch_on.map_or((0.0, 30.0), |on| ((on - 5.0).max(0.0), on + 25.0));
    if secs < start {
        GpuWindow::Before
    } else if secs <= end {
        GpuWindow::In
    } else {
        GpuWindow::After
    }
}

/// The real frame's id as `Update` reads it (frame telemetry's `main_frame`), and where it is in
/// the whole-frame aid's window: taken once here and carried to the render world.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(super) struct RealFrame {
    pub(super) id: u32,
    pub(super) window: GpuWindow,
    /// The window's frames as `Update` met them, rendered or not: its first and its last so far.
    pub(super) first_in: Option<u32>,
    pub(super) last_in: u32,
    /// The visit changed while the window was open: its measure is incomplete.
    pub(super) interrupted: bool,
}

/// The aids that act in `Update`: the torch, the turn, the frame window.
#[derive(Resource, Debug, Default)]
struct UpdateAids {
    torch: Option<LampAid>,
    turn: Option<TurnAid>,
    frame_gpu: bool,
    /// The full lane: a turn without a start waits for the render world's far sweep, unfinished
    /// after a ring; when it began.
    full: bool,
    turn_from: Option<f32>,
    /// The first visit shown lit, and when.
    first: Option<(Place, Instant)>,
    torch_on_done: bool,
    torch_off_done: bool,
    turn_said: bool,
}

fn update_aids() -> UpdateAids {
    let torch = crate::dev_aids::var(TORCH_AID).filter(|v| !v.trim().is_empty());
    let torch = match torch.as_deref().map(|v| (v, lamp_aid(v))) {
        None => None,
        Some((v, None)) => {
            error!("rtgi live: {TORCH_AID}={v}: not <seconds>[:<later seconds>]; the Pip-Boy light is not switched");
            None
        }
        Some((_, Some(a))) => {
            info!("rtgi live: test aid {TORCH_AID}: once, the Pip-Boy light on {} s after the first visit is shown lit{}", a.off, a.on.map_or(String::new(), |off| format!(", off at {off} s")));
            Some(a)
        }
    };
    let turn = crate::dev_aids::var(TURN_AID).filter(|v| !v.trim().is_empty());
    let turn = match turn.as_deref().map(|v| (v, turn_aid(v))) {
        None => None,
        Some((v, None)) => {
            error!("rtgi live: {TURN_AID}={v}: not <deg/s>[@<start>[+<secs>]]; nothing is turned");
            None
        }
        Some((_, Some(t))) => {
            info!("rtgi live: test aid {TURN_AID}: once, the player turned {} deg/s for {} s, from {}", t.rate, t.secs, t.start.map_or("the torch aid's switch-on".to_string(), |s| format!("{s} s after the first visit is shown lit")));
            Some(t)
        }
    };
    let frame_gpu = crate::dev_aids::var(FRAME_GPU_AID).as_deref() == Some("1");
    if frame_gpu {
        info!("rtgi live: test aid {FRAME_GPU_AID}: a whole-frame GPU interval of every real frame from 5 s before the torch aid's switch-on to 25 s after (without it, the first 30 s shown lit)");
    }
    UpdateAids { torch, turn, frame_gpu, ..default() }
}

/// In `Update`, after the input and before the player moves (the flashlight follows after the
/// physics): the real frame's id, the frame window; the torch aid's switches, the turn aid's turn.
#[allow(clippy::too_many_arguments)]
fn in_update(mut aids: ResMut<UpdateAids>, live: Res<LiveLight>, entry: Res<Entry>, frame: Option<Res<FrameCount>>, mut real: ResMut<RealFrame>, mut torch: Option<ResMut<nvf_play::flashlight::Flashlight>>, mut player: Option<ResMut<nvf_play::player::Player>>, time: Res<Time<Real>>) {
    let aids = &mut *aids;
    if aids.first.is_none() {
        aids.first = live.shown.zip(live.visit).map(|(at, place)| (place, at));
    }
    let secs = aids.first.map(|f| f.1.elapsed().as_secs_f32());
    // The lamp aid's form: its first number (`off`) is the switch-on here, its second the switch-off.
    let torch_on = aids.torch.map(|t| t.off);
    let id = frame.as_deref().map_or(0, |f| f.0);
    let window = gpu_window(secs, torch_on);
    (real.id, real.window) = (id, window);
    if window == GpuWindow::In {
        real.first_in.get_or_insert(id);
        real.last_in = id;
        if live.visit != aids.first.map(|f| f.0) {
            real.interrupted = true;
        }
    }
    let (Some(secs), Some((place, _))) = (secs, aids.first) else { return };
    if let (Some(t), Some(light)) = (aids.torch, torch.as_deref_mut()) {
        let switch = |light: &mut nvf_play::flashlight::Flashlight, on: bool| {
            if light.on != on {
                light.toggle();
            }
            info!("rtgi live: test aid {TORCH_AID}: {:08X} visit {}: the Pip-Boy light {} {secs:.2} s after the visit was shown lit", place.cell, place.travels, if on { "on" } else { "off" });
        };
        if !aids.torch_on_done && secs >= t.off {
            aids.torch_on_done = true;
            switch(light, true);
        }
        if let (Some(off), false, true) = (t.on, aids.torch_off_done, aids.torch_on_done) {
            if secs >= off {
                aids.torch_off_done = true;
                switch(light, false);
            }
        }
    }
    if let (Some(t), Some(player)) = (aids.turn, player.as_deref_mut()) {
        // The full lane: from the first frame the far sweep is said unfinished after a ring.
        if aids.full && t.start.is_none() && aids.turn_from.is_none() {
            if let Some((_, left, cursor, n)) = entry.link.lock().sweep_open.filter(|o| o.0 == place) {
                info!("rtgi live: test aid {TURN_AID}: {:08X} visit {}: the far sweep unfinished after the ring: {left} far points left, cursor {cursor} of {n}, at {secs:.2} s", place.cell, place.travels);
                aids.turn_from = Some(secs);
            }
        }
        let start = match (t.start, aids.full) {
            (Some(s), _) => Some(s),
            (None, true) => aids.turn_from,
            (None, false) => Some(torch_on.unwrap_or(0.0)),
        };
        if start.is_some_and(|s| secs >= s && secs < s + t.secs) {
            if !std::mem::replace(&mut aids.turn_said, true) {
                info!("rtgi live: test aid {TURN_AID}: {:08X} visit {}: turning {} deg/s for {} s from {secs:.2} s after the visit was shown lit", place.cell, place.travels, t.rate, t.secs);
            }
            player.heading = (player.heading + t.rate.to_radians() * time.delta_secs()).rem_euclid(std::f32::consts::TAU);
        }
    }
}

#[cfg(test)]
mod tests;
