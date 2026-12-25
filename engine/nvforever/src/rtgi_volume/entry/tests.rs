//! The visit's way with a clock of the test's and results that come when the test says (no GPU).

use super::super::plan::{plan, Admission, Key, Now, Plan};
use super::super::{made, Charge, HookState, Place, RtgiRequest};
use super::device::{word, Link};
use super::live::{BounceShown, RoomShown};
use super::{debug_text, empty_again, take_away, uncovered, Entry, Mode};
use super::visit::{ramp, Admitted, Do, Frame, Limits, Phase, Stocked, Visits, Wait, GAVE_UP, SOLVED, WARM};
use crate::rtgi_collect::worker::{Polled, Worker};
use bevy::ecs::system::{Commands, ResMut, RunSystemOnce};
use bevy::ecs::world::World;
use bevy::render::render_resource::CachedRenderPipelineId;
use nvf_play::loading::Loading;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_millis(1500);
const GIVE_UP: Duration = Duration::from_secs(20);
const FADE: Duration = Duration::from_millis(1500);

fn doc(travels: u64) -> Place {
    Place { cell: 0x0010_4C7A, travels, game: Some(7) }
}

/// A frame at `t` ms: under a screen, scripts made, the room loaded, the device admitted.
fn at(t0: Instant, ms: u64, here: Option<Place>) -> Frame<'static> {
    Frame { now: t0 + Duration::from_millis(ms), here, screen: true, arrival: false, scripts: true, loaded: true, device: Some(Ok(())), room: true, acked: None, ended: None }
}

fn ms(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn visits() -> Visits {
    Visits::new(Limits { hold: LIMIT, give_up: GIVE_UP, fade: FADE })
}

fn in_time(a: Option<Admitted>) -> bool {
    a == Some(Admitted::InTime)
}

fn phase(v: &Visits) -> Option<Phase> {
    v.visit().map(|v| v.phase)
}

fn stock(steps: &[Do]) -> Option<&str> {
    steps.iter().find_map(|d| match d {
        Do::Stock(_, why) => Some(why.as_str()),
        _ => None,
    })
}

#[test]
fn the_intro_grants_only_its_opening_room_and_the_first_script_game() {
    let (now, place) = (Instant::now(), doc(0));
    let pending = Place { game: None, ..place };
    let mut arrival = super::Arrival::default();
    arrival.step(Some(pending), false, false, now);
    assert!(!arrival.admits(Some(pending)), "the room under the menu is not an arrival");
    arrival.step(Some(pending), true, false, now);
    assert!(arrival.admits(Some(pending)));
    arrival.step(Some(pending), false, false, ms(now, 1));
    arrival.step(Some(place), false, false, ms(now, 5));
    assert!(arrival.admits(Some(place)), "scripts started after the intro released them");
    assert!(!arrival.admits(Some(pending)));
    let replacement = Place { game: Some(8), ..place };
    arrival.step(Some(replacement), false, false, ms(now, 6));
    assert!(!arrival.admits(Some(replacement)), "a loaded game cannot inherit the opening");
}

#[test]
fn a_seamless_swap_can_warm_either_side_but_never_another_trip_or_a_refused_device() {
    let now = Instant::now();
    for p in [doc(1), Place { cell: 0x0000_7E57, ..doc(2) }] {
        let mut arrival = super::Arrival::default();
        arrival.step(Some(p), false, true, now);
        arrival.step(Some(p), false, false, ms(now, 100));
        let key = RtgiRequest::empty(p, WARM).key();
        let state = Now { here: Some(p), hook: HookState::Installed, admission: Admission::Granted, open: arrival.admits(Some(p)), views: true, bound_before: None, ended: None };
        assert_eq!(plan(Some(key), &state, None), Plan::Bind { new: true });
        let refused = Now { admission: Admission::Refused, ..state };
        assert_eq!(plan(Some(key), &refused, None), Plan::Stock(super::super::plan::Why::Refused));
        let next = Place { travels: p.travels + 1, ..p };
        arrival.step(Some(next), false, false, ms(now, 110));
        assert!(!arrival.admits(Some(next)));
        arrival.step(Some(p), false, true, now);
        arrival.step(Some(p), false, false, now + GIVE_UP);
        assert!(!arrival.admits(Some(p)), "the arrival cannot leave admission open");
    }
}

/// The arrival closes at the visits' give-up limit, the test aid's shorter one too, not the
/// constant's.
#[test]
fn an_arrival_closes_at_the_visits_give_up_limit() {
    let (now, p) = (Instant::now(), doc(1));
    let short = Visits::new(Limits { hold: LIMIT, give_up: Duration::from_secs(3), fade: FADE }).limits().give_up;
    let mut arrival = super::Arrival::new(short);
    arrival.step(Some(p), false, true, now);
    arrival.step(Some(p), false, false, ms(now, 2900));
    assert!(arrival.admits(Some(p)));
    arrival.step(Some(p), false, false, ms(now, 3000));
    assert!(!arrival.admits(Some(p)), "closed at the shortened limit");
}

/// An admitted arrival has no screen to hold: past the hold it still waits for its room (the
/// previous worker busy), taken with the give-up limit from arming; past that limit, the stock
/// light. A screened visit keeps its hold (`the_stock_lights_request_turns_on_the_screen`).
#[test]
fn an_arrival_waits_for_its_room_past_the_hold() {
    let (t0, p) = (Instant::now(), doc(1));
    let arrival = |t, room| Frame { arrival: true, room, ..at(t0, t, Some(p)) };
    let mut v = visits();
    assert_eq!(v.frame(&arrival(0, false)), [Do::Warm(p)]);
    assert!(v.frame(&arrival(1500, false)).is_empty(), "the hold does not end it");
    assert_eq!(v.frame(&arrival(5000, true)), [Do::Take(p, t0 + GIVE_UP)]);
    let mut v = visits();
    v.frame(&arrival(0, false));
    assert_eq!(stock(&v.frame(&arrival(20_000, false))), Some("the give-up limit of 20 s passed before the room could be taken"));
}

/// A take refused in play in the frame its warm texture was first asked for: that request goes
/// with the stock light, so no view is specialised for the room refused; one already there before
/// the frame stays (the view keeps its bindings).
#[test]
fn a_take_refused_in_play_takes_away_the_warm_texture_of_its_frame() {
    let (t0, p) = (Instant::now(), doc(1));
    for (fresh, after) in [(true, None), (false, Some(Key { place: p, revision: WARM, solved: false }))] {
        let mut v = visits();
        assert_eq!(v.frame(&Frame { arrival: true, ..at(t0, 0, Some(p)) }), [Do::Warm(p), Do::Take(p, t0 + GIVE_UP)]);
        let mut world = World::new();
        world.insert_resource(entry_of(v));
        world
            .run_system_once(move |mut commands: Commands, mut e: ResMut<Entry>| {
                commands.insert_resource(RtgiRequest::empty(p, WARM));
                e.take_refused(p, "the capture: no world camera".into(), false, fresh, &mut commands);
            })
            .expect("the system runs");
        assert_eq!(phase(&world.resource::<Entry>().visits), Some(Phase::Stock));
        assert_eq!(request_key(&world), after);
    }
}

/// The opening's room given its first game token keeps its warm texture, carried over to the place
/// with the token as the visit without one is forgotten; never for another room, another trip, a
/// game that changed, or without the arrival; never over the window's request, nor added.
#[test]
fn the_openings_warm_texture_is_carried_over_to_its_game() {
    let p = doc(0);
    let pending = Place { game: None, ..p };
    assert_eq!(super::carried(pending, Some(p), true), Some(p));
    assert_eq!(super::carried(pending, Some(p), false), None, "not admitted as an arrival");
    assert_eq!(super::carried(pending, Some(doc(1)), true), None, "another trip");
    assert_eq!(super::carried(pending, Some(Place { cell: 0x0000_7E57, ..p }), true), None, "another room");
    assert_eq!(super::carried(p, Some(Place { game: Some(8), ..p }), true), None, "a game that changed");
    assert_eq!(super::carried(pending, None, true), None);
    let out = Place { cell: 0x000D_A726, travels: 0, game: Some(7) };
    let window = Some(RtgiRequest::window_empty(out, 1).key());
    for (there, after) in [(Some(RtgiRequest::empty(pending, WARM)), Some(Key { place: p, revision: WARM, solved: false })), (Some(RtgiRequest::window_empty(out, 1)), window), (None, None)] {
        let mut world = World::new();
        if let Some(r) = there {
            world.insert_resource(r);
        }
        world.run_system_once(move |mut commands: Commands| super::carry_over(&mut commands, pending, p)).expect("the system runs");
        assert_eq!(request_key(&world), after);
    }
}

#[test]
fn an_unscreened_arrival_waits_for_the_room_then_fades_without_holding_play() {
    let (now, p) = (Instant::now(), doc(1));
    let mut arrival = super::Arrival::default();
    arrival.step(Some(p), false, true, now);
    let mut v = visits();
    let mut f = Frame { loaded: false, room: false, ..at(now, 0, Some(p)) };
    assert!(v.frame(&f).is_empty());
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(arrival);
    world.run_system_once(uncovered).unwrap();
    assert_eq!(phase(&world.resource::<Entry>().visits), Some(Phase::Unarmed));
    f.loaded = true;
    assert_eq!(world.resource_mut::<Entry>().visits.frame(&f), [Do::Warm(p)]);
    world.run_system_once(uncovered).unwrap();
    assert_eq!(phase(&world.resource::<Entry>().visits), Some(Phase::Armed));
    let mut idle = Loading::default();
    super::tell(&world.resource::<Entry>().visits, Some(&mut idle));
    assert!(!idle.rtgi_busy && !idle.rtgi_drawing);
    f.room = true;
    assert_eq!(world.resource_mut::<Entry>().visits.frame(&f), [Do::Take(p, now + GIVE_UP)]);
    world.run_system_once(uncovered).unwrap();
    let mut entry = world.resource_mut::<Entry>();
    let v = &mut entry.visits;
    assert_eq!((phase(v), v.wait()), (Some(Phase::Late), Wait::Nothing));
    assert_eq!(v.solved(p, ms(now, 250)), Some(Admitted::Late { lifted: false }));
    assert_eq!(v.level(ms(now, 250)), 0.0);
    f.acked = Some((p, SOLVED));
    f.now = ms(now, 300);
    f.screen = false;
    assert_eq!(v.frame(&f), [Do::Lit(p)]);
    assert_eq!(v.level(ms(now, 300) + FADE), 1.0);
}

/// The whole way: armed, warmed, taken, published, drawn; the screen waits for the light up to the
/// publication and for its draw after it.
#[test]
fn a_visit_is_lit_once_its_draw_is_said() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    let steps = v.frame(&at(t0, 0, Some(p)));
    assert_eq!(steps, [Do::Warm(p), Do::Take(p, t0 + GIVE_UP)]);
    assert_eq!(v.wait(), Wait::Light);
    assert!(v.frame(&at(t0, 300, Some(p))).is_empty(), "the worker is at it");
    assert!(in_time(v.solved(p, ms(t0, 400))));
    assert_eq!((phase(&v), v.wait()), (Some(Phase::Published), Wait::Draw));
    assert!(v.frame(&Frame { acked: Some((p, WARM)), ..at(t0, 420, Some(p)) }).is_empty(), "the empty texture's word is none");
    assert_eq!(v.frame(&Frame { acked: Some((p, SOLVED)), ..at(t0, 450, Some(p)) }), [Do::Lit(p)]);
    assert_eq!(v.wait(), Wait::Nothing);
    assert_eq!(v.visit().unwrap().held(), Duration::from_millis(450));
    assert!(v.frame(&at(t0, 2000, Some(p))).is_empty(), "nothing more in the visit");
}

/// Past the publication the limit no longer counts: the draw waits as pipelines do, and no cap of
/// the visit's own runs after or beside theirs.
#[test]
fn after_the_publication_only_the_screen_limits_the_wait() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 1400))));
    for t in [1500, 5000, 16_000, 60_000] {
        assert!(v.frame(&at(t0, t, Some(p))).is_empty());
        assert_eq!(v.wait(), Wait::Draw);
    }
    // The screen's cap for pipelines takes it down: the stock light, said once.
    assert_eq!(v.uncovered(ms(t0, 60_100)), Some(Do::Stock(p, "the screen came down before the volume was drawn under it".into())));
    assert_eq!(v.wait(), Wait::Nothing);
    assert!(v.uncovered(ms(t0, 60_200)).is_none());
}

/// A volume published in time whose screen comes down before its draw (the pipelines' cap): the
/// stock light in that frame, and with the screen down the request is kept as the empty texture
/// [`GAVE_UP`] in place of the volume, not taken away, so the view keeps its bindings and nothing is
/// specialised again in front of the player. Both ways the screen-down stock light comes: the
/// system after the screen looked (`uncovered`) and the next frame's look (`frame`, no screen).
#[test]
fn a_volume_not_drawn_before_the_screen_comes_down_keeps_an_empty_texture_bound() {
    let (t0, p) = (Instant::now(), doc(0));
    let published = || {
        let mut v = visits();
        v.frame(&at(t0, 0, Some(p)));
        assert!(in_time(v.solved(p, ms(t0, 400))));
        assert!(v.frame(&Frame { acked: Some((p, WARM)), ..at(t0, 16_000, Some(p)) }).is_empty(), "drawn with the warm texture alone");
        assert_eq!((phase(&v), v.wait()), (Some(Phase::Published), Wait::Draw));
        v
    };
    let why = "the screen came down before the volume was drawn under it";
    let mut v = published();
    assert_eq!(v.uncovered(ms(t0, 16_100)), Some(Do::Stock(p, why.into())));
    let mut w = published();
    assert_eq!(stock(&w.frame(&Frame { screen: false, ..at(t0, 16_100, Some(p)) })), Some(why));
    for v in [&v, &w] {
        let visit = v.visit().unwrap();
        assert_eq!((visit.phase, visit.lifted), (Phase::Stock, None), "stock, and never let go at the hold");
        assert_eq!(visit.stocked(false), Stocked::Emptied, "the screen is down: the empty texture replaces the volume");
    }
    // In play (no screen open), with the volume held: the empty texture is bound in its place, a
    // new texture of the same visit, not a first binding.
    let (solved, empty) = (Key { place: p, revision: SOLVED, solved: true }, RtgiRequest::empty(p, GAVE_UP).key());
    let in_play = Now { here: Some(p), hook: HookState::Installed, admission: Admission::Granted, open: false, views: true, bound_before: None, ended: None };
    assert_eq!(plan(Some(empty), &in_play, Some(solved)), Plan::Bind { new: true });
}

/// The entry's resource around `visits`, as `add` makes it, with no worker, device word or aid.
fn entry_of(visits: Visits) -> Entry {
    Entry { visits, worker: Worker::default(), link: Default::default(), budget: Default::default(), taken: None, again: None, travelled: None, mode: Mode::default(), fading: None, remove: None, shown: None }
}

/// A solved volume of `p`, as the worker publishes it.
fn solved_request(p: Place) -> RtgiRequest {
    RtgiRequest::fitted(p, SOLVED, Arc::new(made::made([0, 0, 0])), made::FIT, 1.0, Arc::new(()))
}

/// The key of the request in `world`, none where there is none.
fn request_key(world: &World) -> Option<Key> {
    world.get_resource::<RtgiRequest>().map(RtgiRequest::key)
}

/// A start's screen up, or none.
fn screen(up: bool) -> Loading {
    if up {
        Loading::starting_for_test(false)
    } else {
        Loading::default()
    }
}

/// `conclude` run as `entry` runs it, with its commands applied.
fn conclude_in(world: &mut World, step: Do, screen: bool) {
    world.run_system_once(move |mut commands: Commands, mut e: ResMut<Entry>| e.conclude(&step, screen, &mut commands)).expect("the system runs");
}

/// The `uncovered` system with a published volume not yet drawn: nothing while the screen is up;
/// in the frame it comes down, the stock light, and the request ends as the empty texture
/// (`GAVE_UP`) in the volume's place, not removed (the call site and `conclude`'s mapping, where
/// the reviewer's case was).
#[test]
fn the_uncovered_system_keeps_an_empty_texture_in_place_of_an_undrawn_volume() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 400))));
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(solved_request(p));
    world.insert_resource(screen(true));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!(request_key(&world), Some(Key { place: p, revision: SOLVED, solved: true }), "the screen is up: nothing changes");
    assert_eq!(world.resource::<Entry>().visits.visit().map(|v| v.phase), Some(Phase::Published));
    world.insert_resource(screen(false));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!(world.resource::<Entry>().visits.visit().map(|v| v.phase), Some(Phase::Stock));
    assert_eq!(request_key(&world), Some(Key { place: p, revision: GAVE_UP, solved: false }), "kept as the empty texture, not removed");
    assert_eq!(world.resource::<Entry>().remove, None);
}

/// A stock light decided in `entry` with the screen up leaves its removal for after the screen
/// looked in the frame: the screen still up, the request goes; down in that very frame (its
/// timeout), the view keeps its bindings (the warm texture stays; a published volume gives way to
/// the empty texture). A removal left for another visit does nothing.
#[test]
fn a_removal_under_the_screen_waits_for_the_screens_look() {
    let (t0, p) = (Instant::now(), doc(0));
    let warm = Key { place: p, revision: WARM, solved: false };
    // A refusal while the room is solved (the worker's result, a panic), the warm texture bound.
    for (up, after) in [(true, None), (false, Some(warm))] {
        let mut v = visits();
        v.frame(&at(t0, 0, Some(p)));
        let d = v.refused(p, ms(t0, 600), "the fit: NoReceivers").expect("refused");
        let mut world = World::new();
        world.insert_resource(entry_of(v));
        world.insert_resource(RtgiRequest::empty(p, WARM));
        conclude_in(&mut world, d, true);
        assert_eq!(request_key(&world), Some(warm), "the screen has not looked yet: nothing removed");
        assert_eq!(world.resource::<Entry>().remove, Some(p));
        world.insert_resource(screen(up));
        world.run_system_once(uncovered).expect("the system runs");
        assert_eq!(request_key(&world), after, "screen up {up}");
        assert_eq!(world.resource::<Entry>().remove, None, "taken once");
    }
    // The render world ending a published visit under the screen, the screen down in that frame.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 400))));
    let steps = v.frame(&Frame { ended: Some((p, "Refused")), ..at(t0, 500, Some(p)) });
    let d = steps.into_iter().find(|d| matches!(d, Do::Stock(..))).expect("the stock light");
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(solved_request(p));
    conclude_in(&mut world, d, true);
    assert_eq!(request_key(&world).map(|k| k.revision), Some(SOLVED));
    world.insert_resource(screen(false));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!(request_key(&world), Some(Key { place: p, revision: GAVE_UP, solved: false }));
    // Left for another visit (a stale place): the current visit, stocked under the screen (so the
    // phase alone would let a removal through), keeps its request; the removal is dropped.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let d = v.refused(p, ms(t0, 600), "the fit: NoReceivers").expect("refused");
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(RtgiRequest::empty(p, WARM));
    conclude_in(&mut world, d, true);
    assert_eq!(world.resource::<Entry>().visits.visit().map(|v| v.phase), Some(Phase::Stock));
    world.resource_mut::<Entry>().remove = Some(doc(9));
    world.insert_resource(screen(true));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!((request_key(&world), world.resource::<Entry>().remove), (Some(warm), None));
}

/// The request is shared with the exterior window (rtgi_window/driver.rs `writes`): the entry takes
/// away, or replaces with the empty texture, only its own visit's, looked at as each command is
/// applied; the window's (another place) stays. The removal under the screen, its empty texture
/// when the screen came down in that frame, the stock light in play, and the rule itself as a visit
/// left (`Do::Forget`) uses it.
#[test]
fn the_entry_never_takes_away_or_replaces_the_windows_request() {
    let (t0, p) = (Instant::now(), doc(0));
    let out = Place { cell: 0x000D_A726, travels: 0, game: Some(7) };
    let window = Some(RtgiRequest::window_empty(out, 1).key());
    // A refusal under the screen, the window's request in before the screen looked: not removed.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let d = v.refused(p, ms(t0, 600), "the fit: NoReceivers").expect("refused");
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(RtgiRequest::empty(p, WARM));
    conclude_in(&mut world, d, true);
    assert_eq!(world.resource::<Entry>().remove, Some(p));
    world.insert_resource(RtgiRequest::window_empty(out, 1));
    world.insert_resource(screen(true));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!((request_key(&world), world.resource::<Entry>().remove), (window, None), "the window's stays");
    // The render world ending a published visit under the screen, the screen down as it looked:
    // the empty texture does not go over the window's.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 400))));
    let steps = v.frame(&Frame { ended: Some((p, "Refused")), ..at(t0, 500, Some(p)) });
    let d = steps.into_iter().find(|d| matches!(d, Do::Stock(..))).expect("the stock light");
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(solved_request(p));
    conclude_in(&mut world, d, true);
    world.insert_resource(RtgiRequest::window_empty(out, 1));
    world.insert_resource(screen(false));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!(request_key(&world), window, "not replaced");
    // A published volume not drawn as the screen came down (the stock light in play, `conclude`):
    // the empty texture does not go over the window's.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 400))));
    let mut world = World::new();
    world.insert_resource(entry_of(v));
    world.insert_resource(RtgiRequest::window_empty(out, 1));
    world.insert_resource(screen(false));
    world.run_system_once(uncovered).expect("the system runs");
    assert_eq!(world.resource::<Entry>().visits.visit().map(|v| v.phase), Some(Phase::Stock));
    assert_eq!(request_key(&world), window, "not replaced");
    // The rule: this visit's request goes, the window's stays; the empty texture replaces this
    // visit's, goes in where there is none, never over the window's.
    let gave_up = Some(Key { place: p, revision: GAVE_UP, solved: false });
    for (there, taken, emptied) in [
        (Some(RtgiRequest::empty(p, WARM)), None, gave_up),
        (Some(RtgiRequest::window_empty(out, 1)), window, window),
        (None, None, gave_up),
    ] {
        let mut world = World::new();
        if let Some(r) = there.clone() {
            world.insert_resource(r);
        }
        world.run_system_once(move |mut commands: Commands| take_away(&mut commands, p)).expect("the system runs");
        assert_eq!(request_key(&world), taken, "taken away");
        let mut world = World::new();
        if let Some(r) = there {
            world.insert_resource(r);
        }
        world.run_system_once(move |mut commands: Commands| empty_again(&mut commands, p)).expect("the system runs");
        assert_eq!(request_key(&world), emptied, "emptied");
    }
}

/// The stock light's request by where the screen is, not by the phase that got there: under the
/// screen (the hold passed before the room was taken, the device, the render world, a refusal) the
/// request goes as before; with the screen down before the room was taken the warm texture stays
/// where it was asked for and nothing is added where none was; a visit let go at the hold keeps
/// its bindings under a later screen too.
#[test]
fn the_stock_lights_request_turns_on_the_screen() {
    let (t0, p) = (Instant::now(), doc(0));
    let stocked = |v: &Visits, screen: bool| v.visit().map(|v| v.stocked(screen));
    // Under the screen: removed.
    let mut v = visits();
    let steps = v.frame(&Frame { room: false, ..at(t0, 0, Some(p)) });
    assert_eq!(steps, [Do::Warm(p)]);
    assert_eq!(stock(&v.frame(&Frame { room: false, ..at(t0, 1500, Some(p)) })), Some("the limit of 1.5 s passed before the room could be taken"));
    assert_eq!(stocked(&v, true), Some(Stocked::Removed));
    let mut v = visits();
    assert!(stock(&v.frame(&Frame { device: Some(Err("no")), ..at(t0, 0, Some(p)) })).is_some());
    assert_eq!(stocked(&v, true), Some(Stocked::Removed));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 400))));
    assert_eq!(stock(&v.frame(&Frame { ended: Some((p, "Refused")), ..at(t0, 500, Some(p)) })), Some("the render world: Refused"));
    assert_eq!(stocked(&v, true), Some(Stocked::Removed), "published, but under the screen");
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(v.refused(p, ms(t0, 600), "the fit: NoReceivers").is_some());
    assert_eq!(stocked(&v, true), Some(Stocked::Removed));
    // The screen down before the room was taken: the warm texture (asked for) stays; unarmed, none
    // was asked for and none is added.
    let mut v = visits();
    v.frame(&Frame { room: false, ..at(t0, 0, Some(p)) });
    assert_eq!(v.uncovered(ms(t0, 100)), Some(Do::Stock(p, "the screen came down first".into())));
    assert_eq!(stocked(&v, false), Some(Stocked::Kept));
    let mut v = visits();
    v.frame(&Frame { scripts: false, ..at(t0, 0, Some(p)) });
    assert_eq!(v.uncovered(ms(t0, 100)), Some(Do::Stock(p, "the screen came down first".into())));
    assert_eq!(stocked(&v, false), Some(Stocked::Kept));
    // Let go at the hold: in play whatever screen is up later (as the `lifted` way always was).
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    v.frame(&at(t0, 1500, Some(p)));
    assert_eq!(stock(&v.frame(&at(t0, 20_000, Some(p)))), Some("the give-up limit of 20 s passed while the room was being solved, after the screen lifted"));
    assert_eq!((stocked(&v, true), stocked(&v, false)), (Some(Stocked::Kept), Some(Stocked::Kept)));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    v.frame(&at(t0, 1500, Some(p)));
    assert_eq!(v.solved(p, ms(t0, 3000)), Some(Admitted::Late { lifted: false }));
    assert!(stock(&v.frame(&Frame { screen: false, ..at(t0, 23_000, Some(p)) })).is_some());
    assert_eq!((stocked(&v, true), stocked(&v, false)), (Some(Stocked::Emptied), Some(Stocked::Emptied)));
}

/// Under the start's screen nothing is armed before the scripts are made and a save put back, nor
/// before the destination is loaded: the limit counts from when both are so.
#[test]
fn a_visit_arms_once_its_scripts_are_made_and_its_room_is_loaded() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    for (t, scripts, loaded) in [(0, false, false), (900, true, false), (1500, false, true), (1600, true, false)] {
        assert!(v.frame(&Frame { scripts, loaded, room: loaded, ..at(t0, t, Some(p)) }).is_empty());
        assert_eq!((phase(&v), v.wait()), (Some(Phase::Unarmed), Wait::Nothing));
    }
    assert_eq!(v.frame(&at(t0, 2400, Some(p))), [Do::Warm(p), Do::Take(p, ms(t0, 2400) + GIVE_UP)]);
    assert_eq!(v.wait(), Wait::Light);
    assert_eq!(v.visit().unwrap().armed, Some(ms(t0, 2400)));
}

/// The game's token comes with the scripts: the visit of no game is another one, dropped unarmed.
#[test]
fn the_start_without_its_game_is_another_visit() {
    let t0 = Instant::now();
    let before = Place { game: None, ..doc(0) };
    let mut v = visits();
    assert!(v.frame(&Frame { scripts: false, ..at(t0, 0, Some(before)) }).is_empty());
    let steps = v.frame(&at(t0, 10, Some(doc(0))));
    assert_eq!(steps, [Do::Forget, Do::Warm(doc(0)), Do::Take(doc(0), ms(t0, 10) + GIVE_UP)]);
}

/// A travel into the same cell while the first visit's worker is out: that one is let go; its
/// result and refusal mean nothing to the second.
#[test]
fn a_travel_into_the_same_cell_with_a_worker_out() {
    let (t0, a, b) = (Instant::now(), doc(1), doc(2));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(a)));
    // The new visit's room is not loaded yet: the first forgotten at once, the second armed later.
    assert_eq!(v.frame(&Frame { loaded: false, room: false, ..at(t0, 100, Some(b)) }), [Do::Forget]);
    assert_eq!(v.solved(a, ms(t0, 200)), None, "the first visit's volume, late, is not published");
    assert!(v.refused(a, ms(t0, 200), "late").is_none(), "nor its refusal");
    assert_eq!(v.frame(&at(t0, 300, Some(b))), [Do::Warm(b), Do::Take(b, ms(t0, 300) + GIVE_UP)]);
    assert!(in_time(v.solved(b, ms(t0, 500))));
}

/// A travel into the same cell while the first visit's draw is still to be said: its word, coming
/// late, does not lift the second's screen.
#[test]
fn a_travel_into_the_same_cell_with_a_word_out() {
    let (t0, a, b) = (Instant::now(), doc(1), doc(2));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(a)));
    assert!(in_time(v.solved(a, ms(t0, 300))));
    assert_eq!(v.frame(&at(t0, 400, Some(b))), [Do::Forget, Do::Warm(b), Do::Take(b, ms(t0, 400) + GIVE_UP)]);
    assert!(v.frame(&Frame { acked: Some((a, SOLVED)), ..at(t0, 450, Some(b)) }).is_empty());
    assert!(in_time(v.solved(b, ms(t0, 900))));
    assert!(v.frame(&Frame { acked: Some((a, SOLVED)), ..at(t0, 950, Some(b)) }).is_empty(), "still the first visit's word");
    assert_eq!(v.wait(), Wait::Draw);
    assert_eq!(v.frame(&Frame { acked: Some((b, SOLVED)), ..at(t0, 1000, Some(b)) }), [Do::Lit(b)]);
}

/// Frames whose readers issued no draw with the held texture say nothing: the visit waits.
#[test]
fn a_frame_not_drawn_says_nothing() {
    let p = doc(0);
    let solved = Some(Key { place: p, revision: SOLVED, solved: true });
    assert_eq!(word(solved, true), Some((p, SOLVED)));
    assert_eq!(word(solved, false), None, "no issued reader draw with the held texture");
    assert_eq!(word(Some(Key { place: p, revision: WARM, solved: false }), true), None, "the empty texture");
    assert_eq!(word(None, true), None);
    let (t0, mut v) = (Instant::now(), visits());
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 300))));
    for t in [310, 320, 330] {
        assert!(v.frame(&at(t0, t, Some(p))).is_empty(), "skipped frames");
    }
    assert_eq!(v.wait(), Wait::Draw);
}

/// What bevy_pbr's `NvfRtgiDrawn` does once it runs: a watched pipeline's draw notes the volume
/// texture its view bind group was made with; another pipeline, or a group made without the volume,
/// notes nothing. (No device: the decision is `NvfRtgiDrawWatch::note`'s.)
#[test]
fn a_watched_reader_notes_its_groups_texture() {
    use bevy::pbr::NvfRtgiDrawWatch;
    use bevy::render::render_resource::TextureViewId;
    let (reader, other) = (CachedRenderPipelineId::new(7), CachedRenderPipelineId::new(8));
    let (solved, warm) = (TextureViewId::new(), TextureViewId::new());
    let mut watch = NvfRtgiDrawWatch::default();
    let noted = |w: &NvfRtgiDrawWatch| w.drawn.lock().unwrap().take();
    watch.note(reader, Some(solved));
    assert_eq!(noted(&watch), None, "nothing watched: no volume waits");
    watch.readers.insert(reader);
    watch.note(other, Some(solved));
    assert_eq!(noted(&watch), None, "a pipeline that does not read");
    watch.note(reader, None);
    assert_eq!(noted(&watch), None, "a group made without the volume's entries");
    watch.note(reader, Some(warm));
    assert_eq!(noted(&watch), Some(warm), "the group's texture, the warm one kept where the group was not made again");
    watch.note(reader, Some(solved));
    assert_eq!(noted(&watch), Some(solved));
}

/// A skipped draw notes nothing: `NvfRtgiDrawn` is the last command of `DrawMaterial`, after
/// `DrawMesh`, and a tuple of render commands returns at the first that skips or fails, before the
/// commands after it run (vendored bevy_render's tuple, read here as it is: no device is needed).
#[test]
fn a_skipped_draw_notes_nothing() {
    use bevy::pbr::{DrawMaterial, DrawMesh, NvfRtgiDrawn, SetMaterialBindGroup, SetMeshBindGroup, SetMeshViewBindGroup, SetMeshViewBindingArrayBindGroup, MATERIAL_BIND_GROUP_INDEX};
    use bevy::render::render_phase::SetItemPipeline;
    type Ends = (SetItemPipeline, SetMeshViewBindGroup<0>, SetMeshViewBindingArrayBindGroup<1>, SetMeshBindGroup<2>, SetMaterialBindGroup<MATERIAL_BIND_GROUP_INDEX>, DrawMesh, NvfRtgiDrawn);
    let _note_after_the_draw: fn(DrawMaterial) -> Ends = |d| d;
    let draw = include_str!("../../../../vendor/bevy_render/src/render_phase/draw.rs").replace("\r\n", "\n");
    let tuple = &draw[draw.find("macro_rules! render_command_tuple_impl").expect("the tuple's impl")..];
    let tuple = &tuple[..tuple.find("all_tuples!").unwrap_or(tuple.len())];
    for branch in ["match $name::render(_item, $view, None, $name, _pass) {", "match $name::render(_item, $view, Some($entity), $name, _pass) {"] {
        let at = tuple.find(branch).unwrap_or_else(|| panic!("the tuple renders each command in turn: {branch}"));
        let next = &tuple[at..at + 400.min(tuple.len() - at)];
        assert!(next.contains("RenderCommandResult::Skip => return RenderCommandResult::Skip"), "a skip returns before the next command: {next}");
    }
}

/// Past the hold the screen lifts with the stock light and the room goes on being solved (late
/// admission: it was the stock light for the visit before); past the give-up limit the visit has the
/// stock light to its end, and a result after it is not published.
#[test]
fn past_the_limit_the_visit_keeps_the_stock_light() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let steps = v.frame(&at(t0, 1500, Some(p)));
    assert_eq!(steps, [Do::Lifted(p, "at the limit of 1.5 s".into())]);
    assert_eq!((phase(&v), v.wait()), (Some(Phase::Late), Wait::Nothing), "the screen is let go");
    assert_eq!(v.visit().unwrap().held(), LIMIT);
    assert!(v.frame(&Frame { screen: false, ..at(t0, 10_000, Some(p)) }).is_empty(), "solving in play, nothing to do");
    let steps = v.frame(&Frame { screen: false, ..at(t0, 20_000, Some(p)) });
    assert_eq!(stock(&steps), Some("the give-up limit of 20 s passed while the room was being solved, after the screen lifted"));
    assert_eq!(v.wait(), Wait::Nothing);
    assert_eq!(v.solved(p, ms(t0, 19_990)), None, "a result looked at after the stock light is dropped, whatever its time");
    assert!(v.frame(&Frame { acked: Some((p, SOLVED)), ..at(t0, 20_100, Some(p)) }).is_empty());
    assert_eq!(phase(&v), Some(Phase::Stock));
    assert_eq!(v.visit().unwrap().held(), LIMIT, "the screen was held up to the hold alone");
    // A result whose publication would come at the hold is late; at the give-up limit, dropped.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.solved(p, t0 + LIMIT), Some(Admitted::Late { lifted: true }));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.solved(p, t0 + GIVE_UP), None);
}

/// Late admission whole: the screen lifts at the hold, the volume is published at share 0, its
/// first draw starts the fade, the fade runs to full share; the visit is lit (live updates and the RT
/// effects go by that), and the screen was held for the hold alone.
#[test]
fn a_late_volume_fades_in_after_its_first_draw() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.frame(&at(t0, 1500, Some(p))), [Do::Lifted(p, "at the limit of 1.5 s".into())]);
    assert_eq!(v.level(ms(t0, 1600)), 1.0, "nothing solved to show yet: the level does not matter");
    assert_eq!(v.solved(p, ms(t0, 2100)), Some(Admitted::Late { lifted: false }));
    assert_eq!((phase(&v), v.wait()), (Some(Phase::Arriving), Wait::Nothing));
    assert_eq!(v.level(ms(t0, 2100)), 0.0, "published at share 0");
    // The warm texture's word and frames with no draw say nothing; it waits at share 0.
    assert!(v.frame(&Frame { screen: false, acked: Some((p, WARM)), ..at(t0, 2120, Some(p)) }).is_empty());
    assert!(v.frame(&Frame { screen: false, ..at(t0, 2140, Some(p)) }).is_empty());
    assert_eq!(v.level(ms(t0, 2140)), 0.0);
    assert_eq!(v.frame(&Frame { screen: false, acked: Some((p, SOLVED)), ..at(t0, 2150, Some(p)) }), [Do::Lit(p)]);
    let visit = *v.visit().unwrap();
    assert_eq!((visit.phase, visit.lifted, visit.fade), (Phase::Lit, Some(ms(t0, 1500)), Some(ms(t0, 2150))));
    assert_eq!(visit.held(), LIMIT, "the screen held for the hold alone");
    assert_eq!(v.level(ms(t0, 2150)), 0.0);
    let mid = v.level(ms(t0, 2150 + 750));
    assert!((mid - 0.5).abs() < 1e-6, "halfway: {mid}");
    assert_eq!(v.level(ms(t0, 2150 + 1500)), 1.0);
    assert_eq!(v.level(ms(t0, 60_000)), 1.0);
    assert!(v.frame(&Frame { screen: false, ..at(t0, 30_000, Some(p)) }).is_empty(), "lit: the give-up limit no longer counts");
    assert_eq!(phase(&v), Some(Phase::Lit));
}

/// The ramp: 0 at its start, 1 at its end and after, rising all the way, no step at either end.
#[test]
fn the_fade_ramps_smoothly() {
    let f = |ms: u64| ramp(Duration::from_millis(ms), FADE);
    assert_eq!((f(0), f(1500), f(4000)), (0.0, 1.0, 1.0));
    let mut was = 0.0;
    for ms in (10..=1500).step_by(10) {
        let now = f(ms);
        assert!(now > was, "rising at {ms} ms");
        was = now;
    }
    assert!(f(10) < 1e-3 && 1.0 - f(1490) < 1e-3, "no step at either end");
    assert_eq!(ramp(Duration::from_millis(5), Duration::ZERO), 1.0, "no fade: all at once");
}

/// A result that comes in the frame the hold passes, before the frame looked: the screen is let go
/// in that look and the volume goes the late way.
#[test]
fn a_result_at_the_hold_lifts_the_screen_and_goes_late() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.solved(p, ms(t0, 1700)), Some(Admitted::Late { lifted: true }));
    let visit = *v.visit().unwrap();
    assert_eq!((visit.phase, visit.lifted, visit.ended), (Phase::Arriving, Some(ms(t0, 1700)), Some(ms(t0, 1700))));
    assert_eq!(v.wait(), Wait::Nothing);
    assert!(v.frame(&at(t0, 1710, Some(p))).is_empty(), "no second lift");
}

/// In time stays as it was: within the hold the volume is drawn under the screen at full share, no
/// fade.
#[test]
fn in_time_there_is_no_fade() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(in_time(v.solved(p, ms(t0, 900))));
    assert_eq!(v.level(ms(t0, 900)), 1.0, "published at full share");
    assert_eq!(v.frame(&Frame { acked: Some((p, SOLVED)), ..at(t0, 950, Some(p)) }), [Do::Lit(p)]);
    let visit = *v.visit().unwrap();
    assert_eq!((visit.lifted, visit.fade), (None, None));
    assert_eq!(v.level(ms(t0, 951)), 1.0);
}

/// Late, a refusal of the worker (the fit, the budget), a panic or the render world's end: the stock
/// light for the visit with its own reason, never the give-up limit's before it.
#[test]
fn a_late_refusal_keeps_its_reason() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    v.frame(&at(t0, 1500, Some(p)));
    assert_eq!(v.refused(p, ms(t0, 3000), "the fit: NoReceivers"), Some(Do::Stock(p, "the fit: NoReceivers".into())));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    v.frame(&at(t0, 1500, Some(p)));
    let d = v.refused(p, t0 + GIVE_UP, "entry: the entry deadline expired");
    assert_eq!(d, Some(Do::Stock(p, "the give-up limit of 20 s passed while the room was being solved, after the screen lifted".into())));
    // The render world ends it, published or not, screen or not.
    for published in [false, true] {
        let mut v = visits();
        v.frame(&at(t0, 0, Some(p)));
        v.frame(&at(t0, 1500, Some(p)));
        if published {
            assert!(v.solved(p, ms(t0, 2000)).is_some());
        }
        let steps = v.frame(&Frame { screen: false, ended: Some((p, "Late")), ..at(t0, 2100, Some(p)) });
        assert_eq!(stock(&steps), Some("the render world: Late"), "published {published}");
        assert_eq!(v.visit().unwrap().published.is_some(), published, "the caller replaces a published one with the empty texture");
    }
    const { assert!(GAVE_UP > SOLVED, "the empty texture after a given-up late volume replaces it, being newer") };
}

/// Leaving while late, at each step (solving, published, fading): forgotten, its result dropped; the
/// next visit's results never meet the left one's keys.
///
/// Step 0 leaves while the late worker is still at it: as in the game (entry.rs, `room` needs
/// `!worker.busy()`), the next visit's room waits until the cancelled worker has returned (its
/// result dropped as stale), then is taken; its deadline still counts from its own arming.
#[test]
fn leaving_a_late_visit_forgets_it() {
    let (t0, a, b) = (Instant::now(), doc(1), doc(2));
    for step in 0..3 {
        let mut v = visits();
        // Step 0: `a`'s late worker, at work until it is cancelled, then held until the test lets it return.
        let mut worker = Worker::<u32>::default();
        let (release, held) = std::sync::mpsc::channel::<()>();
        if step == 0 {
            worker
                .start(a, move |cancel| {
                    while !cancel() {
                        std::thread::yield_now();
                    }
                    held.recv().ok();
                    7
                })
                .unwrap();
        }
        v.frame(&at(t0, 0, Some(a)));
        v.frame(&at(t0, 1500, Some(a)));
        if step >= 1 {
            assert!(v.solved(a, ms(t0, 2000)).is_some());
        }
        if step >= 2 {
            assert_eq!(v.frame(&Frame { screen: false, acked: Some((a, SOLVED)), ..at(t0, 2050, Some(a)) }), [Do::Lit(a)]);
        }
        // The frame that leaves: the worker is looked at with the new visit first (entry.rs), which cancels it.
        if step == 0 {
            assert_eq!(worker.poll(Some(b)), Polled::Busy, "cancelled, not returned yet");
        }
        assert_eq!(v.frame(&Frame { loaded: false, room: false, ..at(t0, 2100, Some(b)) }), [Do::Forget], "step {step}");
        assert_eq!(v.solved(a, ms(t0, 2200)), None, "step {step}: the left visit's volume");
        assert!(v.refused(a, ms(t0, 2200), "late").is_none());
        if step == 0 {
            assert!(worker.busy());
            assert_eq!(v.frame(&Frame { room: !worker.busy(), ..at(t0, 2300, Some(b)) }), [Do::Warm(b)], "armed and warmed; the room waits for the worker");
            release.send(()).unwrap();
            let last = loop {
                match worker.poll(Some(b)) {
                    Polled::Busy => std::thread::yield_now(),
                    other => break other,
                }
            };
            assert_eq!(last, Polled::Stale, "its result dropped");
            assert_eq!(v.frame(&Frame { room: !worker.busy(), ..at(t0, 2350, Some(b)) }), [Do::Take(b, ms(t0, 2300) + GIVE_UP)]);
        } else {
            assert_eq!(v.frame(&Frame { room: !worker.busy(), ..at(t0, 2300, Some(b)) }), [Do::Warm(b), Do::Take(b, ms(t0, 2300) + GIVE_UP)]);
        }
        assert!(v.frame(&Frame { acked: Some((a, SOLVED)), ..at(t0, 2400, Some(b)) }).is_empty(), "step {step}: the left visit's word");
        assert_eq!(v.level(ms(t0, 2400)), 1.0);
    }
}

/// A late volume whose first draw never comes is refused at the give-up limit's length after its
/// publication (its own reason), in play, with no screen up; the word coming in that very frame
/// still lights it. Counted from the publication: one published just before the give-up limit has
/// as long as any other.
#[test]
fn a_late_volume_never_drawn_is_refused_after_its_draw_limit() {
    let (t0, p) = (Instant::now(), doc(0));
    let late = |published: u64| {
        let mut v = visits();
        v.frame(&at(t0, 0, Some(p)));
        assert_eq!(v.frame(&at(t0, 1500, Some(p))), [Do::Lifted(p, "at the limit of 1.5 s".into())]);
        assert_eq!(v.solved(p, ms(t0, published)), Some(Admitted::Late { lifted: false }));
        assert_eq!(v.draw_deadline(), Some(ms(t0, published) + GIVE_UP));
        v
    };
    for published in [3000, 19_900] {
        let mut v = late(published);
        let edge = published + GIVE_UP.as_millis() as u64;
        for t in [published + 1, 20_100, edge - 1] {
            assert!(v.frame(&Frame { screen: false, acked: Some((p, WARM)), ..at(t0, t, Some(p)) }).is_empty(), "published {published}, at {t}: still waited for");
            assert_eq!((phase(&v), v.level(ms(t0, t))), (Some(Phase::Arriving), 0.0));
        }
        let steps = v.frame(&Frame { screen: false, ..at(t0, edge, Some(p)) });
        assert_eq!(stock(&steps), Some("its late volume was not drawn within 20 s of its publication"), "published {published}");
        assert_eq!(phase(&v), Some(Phase::Stock));
        assert!(v.visit().unwrap().published.is_some(), "the caller replaces the published volume with an empty texture (GAVE_UP)");
        assert_eq!(v.draw_deadline(), None);
        assert!(v.frame(&Frame { screen: false, acked: Some((p, SOLVED)), ..at(t0, edge + 10, Some(p)) }).is_empty(), "a word after it lights nothing");
        assert_eq!(v.level(ms(t0, edge + 10)), 1.0, "no solved request is left to scale");
        // The word in the frame the limit passes: lit, not refused.
        let mut v = late(published);
        assert_eq!(v.frame(&Frame { screen: false, acked: Some((p, SOLVED)), ..at(t0, edge, Some(p)) }), [Do::Lit(p)]);
    }
}

/// The give-up limit is never shorter than the hold; with both tiny (the test aids) a room still
/// being solved is refused as soon as the frame looks.
#[test]
fn the_give_up_limit_is_never_below_the_hold() {
    let v = Visits::new(Limits { hold: LIMIT, give_up: Duration::from_millis(10), fade: FADE });
    assert_eq!(v.limits().give_up, LIMIT);
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = Visits::new(Limits { hold: Duration::from_millis(1), give_up: Duration::from_millis(2), fade: FADE });
    assert_eq!(v.frame(&at(t0, 0, Some(p))), [Do::Warm(p), Do::Take(p, ms(t0, 2))]);
    let steps = v.frame(&at(t0, 5, Some(p)));
    assert_eq!(steps, [Do::Lifted(p, "at the limit of 0.001 s".into())]);
    let steps = v.frame(&Frame { screen: false, ..at(t0, 6, Some(p)) });
    assert_eq!(stock(&steps), Some("the give-up limit of 0.002 s passed while the room was being solved, after the screen lifted"));
}

/// A room that is not ready by the limit, and a device that never answers, run out the same way.
#[test]
fn the_limit_runs_while_the_room_and_the_device_are_waited_for() {
    let (t0, p) = (Instant::now(), doc(0));
    for frame in [Frame { room: false, ..at(t0, 0, Some(p)) }, Frame { device: None, ..at(t0, 0, Some(p)) }] {
        let mut v = visits();
        let first = v.frame(&frame);
        assert!(!first.contains(&Do::Take(p, t0 + GIVE_UP)));
        assert_eq!(v.wait(), Wait::Light);
        let steps = v.frame(&Frame { now: t0 + LIMIT, ..frame });
        assert_eq!(stock(&steps), Some("the limit of 1.5 s passed before the room could be taken"));
    }
    let mut v = visits();
    assert!(v.frame(&Frame { device: None, ..at(t0, 0, Some(p)) }).is_empty(), "without the device's answer nothing is warmed");
}

/// A device without ray queries: nothing taken, nothing warmed, the screen not held for a frame.
#[test]
fn a_device_refused_in_stage_one_takes_nothing_and_holds_nothing() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    let steps = v.frame(&Frame { device: Some(Err("the device has no ray queries")), ..at(t0, 0, Some(p)) });
    assert_eq!(steps, [Do::Stock(p, "the device: the device has no ray queries".into())]);
    assert_eq!(v.wait(), Wait::Nothing);
    assert_eq!(v.visit().unwrap().held(), Duration::ZERO);
    let mut v = visits();
    assert!(v.frame(&Frame { scripts: false, device: Some(Err("no")), ..at(t0, 0, Some(p)) }).is_empty(), "not even armed before the scripts");
    assert_eq!(v.wait(), Wait::Nothing);
}

/// Kernels that failed to compile are the device's refusal, latched once (#7337): a device admitted
/// by stage one is refused from then on, and the next visit warms nothing and takes no room, where
/// it would otherwise capture and prepare it and only then fail at the kernels' wait.
#[test]
fn a_kernel_failure_is_the_devices_refusal() {
    let link = Link::default();
    assert_eq!(link.lock().latch_kernels(), None, "no answer from the kernels yet");
    link.lock().capability = Some(Ok(()));
    assert_eq!(link.lock().latch_kernels(), None, "kernels still being made");
    link.lock().kernels = Some(Err("the shader did not compile".into()));
    let why = link.lock().latch_kernels();
    assert_eq!(why.as_deref(), Some("the kernels: the shader did not compile"));
    assert_eq!(link.lock().latch_kernels(), None, "said once");
    let capability = link.lock().capability.clone();
    assert_eq!(capability, Some(Err("the kernels: the shader did not compile".into())));
    assert!(link.lock().gpu.is_none());
    // A failure before stage one answered is its answer too (stage one then asks nothing).
    let early = Link::default();
    early.lock().kernels = Some(Err("no thread".into()));
    assert_eq!(early.lock().latch_kernels().as_deref(), Some("the kernels: no thread"));
    // The visit, with the device as entry.rs `entry` reads it.
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    let device = capability.as_ref().map(|c| c.as_ref().map(|_| ()).map_err(String::as_str));
    let steps = v.frame(&Frame { device, ..at(t0, 0, Some(p)) });
    assert_eq!(steps, [Do::Stock(p, "the device: the kernels: the shader did not compile".into())]);
    assert!(!steps.iter().any(|d| matches!(d, Do::Warm(_) | Do::Take(..))), "no warm request, no room taken");
    assert_eq!(v.wait(), Wait::Nothing);
    // A visit armed while the device was admitted, before the kernels failed, gives up at once.
    let mut v = visits();
    assert_eq!(v.frame(&Frame { room: false, ..at(t0, 0, Some(p)) }), [Do::Warm(p)]);
    let steps = v.frame(&Frame { device, room: true, ..at(t0, 5, Some(p)) });
    assert_eq!(stock(&steps), Some("the device: the kernels: the shader did not compile"));
    assert!(!steps.iter().any(|d| matches!(d, Do::Take(..))));
}

/// The capture, the worker or the volume refused: the stock light at once, with the reason; one
/// stopped by the deadline before the frame looked gives the limit as its reason.
#[test]
fn a_refusal_releases_the_screen_with_its_reason() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let d = v.refused(p, ms(t0, 600), "moments: 70000 bytes held plus 1 for staging exceeds 70000");
    assert_eq!(d, Some(Do::Stock(p, "moments: 70000 bytes held plus 1 for staging exceeds 70000".into())));
    assert_eq!(v.wait(), Wait::Nothing);
    assert!(v.refused(p, ms(t0, 700), "again").is_none(), "one line a visit");
    // A worker stopped at its deadline (the give-up limit's) gives that limit as its reason; under the
    // screen past the hold a real refusal keeps its own.
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let d = v.refused(p, t0 + GIVE_UP, "entry: the entry deadline expired");
    assert_eq!(d, Some(Do::Stock(p, "the give-up limit of 20 s passed while the room was being solved".into())));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    let d = v.refused(p, t0 + LIMIT, "the fit: NoReceivers");
    assert_eq!(d, Some(Do::Stock(p, "the fit: NoReceivers".into())));
}

/// What the render world ends (the hook, an admission, a pipeline that failed) ends the visit.
#[test]
fn the_render_worlds_end_of_the_light_ends_the_visit() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert!(v.frame(&Frame { ended: Some((doc(9), "Refused")), ..at(t0, 10, Some(p)) }).is_empty(), "another visit's end");
    let steps = v.frame(&Frame { ended: Some((p, "Refused")), ..at(t0, 20, Some(p)) });
    assert_eq!(stock(&steps), Some("the render world: Refused"));
}

/// A visit without a loading screen or arrival ticket is never armed; one whose screen came
/// down first ends, in the frame it came down.
#[test]
fn no_screen_no_entry() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    let steps = v.frame(&Frame { screen: false, ..at(t0, 0, Some(p)) });
    assert_eq!(stock(&steps), Some("no start's or travel's screen was up as it began"));
    assert_eq!(v.wait(), Wait::Nothing);
    // Not taken yet: the stock light; being solved: it goes on late, as at the hold.
    let mut v = visits();
    v.frame(&Frame { room: false, ..at(t0, 0, Some(p)) });
    assert_eq!(v.uncovered(ms(t0, 100)), Some(Do::Stock(p, "the screen came down first".into())));
    assert!(v.frame(&Frame { screen: false, ..at(t0, 116, Some(p)) }).is_empty(), "said once");
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.uncovered(ms(t0, 100)), Some(Do::Lifted(p, "as it came down first".into())));
    assert!(v.uncovered(ms(t0, 116)).is_none(), "said once");
    assert!(v.frame(&Frame { screen: false, ..at(t0, 132, Some(p)) }).is_empty());
    assert_eq!(phase(&v), Some(Phase::Late));
}

/// Out of the interior, a load or the exit: the visit is forgotten, nothing held.
#[test]
fn leaving_forgets_the_visit() {
    let (t0, p) = (Instant::now(), doc(0));
    let mut v = visits();
    v.frame(&at(t0, 0, Some(p)));
    assert_eq!(v.frame(&at(t0, 100, None)), [Do::Forget]);
    assert!(v.wait() == Wait::Nothing && v.visit().is_none());
    assert_eq!(v.solved(p, ms(t0, 200)), None);
}

/// The volume and its fit go in one request: what is bound and what lights it cannot part; the
/// request of a fitted volume carries its allowance to the texture's holder.
#[test]
fn the_volume_and_its_fit_are_published_together() {
    let volume = made::made([0, 0, 0]);
    let charge: Charge = Arc::new(5u32);
    let request = RtgiRequest::fitted(doc(0), SOLVED, Arc::new(volume.clone()), made::FIT, 1.0, charge.clone());
    let key = request.key();
    assert!(key.solved && key.revision == SOLVED && key.place == doc(0));
    assert_eq!(request.atlas().0, volume.atlas);
    let u = request.uniform();
    // b as the room's kept ambient takes it after the fit (rt_settings.rs `KEPT_SCALE`, #7082, or its aid).
    let (bounce, kept) = crate::rt_settings::room_scales();
    assert_eq!((u.light.x, u.light.y, u.light.z), (made::FIT.b * kept, made::FIT.g * bounce, 1.0), "the fit at full share");
    assert_eq!(u.fit.x, made::FIT.pay);
    assert_eq!(Arc::strong_count(&charge), 2);
    drop(request);
    assert_eq!(Arc::strong_count(&charge), 1, "let go with the request");
}

/// F8: the same request, key, texture and fit, at full share or none (the stock light); the empty
/// texture's is left alone.
#[test]
fn the_flip_changes_the_share_alone() {
    let volume = Arc::new(made::made([0, 0, 0]));
    let mut request = RtgiRequest::fitted(doc(0), SOLVED, volume, made::FIT, 1.0, Arc::new(()));
    let (key, atlas, on) = (request.key(), request.atlas().0, request.uniform());
    assert!(super::shown(&mut request, Mode::Off, 1.0));
    let off = request.uniform();
    assert_eq!((request.key(), request.atlas().0), (key, atlas), "nothing to make or bind again");
    assert_eq!((on.light.z, off.light.z), (1.0, 0.0));
    assert_eq!((off.light.x, off.light.y, off.fit, off.origin), (on.light.x, on.light.y, on.fit, on.origin), "the fit and the volume's place stay");
    assert!(super::shown(&mut request, Mode::On, 1.0));
    assert_eq!(request.uniform(), on);
    let mut empty = RtgiRequest::empty(doc(0), WARM);
    assert!(!super::shown(&mut empty, Mode::Off, 1.0));
    assert_eq!(empty.uniform().light.z, 0.0);
}

/// A late volume's share is the mode's times the level: 0 before its first draw (F8 cannot show it
/// early), the ramp after; off stays off; the view is the mode's throughout.
#[test]
fn the_fade_scales_the_modes_share() {
    let volume = Arc::new(made::made([0, 0, 0]));
    let mut request = RtgiRequest::fitted(doc(0), SOLVED, volume, made::FIT, 1.0, Arc::new(()));
    let full = request.uniform();
    for (mode, level, share) in [(Mode::On, 0.0, 0.0), (Mode::On, 0.25, 0.25), (Mode::Bounce, 0.5, 0.5), (Mode::Off, 0.5, 0.0), (Mode::On, 1.0, 1.0), (Mode::On, 2.0, 1.0)] {
        assert!(super::shown(&mut request, mode, level));
        let u = request.uniform();
        assert_eq!((u.light.z, u.light.w), (share, mode.number()), "{mode:?} at {level}");
        assert_eq!((u.light.x, u.light.y, u.fit, u.origin), (full.light.x, full.light.y, full.fit, full.origin), "only the share changes");
        assert!(!super::shows_otherwise(&request, mode, level));
    }
    assert_eq!(request.key().revision, SOLVED, "the key stays: nothing made or bound again");
    // The empty texture at share 0 is the stock light's uniform exactly.
    let empty = RtgiRequest::empty(doc(0), GAVE_UP);
    assert_eq!(empty.uniform().light.z, 0.0);
    assert!(!empty.key().solved);
}

/// A worker asked to stop gives nothing to the visit, even one still the same.
#[test]
fn a_cancelled_worker_gives_nothing() {
    let mut w: Worker<u32> = Worker::default();
    w.start(doc(0), |_| 5).unwrap();
    w.cancel();
    let start = Instant::now();
    let got = loop {
        match w.poll(Some(doc(0))) {
            Polled::Busy if start.elapsed() < Duration::from_secs(10) => std::thread::yield_now(),
            other => break other,
        }
    };
    assert_eq!(got, Polled::Stale);
}

/// F8 cycles the light, the bounce alone, k and off, from the light; each mode its share and view.
#[test]
fn the_f8_modes_cycle() {
    let mut m = Mode::default();
    assert_eq!(m, Mode::On, "the light by default");
    let mut seen = Vec::new();
    for _ in 0..5 {
        seen.push(m.name());
        m = m.next();
    }
    assert_eq!(seen, ["on", "bounce only", "k", "off", "on"]);
    assert_eq!([Mode::On, Mode::Bounce, Mode::K, Mode::Off].map(Mode::number), [0.0, 1.0, 2.0, 0.0]);
    assert_eq!([Mode::On, Mode::Bounce, Mode::K, Mode::Off].map(Mode::share), [1.0, 1.0, 1.0, 0.0]);
}

/// The uniform carries the mode's view in `light.w`; the light's own mode is the uniform as it was
/// (the view 0, at full share), off the stock light's share; the empty texture's is left alone.
#[test]
fn the_uniform_carries_the_mode() {
    let volume = Arc::new(made::made([0, 0, 0]));
    let fit = super::super::Fit { direction: 0.75, ..made::FIT };
    let mut request = RtgiRequest::fitted(doc(0), SOLVED, volume, fit, 1.0, Arc::new(())).written_live();
    let before = request.uniform();
    assert_eq!(before.light.w, 0.0);
    for (mode, share, view) in [(Mode::Bounce, 1.0, 1.0), (Mode::K, 1.0, 2.0), (Mode::Off, 0.0, 0.0), (Mode::On, 1.0, 0.0)] {
        assert!(super::shown(&mut request, mode, 1.0));
        let u = request.uniform();
        assert_eq!((u.light.z, u.light.w, u.direction), (share, view, 0.75), "{mode:?}");
        assert_eq!((u.light.x, u.light.y, u.fit, u.origin, u.atlas, u.dimensions), (before.light.x, before.light.y, before.fit, before.origin, before.atlas, before.dimensions), "{mode:?}: the volume's own numbers stay");
    }
    assert_eq!(request.uniform(), before, "back to the light: as it was");
    let mut empty = RtgiRequest::empty(doc(0), WARM);
    assert!(!super::shown(&mut empty, Mode::Bounce, 1.0));
    assert_eq!(empty.uniform().light.w, 0.0);
}

/// The debug line's words: the mode, the room, live idle or the round on, the Pip-Boy bounce's
/// switch and lane where the lane is asked for, the gain where its aid is set.
#[test]
fn the_debug_line() {
    assert_eq!(debug_text(Mode::Off, None, None), "RTGI F8: off | no live room");
    let room = RoomShown { place: doc(0), points: 1342, per: 340, batches: 4, round: None, lane: "episode", lights: 12, per_second: 31, pace: 4 };
    assert_eq!(debug_text(Mode::Bounce, Some(&room), None), "RTGI F8: bounce only | 00104C7A: 1342 pts, 340x4 | live idle");
    let bounce = BounceShown { lane: true, off: false, gain: Some(2.0) };
    assert_eq!(
        debug_text(Mode::K, Some(&RoomShown { round: Some(3), ..room.clone() }), Some(bounce)),
        "RTGI F8: k | 00104C7A: 1342 pts, 340x4 | live round 3 | Pip-Boy F7 on: episode, 12 lights, 31/s, pace 4 | gain 2"
    );
    let off = BounceShown { lane: true, off: true, gain: None };
    assert!(debug_text(Mode::On, Some(&RoomShown { lane: "refused", ..room.clone() }), Some(off)).ends_with("| Pip-Boy F7 off: refused, 12 lights, 31/s, pace 4"));
    let no_lane = BounceShown { lane: false, off: false, gain: None };
    assert!(!debug_text(Mode::On, Some(&room), Some(no_lane)).contains("Pip-Boy"), "without the lane, nothing of it");
}

/// The word the RT effects' contact count waits for (rt_shadows/render.rs `may_count`): shared with
/// the visit's admitted line alone, never with a screen let go before the light or the stock light.
#[test]
fn the_admitted_word_is_shared_with_the_lit_line_alone() {
    use bevy::ecs::world::CommandQueue;
    let entry = || super::Entry { visits: visits(), worker: Worker::default(), link: super::Link::default(), budget: nvf_rtgi_live::Budget::default(), taken: None, again: None, travelled: None, mode: Mode::default(), fading: None, remove: None, shown: None };
    let (world, mut queue) = (World::new(), CommandQueue::default());
    let mut commands = Commands::new(&mut queue, &world);
    let (t0, p, q) = (Instant::now(), doc(0), doc(1));
    let mut e = entry();
    e.visits.frame(&at(t0, 0, Some(p)));
    let lifted = e.visits.frame(&at(t0, 1500, Some(p)));
    assert_eq!(lifted, [Do::Lifted(p, "at the limit of 1.5 s".into())]);
    // The screen still up at the hold; then let go, so the refusal comes in play.
    e.conclude(&lifted[0], true, &mut commands);
    assert_eq!(e.link.admitted(), None, "the screen let go before the light");
    let refused = e.visits.refused(p, ms(t0, 1600), "a test's refusal").expect("the stock light");
    assert!(matches!(refused, Do::Stock(..)));
    e.conclude(&refused, false, &mut commands);
    assert_eq!(e.link.admitted(), None, "the stock light");
    let mut e = entry();
    e.visits.frame(&at(t0, 0, Some(q)));
    assert!(in_time(e.visits.solved(q, ms(t0, 400))));
    let lit = e.visits.frame(&Frame { acked: Some((q, SOLVED)), ..at(t0, 450, Some(q)) });
    assert_eq!(lit, [Do::Lit(q)]);
    e.conclude(&lit[0], true, &mut commands);
    assert_eq!(e.link.admitted(), Some(q), "said with the admitted line");
}

/// A visit of a made-up cell of the test's own, so that its guards in lost.rs's global note
/// (`lost::held`) are told apart from every other test's.
fn own(cell: u32) -> Place {
    Place { cell, travels: 0, game: Some(7) }
}

/// #8069: the admitted room's lost-room guard, held by the entry from the worker's result, goes
/// once the render world drew its visit's volume steadily for `SHOWN_SECS`, and before that with
/// the visit's stock light, its end (`Do::Forget`) or the render world's end of its light; another
/// visit's frames do not let it go. Each case checks the global note itself.
#[test]
fn the_admitted_rooms_guard_goes_with_its_frames_or_its_visit() {
    use super::lost::{held, until_shown, Present, Run, SHOWN_SECS};
    use bevy::ecs::world::CommandQueue;
    let (world, mut queue) = (World::new(), CommandQueue::default());
    let mut commands = Commands::new(&mut queue, &world);
    let t0 = Instant::now();
    // `n` frames, 10 a second from t0.
    let frames = |run: Run, place: Place, n: u64| (0..n).fold(run, |r, i| r.after(Some(place), Present::Own, t0 + Duration::from_millis(100 * i)));
    // The frames: one short, another visit's, then the last one.
    let (p, q) = (own(0x00EE_0001), own(0x00EE_0002));
    let mut e = entry_of(visits());
    e.shown = Some(until_shown(p));
    assert_eq!(held(p.cell), 1);
    let run = frames(Run::default(), p, 150);
    e.presented(run, None);
    assert_eq!(held(p.cell), 1, "14.9 s steady: held");
    e.presented(frames(Run::default(), q, 200), None);
    assert_eq!(held(p.cell), 1, "another visit's frames");
    e.presented(run.after(Some(p), Present::Own, t0 + SHOWN_SECS), None);
    assert!(e.shown.is_none());
    assert_eq!(held(p.cell), 0, "15 s steady: let go");
    // The render world ended the visit's light: drawn no more, let go.
    let p = own(0x00EE_0003);
    let mut e = entry_of(visits());
    e.shown = Some(until_shown(p));
    e.presented(Run::default(), Some(q));
    assert_eq!(held(p.cell), 1, "another visit's end");
    e.presented(Run::default(), Some(p));
    assert_eq!(held(p.cell), 0, "its own end");
    // Left before the count.
    let p = own(0x00EE_0004);
    let mut e = entry_of(visits());
    e.shown = Some(until_shown(p));
    e.forgot();
    assert_eq!(held(p.cell), 0, "the visit left");
    // The stock light for the visit.
    let p = own(0x00EE_0005);
    let mut e = entry_of(visits());
    e.visits.frame(&at(t0, 0, Some(p)));
    e.shown = Some(until_shown(p));
    let refused = e.visits.refused(p, ms(t0, 100), "a test's refusal").expect("the stock light");
    e.conclude(&refused, true, &mut commands);
    assert_eq!(held(p.cell), 0, "refused");
}

/// #8069: `Entry::result` keeps the worker's guard of an admitted volume, and drops it with a
/// result that is not published (no visit, or a visit no longer at work on that room).
#[test]
fn a_result_keeps_its_guard_only_when_admitted() {
    use super::lost::{held, until_shown};
    use super::{Report, Solved};
    use bevy::ecs::world::CommandQueue;
    let (world, mut queue) = (World::new(), CommandQueue::default());
    let mut commands = Commands::new(&mut queue, &world);
    let report = |p: Place| Report { outcome: Ok(Solved { request: solved_request(p), points: 1, atlas: [3, 3, 12], fit: made::FIT, peak: 0, shown: Some(until_shown(p)) }) };
    // Admitted: the visit at work on its room when the result comes.
    let p = own(0x00EE_0011);
    let mut e = entry_of(visits());
    let steps = e.visits.frame(&at(Instant::now(), 0, Some(p)));
    assert!(steps.iter().any(|d| matches!(d, Do::Take(..))), "the room taken: {steps:?}");
    e.result(report(p), true, &mut commands);
    assert!(e.shown.as_ref().is_some_and(|s| s.place() == p), "kept by the entry");
    assert_eq!(held(p.cell), 1);
    e.forgot();
    assert_eq!(held(p.cell), 0);
    // No visit: dropped with the result.
    let p = own(0x00EE_0012);
    let mut e = entry_of(visits());
    e.result(report(p), true, &mut commands);
    assert!(e.shown.is_none());
    assert_eq!(held(p.cell), 0, "no visit: not kept");
    // A visit done already (the stock light): not admitted, dropped with the result.
    let p = own(0x00EE_0013);
    let (t0, mut e) = (Instant::now(), entry_of(visits()));
    e.visits.frame(&at(t0, 0, Some(p)));
    let refused = e.visits.refused(p, ms(t0, 100), "a test's refusal").expect("the stock light");
    assert!(matches!(refused, Do::Stock(..)));
    e.result(report(p), true, &mut commands);
    assert!(e.shown.is_none());
    assert_eq!(held(p.cell), 0, "not admitted: not kept");
}

/// #8069, the watch's cost: the readers are watched only while the held solved request waits for
/// its first draw or its steady stretch is followed, and the set is built again only when the pipeline
/// cache may have changed (another size, or a pipeline waiting when it was built or now).
#[test]
fn the_watch_ends_with_the_count_and_keeps_its_set() {
    use super::device::{readers_current, watched};
    use super::lost::{Present, Run, SHOWN_SECS};
    let p = doc(0);
    let held = Some((p, SOLVED));
    let t0 = Instant::now();
    assert!(!watched(None, None, Run::default()), "nothing held: nothing watched");
    assert!(watched(held, None, Run::default()), "its first draw waited for");
    let counted = (0..150).fold(Run::default(), |r, i| r.after(Some(p), Present::Own, t0 + Duration::from_millis(100 * i)));
    assert!(watched(held, held, counted), "said, still followed");
    let done = counted.after(Some(p), Present::Own, t0 + SHOWN_SECS);
    assert!(!watched(held, held, done), "long enough: watched no more");
    assert!(!readers_current(None, (10, false)), "never built");
    assert!(readers_current(Some((10, false)), (10, false)), "the same cache: kept");
    assert!(!readers_current(Some((10, false)), (11, false)), "a pipeline added");
    assert!(!readers_current(Some((10, false)), (10, true)), "one waiting now");
    assert!(!readers_current(Some((10, true)), (10, false)), "one waiting when built, ready since");
}

/// The live updates' kernel is made after the entry's two only where live updates were admitted
/// and the device's answer is not already a refusal (#8342).
#[test]
fn the_live_kernel_is_made_only_for_an_admitted_device() {
    use super::device::spawns_live;
    let (yes, no): (Result<(), String>, Result<(), String>) = (Ok(()), Err("refused".into()));
    assert!(spawns_live(true, Some(&yes), Some(&yes)));
    assert!(spawns_live(true, Some(&yes), None), "the device's answer not in yet");
    assert!(!spawns_live(true, Some(&yes), Some(&no)), "the device refused");
    assert!(!spawns_live(false, Some(&yes), Some(&yes)), "the entry's kernels not made");
    assert!(!spawns_live(true, Some(&no), Some(&yes)), "live updates refused");
    assert!(!spawns_live(true, None, Some(&yes)), "live updates not asked");
}
