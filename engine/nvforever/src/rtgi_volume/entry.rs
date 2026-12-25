//! The bounce light on entering a room, solved on the GPU under the loading screen so that the room
//! is lit on its first frame (#3009, docs/design/rtgi-entry.md) [design], an engineering choice, not
//! the original game's, and a home-grown one. **Off unless asked for**: the Ray-traced bounce light
//! row (rt_settings.rs, off in every preset) or, in builds with the aids (`crate::dev_aids`), the
//! developer aid `NVF_PLAY_DEBUG_RTGI_ENTRY=1`, which wins where it is set, adds it. Without them
//! nothing here exists: no resource, system, thread, request or hold.
//!
//! The way of a visit ([`visit`]): armed once the destination is loaded (under the start's screen,
//! once its scripts are made and a save put back too); the start's or the travel's screen waits for
//! the bounce light (nvf_play `Loading::rtgi_busy`) up to its publication, within [`LIMIT`] of real
//! time from arming; then for its draw as it waits for pipelines (`Loading::rtgi_drawing`), under
//! their cap. Past [`LIMIT`] the screen lifts with the stock light and the solve goes on: once done,
//! within [`GIVE_UP`] of arming, its volume replaces the warm empty texture at share 0 and fades in
//! over [`FADE`] from its first draw (late admission); past [`GIVE_UP`] the visit keeps the stock
//! light to its end. On the way: the device's answer
//! ([`device`], stage one), the empty texture so that the readers are made under the screen, one
//! capture of the room in a frame (rtgi_collect `capture`), one worker (rtgi_collect `worker`) that
//! reads it again and puts it together, prepares the scene and runs `nvf_rtgi_live`'s entry on the
//! render device's queue, and 5b's request at full share. Afterwards, in play, a lamp switched,
//! moved or recoloured lights the room again on the GPU ([`live`], docs/design/rtgi-live.md), on
//! with this aid unless `NVF_PLAY_DEBUG_RTGI_LIVE=0`.

use super::{place, Charge, Fit, Place, RtgiRequest};
use crate::rtgi_collect::assemble::{assemble, Limits, Observed, SamplerBudget, Stop};
use crate::rtgi_collect::capture::{Capture, CaptureLimits};
use crate::rtgi_collect::worker::{Polled, Worker};
use crate::rtgi_collect::Disk;
use crate::world::{Streamer, WorldData};
use bevy::prelude::*;
pub(crate) use device::Link;
use nvf_assets::GameData;
use nvf_rtgi::{FitOutcome, SceneLimits, MOST_THREADS};
use nvf_rtgi_live::{enter_and_fit, Budget, EntryConfig, Poll, Tables, Timings, Waves, WgpuWaves};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use visit::{Admitted, Do, Frame, Phase, Stocked, Visits, Wait, GAVE_UP, SOLVED, WARM};

mod device;
mod live;
pub(crate) mod lost;
pub(crate) mod visit;

/// The aid's variables: on; the limit in seconds (a test aid that forces it); stage one refused.
const AID: &str = "NVF_PLAY_DEBUG_RTGI_ENTRY";
const LIMIT_AID: &str = "NVF_PLAY_DEBUG_RTGI_ENTRY_LIMIT";
/// Test aid: the give-up limit in seconds ([`GIVE_UP`]; never less than the hold).
const GIVE_UP_AID: &str = "NVF_PLAY_DEBUG_RTGI_ENTRY_GIVE_UP";
const REFUSE_AID: &str = "NVF_PLAY_DEBUG_RTGI_ENTRY_UNSUPPORTED";
/// Test aid: once, as the worker starts on a visit entered by a travel, the same travel is asked for
/// again under its screen (a replacement travel into the same cell while the first is solved).
const AGAIN_AID: &str = "NVF_PLAY_DEBUG_RTGI_ENTRY_AGAIN";
/// The developer key that cycles the bounce light's modes ([`Mode`]), with the aid on (a free key
/// in this build: F9 is the quick load, F10 the developer menu, F12 the screenshot).
const FLIP: KeyCode = KeyCode::F8;
/// Seconds between two refreshes of the debug line ([`debug_line`]).
const LINE_SECS: f32 = 0.25;

/// [`FLIP`]'s modes, a developer's, in their order: the light (the solved bounce light, the
/// default), the bounce alone (the linear light the volume adds, the Pip-Boy light's too where the
/// transient lane wrote it, in place of the colour), k (the part of the ambient taken away, as a
/// grey), and off (the stock light; live updates paused).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    On,
    Bounce,
    K,
    Off,
}

impl Mode {
    pub(super) fn next(self) -> Mode {
        match self {
            Mode::On => Mode::Bounce,
            Mode::Bounce => Mode::K,
            Mode::K => Mode::Off,
            Mode::Off => Mode::On,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Mode::On => "on",
            Mode::Bounce => "bounce only",
            Mode::K => "k",
            Mode::Off => "off",
        }
    }

    /// The uniform's view (`light.w`, rtgi_volume.wesl `nvf_rtgi_view`): 0 the light (and off,
    /// whose share is 0), 1 the bounce alone, 2 k.
    pub(super) fn number(self) -> f32 {
        match self {
            Mode::On | Mode::Off => 0.0,
            Mode::Bounce => 1.0,
            Mode::K => 2.0,
        }
    }

    /// The share of the solved light: none off, all of it otherwise.
    pub(super) fn share(self) -> f32 {
        if self == Mode::Off { 0.0 } else { 1.0 }
    }
}

/// [design: the user's decision 2026-11-26, fork-notes PLAN.md] Real time from arming within which the
/// volume is published for the screen to wait for it (the screen's hold). Its draw afterwards waits
/// as the screen's pipelines do, under their cap. Past it the screen lifts and the solve goes on, up
/// to [`GIVE_UP`] (late admission).
pub(crate) const LIMIT: Duration = Duration::from_millis(1500);
/// [design] Real time from arming after which a solve still at work is given up: the stock light
/// for the rest of the visit. Kept apart from [`LIMIT`], which is how long the screen waits.
pub(crate) const GIVE_UP: Duration = Duration::from_secs(20);
/// [design] How long a late volume takes to fade in from its first draw (the uniform's share,
/// `light.z`, from 0 to 1 on a smoothstep, `visit::ramp`).
pub(crate) const FADE: Duration = Duration::from_millis(1500);
/// The destination's root in `Streamer::loaded`.
pub(crate) const INTERIOR: (i32, i32) = (i32::MIN, i32::MIN);

/// The aid where it is set, else the Ray-traced bounce light row (rt_settings.rs).
pub(crate) fn wanted() -> bool {
    crate::rt_settings::aid_or(crate::dev_aids::var(AID), "1", crate::rt_settings::choice().bounce)
}

/// Whether the render world keeps each visit's room in this run (the entry's aid on, not beside
/// the made volume's, live updates not off): the room the RT effects trace (rt_shadows.rs).
pub(crate) fn keeps_rooms() -> bool {
    wanted() && !super::made::wanted() && live::wanted()
}

/// A test aid's seconds, else `default`.
fn seconds(aid: &str, default: Duration) -> Duration {
    let aid = crate::dev_aids::var(aid).and_then(|v| v.parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.0 && *s < 1e9);
    aid.map_or(default, Duration::from_secs_f64)
}

/// The hold and the give-up limit, or the test aids'; the fade.
fn limits() -> visit::Limits {
    visit::Limits { hold: seconds(LIMIT_AID, LIMIT), give_up: seconds(GIVE_UP_AID, GIVE_UP), fade: FADE }
}

/// The entry where it is [`wanted`] (in play only: it takes rooms); nothing at all otherwise. Not
/// beside the made volume's aid, which asks for its own volume.
pub(crate) fn add(app: &mut App) {
    if !wanted() {
        return;
    }
    if super::made::wanted() {
        return warn!("rtgi entry: not with NVF_PLAY_DEBUG_RTGI_MADE, which asks for a volume of its own; the stock light");
    }
    // Under Physical lighting the bounce's gain and floor, fixed and said at the start (the look's).
    if super::light_source() == nvf_rtgi::Source::Physical {
        super::physical_look();
    }
    let visits = Visits::new(limits());
    let limits = visits.limits();
    let link = Link::default();
    // The run's one budget, which the exterior window's driver draws on too (#3009 exterior S4).
    let budget = super::shared_budget();
    let live = live::wanted();
    {
        let mut s = link.lock();
        s.refuse = crate::dev_aids::var(REFUSE_AID).as_deref() == Some("1");
        (s.live_wanted, s.budget) = (live, budget.clone());
    }
    info!(
        "rtgi entry: on, each interior lit under its loading screen within {} s of its arming, else once solved within {} s, faded in over {} s; else the stock light",
        limits.hold.as_secs_f64(),
        limits.give_up.as_secs_f64(),
        limits.fade.as_secs_f64()
    );
    let again = crate::dev_aids::var(AGAIN_AID).as_deref() == Some("1");
    if again {
        info!("rtgi entry: test aid {AGAIN_AID}: the first travel's visit is travelled into again while its room is solved");
    }
    app.insert_resource(Arrival::new(limits.give_up)).insert_resource(Entry { visits, worker: Worker::default(), link: link.clone(), budget, taken: None, again: again.then_some(None), travelled: None, mode: Mode::default(), fading: None, remove: None, shown: None })
        .add_systems(Last, (entry.before(nvf_play::loading::LoadingFinish), uncovered.after(nvf_play::loading::LoadingFinish)));
    // F8 and the debug line, a developer's: only in a build with the aids.
    if crate::dev_aids::ON {
        app.add_systems(Update, (flip, debug_line));
    }
    if live {
        live::add(app);
    } else {
        info!("rtgi live: off (NVF_PLAY_DEBUG_RTGI_LIVE=0): the entry's light alone, nothing kept, watched or written after it");
    }
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        device::add(render_app, link);
    }
}

/// Main world: the visit, its worker, and the device's word.
#[derive(Resource)]
struct Entry {
    visits: Visits,
    worker: Worker<Report>,
    link: Link,
    /// The entry's GPU ceiling, across visits: work still on the queue counts against the next, and
    /// a published atlas until the GPU is done with its texture (gpu.rs).
    budget: Budget,
    /// The capture of the visit at work, and the worker's way so far, for its line.
    taken: Option<Taken>,
    /// The test aid [`AGAIN_AID`]: on while `Some`, and the visit it travelled away from.
    again: Option<Option<Place>>,
    /// The last travel that went out.
    travelled: Option<nvf_play::Travel>,
    /// [`FLIP`]'s mode, this visit's and the next's.
    mode: Mode,
    /// A late volume fading in: its visit and the frames so far, for the line at its end.
    fading: Option<(Place, u32)>,
    /// A stock light decided with the screen up in `entry`, before the screen looks in the frame:
    /// its visit, whose request goes in [`uncovered`] once the screen has looked, where it is known
    /// whether the screen came down in this very frame ([`Entry::removal`]).
    remove: Option<Place>,
    /// The admitted room's lost-room guard, from the worker's result until its volume was drawn in
    /// steadily for [`lost::SHOWN_SECS`] ([`Entry::presented`]); dropped with the visit's stock light
    /// or its end (#8069).
    shown: Option<lost::UntilShown>,
}

impl Entry {
    /// The stock light shown in place of a solved one ([`Mode::Off`]).
    fn off(&self) -> bool {
        self.mode == Mode::Off
    }
}

#[derive(Clone, Debug, Default)]
struct Taken {
    capture_ms: f64,
    shapes: usize,
    progress: Option<Arc<Mutex<Progress>>>,
    /// Of a published volume: points, atlas, fit's b and g, peak bytes.
    lit: Option<(usize, [u32; 3], f32, f32, u64)>,
}

/// The worker's way, as far as it has gone: what each finished stage took (and whether the give-up
/// limit had passed as it ended: it ran up to that limit), the stage at work, and the entry's own
/// stages once it has run.
#[derive(Clone, Debug, Default)]
struct Progress {
    started: Option<Instant>,
    deadline: Option<Instant>,
    done: Vec<(&'static str, f64, bool)>,
    at: Option<(&'static str, Instant)>,
    entry: Option<Timings>,
    ended: Option<Instant>,
}

impl Progress {
    fn lock(p: &Mutex<Progress>) -> std::sync::MutexGuard<'_, Progress> {
        p.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `work` as the stage `name`, timed.
    fn stage<T>(p: &Mutex<Progress>, name: &'static str, work: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        Progress::lock(p).at = Some((name, start));
        let out = work();
        let mut p = Progress::lock(p);
        p.at = None;
        let cut = p.deadline.is_some_and(|d| Instant::now() >= d);
        p.done.push((name, ms(start.elapsed()), cut));
        out
    }
}

/// What the worker gives back.
struct Report {
    outcome: Result<Solved, String>,
}

struct Solved {
    request: RtgiRequest,
    points: usize,
    atlas: [u32; 3],
    fit: Fit,
    peak: u64,
    /// The room noted for a device loss until its volume is drawn (lost.rs `UntilShown`, #8069);
    /// none where the worker was stopped (its visit left, the give-up limit) as it ended.
    shown: Option<lost::UntilShown>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// A New Game intro and a seamless swap do not raise a start or travel screen (#8339).
/// They grant the destination a bounded opportunity to bind its warm texture, without
/// blocking play. Script startup can give that same room its first game token after the
/// intro, so follow that one transition. A replacement game or trip never inherits it.
#[derive(Resource)]
pub(super) struct Arrival {
    visit: Option<(Place, Instant)>,
    /// How long it stays open after the last frame that granted it: the visits' give-up limit
    /// (its test aid's too).
    give_up: Duration,
}

impl Default for Arrival {
    fn default() -> Arrival {
        Arrival::new(GIVE_UP)
    }
}

impl Arrival {
    fn new(give_up: Duration) -> Arrival {
        Arrival { visit: None, give_up }
    }

    fn step(&mut self, here: Option<Place>, opening: bool, swapped: bool, now: Instant) {
        self.visit = here.and_then(|p| {
            if opening || swapped {
                return Some((p, now + self.give_up));
            }
            let (old, until) = self.visit?;
            let same = p.cell == old.cell && p.travels == old.travels && (old.game.is_none() || p.game == old.game);
            (same && now < until).then_some((p, until))
        });
    }

    pub(super) fn admits(&self, here: Option<Place>) -> bool {
        self.visit.is_some_and(|(p, _)| Some(p) == here)
    }
}

/// The travel messages, the live light and the visit's request, taken together (one system parameter).
type TravelAndLight<'w, 's> = (MessageReader<'w, 's, nvf_play::Travel>, MessageWriter<'w, nvf_play::loading::TravelRequest>, Option<ResMut<'w, live::LiveLight>>, Option<ResMut<'w, RtgiRequest>>);
/// Once a frame in `Last`, before the loading screen looks: the worker's result, then the visit's
/// steps, then what the screen waits for.
#[allow(clippy::too_many_arguments)]
fn entry(
    mut commands: Commands,
    mut entry: ResMut<Entry>,
    mut arrival: ResMut<Arrival>,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    intro: Option<Res<nvf_play::intro::Intro>>,
    staged: Option<Res<nvf_play::seamless::Staged>>,
    streamer: Option<Res<Streamer>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut loading: Option<ResMut<nvf_play::loading::Loading>>,
    world: Option<Res<WorldData>>,
    data: Option<Res<GameData>>,
    capture: Capture,
    (mut travels, mut again, mut live, mut request): TravelAndLight,
) {
    let e = &mut *entry;
    if let Some(t) = travels.read().last() {
        e.travelled = Some(*t);
    }
    // The menu hides a room whose script game has not started yet. Consuming that
    // visit would leave it in Phase::Stock before the player chooses New Game.
    let screen = loading.as_deref().is_some_and(|l| l.starting() || l.travelling());
    let in_menu = !screen && menu.as_deref().is_some_and(|m| m.open);
    let here = place(streamer.as_deref(), script.as_deref()).filter(|_| !in_menu);
    let opening = intro.as_deref().is_some_and(|i| i.holds_game() && !i.playing_script_film());
    // Includes an immediate cut, where Staged::arrival_black() returns None.
    let swapped = staged.as_deref().and_then(|s| s.crossing).is_some_and(|c| c.swapped.is_some() && c.drawn.is_none());
    let destination = if screen || in_menu { None } else { here.or_else(|| super::exterior_place(streamer.as_deref(), script.as_deref(), world.as_deref())) };
    arrival.step(destination, opening, swapped, Instant::now());
    let arriving = arrival.admits(here);
    let before = e.visits.visit().copied();
    match e.worker.poll(here) {
        Polled::Done(Ok(report)) => e.result(report, screen, &mut commands),
        Polled::Done(Err(panic)) => {
            if let Some(d) = here.and_then(|p| e.visits.refused(p, Instant::now(), format!("a panic in the worker, {panic}"))) {
                e.conclude(&d, screen, &mut commands);
            }
        }
        // Another visit, a load or the exit: dropped without a word.
        Polled::Stale | Polled::Idle | Polled::Busy => {}
    }
    let (capability, acked, ended, run) = {
        let s = e.link.lock();
        (s.capability.clone(), s.acked, s.ended.clone(), s.run)
    };
    let loaded = streamer.as_deref().is_some_and(|s| s.settled && s.loaded.contains_key(&INTERIOR));
    let now = Instant::now();
    // Under the intro, the scripts can stay held until the opening begins. Specialise
    // the warm view while hidden but wait for the real game before taking its room.
    let starting = loading.as_deref().is_some_and(|l| l.starting());
    let scripts = !(starting || arriving) || script.as_deref().is_none_or(|s| !s.loading() && !s.pending_game_waiting());
    let prewarm = arriving && opening && !scripts && capability.as_ref().is_some_and(Result::is_ok);
    if let Some(p) = here.filter(|p| prewarm && request.as_deref().is_none_or(|r| r.place() != *p)) {
        commands.insert_resource(RtgiRequest::empty(p, WARM));
    }
    let frame = Frame {
        now,
        here,
        screen: screen || arriving,
        arrival: arriving && !screen,
        scripts,
        loaded,
        device: capability.as_ref().map(|c| c.as_ref().map(|_| ()).map_err(String::as_str)),
        room: loaded && streamer.as_deref().is_some_and(|s| s.spawning.is_empty()) && !e.worker.busy(),
        acked,
        ended: ended.as_ref().map(|(p, why)| (*p, why.as_str())),
    };
    // The visit whose warm texture was asked for in this frame with nothing of its room there before.
    let mut fresh = None;
    for step in e.visits.frame(&frame) {
        match step {
            Do::Forget => {
                // An unarmed one (the start's before its game) did nothing to say.
                if let Some(v) = before.filter(|v| !v.done() && v.armed.is_some()) {
                    info!("rtgi entry: {:08X} visit {}: left before it was done (a travel, a load or the exit); its work dropped, nothing of it bound", v.place.cell, v.place.travels);
                }
                // Only the left visit's request: the exterior window's (another place) stays. The
                // opening's room given its game token keeps its warm texture, carried over (#8339).
                if let Some(v) = before {
                    match carried(v.place, here, arriving) {
                        Some(to) => carry_over(&mut commands, v.place, to),
                        None => take_away(&mut commands, v.place),
                    }
                }
                e.forgot();
            }
            Do::Warm(place) => {
                if request.as_deref().is_none_or(|r| !same_room(r.place(), place)) {
                    fresh = Some(place);
                }
                commands.insert_resource(RtgiRequest::empty(place, WARM));
            }
            Do::Take(place, deadline) => {
                let streamer = streamer.as_deref().expect("a room is there");
                let taken = match (world.as_deref(), data.as_deref(), streamer.loaded.get(&INTERIOR)) {
                    // A room whose bounce light lost the device under this build: nothing of it taken (#7974).
                    _ if lost::marked(place.cell) => Err(lost::why()),
                    (Some(world), Some(data), Some(root)) => e.take(place, deadline, *root, &capture, Disk::new(data, world), live.as_deref_mut()),
                    _ => Err("no game data to read the room again from".into()),
                };
                match taken {
                    Err(why) => e.take_refused(place, why, screen, fresh == Some(place), &mut commands),
                    // The test aid: the same travel again while this one is solved.
                    Ok(()) if place.travels > 0 && e.again == Some(None) => {
                        if let Some(t) = e.travelled {
                            info!("rtgi entry: test aid {AGAIN_AID}: {:08X} visit {}: the same travel again while its room is solved", place.cell, place.travels);
                            again.write(nvf_play::loading::TravelRequest(t));
                            e.again = Some(Some(place));
                        }
                    }
                    Ok(()) => {}
                }
            }
            Do::Lit(_) | Do::Stock(..) | Do::Lifted(..) => e.conclude(&step, screen, &mut commands),
        }
    }
    e.presented(run, ended.as_ref().map(|(place, _)| *place));
    e.fade(here, now, request.as_mut());
    tell(&e.visits, loading.as_deref_mut());
}

/// After the loading screen looked: first the removal a stock light under the screen left in this
/// frame ([`Entry::removal`]); then a screen that came down in this frame before the visit was done
/// leaves it the stock light in the same frame, before anything of a published volume is drawn
/// uncovered; with the screen down the view keeps its bindings (visit.rs `Visit::stocked`).
fn uncovered(mut commands: Commands, mut entry: ResMut<Entry>, mut loading: Option<ResMut<nvf_play::loading::Loading>>, arrival: Option<Res<Arrival>>) {
    let screen = loading.as_deref().is_some_and(|l| l.starting() || l.travelling());
    let e = &mut *entry;
    e.removal(screen, &mut commands);
    if screen {
        return;
    }
    // An unscreened arrival waits for scripts, the room and the device only. As
    // soon as the worker starts, lift immediately into the normal late fade.
    if e.visits.visit().is_some_and(|v| matches!(v.phase, Phase::Unarmed | Phase::Armed) && arrival.as_deref().is_some_and(|a| a.admits(Some(v.place)))) {
        return;
    }
    if let Some(d) = e.visits.uncovered(Instant::now()) {
        e.conclude(&d, false, &mut commands);
    }
    tell(&e.visits, loading.as_deref_mut());
}

/// A solved request shown in `mode` at `level` (the visit's: 0 while a late volume waits for its
/// first draw, its fade's ramp, else 1): the share the mode's (all or, off, none: the stock light
/// through the same bindings and texture) times the level, with the mode's view; its key stays, so
/// nothing is solved, made or bound again (gpu.rs writes the uniform). Whether it is a solved one.
fn shown(request: &mut RtgiRequest, mode: Mode, level: f32) -> bool {
    let Some(s) = request.solved.as_mut() else { return false };
    (s.share, s.view) = (mode.share() * level.clamp(0.0, 1.0), mode.number());
    true
}

/// Whether [`shown`] would change the request.
fn shows_otherwise(request: &RtgiRequest, mode: Mode, level: f32) -> bool {
    request.solved.as_ref().is_some_and(|s| (s.share, s.view) != (mode.share() * level.clamp(0.0, 1.0), mode.number()))
}

/// [`FLIP`]: the next mode, at once; the visit's state is not touched. One line a press.
fn flip(keys: Option<Res<ButtonInput<KeyCode>>>, mut entry: ResMut<Entry>, request: Option<ResMut<RtgiRequest>>) {
    if !keys.is_some_and(|k| k.just_pressed(FLIP)) {
        return;
    }
    entry.mode = entry.mode.next();
    let level = entry.visits.level(Instant::now());
    // Only the entry's own visit's request: the exterior window's (another place) keeps its share
    // and view.
    let mine = entry.visits.visit().map(|v| v.place);
    let solved = request.filter(|r| Some(r.place) == mine).is_some_and(|mut r| shown(&mut r, entry.mode, level));
    info!("rtgi entry: F8: {}{}", entry.mode.name(), if solved { "" } else { " (no solved volume now; kept for the next)" });
}

#[derive(Component)]
struct DebugLine;

/// The debug line's words: the mode; the room as the render world last said it (its cell, points,
/// batch size and batches; live: idle or the round on; the Pip-Boy bounce's lane); the Pip-Boy
/// bounce's switch and the gain aid from the main world's live light.
fn debug_text(mode: Mode, room: Option<&live::RoomShown>, bounce: Option<live::BounceShown>) -> String {
    let mut s = format!("RTGI F8: {}", mode.name());
    match room {
        None => s += " | no live room",
        Some(r) => {
            s += &format!(" | {:08X}: {} pts, {}x{} | live ", r.place.cell, r.points, r.per, r.batches);
            s += &r.round.map_or_else(|| "idle".to_string(), |n| format!("round {n}"));
            if let Some(b) = bounce.filter(|b| b.lane) {
                s += &format!(
                    " | Pip-Boy F7 {}: {}, {} lights, {}/s, pace {}",
                    if b.off { "off" } else { "on" },
                    r.lane,
                    r.lights,
                    r.per_second,
                    r.pace
                );
            }
        }
    }
    if let Some(gain) = bounce.and_then(|b| b.gain) {
        s += &format!(" | gain {gain}");
    }
    s
}

/// The debug line at the top left while the entry is on (its aid, a developer's: never in a
/// player's game), its words refreshed every [`LINE_SECS`]: UI text, never a log line.
fn debug_line(mut commands: Commands, entry: Res<Entry>, light: Option<Res<live::LiveLight>>, time: Res<Time<Real>>, mut line: Query<&mut Text, With<DebugLine>>, mut since: Local<Option<f32>>) {
    let Ok(mut text) = line.single_mut() else {
        if since.is_none() {
            let node = Node { position_type: PositionType::Absolute, left: Val::Px(12.0), top: Val::Px(12.0), ..default() };
            let font = TextFont { font_size: nvf_play::interface::font_units(16.0), ..default() };
            commands.spawn((DebugLine, node, Text::default(), font, TextColor(Color::WHITE), GlobalZIndex(1000), Pickable::IGNORE));
            *since = Some(LINE_SECS);
        }
        return;
    };
    let waited = since.get_or_insert(LINE_SECS);
    *waited += time.delta_secs();
    if *waited < LINE_SECS {
        return;
    }
    *waited = 0.0;
    let room = entry.link.lock().shown.clone();
    let mut words = debug_text(entry.mode, room.as_ref(), light.as_deref().map(live::LiveLight::bounce_shown));
    // The RT lamp shadows' mode, slots and rays a frame (rt_shadows.rs, their hard arm alone).
    let rt = crate::rt_shadows::debug_words();
    if !rt.is_empty() {
        words += " | ";
        words += &rt;
    }
    if text.0 != words {
        text.0 = words;
    }
}

/// What the screen waits for of the visit.
fn tell(visits: &Visits, loading: Option<&mut nvf_play::loading::Loading>) {
    let Some(l) = loading else { return };
    // The intro and a seamless swap own their own timing. They never wait for RTGI.
    let wait = if l.starting() || l.travelling() { visits.wait() } else { Wait::Nothing };
    let (busy, drawing) = (wait == Wait::Light, wait == Wait::Draw);
    if (l.rtgi_busy, l.rtgi_drawing) != (busy, drawing) {
        (l.rtgi_busy, l.rtgi_drawing) = (busy, drawing);
    }
}

impl Entry {
    /// The room of this frame, and the worker on it.
    fn take(&mut self, here: Place, deadline: Instant, root: Entity, capture: &Capture, disk: Disk, live: Option<&mut live::LiveLight>) -> Result<(), String> {
        let start = Instant::now();
        // What may move each shape is read only for the RT lamp shadows' own structure (their aid).
        let taken = capture.take(root, here.cell, &CaptureLimits { parts: crate::rt_shadows::wants_parts(), ..CaptureLimits::default() });
        let capture_ms = ms(start.elapsed());
        self.taken = Some(Taken { capture_ms, ..default() });
        let (observed, census) = taken.map_err(|why| format!("the capture: {why}"))?;
        // The light the entry is solved in, by its lamps' entities: what live updates hold the
        // light of play against (read again in the same frame: the same light).
        if let (Some(live), Ok(light)) = (live, capture.lighting().seen(root, CaptureLimits::default().lamps)) {
            live.entered(here, light);
        }
        let progress = Arc::new(Mutex::new(Progress { started: Some(Instant::now()), deadline: Some(deadline), ..default() }));
        self.taken = Some(Taken { capture_ms, shapes: census.candidates, progress: Some(progress.clone()), ..default() });
        let (link, budget) = (self.link.clone(), self.budget.clone());
        let work = move |cancel: &(dyn Fn() -> bool + Sync)| {
            let outcome = solve(observed, here, &disk, &link, &budget, deadline, cancel, &progress);
            Progress::lock(&progress).ended = Some(Instant::now());
            Report { outcome }
        };
        self.worker.start(here, work)
    }

    /// The worker's result for the current visit: published, with the clock read just before, or the
    /// stock light (`screen`: a start's or a travel's screen up).
    fn result(&mut self, report: Report, screen: bool, commands: &mut Commands) {
        let Some(place) = self.visits.visit().map(|v| v.place) else { return };
        let refused = match report.outcome {
            Ok(solved) => {
                // Past the give-up limit, or the visit ended meanwhile: dropped, its allowance with it.
                let now = Instant::now();
                let Some(admitted) = self.visits.solved(place, now) else { return };
                if admitted == (Admitted::Late { lifted: true }) {
                    self.lifted_line(&format!("at the limit of {} s", self.visits.limits().hold.as_secs_f64()));
                }
                // In time at the mode's share; late at none, until its first draw starts the fade.
                let mut request = solved.request;
                shown(&mut request, self.mode, self.visits.level(now));
                commands.insert_resource(request);
                if let Some(t) = self.taken.as_mut() {
                    t.lit = Some((solved.points, solved.atlas, solved.fit.b, solved.fit.g, solved.peak));
                }
                // The room stays noted while its volume's first frames are drawn (#8069).
                self.shown = solved.shown;
                return;
            }
            Err(why) => why,
        };
        if let Some(d) = self.visits.refused(place, Instant::now(), refused) {
            self.conclude(&d, screen, commands);
        }
    }

    /// The visit's one line. The stock light under the screen drops the request (its allowance goes
    /// with the texture) once the screen has looked in this frame ([`Entry::removal`]); with the
    /// screen down it keeps the view's bindings (visit.rs `Visit::stocked`; `screen`: a start's or a
    /// travel's screen up).
    fn conclude(&mut self, step: &Do, screen: bool, commands: &mut Commands) {
        let Some(v) = self.visits.visit().copied() else { return };
        let at = format!("rtgi entry: {:08X} visit {}", v.place.cell, v.place.travels);
        let since = |t: Option<Instant>| t.zip(v.armed).map(|(t, a)| ms(t.saturating_duration_since(a)));
        let way = match since(v.taken) {
            Some(taken) => format!("taken {taken:.0} ms after arming, {}", self.taken.as_ref().map_or_else(|| "no capture".into(), times)),
            None => "nothing taken".into(),
        };
        let held = v.held().as_secs_f64();
        match step {
            Do::Lit(_) => {
                let (points, atlas, b, g, peak) = self.taken.as_ref().and_then(|t| t.lit).unwrap_or_default();
                let peak = peak as f64 / f64::from(1 << 20);
                let published = since(v.published).unwrap_or_default();
                match (v.lifted, v.fade) {
                    (Some(lifted), Some(fade)) => {
                        let drawn = v.published.map_or(0.0, |p| ms(fade.saturating_duration_since(p)));
                        let after = ms(fade.saturating_duration_since(lifted));
                        info!(
                            "{at}: admitted late, {after:.0} ms after the screen lifted; fading in over {:.2} s: {points} points, atlas {atlas:?}, fit b {b:.3} g {g:.3}, peak {peak:.1} MiB; {way}; published {published:.0} ms after arming, drawn {drawn:.0} ms later; the screen held {held:.2} s for it",
                            self.visits.limits().fade.as_secs_f64()
                        );
                        self.fading = Some((v.place, 0));
                    }
                    _ => {
                        let drawn = v.ended.zip(v.published).map_or(0.0, |(e, p)| ms(e.saturating_duration_since(p)));
                        info!(
                            "{at}: admitted, bound before the screen lifts: {points} points, atlas {atlas:?}, fit b {b:.3} g {g:.3}, peak {peak:.1} MiB; {way}; published {published:.0} ms after arming, drawn {drawn:.0} ms later; the screen held {held:.2} s for it"
                        );
                    }
                }
                // Only now, the line said: the RT effects' contact count may begin (rt_shadows/render.rs `may_count`).
                self.link.lock().admitted = Some(v.place);
            }
            Do::Stock(_, why) => {
                self.worker.cancel();
                // Decided on whether the screen still covers the visit, whatever phase got here. Once
                // it does not (it lifted at the hold, or came down first), the view keeps its
                // bindings, so that nothing is specialised again in front of the player: the warm
                // empty texture stays (the stock light, share 0), or, where a volume was already
                // published (in time with the screen down before its draw, a late one's draw not come
                // in time, or the render world ended a late visit: visit.rs `GAVE_UP`), another empty
                // one replaces it. Under the screen the request goes, but only once the screen has
                // looked in this frame: it may come down in this very frame (its timeout, or a
                // settle already counting: after the pipelines' cap took the draw's wait off, the
                // screen may settle while a volume is still published and not drawn).
                match v.stocked(screen) {
                    Stocked::Removed => self.remove = Some(v.place),
                    Stocked::Emptied => empty_again(commands, v.place),
                    Stocked::Kept => {}
                }
                (self.fading, self.shown) = (None, None);
                info!("{at}: refused, {why}; stock light for the visit; {way}; the screen held {held:.2} s for it");
            }
            Do::Lifted(_, why) => self.lifted_line(why),
            _ => {}
        }
    }

    /// The room's take refused (`Do::Take`): the visit's stock light. In play, where its warm texture
    /// was asked for in this very frame with nothing of the room there before (`fresh`), that request
    /// goes too, before any view was specialised for a room refused (#8339); under the screen the
    /// stock light's removal takes it ([`Entry::removal`]).
    fn take_refused(&mut self, place: Place, why: String, screen: bool, fresh: bool, commands: &mut Commands) {
        let Some(d) = self.visits.refused(place, Instant::now(), why) else { return };
        self.conclude(&d, screen, commands);
        if fresh && !screen {
            take_away(commands, place);
        }
    }

    /// [design] The removal [`Entry::conclude`] left for after the screen looked in this frame
    /// (`screen`: a start's or a travel's screen up now): decided again on the screen as it is
    /// now, so that a screen that came down in this very frame (its timeout, or a settle already
    /// counting: after the pipelines' cap, nvf_play loading.rs `cap_pipelines`, took the draw's wait
    /// off, the screen may settle while a volume is still published and not drawn, and the render
    /// world may end the light in the frame the settle ends) keeps the view's bindings as any stock
    /// light in play does (visit.rs
    /// `Visit::stocked`), and one still up takes the request away. Only for the visit it was left
    /// for, stocked; a visit left meanwhile (`Do::Forget`) took its request and the removal with it.
    /// The commands are applied in `Last`, before the render world extracts this frame, and touch
    /// only this visit's request ([`take_away`], [`empty_again`]).
    fn removal(&mut self, screen: bool, commands: &mut Commands) {
        let Some(place) = self.remove.take() else { return };
        let Some(v) = self.visits.visit().filter(|v| v.place == place && v.phase == Phase::Stock) else { return };
        match v.stocked(screen) {
            Stocked::Removed => take_away(commands, place),
            Stocked::Emptied => empty_again(commands, place),
            Stocked::Kept => {}
        }
    }

    /// The visit left (`Do::Forget`): what was kept of it goes, its lost-room guard too (#8069).
    fn forgot(&mut self) {
        (self.taken, self.fading, self.remove, self.shown) = (None, None, None, None);
    }

    /// [design, #8069] The admitted room's lost-room guard ([`lost::UntilShown`]) let go once the
    /// render world drew its visit's volume steadily for [`lost::SHOWN_SECS`] (`run`), with one
    /// line; without one once the render world ended that visit's light (`ended`), which draws it no
    /// more. Frames that stop coming keep it held: that is the point.
    fn presented(&mut self, run: lost::Run, ended: Option<Place>) {
        if self.shown.as_ref().is_some_and(|s| Some(s.place()) == ended) {
            self.shown = None;
            return;
        }
        let Some(shown) = self.shown.take_if(|s| s.shown(run)) else { return };
        let place = shown.place();
        let (frames, secs) = run.stretch(place).map_or((0, 0.0), |(n, d)| (n, d.as_secs_f64()));
        info!(
            "rtgi entry: {:08X} visit {}: its volume drawn in {frames} frames in a row; the lost-room guard let go ({secs:.1} s steady, no two frames more than {} s apart)",
            place.cell,
            place.travels,
            lost::STALL.as_secs()
        );
    }

    /// The screen let go while the room is still being solved: one line, with the worker's way so far.
    fn lifted_line(&self, why: &str) {
        let Some(v) = self.visits.visit().copied() else { return };
        let way = self.taken.as_ref().map_or_else(|| "no capture".into(), times);
        info!(
            "rtgi entry: {:08X} visit {}: the screen lifted {why}; the room is still being solved (given up {} s after arming), the stock light meanwhile; {way}",
            v.place.cell,
            v.place.travels,
            self.visits.limits().give_up.as_secs_f64()
        );
    }

    /// Once a frame: the visit's request shown at its level (a late volume's fade, driven here, its
    /// share alone changed: gpu.rs writes the uniform, nothing else); the line at the fade's end.
    fn fade(&mut self, here: Option<Place>, now: Instant, request: Option<&mut ResMut<RtgiRequest>>) {
        let level = self.visits.level(now);
        if let Some(r) = request.filter(|r| Some(r.place()) == here && shows_otherwise(r, self.mode, level)) {
            shown(r, self.mode, level);
        }
        let Some((place, frames)) = self.fading.as_mut() else { return };
        *frames += 1;
        if level < 1.0 {
            return;
        }
        let (place, frames) = (*place, *frames);
        self.fading = None;
        let secs = self.visits.visit().and_then(|v| v.fade).map_or(0.0, |f| now.saturating_duration_since(f).as_secs_f64());
        info!("rtgi entry: {:08X} visit {}: faded in after {secs:.2} s ({frames} frames); the bounce light at full share", place.cell, place.travels);
    }
}

/// [design] The entry's one rule for taking its request away, as the exterior window's driver's
/// (rtgi_window/driver.rs `writes` and its `end`): the resource is shared with the window, so the
/// command looks at it as it is applied and takes away only a request of the entry's visit `place`;
/// another place's (the window's, an exterior's) is never removed here. Used by a visit left
/// (`Do::Forget`) and by the stock light's removal under the screen ([`Entry::removal`]).
fn take_away(commands: &mut Commands, place: Place) {
    commands.queue(move |world: &mut World| {
        if world.get_resource::<RtgiRequest>().is_some_and(|r| r.place() == place) {
            world.remove_resource::<RtgiRequest>();
        }
    });
}

/// The same room: its cell and travel, whatever its game token (the opening's room is first seen
/// without one, #8339).
fn same_room(a: Place, b: Place) -> bool {
    a.cell == b.cell && a.travels == b.travels
}

/// [#8339] Where a left visit's request goes on to: the place `here` when it is the opening's room,
/// admitted as an arrival, given its first game token (the same room; no game before, one now).
fn carried(left: Place, here: Option<Place>, arriving: bool) -> Option<Place> {
    here.filter(|p| arriving && left.game.is_none() && p.game.is_some() && same_room(*p, left))
}

/// [design, #8339] The request of the place left, `from`, becomes the warm empty texture of `to`,
/// the same room ([`carried`]), in the same frame: the render world replaces the texture with the
/// views' bindings kept, where taking it away would unbind them until the next visit's warm
/// texture. Another place's (the window's) is never replaced and none is added ([`take_away`]'s rule).
fn carry_over(commands: &mut Commands, from: Place, to: Place) {
    commands.queue(move |world: &mut World| {
        if world.get_resource::<RtgiRequest>().is_some_and(|r| r.place() == from) {
            world.insert_resource(RtgiRequest::empty(to, WARM));
        }
    });
}

/// [design] The stock light in play with a volume published (`Stocked::Emptied`): the empty texture
/// [`GAVE_UP`] of the entry's visit `place` replaces this visit's request, or goes in where there is
/// none; another place's (the window's) is never replaced here ([`take_away`]'s rule).
fn empty_again(commands: &mut Commands, place: Place) {
    commands.queue(move |world: &mut World| {
        if world.get_resource::<RtgiRequest>().is_none_or(|r| r.place() == place) {
            world.insert_resource(RtgiRequest::empty(place, GAVE_UP));
        }
    });
}

/// The capture's and the worker's times, for the line; a stage still at work said as unfinished.
fn times(t: &Taken) -> String {
    let mut out = format!("capture {:.2} ms in one pass ({} shapes)", t.capture_ms, t.shapes);
    let Some(p) = t.progress.as_ref().map(|p| Progress::lock(p).clone()) else { return out };
    let total = p.started.map(|s| ms(p.ended.unwrap_or_else(Instant::now).saturating_duration_since(s))).unwrap_or_default();
    let mut stages: Vec<String> = p.done.iter().map(|(name, ms, cut)| format!("{name} {ms:.1}{}", if *cut { " (up to the give-up limit)" } else { "" })).collect();
    if let Some(e) = p.entry {
        stages.extend([("tables and build", e.prepare), ("reach", e.reach), ("moments", e.moments), ("pack", e.pack), ("fit", e.fit)].map(|(name, d)| format!("{name} {:.1}", ms(d))));
    }
    if let Some((name, since)) = p.at {
        stages.push(format!("{name} unfinished after {:.1}", ms(since.elapsed())));
    }
    let state = if p.ended.is_some() { "" } else { " so far, at work" };
    out += &format!(", worker {total:.1} ms{state} ({})", stages.join(", "));
    out
}

/// Threads for the scene and the fit: half the machine's, leaving the cell reads and the pipeline
/// compiles under the screen theirs [design].
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, MOST_THREADS))
}

/// On the worker: the room read again and put together, its scene, the entry on the GPU and the fit;
/// the request made of it here, off the main thread. The fit read the volume whole with the reader
/// the request would check it with, and only one it accepts comes to constants.
#[allow(clippy::too_many_arguments)]
fn solve(observed: Observed, here: Place, disk: &Disk, link: &Link, budget: &Budget, deadline: Instant, cancel: &(dyn Fn() -> bool + Sync), progress: &Mutex<Progress>) -> Result<Solved, String> {
    let stop = || cancel() || Instant::now() >= deadline;
    let late = |stage: &str| if cancel() { format!("{stage}: cancelled") } else { format!("the give-up limit passed in {stage}") };
    let floor = Progress::stage(progress, "navmeshes", || disk.floor(here.cell))?;
    // The RT effects' parts (their aid's hard arm alone): records asked and boxes found only then.
    let limits = Limits { sampling: Some(SamplerBudget::Entry(deadline)), parts: crate::rt_shadows::wants_parts(), ..Limits::default() };
    let collected = Progress::stage(progress, "assembly", || assemble(observed, floor, disk, &limits, &stop)).map_err(|e| match e {
        Stop::Refused(why) => format!("the room: {why}"),
        Stop::Cancelled => late("the room"),
    })?;
    let threads = threads();
    let tally = &collected.tally;
    info!("rtgi entry: {:08X} visit {}: {} emitting materials ({} with a glow map) on {} shapes", here.cell, here.travels, tally.emitters, tally.with_glow, tally.emitting_shapes);
    let (light, seeds, parts) = (collected.light, collected.seeds, collected.parts);
    let mut scene = Progress::stage(progress, "scene", || nvf_rtgi::prepare(collected.scene, &SceneLimits::default(), threads, &stop)).map_err(|e| if stop() { late("the scene") } else { format!("the scene: {e}") })?;
    let mut samples = collected.emission_samples;
    samples.retain(|sample| Tables::supports_position(sample.position));
    scene.set_emission_samples(samples)?;
    let (gpu, [reach, moments]) = Progress::stage(progress, "kernels", || link.wait_for_kernels(deadline, cancel))?;
    let mut config = EntryConfig::new(deadline);
    config.gather.threads = threads;
    config.gather.emission_gain = crate::dev_aids::rtgi_emission_gain();
    // Look development: allow sheltered surfaces to lose more of the cell ambient
    // and bounced light to keep its hue. Fit the gain to the same room-brightness target.
    let mut direction = 0.0;
    if let Some(look) = crate::rt_settings::tuning() {
        let fit = nvf_rtgi::FitConfig {
            share: look.share,
            least: look.least,
            pull: look.pull,
            cap: 20.0,
            emission: config.gather.emission,
            offset: config.offset,
            threads,
            ..Default::default()
        };
        direction = look.direction;
        info!("rtgi entry: pronounced light balance, share {:.3}, least {:.3}, pull {:.3}, directional spill {direction:.3}", fit.share, fit.least, fit.pull);
        config.fit = Some(fit);
    }
    // Look development for #7082 (a developer aid, rt_settings.rs `KNEE_AID`): the knee on the look's
    // fit, or on the default fit nvf_rtgi_live makes without one (the same emission, offset and threads).
    // Said once a run. Not under Physical lighting, whose fit makes no constants (nvf_rtgi
    // `PHYSICAL_FITTED`): the config stays as it is there.
    if let Some(knee) = crate::rt_settings::knee().filter(|_| light.source == nvf_rtgi::Source::Display) {
        let fit = config.fit.unwrap_or_else(|| nvf_rtgi::FitConfig { emission: config.gather.emission, offset: config.offset, threads, ..Default::default() });
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| info!("rtgi entry: test aid {}: the fit's pay x {knee:.3} (share {:.3}, least {:.3}, pull {:.3}, cap {:.1})", crate::rt_settings::KNEE_AID, fit.share, fit.least, fit.pull, fit.cap));
        config.fit = Some(nvf_rtgi::FitConfig { knee, ..fit });
    }
    // Live updates admitted: the room is kept on success (its reservations stay taken) and handed to
    // the render world alone.
    let live = link.lock().live == Some(Ok(()));
    let (device, queue) = (gpu.device.clone(), gpu.queue.clone());
    // From here the room's work is on the queue: a device lost meanwhile marks the room for the next
    // start of this build (lost.rs, #7974). Held past the worker's return, whatever its way out (the
    // give-up limit too): handed to the queue, which lets it go once the work submitted until then is
    // done (#8069). Declared before the waves, so handed on after they are dropped.
    let retire = queue.clone();
    let _on_gpu = lost::on_gpu(here.cell).until(move |guard| {
        let _gate = device::gate();
        // Let go with a grace (lost.rs `GRACE`): a lost device's fence may read as done (#8134 review).
        retire.on_submitted_work_done(move || guard.done());
    });
    let waves = WgpuWaves::new(gpu.device, gpu.queue, reach, moments, Poll::External).map_err(|r| r.to_string())?;
    let mut waves = if live { waves.keeping() } else { waves }.with_gate(device::gate);
    let (mut entered, fit) = Progress::stage(progress, "entry", || enter_and_fit(&scene, &light, &seeds, &config, &mut waves, budget, cancel)).map_err(|r| r.to_string())?;
    // Under Physical lighting (rtgi_volume.rs `light_source`): one line a visit that its light is the physical
    // source's; its fit makes no constants (nvf_rtgi `PHYSICAL_FITTED`) and refuses only for no receivers or no bounce.
    if light.source == nvf_rtgi::Source::Physical {
        info!("rtgi entry: {:08X} visit {}: solved in physical mode: lamps and directional lit as the physical light loop draws them, no ambient, no display fit", here.cell, here.travels);
    }
    let kept = std::mem::replace(&mut entered.kept, Err(String::new()));
    {
        let mut p = Progress::lock(progress);
        p.done.retain(|(name, ..)| *name != "entry");
        p.entry = Some(entered.timings);
    }
    let f = match fit {
        FitOutcome::Fitted(f) => f,
        FitOutcome::Stock(why) => {
            if let Ok(kept) = kept {
                waves.forget(kept);
            }
            return Err(format!("the fit: {why:?}"));
        }
    };
    let (points, atlas, peak) = (entered.volume.counts.reached, entered.volume.atlas, entered.peak_bytes);
    let fit = Fit { direction, ..Fit::from(&f) };
    let (emission, rays) = (entered.volume.emission, config.gather.rays as u32);
    // A worker cancelled (its visit left) or past the give-up limit returns here, before its texture
    // is made and filled: the next visit's room waits for it (`Worker::busy`), and its result would
    // be dropped anyway.
    if stop() {
        if let Ok(kept) = kept {
            waves.forget(kept);
        }
        return Err(late("the publication"));
    }
    let charge: Charge = Arc::new(entered.atlas_reservation);
    let request = RtgiRequest::fitted(here, SOLVED, Arc::new(entered.volume), fit, 1.0, charge);
    let request = if kept.is_ok() { request.written_live() } else { request };
    // Its texture made and filled here, so that a publication in play (late) costs the render thread
    // no upload; under the screen too, one way for both. Refused, before anything is made, where the
    // bind's admission would refuse its sides or bytes on this device (a refusal of the visit, under
    // the screen where it is still up), or where its making left an error.
    let request = match request.premade(&device, &queue) {
        Ok(request) => request,
        Err(why) => {
            if let Ok(kept) = kept {
                waves.forget(kept);
            }
            return Err(format!("the volume's texture: {why}"));
        }
    };
    // Handed on before the result: a result dropped (late, of a visit left) leaves it to the render
    // world, which gives it up as its visit ends.
    match kept {
        Ok(kept) => {
            let mut owned = live::Owned::new(here, emission, rays, kept, queue.clone());
            // The RT lamp shadows' own structure (rt_shadows/split.rs, their aid alone): its inputs go
            // with the kept room, moved, not copied (the scene's instance offsets taken out of it, the
            // parts); the render world takes the room apart on a thread of its own once it took the room,
            // after this result is handed on. The bounce light's tables and structure are not touched.
            if limits.parts {
                owned.effects = Some(crate::rt_shadows::split::PartsInputs { place: here, firsts: Arc::new(scene.take_instance_firsts()), parts: Arc::new(parts) });
            }
            link.lock().kept.push(owned);
        }
        Err(why) => {
            if live {
                info!("rtgi live: {:08X} visit {}: the room is not kept ({why}); the entry's light alone", here.cell, here.travels);
            }
        }
    }
    // The room stays noted past the queue's work, until its volume's first frames were drawn: the
    // hang may come with them (#8069). Armed here, while `_on_gpu` is still held, so there is no gap;
    // not for a worker stopped meanwhile (its visit left during the texture's making, the give-up
    // limit), whose result is dropped as it is polled.
    let shown = (!stop()).then(|| lost::until_shown(here));
    Ok(Solved { request, points, atlas, fit, peak, shown })
}

#[cfg(test)]
mod tests;
