//! Live updates from plain values (no GPU): what starts a round, how rounds go, which room and light
//! the render world takes, what it gives up, and the check.

use super::check::{row, unpadded, Verdict, SEED, TEXEL};
use super::frame_gpu::FrameWindow;
use super::render::{keeps, newer, pick, stamp_at, Departing, Handoffs, LaneFrame, LaneTag, Path, Placed, DRAIN_FRAMES, RETRY_FRAMES};
use super::guard::{offer, window_cost, Act, Guard, Offer, CLOSING_SPACING, MOST_PACE, PROBE_EVERY, SIDE, WINDOW_FRAMES};
use super::rounds::{enforced, give_back_request, measured_points, take_over_request, Batches, StaticRequest, SHARE_MS, batches_within, estimate_ms, lane_admits, lane_admits_at, plausible, FLOOR_MS, lane_first_points, lane_next_points, lane_sample, latch, FIRST_MS, nearest, per_frame, smaller, smaller_at, Gate, Rounds, Sample, Turn, BUDGET_MS, LANE_BATCHES, LEAST_POINTS, MOST_BATCHES};
use super::stamps::span_ms;
use super::watch::{differs, Change, Clock, Torch, TorchWatch, Watch, FLIPS, GAP, HOLD, REST, TORCH_MOVED, TORCH_POWER, TORCH_REST_DEG, TORCH_REST_MOVED, TORCH_SETTLE, TORCH_TURNED_DEG};
use super::{acceptance_said, enqueue, gain_aid, gpu_window, lamp_aid, lane_as_entry, status, torch_rule, torch_taken, turn_aid, GpuWindow, LampAid, Relit, TorchRule, TurnAid};
use crate::lights::{LightMotion, MovingLight};
use crate::rtgi_collect::assemble::LampSeen;
use crate::rtgi_collect::capture::{held_intensity, Emitted, LampRow, LightSeen};
use crate::rtgi_volume::entry::visit::{Phase, SOLVED};
use crate::rtgi_volume::plan::Key;
use crate::rtgi_volume::{made, Place, RtgiRequest};
use bevy::prelude::Entity;
use nvf_rtgi::{Directional, V3};
use nvf_rtgi_live::PackedLight;
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

fn doc(travels: u64) -> Place {
    Place { cell: 0x0010_4C7A, travels, game: Some(7) }
}

fn entity(n: u32) -> Entity {
    Entity::from_raw_u32(n).unwrap()
}

fn lamp(n: u32, x: f32) -> LampRow {
    LampRow { entity: entity(n), lamp: LampSeen { position: [x, 0.0, 0.0], display: [0.5, 0.4, 0.3], range: 300.0, cone: None }, emitted: None }
}

fn room() -> LightSeen {
    let sun = Directional { display: V3([0.2; 3]), to_source: V3([0.0, 1.0, 0.0]) };
    // Met out of order: the watch takes them by entity.
    LightSeen { ambient: [0.1, 0.1, 0.12], lamps: vec![lamp(3, 64.0), lamp(1, 0.0), lamp(2, 128.0)], directionals: vec![sun], transient: 0 }
}

/// A frame's seconds.
const DT: f32 = 1.0 / 60.0;

/// Frames of the same light, 1/60 s apart.
fn quiet(w: &mut Watch, light: &LightSeen, frames: usize) -> Vec<Option<Change>> {
    (0..frames).map(|_| w.frame(light.clone(), 1.0 / 60.0, 0)).collect()
}

/// The light of the entry, frame after frame (in another order too): no work.
#[test]
fn an_equal_light_starts_nothing() {
    let mut w = Watch::new(room(), 0);
    assert!(quiet(&mut w, &room(), 600).iter().all(Option::is_none));
    let mut shuffled = room();
    shuffled.lamps.reverse();
    assert_eq!(w.frame(shuffled, 0.016, 0), None);
    assert!(w.as_entry());
}

/// A fixture that flickers is taken at its mean, whatever its intensity is in the frame: the light
/// stays the same, and so no work.
#[test]
fn flicker_starts_nothing() {
    let moving = MovingLight { motion: LightMotion::Flicker, full: 800.0, seed: 0.3 };
    let held = (0..50).map(|i| held_intensity(100.0 + 37.0 * i as f32, Some(&moving))).collect::<Vec<_>>();
    assert!(held.iter().all(|h| *h == held[0]), "the mean, every frame");
    assert_eq!(held_intensity(250.0, None), 250.0, "a lamp that does not move is as it is");
    let mut w = Watch::new(room(), 0);
    assert!(quiet(&mut w, &room(), 120).iter().all(Option::is_none));
}

/// A lamp that goes counts at once, once; its return once more, as the entry's light again.
#[test]
fn a_lamp_off_is_one_light() {
    let mut w = Watch::new(room(), 0);
    let mut off = room();
    off.lamps.retain(|l| l.entity != entity(2));
    assert_eq!(w.frame(off.clone(), 0.016, 0), Some(Change::Members), "at once");
    assert!(!w.as_entry());
    assert!(quiet(&mut w, &off, 120).iter().all(Option::is_none), "once");
    assert_eq!(w.frame(room(), 0.016, 0), Some(Change::Members));
    assert!(w.as_entry(), "the entry's light again");
    // Dark: at once too.
    let mut dark = room();
    dark.lamps[0].lamp.display = [0.0; 3];
    assert_eq!(w.frame(dark, 0.016, 0), Some(Change::Switched));
}

/// A change of numbers counts once it has held HOLD frames; one taken back before starts nothing.
#[test]
fn numbers_count_once_they_hold() {
    let mut w = Watch::new(room(), 0);
    let mut brighter = room();
    brighter.lamps[1].lamp.display = [0.6, 0.4, 0.3];
    for _ in 1..HOLD {
        assert_eq!(w.frame(brighter.clone(), 0.016, 0), None);
    }
    assert_eq!(w.frame(room(), 0.016, 0), None, "taken back");
    let got: Vec<_> = (0..HOLD).map(|_| w.frame(brighter.clone(), 0.016, 0)).collect();
    assert_eq!(got.last(), Some(&Some(Change::Values)));
    assert!(got[..got.len() - 1].iter().all(Option::is_none));
    // Within a thousandth: nothing, ever.
    let mut near = brighter.clone();
    near.lamps[1].lamp.display[0] += 0.0004;
    assert!(quiet(&mut w, &near, 60).iter().all(Option::is_none));
}

/// A colour that keeps cycling never holds the same numbers for HOLD frames: no light; one that
/// steps every few frames is a light every GAP seconds at the most.
#[test]
fn a_cycling_colour_is_not_a_light_a_frame() {
    let mut w = Watch::new(room(), 0);
    let mut cycling = room();
    let fast = (0..600).filter(|i| {
        cycling.lamps[1].lamp.display[0] = if i % 2 == 0 { 0.7 } else { 0.9 };
        w.frame(cycling.clone(), 1.0 / 60.0, 0).is_some()
    });
    assert_eq!(fast.count(), 0);
    let mut w = Watch::new(room(), 0);
    let stepping = (0..600).filter(|i| {
        cycling.lamps[1].lamp.display[0] = 0.6 + 0.1 * ((i / 4) % 4) as f32;
        w.frame(cycling.clone(), 1.0 / 60.0, 0).is_some()
    });
    let n = stepping.count();
    assert!((1..=(10.0 / GAP) as usize + 1).contains(&n), "{n} lights in ten seconds");
}

/// Each lamp holds its own: one that keeps cycling does not hold back another's lasting change, and
/// is not taken itself.
#[test]
fn a_cycling_lamp_does_not_hold_back_another() {
    let mut w = Watch::new(room(), 0);
    let mut light = room();
    light.lamps[2].lamp.range = 250.0;
    let got: Vec<_> = (0..10)
        .map(|i| {
            light.lamps[1].lamp.display[0] = if i % 2 == 0 { 0.7 } else { 0.9 };
            w.frame(light.clone(), 1.0 / 60.0, 0)
        })
        .collect();
    assert_eq!(got.iter().position(Option::is_some), Some(HOLD as usize - 1), "{got:?}");
    let accepted = w.accepted();
    let of = |n| accepted.lamps.iter().find(|l| l.entity == entity(n)).unwrap().lamp;
    assert_eq!(of(2).range, 250.0, "the lasting change taken");
    assert_eq!(of(1).display[0], 0.5, "the cycling one at its accepted numbers");
    // A recoloured lamp driven by a weather: its own colour counts once it holds, the hour's factor
    // on it.
    let mut weather = room();
    emitted(&mut weather, [0.5, 0.0, 0.0], [0.8; 3]);
    let mut w = Watch::new(weather.clone(), 0);
    emitted(&mut weather, [0.0, 0.0, 0.5], [0.3; 3]);
    let got: Vec<_> = (0..HOLD).map(|_| w.frame(weather.clone(), 0.016, 0)).collect();
    assert_eq!(got.last(), Some(&Some(Change::Values)), "red to blue: not dark, not frozen");
    let blue = w.accepted().lamps.iter().find(|l| l.emitted.is_some()).unwrap().lamp.display;
    assert_eq!(blue, [0.0, 0.0, 0.5 * 0.8], "at the factor of the hour it was taken in");
}

/// What creeps is held against the last accepted light, not the last frame's: it counts once it
/// has crept far enough.
#[test]
fn slow_drift_counts_in_the_end() {
    let mut w = Watch::new(room(), 0);
    let mut drift = room();
    let mut accepted = 0;
    for _ in 0..400 {
        drift.ambient[0] += 1e-5;
        accepted += usize::from(w.frame(drift.clone(), 0.016, 0).is_some());
    }
    assert!(accepted >= 1, "a twelfth more ambient counts");
    assert!(accepted <= 40, "but not a frame each: {accepted}");
}

/// A lamp that keeps moving is held at its accepted place until it has rested REST seconds.
#[test]
fn a_restless_lamp_is_held() {
    let mut w = Watch::new(room(), 0);
    let mut moving = room();
    // Carried along a unit a frame for two seconds: nothing.
    for i in 0..120 {
        moving.lamps[0].lamp.position[1] = i as f32;
        assert_eq!(w.frame(moving.clone(), 1.0 / 60.0, 0), None, "frame {i}");
    }
    // At rest: accepted once it has rested (and its numbers held).
    let rested = (0..60).map(|_| w.frame(moving.clone(), 1.0 / 60.0, 0)).position(|c| c.is_some()).expect("accepted at rest");
    assert!(rested as f32 / 60.0 >= REST - 0.02, "after {rested} frames");
    assert_eq!(w.accepted().lamps.iter().find(|l| l.entity == entity(3)).unwrap().lamp.position[1], 119.0);
    // A lamp that comes is taken where it is.
    let mut more = moving.clone();
    more.lamps.push(lamp(9, -5.0));
    assert_eq!(w.frame(more, 0.016, 0), Some(Change::Members));
}

/// An emittance-driven lamp at `factor` of its source, its own colour giving `plain`.
fn emitted(light: &mut LightSeen, plain: [f32; 3], factor: [f32; 3]) {
    let e = Emitted { plain, factor };
    (light.lamps[0].emitted, light.lamps[0].lamp.display) = (Some(e), e.display(factor));
}

/// The emittance factor of a lamp is taken once an hour, and after a jump; its power, visibility and
/// the exposure count at once (a switch of such a lamp is seen in the frame).
#[test]
fn clock_colours_are_taken_hourly() {
    let mut light = room();
    emitted(&mut light, [0.5, 0.4, 0.3], [1.0; 3]);
    let mut w = Watch::new(light.clone(), 0);
    let mut clock = Clock::default();
    assert_eq!(clock.step(Some(10.2)), 0);
    for minute in 0..40 {
        emitted(&mut light, [0.5, 0.4, 0.3], [1.0 - 0.01 * minute as f32; 3]);
        let epoch = clock.step(Some(10.2 + minute as f32 / 60.0));
        assert_eq!(w.frame(light.clone(), 0.016, epoch), None, "minute {minute}: the hour's factor holds");
    }
    // Its power off mid-hour: at once, whatever the factor.
    let mut off = light.clone();
    emitted(&mut off, [0.0; 3], [0.61; 3]);
    let epoch = clock.epoch;
    assert_eq!(w.frame(off, 0.016, epoch), Some(Change::Switched), "a switch is not held to the hour");
    assert_eq!(w.frame(light.clone(), 0.016, epoch), Some(Change::Switched), "and back, at the hour's factor");
    let epoch = clock.step(Some(11.0));
    assert_eq!(epoch, 1, "another hour");
    let got: Vec<_> = (0..HOLD).map(|_| w.frame(light.clone(), 0.016, epoch)).collect();
    assert_eq!(got.last(), Some(&Some(Change::Values)), "taken in the new hour");
    let want = light.lamps[0].lamp.display;
    assert_eq!(w.accepted().lamps.iter().find(|l| l.emitted.is_some()).unwrap().lamp.display, want, "the new hour's factor");
    assert_eq!(clock.step(Some(11.5)), 2, "a wait of half an hour is a jump");
    assert_eq!(clock.step(Some(11.5001)), 2);
    assert_eq!(clock.step(None), 2, "no sky: as it was");
    let mut midnight = Clock::default();
    midnight.step(Some(23.99));
    assert_eq!(midnight.step(Some(0.01)), 1, "the day turns");
}

#[test]
fn how_lights_differ() {
    let (a, mut b) = (room(), room());
    let order = |mut l: LightSeen| {
        l.lamps.sort_by_key(|r| r.entity);
        l
    };
    assert_eq!(differs(&order(a.clone()), &order(b.clone())), None);
    b.directionals.clear();
    assert_eq!(differs(&order(a.clone()), &order(b)), Some(Change::Members));
    let mut spot = room();
    spot.lamps[0].lamp.cone = Some(([0.0, -1.0, 0.0], 0.4, 0.6));
    assert_eq!(differs(&order(spot), &order(a.clone())), Some(Change::Switched));
    let mut far = room();
    far.lamps[0].lamp.position[2] += 1.0;
    assert_eq!(differs(&order(far), &order(a)), Some(Change::Values), "a unit is beyond a thousandth of 300");
}

fn rounds(batches: u32) -> Rounds {
    Rounds::new(batches)
}

fn turn(first: bool, batches: std::ops::Range<u32>, last: bool) -> Option<Turn> {
    Some(Turn { first, batches, last })
}

/// The entry's light is the first round, done: nothing until another light; then every batch once,
/// in one round with one light; one accepted meanwhile waits, and the next takes the latest.
#[test]
fn a_round_is_all_points_once_with_one_light() {
    let mut r = rounds(5);
    assert!((0..10).all(|_| r.turn(0, 2).is_none()), "settled at the entry's light");
    assert_eq!(r.turn(1, 2), turn(true, 0..2, false));
    assert_eq!((r.number, r.revision), (1, 1));
    assert_eq!(r.turn(2, 2), turn(false, 2..4, false), "light 2 waits");
    assert_eq!(r.turn(3, 2), turn(false, 4..5, true), "no more than the round's");
    assert_eq!(r.turn(3, 2), turn(true, 0..2, false), "the next takes the latest");
    assert_eq!((r.number, r.revision), (2, 3), "2 was never a round of its own");
    let mut covered = vec![0; 5];
    for b in r.turn(3, 2).unwrap().batches.chain(r.turn(3, 2).unwrap().batches) {
        covered[b as usize] += 1;
    }
    assert_eq!(covered, [0, 0, 1, 1, 1]);
    assert!(r.between() && r.turn(3, 9).is_none(), "settled");
    assert_eq!(r.turn(4, 99), turn(true, 0..5, true));
    assert_eq!(rounds(1).turn(1, 0), turn(true, 0..1, true), "a batch at the least");
    let mut small = rounds(4);
    small.turn(1, 1);
    assert!(!small.between());
}

#[test]
fn the_nearest_first() {
    let points = [V3::new(9.0, 0.0, 0.0), V3::new(1.0, 0.0, 0.0), V3::new(-3.0, 0.0, 0.0), V3::new(-1.0, 0.0, 0.0)];
    assert_eq!(nearest(&points, V3::ZERO), [1, 3, 2, 0], "equals in their order");
    assert_eq!(nearest(&points, V3::new(10.0, 0.0, 0.0)), [0, 1, 3, 2]);
    assert!(nearest(&[], V3::ZERO).is_empty());
}

/// A frame's batches fit the GPU budget, one at the least and never more than the cap.
#[test]
fn batches_from_the_gpu_budget() {
    assert_eq!(batches_within(1.0, 0.3), 3);
    assert_eq!(batches_within(1.0, 4.0), 1, "a batch at the least");
    assert_eq!(batches_within(1.0, 0.1), MOST_BATCHES, "never more than the cap");
    assert_eq!(batches_within(1.0, 0.0), 1, "a time of none is no time");
    assert_eq!(batches_within(1.0, f32::NAN), 1);
    // A workload not measured yet starts at a batch a frame where the device can measure it.
    assert_eq!(per_frame(None, true, 0.1), 1);
    assert_eq!(per_frame(None, false, 0.3), 3);
    assert_eq!(per_frame(Some(0.25), true, 9.0), 4);
    // One batch alone past the budget: fewer points a batch, not below the least.
    assert_eq!(smaller(512, 4.0), Some(256));
    assert_eq!(smaller(512, 1.2), None, "within half as much again");
    assert_eq!(smaller(40, 9.0), Some(LEAST_POINTS));
    assert_eq!(smaller(LEAST_POINTS, 9.0), None);
    let doc = estimate_ms(512, 512, 8);
    assert!((1.0..3.0).contains(&doc), "{doc}");
    assert!(estimate_ms(512, 512, 24) > doc, "more lamps a hit, longer");
}

fn relit(place: Place, revision: u64) -> Relit {
    Relit { place, revision, light: PackedLight::of(&nvf_rtgi::LightState::default()).unwrap(), lamps: 0, as_entry: false, why: Change::Members, frame: 0, torch: false, pose: None, room_rev: 0, gen: 0 }
}

/// A light of another visit, or one not newer than the room's (or than the last it refused), is
/// not taken.
#[test]
fn stale_lights_are_ignored() {
    assert!(newer(&relit(doc(0), 2), doc(0), 1, None, 0));
    assert!(!newer(&relit(doc(1), 2), doc(0), 1, None, 0), "another visit's");
    assert!(!newer(&relit(doc(0), 1), doc(0), 1, None, 0), "the one it has");
    assert!(!newer(&relit(doc(0), 1), doc(0), 2, None, 0), "an older one");
    assert!(!newer(&relit(doc(0), 3), doc(0), 1, Some((3, 100)), 101), "the refused one, just now");
    assert!(newer(&relit(doc(0), 3), doc(0), 1, Some((3, 100)), 100 + RETRY_FRAMES), "tried again later: a switch is not left stale");
    assert!(newer(&relit(doc(0), 4), doc(0), 1, Some((3, 100)), 101));
}

/// A frame's timestamps: the first pass writes the beginning, the last the end, a pass between them
/// none at all (three batches and more).
#[test]
fn timestamps_of_three_batches_and_more() {
    assert_eq!(stamp_at(0, 1), Some((true, true)));
    assert_eq!([0, 1].map(|i| stamp_at(i, 2)), [Some((true, false)), Some((false, true))]);
    assert_eq!([0, 1, 2].map(|i| stamp_at(i, 3)), [Some((true, false)), None, Some((false, true))]);
    assert!((1..7).all(|i| stamp_at(i, 8).is_none()) && stamp_at(7, 8) == Some((false, true)));
}

/// A kept room that counts its drops: each is a `Kept::retire` in the game.
struct Room(Place, Rc<Cell<u32>>);

impl Placed for Room {
    fn place(&self) -> Place {
        self.0
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.1.set(self.1.get() + 1);
    }
}

/// Every kept room is given up: on travel, on the stock light, at the exit; the one of the volume
/// bound is taken, the others wait for theirs.
#[test]
fn kept_rooms_are_given_up_on_every_path() {
    let given = Rc::new(Cell::new(0));
    let kept = |p| Room(p, given.clone());
    let mut h = Handoffs::default();
    // Under the screen: waits for its volume.
    let (taken, gone) = h.step([kept(doc(0))], Some((doc(0), Phase::Published)), None);
    assert!(taken.is_none() && gone.is_empty());
    // Bound: taken.
    let (taken, gone) = h.step([], Some((doc(0), Phase::Lit)), Some(doc(0)));
    assert!(taken.is_some_and(|r| r.0 == doc(0)) && gone.is_empty());
    assert_eq!(given.get(), 1, "the room taken, dropped here: the render world's to give up");
    // Travelled away from before its volume was bound.
    let (taken, gone) = h.step([kept(doc(1))], Some((doc(2), Phase::Armed)), None);
    assert!(taken.is_none() && gone.len() == 1);
    drop(gone);
    assert_eq!(given.get(), 2);
    // The visit ended in the stock light (its result late, the fit stock, its pipelines failed).
    let (_, gone) = h.step([kept(doc(2))], Some((doc(2), Phase::Stock)), None);
    drop(gone);
    assert_eq!(given.get(), 3);
    // Outdoors, a load, the exit.
    let (_, gone) = h.step([kept(doc(3))], None, None);
    drop(gone);
    assert_eq!(given.get(), 4);
    // Late admission: a room kept while its visit is solved after the screen, or waits for its late
    // volume's first draw, waits for its volume as under the screen; given up if the visit gives up.
    let (taken, gone) = h.step([kept(doc(5))], Some((doc(5), Phase::Late)), None);
    assert!(taken.is_none() && gone.is_empty());
    let (taken, gone) = h.step([], Some((doc(5), Phase::Arriving)), None);
    assert!(taken.is_none() && gone.is_empty());
    let (_, gone) = h.step([], Some((doc(5), Phase::Stock)), None);
    drop(gone);
    assert_eq!(given.get(), 5, "given up with the late visit");
    h.step([kept(doc(4))], Some((doc(4), Phase::Working)), None);
    drop(h);
    assert_eq!(given.get(), 6, "at the exit");
}

/// A room stays while its visit is current and lit or on its way there, and the texture bound is its
/// own solved one, made for live writes; travel, the stock light or another texture let it go.
#[test]
fn a_room_is_let_go_with_its_visit() {
    let key = Key { place: doc(0), revision: SOLVED, solved: true };
    let lit = Some((doc(0), Phase::Lit));
    assert!(keeps(doc(0), lit, Some((key, true, true))));
    assert!(keeps(doc(0), Some((doc(0), Phase::Published)), Some((key, true, true))), "under the screen too");
    assert!(!keeps(doc(0), Some((doc(1), Phase::Armed)), Some((key, true, true))), "travelled away");
    assert!(!keeps(doc(0), None, Some((key, true, true))), "outdoors, the exit");
    assert!(!keeps(doc(0), Some((doc(0), Phase::Stock)), Some((key, true, true))));
    assert!(!keeps(doc(0), lit, None), "unbound");
    assert!(!keeps(doc(0), lit, Some((key, true, false))), "another texture");
    assert!(!keeps(doc(0), lit, Some((key, false, true))), "not made for live writes");
    assert!(!keeps(doc(0), lit, Some((Key { revision: 1, solved: false, ..key }, true, true))), "the warm texture");
}

/// Rounds are written for a lit visit, uncovered, whose texture is written live; F8 off pauses them
/// on the same texture (the request's key is unchanged, so nothing is made again).
#[test]
fn f8_pauses_the_writes() {
    let lit = Some((doc(0), Phase::Lit));
    assert!(status(lit, false, true, false).write);
    assert!(!status(lit, false, true, true).write, "F8 off");
    assert!(!status(lit, true, true, false).write, "under a screen");
    assert!(!status(lit, false, false, false).write, "not written live, or not watched");
    assert!(!status(Some((doc(0), Phase::Published)), false, true, false).write);
    // Late admission: nothing is written while the room is solved after the screen or its volume waits
    // for its first draw; from the late visit's first lit frame, as from an in-time one.
    assert!(!status(Some((doc(0), Phase::Late)), false, true, false).write);
    assert!(!status(Some((doc(0), Phase::Arriving)), false, true, false).write);
    assert_eq!(status(lit, false, true, true).visit, lit, "the visit is said all the same");
    let volume = Arc::new(made::made([0, 0, 0]));
    let mut request = RtgiRequest::fitted(doc(0), SOLVED, volume, made::FIT, 1.0, Arc::new(())).written_live();
    let key = request.key();
    assert!(crate::rtgi_volume::entry::shown(&mut request, crate::rtgi_volume::entry::Mode::Off, 1.0) && request.key() == key && request.live());
}

/// A refused live admission leaves the entry's request as it was: not written live, its texture
/// made with the usages it always had.
#[test]
fn a_refusal_keeps_the_entry_light() {
    let volume = Arc::new(made::made([0, 0, 0]));
    let request = RtgiRequest::fitted(doc(0), SOLVED, volume.clone(), made::FIT, 1.0, Arc::new(()));
    assert!(!request.live() && request.solved.is_some(), "the entry's light, its usages");
    assert!(RtgiRequest::fitted(doc(0), SOLVED, volume, made::FIT, 1.0, Arc::new(())).written_live().live());
    assert!(!RtgiRequest::empty(doc(0), 1).written_live().live(), "the empty texture is never written");
    let all = wgpu::TextureFormatFeatures { allowed_usages: wgpu::TextureUsages::all(), flags: wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY | wgpu::TextureFormatFeatureFlags::FILTERABLE };
    assert_eq!(super::super::device::live_writes(all, &wgpu::Limits::default()), Ok(()));
    assert!(super::super::device::live_writes(wgpu::TextureFormatFeatures { flags: wgpu::TextureFormatFeatureFlags::FILTERABLE, ..all }, &wgpu::Limits::default()).is_err());
    let no_copy = wgpu::TextureUsages::all().difference(wgpu::TextureUsages::COPY_SRC);
    assert!(super::super::device::live_writes(wgpu::TextureFormatFeatures { allowed_usages: no_copy, ..all }, &wgpu::Limits::default()).is_err());
}

#[test]
fn the_lamp_aid() {
    assert_eq!(lamp_aid("10:18"), Some(LampAid { off: 10.0, on: Some(18.0) }));
    assert_eq!(lamp_aid(" 2.5 "), Some(LampAid { off: 2.5, on: None }));
    for bad in ["", "x", "10:", "10:5", "10:10", "-1:4", "inf", "10:18:20", "10:x"] {
        assert_eq!(lamp_aid(bad), None, "{bad}");
    }
}

/// A texture of `atlas` with every texel `fill`, and point texels at `texels` (slab step 1 of 4).
fn texture(atlas: [u32; 3], fill: [f32; 4], points: &[([u32; 3], [[f32; 4]; 4])]) -> Vec<u8> {
    let count = (atlas[0] * atlas[1] * atlas[2]) as usize;
    let half = |v: [f32; 4]| v.iter().flat_map(|c| half::f16::from_f32(*c).to_le_bytes()).collect::<Vec<u8>>();
    let mut out: Vec<u8> = (0..count).flat_map(|_| half(fill)).collect();
    for (t, slabs) in points {
        for (s, v) in slabs.iter().enumerate() {
            let at = (((t[2] as usize + s) * atlas[1] as usize + t[1] as usize) * atlas[0] as usize + t[0] as usize) * TEXEL;
            out[at..at + TEXEL].copy_from_slice(&half(*v));
        }
    }
    out
}

fn point(c0: [f32; 3]) -> [[f32; 4]; 4] {
    let v = 0.2126 * c0[0] + 0.7152 * c0[1] + 0.0722 * c0[2];
    [[c0[0], c0[1], c0[2], 1.0], [0.1, 0.1, 0.1, v], [0.0, 0.0, 0.0, 0.0], [0.05, 0.05, 0.05, 0.0]]
}

/// The check: the entry's light gives the entry's volume within the gates; another light changes
/// points and passes when every point is written whole and nothing else.
#[test]
fn the_check() {
    let atlas = [3, 3, 4];
    let texels = [[1, 1, 0]];
    let entry = texture(atlas, [0.0; 4], &[(texels[0], point([0.4, 0.3, 0.2]))]);
    let (written, skipped, left) = ([0u32], [1u32], [SEED]);
    let same = Verdict::of(&entry, &entry, &texels, 1, atlas, &written, true).unwrap();
    assert!(same.passed() && same.changed == 0, "{same:?}");
    let darker = texture(atlas, [0.0; 4], &[(texels[0], point([0.2, 0.15, 0.1]))]);
    let lamp_off = Verdict::of(&darker, &entry, &texels, 1, atlas, &written, false).unwrap();
    assert!(lamp_off.passed() && lamp_off.changed == 1, "{lamp_off:?}");
    assert!(!Verdict::of(&darker, &entry, &texels, 1, atlas, &written, true).unwrap().passed(), "not the entry's volume in its light");
    assert!(!Verdict::of(&darker, &entry, &texels, 1, atlas, &skipped, false).unwrap().passed(), "a point the guard skipped");
    let not = Verdict::of(&darker, &entry, &texels, 1, atlas, &left, false).unwrap();
    assert!(!not.passed() && not.unwritten == 1, "a point the round left out keeps the seed");
    assert!(Verdict::of(&darker, &entry, &texels, 1, atlas, &[], false).is_err(), "a word a point");
    let mut stray = darker.clone();
    stray[0] = 0x55;
    assert_eq!(Verdict::of(&stray, &entry, &texels, 1, atlas, &written, false).unwrap().stray, 1);
    let mut alpha = point([0.2, 0.15, 0.1]);
    alpha[2][3] = 0.5;
    let wrong = texture(atlas, [0.0; 4], &[(texels[0], alpha)]);
    assert_eq!(Verdict::of(&wrong, &entry, &texels, 1, atlas, &written, false).unwrap().alphas, 1);
    let inf = texture(atlas, [0.0; 4], &[(texels[0], point([f32::INFINITY, 0.1, 0.1]))]);
    assert!(!Verdict::of(&inf, &entry, &texels, 1, atlas, &written, false).unwrap().written());
    assert!(Verdict::of(&entry[8..], &entry, &texels, 1, atlas, &written, true).is_err(), "not a texture of the atlas");
    // A copy's rows are padded to 256 bytes.
    assert_eq!(row(atlas), 256);
    let mut padded = Vec::new();
    for r in entry.chunks(24) {
        padded.extend_from_slice(r);
        padded.resize(padded.len() + 256 - 24, 0xEE);
    }
    assert_eq!(unpadded(&padded, atlas).as_deref(), Some(&entry[..]));
    assert_eq!(unpadded(&padded[..300], atlas), None);
}

// 8L, the transient lane (small variant): its watch of the Pip-Boy light, its budget and its books.

fn torch_at(x: f32, facing: [f32; 3]) -> LampSeen {
    LampSeen { position: [x, 0.0, 0.0], display: [0.8, 0.76, 0.69], range: 2800.0, cone: Some((facing, 0.24, 0.52)) }
}

const AHEAD: [f32; 3] = [0.0, 1.0, 0.0];

/// It comes and goes at once, each once; a light that stays where it is starts nothing.
#[test]
fn the_pip_boy_light_comes_and_goes_at_once() {
    let mut w = TorchWatch::default();
    assert_eq!(w.frame(None, DT), None, "off and off");
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came));
    assert_eq!(w.accepted(), Some(torch_at(0.0, AHEAD)));
    for _ in 0..30 {
        assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), None, "on and still");
    }
    assert_eq!(w.frame(None, DT), Some(Torch::Went));
    assert_eq!(w.accepted(), None);
    assert_eq!(w.frame(None, DT), None);
}

/// Moved by a quarter grid step or turned by two degrees: a light at once; jitter under them that
/// never rests away from the accepted pose starts nothing, a pose that rests there does.
#[test]
fn the_pip_boy_light_moves_turns_and_rests() {
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    assert_eq!(w.frame(Some(torch_at(TORCH_MOVED - 1.0, AHEAD)), DT), None, "under a quarter step");
    assert_eq!(w.frame(Some(torch_at(TORCH_MOVED, AHEAD)), DT), Some(Torch::Moved));
    let turned = |deg: f32| {
        let r = deg.to_radians();
        [r.sin(), r.cos(), 0.0]
    };
    assert_eq!(w.frame(Some(torch_at(TORCH_MOVED, turned(1.0))), DT), None, "a degree");
    assert_eq!(w.frame(Some(torch_at(TORCH_MOVED, turned(TORCH_TURNED_DEG + 0.01))), DT), Some(Torch::Turned));
    // Jitter: back and forth by more than a frame's stillness, never still long enough.
    let base = TORCH_MOVED;
    for i in 0..40 {
        let x = base + if i % 2 == 0 { 4.0 } else { 0.0 };
        assert_eq!(w.frame(Some(torch_at(x, turned(TORCH_TURNED_DEG + 0.01))), DT), None, "jitter {i}");
    }
    // Then still at 4 units off the accepted pose: taken once still for the settle time.
    let mut got = Vec::new();
    for _ in 0..((TORCH_SETTLE / DT).ceil() as usize + 3) {
        got.push(w.frame(Some(torch_at(base + 4.0, turned(TORCH_TURNED_DEG + 0.01))), DT));
    }
    assert_eq!(got.iter().filter(|g| g.is_some()).collect::<Vec<_>>(), vec![&Some(Torch::Rested)], "{got:?}");
}

/// Its power: a change of a tenth that holds three frames; a dip of a frame or two does not.
#[test]
fn the_pip_boy_light_power_holds() {
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    let mut dim = torch_at(0.0, AHEAD);
    dim.display = dim.display.map(|c| c * (1.0 - 2.0 * TORCH_POWER));
    assert_eq!(w.frame(Some(dim), DT), None);
    assert_eq!(w.frame(Some(dim), DT), None);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), None, "a flicker's dip");
    let got: Vec<_> = (0..HOLD).map(|_| w.frame(Some(dim), DT)).collect();
    assert_eq!(got.last(), Some(&Some(Torch::Power)), "{got:?}");
    assert!(got[..got.len() - 1].iter().all(Option::is_none));
}

/// Refused for the visit: left out at once (a light, where it was in), and never again.
#[test]
fn the_pip_boy_light_left_out() {
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    assert_eq!(w.leave_out(), Some(Torch::LeftOut));
    assert_eq!(w.leave_out(), None);
    assert_eq!(w.frame(Some(torch_at(100.0, AHEAD)), DT), None);
    assert_eq!(w.accepted(), None);
    let mut off = TorchWatch::default();
    assert_eq!(off.leave_out(), None, "nothing to leave out");
    assert!(Change::Torch(Torch::LeftOut).text().contains("refused"));
    assert_eq!(Change::Torch(Torch::Came).text(), "the Pip-Boy light came");
}

/// The entry's light again only where the room's light is the entry's and the Pip-Boy light is out.
#[test]
fn the_entry_light_again_without_the_pip_boy_light() {
    let entry = room();
    let watch = Watch::new(entry.clone(), 0);
    let mut torch = TorchWatch::default();
    assert!(lane_as_entry(watch.as_entry(), torch.accepted().is_some()));
    torch.frame(Some(torch_at(0.0, AHEAD)), DT);
    assert!(!lane_as_entry(watch.as_entry(), torch.accepted().is_some()), "the Pip-Boy light in it");
    torch.frame(None, DT);
    assert!(lane_as_entry(watch.as_entry(), torch.accepted().is_some()), "gone: the entry's light");
    assert!(!lane_as_entry(false, false), "another room light");
}

/// The lane's budget, from the raw span: over 1 ms halves the points, not below the fewest; over it
/// at the fewest refuses; and only rooms of at most four batches take it.
#[test]
fn the_lane_budget() {
    assert_eq!(lane_sample(512, 0.9), Sample::Fine);
    assert_eq!(lane_sample(512, BUDGET_MS), Sample::Fine, "at the budget");
    assert_eq!(lane_sample(512, 1.01), Sample::Fewer(256));
    assert_eq!(lane_sample(48, 1.2), Sample::Fewer(LEAST_POINTS));
    assert_eq!(lane_sample(LEAST_POINTS, 1.01), Sample::Refuse);
    assert_eq!(lane_sample(LEAST_POINTS, 0.99), Sample::Fine);
    assert_eq!(smaller(512, 1.2), None, "8a2's own rule keeps half as much again");
    assert_eq!(smaller_at(512, 1.2, 1.0), Some(256));
    assert!(lane_admits(1500, LANE_BATCHES, 512).is_ok());
    let no = lane_admits(1500, LANE_BATCHES + 1, 300).unwrap_err();
    assert!(no.contains("1500 points in 5 batches of up to 300, more than 4"), "{no}");
}

/// An overrun is latched until acted on, whatever resolves in the same read back after it: a
/// sample within the budget does not clear it, a refusal outranks fewer points, fewer outranks more.
#[test]
fn overruns_are_latched() {
    let over = latch(None, (Sample::Fewer(256), 512, 1.2, 10));
    assert_eq!(over, Some((Sample::Fewer(256), 512, 1.2, 10)));
    assert_eq!(latch(over, (Sample::Fine, 512, 0.8, 11)), over, "a later fine sample keeps it");
    assert_eq!(latch(over, (Sample::Fewer(512), 1024, 1.3, 12)), over, "more points do not outrank it");
    assert_eq!(latch(over, (Sample::Fewer(128), 256, 1.3, 12)).unwrap().0, Sample::Fewer(128));
    assert_eq!(latch(over, (Sample::Refuse, 32, 1.1, 13)).unwrap().0, Sample::Refuse);
    assert_eq!(latch(None, (Sample::Fine, 512, 0.5, 1)), None);
    let refused = latch(None, (Sample::Refuse, 32, 1.1, 2));
    assert_eq!(latch(refused, (Sample::Fewer(32), 64, 2.0, 3)), refused, "a refusal stays");
}

/// The gate: every active frame counts; one over the budget, or one without a timestamp, fails it
/// and is named.
#[test]
fn the_lane_gate() {
    let mut g = Gate::default();
    assert!(!g.passed(), "no frame measured");
    for (f, ms) in [(100, 0.4), (101, 0.6), (102, 0.5)] {
        g.record(f, Some(ms));
    }
    assert!(g.passed());
    let pass = g.text();
    assert!(pass.starts_with("PASS: 3 active frames, GPU max 0.600 ms"), "{pass}");
    assert!(pass.contains(" 0 without a timestamp, 0 over 1.0 ms"), "{pass}");
    let mut over = g.clone();
    over.record(103, Some(1.2));
    assert!(!over.passed());
    assert!(over.text().contains("1 over 1.0 ms: frame 103 (1.200 ms)"), "{}", over.text());
    let mut missing = g.clone();
    missing.record(104, None);
    assert!(!missing.passed());
    assert!(missing.text().contains("4 active frames") && missing.text().contains("1 without a timestamp") && missing.text().contains("frame 104"), "{}", missing.text());
}

/// A round given up (the lane refused in it): none is on, and the next turn begins another.
#[test]
fn an_abandoned_round() {
    let mut r = rounds(3);
    assert_eq!(r.turn(1, 1), turn(true, 0..1, false));
    r.abandon();
    assert!(r.between());
    assert_eq!(r.turn(1, 1), None, "its light counts as done");
    r.revision = u64::MAX;
    assert_eq!(r.turn(1, 1), turn(true, 0..1, false), "made due: a round from the first batch");
}

/// The aids' values.
#[test]
fn the_lane_aids() {
    assert_eq!(gain_aid("0.5"), Some(0.5));
    assert_eq!(gain_aid("4"), Some(4.0));
    assert_eq!(gain_aid("0"), None);
    assert_eq!(gain_aid("4.5"), None);
    assert_eq!(gain_aid("x"), None);
    assert_eq!(turn_aid("90"), Some(TurnAid { rate: 90.0, start: None, secs: 1.0 }));
    assert_eq!(turn_aid("-45@6"), Some(TurnAid { rate: -45.0, start: Some(6.0), secs: 1.0 }));
    assert_eq!(turn_aid("30@6+2.5"), Some(TurnAid { rate: 30.0, start: Some(6.0), secs: 2.5 }));
    assert_eq!(turn_aid("0"), None);
    assert_eq!(turn_aid("30@-1"), None);
    assert_eq!(turn_aid("30@6+0"), None);
    assert_eq!(turn_aid("30+2"), None);
    // The torch aid is the lamp aid's form: on, then off later.
    assert_eq!(lamp_aid("4:12"), Some(LampAid { off: 4.0, on: Some(12.0) }));
}

/// The whole-frame window: 5 s before the torch aid's switch-on to 25 s after (else the first 30 s
/// shown lit); its frames expected from its first to its last; an interval of a frame outside it
/// not kept.
#[test]
fn the_frame_window() {
    assert_eq!(gpu_window(None, Some(8.0)), GpuWindow::Before);
    assert_eq!(gpu_window(Some(2.9), Some(8.0)), GpuWindow::Before);
    assert_eq!(gpu_window(Some(3.0), Some(8.0)), GpuWindow::In);
    assert_eq!(gpu_window(Some(33.0), Some(8.0)), GpuWindow::In);
    assert_eq!(gpu_window(Some(33.1), Some(8.0)), GpuWindow::After);
    assert_eq!(gpu_window(Some(0.0), Some(2.0)), GpuWindow::In, "not before the visit was shown");
    assert_eq!(gpu_window(Some(0.0), None), GpuWindow::In);
    assert_eq!(gpu_window(Some(30.5), None), GpuWindow::After);
    let mut w = FrameWindow::default();
    assert_eq!(w.expected(), 0);
    for id in 500..=509 {
        w.inside(id);
    }
    w.record(499, 3.0);
    w.record(510, 3.0);
    for id in 500..=507 {
        w.record(id, 2.0 + (id - 500) as f32 * 0.1);
    }
    assert_eq!((w.expected(), w.spans.len()), (10, 8));
    let text = w.text();
    assert!(text.starts_with("window frames 500..509: 10 frames expected, 8 with an interval, 2 without a timestamp, p50 2.300 ms"), "{text}");
    assert!(text.ends_with("max 2.700 ms"), "{text}");
    // Across the id's wrap.
    let mut wrap = FrameWindow::default();
    wrap.inside(u32::MAX);
    wrap.inside(1);
    wrap.record(0, 1.0);
    assert_eq!((wrap.expected(), wrap.spans.len()), (3, 1));
}

/// Two ticks make an interval only forward.
#[test]
fn timestamp_spans() {
    assert!(span_ms([1_000, 3_000_000], 1.0).is_some_and(|ms| (ms - 2.999).abs() < 1e-5));
    assert_eq!(span_ms([5, 5], 1.0), None);
    assert_eq!(span_ms([9, 5], 1.0), None);
}

/// A flicker in the frame of a turn: the pose is taken at once, the power accepted stays until its
/// own change has held.
#[test]
fn a_turn_does_not_take_a_flicker() {
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    let mut flicker = torch_at(TORCH_MOVED, AHEAD);
    flicker.display = flicker.display.map(|c| c * 0.2);
    assert_eq!(w.frame(Some(flicker), DT), Some(Torch::Moved));
    let taken = w.accepted().unwrap();
    assert_eq!((taken.position, taken.display), (flicker.position, torch_at(0.0, AHEAD).display), "moved, its power as accepted");
    // The flicker's frame counted one off the accepted power; back to it, the count starts again.
    assert_eq!(w.frame(Some(torch_at(TORCH_MOVED, AHEAD)), DT), None);
    // A dimming that lasts is taken once off the accepted power for three frames in a row, moving
    // or not; dims that wander (half, then seven tenths) still count against the accepted one.
    let mut got = Vec::new();
    for (i, part) in [0.5, 0.7, 0.5].into_iter().enumerate() {
        let mut dim = torch_at(TORCH_MOVED + 20.0 * (i + 1) as f32, AHEAD);
        dim.display = dim.display.map(|c| c * part);
        got.push(w.frame(Some(dim), DT));
    }
    assert_eq!(got, vec![Some(Torch::Moved), Some(Torch::Moved), Some(Torch::Moved)]);
    assert_eq!(w.accepted().unwrap().display, torch_at(0.0, AHEAD).display.map(|c| c * 0.5), "the third frame's move took the held power with it");
}

/// The lane's first batch size: within the first frame's target by the estimate, never below the
/// fewest points nor above what was asked; a room it takes past the lane's batches is refused.
#[test]
fn the_lane_first_batch_size() {
    let (rays, lamps) = (512, 9);
    let p = lane_first_points(512, rays, lamps);
    assert!(estimate_ms(p, rays, lamps) <= FIRST_MS && estimate_ms(p + 1, rays, lamps) > FIRST_MS, "the largest within the target: {p}");
    assert_eq!(p, 183);
    assert!(lane_admits(1200, 1200u32.div_ceil(p), p).is_err(), "1,200 points at 183 take 7 batches: refused");
    assert!(lane_admits(600, 600u32.div_ceil(p), p).is_ok());
    assert_eq!(lane_first_points(512, 1, 0), 512, "never more than asked");
    assert_eq!(lane_first_points(512, 100_000, 64), LEAST_POINTS, "never fewer than the fewest");
}

fn tag(frame: u32, epoch: u32) -> LaneTag {
    LaneTag { place: doc(0), frame, per: 512, count: 512, workload: 1, round: 1, light: 1, epoch, full: None }
}

/// A visit let go with lane frames out: its line waits for them (taking what is read back, even of
/// slots out at the let go), and counts what is still out after the drain as without a timestamp.
#[test]
fn a_departing_visit_drains_its_frames() {
    let mut d = Departing { at: "rtgi live: 00104C7A visit 0".into(), place: doc(0), epoch: 2, gate: Gate::default(), waited: 0, closed: false, guard: None };
    let out = [tag(10, 2), tag(11, 2), tag(12, 1)];
    assert!(!d.step(&[], &out), "frames out: it waits");
    assert!(!d.step(&[(tag(10, 2), Some(0.4))], &out[1..]), "one read back, one out");
    assert!(d.step(&[(tag(11, 2), Some(0.5)), (tag(12, 1), Some(9.0))], &out[2..]), "all of its epoch read back");
    assert_eq!(d.gate.spans, vec![(10, 0.4), (11, 0.5)], "another epoch's frame not counted");
    assert!(d.gate.missing.is_empty());
    let mut late = Departing { at: String::new(), place: doc(0), epoch: 0, gate: Gate::default(), waited: 0, closed: true, guard: None };
    let stuck = [tag(20, 0)];
    for _ in 0..DRAIN_FRAMES {
        assert!(!late.step(&[], &stuck));
    }
    assert!(late.step(&[], &stuck), "the drain's end");
    assert_eq!(late.gate.missing, vec![20]);
}

/// The window's bounds are the frames `Update` met in it: an edge frame never rendered is one
/// without a timestamp.
#[test]
fn the_frame_window_counts_unrendered_edges() {
    let mut w = FrameWindow::default();
    for id in 101..=108 {
        w.inside(id);
        w.record(id, 1.0);
    }
    w.bounds(Some(100), 109);
    assert_eq!((w.expected(), w.spans.len()), (10, 8));
    w.bounds(None, 0);
    assert_eq!(w.expected(), 10, "no bounds from Update: kept");
}

/// A frame touched by GPU work outside the markers counts without a timestamp, its interval dropped
/// if it was read back already, and none kept if it comes later.
#[test]
fn the_frame_window_taints() {
    let mut w = FrameWindow::default();
    for id in 1..=4 {
        w.inside(id);
    }
    w.record(1, 1.0);
    w.record(2, 1.0);
    w.taint(2);
    w.taint(3);
    w.record(3, 1.0);
    w.record(4, 1.0);
    assert_eq!(w.spans, vec![(1, 1.0), (4, 1.0)]);
    assert!(w.text().contains("4 frames expected, 2 with an interval, 2 without a timestamp"), "{}", w.text());
}

/// The lane's admission counts batches at the room's standard size, not at the lane's own (smaller,
/// estimate-sized) batches: Doc's about 1,100 points at 440 a batch are admitted though its first
/// batch is sized far smaller.
#[test]
fn the_lane_admits_at_the_standard_size() {
    assert!(lane_admits_at(1100, 440).is_ok(), "3 batches at the standard size");
    assert!(lane_admits_at(2048, 512).is_ok(), "exactly 4");
    assert!(lane_admits_at(2049, 512).unwrap_err().contains("5 batches of up to 512, more than 4"));
    let first = lane_first_points(440, 512, 9);
    assert!(first < 440 && 1100u32.div_ceil(first) > LANE_BATCHES, "the first batch is small: {first}");
    assert!(lane_admits_at(1100, 440).is_ok(), "and the room is admitted all the same");
    assert!(lane_admits_at(1100, 0).is_err(), "no standard size: every point a batch");
}

/// The next batch size from a measure: what the first frame's target holds at the measured rate,
/// at least the fewest, never above the standard size; no measure, no size.
#[test]
fn the_lane_grows_from_a_measure() {
    // Doc on a fast device: 183 points in 0.08 ms; 0.8 ms would hold 1,830, the standard 440 caps it.
    assert_eq!(lane_next_points(440, 183, 0.08), Some(440));
    // 256 points in 0.5 ms: 409 within 0.8 ms.
    assert_eq!(lane_next_points(512, 256, 0.5), Some(409));
    // 0.9 ms (within the budget, over the target): a little fewer.
    assert_eq!(lane_next_points(512, 300, 0.9), Some(266));
    // A slow device: never below the fewest.
    assert_eq!(lane_next_points(512, 32, 0.95), Some(LEAST_POINTS));
    assert_eq!(lane_next_points(512, 100, 0.0), None);
    assert_eq!(lane_next_points(512, 100, f32::NAN), None);
    assert_eq!(lane_next_points(512, 0, 0.5), None);
    // Over the budget the latch decides (halving, refusal at the fewest), not growth.
    assert_eq!(lane_sample(440, 1.2), Sample::Fewer(220));
    assert_eq!(lane_sample(LEAST_POINTS, 1.2), Sample::Refuse);
}

// 8L, the full lane: the near ring, the far sweep, the closing, their check and their verdict.

mod full {
    use super::super::check::{LaneBooks, LaneCheck, LaneVerdict, SEED};
    use super::super::render::{verdict_line, CheckStatus, GateSummary, Pending};
    use super::super::ring_aid;
    use super::super::rounds::{torch_nearest, Lane, LaneLight, LanePhase, Proposal, TorchPose};
    use super::{point, texture};
    use nvf_rtgi::V3;

    fn torch(revision: u64, ring: std::ops::Range<u32>) -> LaneLight {
        LaneLight { revision, torch: true, ring: ring.collect(), ..LaneLight::default() }
    }

    fn turned(revision: u64, ring: std::ops::Range<u32>) -> LaneLight {
        LaneLight { turned: true, ..torch(revision, ring) }
    }

    fn off(revision: u64) -> LaneLight {
        LaneLight { revision, ..LaneLight::default() }
    }

    fn identity(n: u32) -> impl FnOnce() -> Vec<u32> {
        move || (0..n).collect()
    }

    /// A permutation of `0..n`.
    fn permutation(order: &[u32], n: usize) -> bool {
        let mut sorted = order.to_vec();
        sorted.sort_unstable();
        sorted.len() == n && sorted.iter().enumerate().all(|(i, v)| *v as usize == i)
    }

    /// A frame: proposed, checked to be a whole permutation whose first slots are what it solves,
    /// and committed.
    fn frame(lane: &mut Lane, per: u32) -> (Proposal, super::super::rounds::Committed) {
        let p = lane.propose(per).expect("work to do");
        assert!(permutation(&p.order, lane.points()), "the order is a whole permutation each frame");
        assert_eq!(p.dispatched, p.order[..(per as usize).min(lane.points())], "the batch solves the order's first slots, filler too");
        (p.clone(), lane.commit(p))
    }

    /// The ring takes three parts of a batch while far points are stale, the far set the fourth,
    /// only outside the whole ring; what one leaves goes to the other.
    #[test]
    fn the_ring_and_the_far_quota() {
        let mut lane = Lane::new(40);
        let got = lane.accept(torch(1, 0..16), identity(40));
        assert!(got.began && got.during.is_none());
        assert_eq!((lane.ring_left, lane.far_left), (16, 24));
        let (p, done) = frame(&mut lane, 8);
        assert_eq!((p.ring, p.far), (6, 2), "a quarter of the batch, rounded up, to the far set");
        assert!(p.dispatched[..6].iter().all(|i| *i < 16) && p.dispatched[6..].iter().all(|i| *i >= 16), "far points only outside the ring");
        assert!(!done.ring_done);
        frame(&mut lane, 8);
        let (p, done) = frame(&mut lane, 8);
        assert_eq!((p.ring, p.far), (4, 4), "the ring's last four, the rest to the far set");
        assert!(done.ring_done && lane.ring_left == 0);
        let (p, _) = frame(&mut lane, 8);
        assert_eq!((p.ring, p.far), (0, 8), "the ring done: the whole batch to the far set");
        // No far point left: a quota of none, and the ring takes all.
        let mut near = Lane::new(10);
        near.accept(torch(1, 0..10), identity(10));
        let (p, _) = frame(&mut near, 8);
        assert_eq!((p.ring, p.far), (8, 0));
    }

    /// Lights during the sweep: the ring starts again each time; the cursor and its passes are
    /// carried across them and never go back; a turn while far points are left is counted, and the
    /// far points served after it; the sweep is done once no point is stale for the latest light.
    #[test]
    fn the_sweep_keeps_its_place_and_finishes() {
        let n = 40;
        let mut lane = Lane::new(n);
        lane.accept(torch(1, 0..8), identity(n));
        let walked = |l: &Lane| l.cursor + l.passes as usize * n as usize;
        let mut was = walked(&lane);
        let (_, done) = frame(&mut lane, 4);
        assert!(!done.ring_done);
        let (_, done) = frame(&mut lane, 4);
        assert!(!done.ring_done, "6 of 8 ring points");
        let (_, done) = frame(&mut lane, 4);
        assert!(done.ring_done && lane.far_left > 0, "the ring whole, the far sweep unfinished");
        assert!(walked(&lane) >= was);
        was = walked(&lane);
        let (left, cursor, passes) = (lane.far_left, lane.cursor, lane.passes);
        let got = lane.accept(turned(2, 20..28), identity(n));
        assert_eq!(got.during, Some((left, cursor, passes)), "the far count before the turn was applied");
        assert_eq!((lane.cursor, lane.passes), (cursor, passes), "the cursor keeps its place");
        assert_eq!((lane.ring_left, lane.far_left), (8, 32), "every point stale for the new light");
        let mut sweep = None;
        for _ in 0..40 {
            let (p, done) = frame(&mut lane, 4);
            assert!(walked(&lane) >= was, "the cursor never goes back");
            was = walked(&lane);
            if p.far > 0 {
                assert!(p.dispatched.iter().filter(|i| !(20..28).contains(*i)).count() >= p.far as usize);
            }
            if let Some(b) = done.sweep_done {
                sweep = Some(b);
                break;
            }
        }
        let b = sweep.expect("the sweep finishes once the light rests");
        assert_eq!((b.light, b.lights, b.turned), (1, 1, 1));
        assert!(b.served > 0, "far points served after the turn: {b:?}");
        assert!(lane.passes > b.passes, "the cursor went round");
        assert!(lane.propose(4).is_none(), "nothing stale: the lane idles with the light on");
        // A light without far points left (only the ring stale) is not a counted turn.
        let mut l = Lane::new(8);
        l.accept(torch(1, 0..8), identity(8));
        let got = l.accept(turned(2, 0..8), identity(8));
        assert_eq!(got.during, Some((0, 0, 0)));
        assert_eq!(l.sweep_books.map(|b| b.turned), Some(0));
    }

    /// A batch whose upload was refused is never committed: the books stay as they were, and the
    /// next frame proposes the same.
    #[test]
    fn a_refused_upload_changes_nothing() {
        let mut lane = Lane::new(30);
        lane.accept(torch(1, 0..10), identity(30));
        let p = lane.propose(8).unwrap();
        let again = lane.propose(8).unwrap();
        assert_eq!(p, again);
        assert_eq!((lane.ring_left, lane.far_left, lane.cursor), (10, 20, 0));
        assert!(lane.since_seed.iter().all(|s| !s));
    }

    /// The closing: every point the episode touched, filler recorded; each attempt again, the whole
    /// union; a static change makes it the whole room; the Pip-Boy light back gives it up and the
    /// next closing still covers all.
    #[test]
    fn the_closing_covers_the_union_each_attempt() {
        let n = 20;
        let mut lane = Lane::new(n);
        lane.accept(torch(1, 0..4), identity(n));
        frame(&mut lane, 4); // 3 ring + 1 far
        let got = lane.accept(off(2), identity(n));
        assert_eq!(got.closing, Some((4, false)), "the four touched");
        assert!(got.unfinished.is_some(), "the sweep left unfinished");
        assert_eq!(lane.phase, LanePhase::Closing);
        let (p, done) = frame(&mut lane, 8);
        assert_eq!(p.closing, 4);
        assert!(done.closing_done && lane.phase == LanePhase::Idle);
        assert_eq!(lane.since_seed.iter().filter(|s| **s).count(), 8, "filler is written and recorded");
        assert!(lane.must.iter().zip(&lane.since_seed).all(|(m, w)| !m || *w), "no point that had to be missed");
        // Unsettled (its check not back, or not passed): the next episode's closing still covers it.
        let mut kept = lane.clone();
        kept.accept(torch(3, 10..12), identity(n));
        frame(&mut kept, 2);
        assert_eq!(kept.accept(off(4), identity(n)).closing, Some((5, false)), "the four of the closing not settled, and the new near point (the new far one is among the four)");
        // Settled (its check passed): forgotten.
        lane.settle();
        // Another episode: a closing attempt superseded by a static change, then the light back.
        lane.accept(torch(3, 0..4), identity(n));
        frame(&mut lane, 4);
        frame(&mut lane, 4);
        let touched = 8;
        assert_eq!(lane.accept(off(4), identity(n)).closing, Some((touched, false)));
        frame(&mut lane, 4); // half of the closing
        let got = lane.accept(LaneLight { room_changed: true, ..off(5) }, identity(n));
        assert_eq!(got.closing, Some((n as usize, true)), "a static change: the whole room, from its start");
        assert!(lane.since_seed.iter().all(|s| !s), "each attempt seeds again");
        frame(&mut lane, 4);
        let got = lane.accept(torch(6, 10..14), identity(n));
        assert!(!got.began && got.closing.is_none() && lane.phase == LanePhase::Episode, "the closing given up, the episode goes on");
        frame(&mut lane, 4);
        let got = lane.accept(off(7), identity(n));
        assert_eq!(got.closing, Some((n as usize, true)), "the whole room still: the static change is not forgotten");
        let mut closed = false;
        for _ in 0..10 {
            if frame(&mut lane, 4).1.closing_done {
                closed = true;
                break;
            }
        }
        assert!(closed && lane.since_seed.iter().all(|s| *s), "every point solved in the closing's light");
        assert!(lane.whole, "the repair is kept until the closing's check settles it");
        lane.settle();
        assert!(!lane.whole);
        // A closing with nothing touched: idle at once.
        let mut quiet = Lane::new(5);
        quiet.accept(torch(1, 0..2), identity(5));
        let got = quiet.accept(off(2), identity(5));
        assert!(got.nothing && quiet.phase == LanePhase::Idle && quiet.propose(4).is_none());
        // A light without the Pip-Boy light outside an episode: none of the lane's.
        assert_eq!(quiet.accept(off(3), identity(5)), Default::default());
    }

    /// The ring's order: along the light's axis first, in steps of 16 units, then by the eye; the
    /// first `k`, all of them at the most.
    #[test]
    fn the_near_ring() {
        let points: Vec<V3> = vec![V3([500.0, 0.0, 0.0]), V3([0.0, 300.0, 0.0]), V3([100.0, 4.0, 0.0]), V3([-200.0, 0.0, 0.0]), V3([2000.0, 8.0, 0.0])];
        let pose = TorchPose { at: V3::ZERO, facing: Some(V3([1.0, 0.0, 0.0])), range: 2800.0 };
        let all = torch_nearest(&points, &pose, V3::ZERO, 99);
        assert_eq!(all.len(), 5);
        assert_eq!(&all[..3], &[2, 0, 4], "on the axis (within a 16-unit step) first, nearer the eye first");
        assert_eq!(torch_nearest(&points, &pose, V3::ZERO, 2), vec![2, 0]);
        assert!(torch_nearest(&points, &pose, V3::ZERO, 0).is_empty());
        let point = TorchPose { facing: None, ..pose };
        assert_eq!(torch_nearest(&points, &point, V3::ZERO, 1), vec![2], "a point light: the nearest to it");
    }

    /// The lane's check: every point that had to be written was, the kernel's words say exactly what
    /// the books say, and of a ring the near points changed.
    #[test]
    fn the_lane_check() {
        let atlas = [3, 3, 4];
        let texels = [[0, 0, 0], [1, 1, 0], [2, 2, 0]];
        let entry = texture(atlas, [0.0; 4], &texels.map(|t| (t, point([0.4, 0.3, 0.2]))));
        let mut lit = texels.map(|t| (t, point([0.4, 0.3, 0.2])));
        lit[0].1 = point([0.8, 0.6, 0.4]);
        let got = texture(atlas, [0.0; 4], &lit);
        let ring = LaneBooks { check: LaneCheck::Ring { light: 3 }, written: vec![true, true, false], must: vec![true, false, false] };
        let v = LaneVerdict::of(&got, &entry, &texels, 1, atlas, &[0, 0, SEED], &ring, false).unwrap();
        assert!(v.passed() && v.near_changed == 1 && v.written == 2, "{v:?}");
        assert!(v.text().starts_with("PASS: ring 1 ids, 2 written, 0 missed, 0 mismatched, 0 skipped"), "{}", v.text());
        assert!(v.text().contains("; near changed 1 "), "{}", v.text());
        let stale = LaneVerdict::of(&got, &entry, &texels, 1, atlas, &[0, SEED, SEED], &ring, false).unwrap();
        assert!(!stale.passed() && stale.mismatched == 1, "a point the books say was written keeps the seed");
        let extra = LaneVerdict::of(&got, &entry, &texels, 1, atlas, &[0, 0, 0], &ring, false).unwrap();
        assert_eq!(extra.mismatched, 1, "a word written that the books do not have");
        let unchanged = LaneVerdict::of(&entry, &entry, &texels, 1, atlas, &[0, 0, SEED], &ring, false).unwrap();
        assert!(!unchanged.passed() && unchanged.text().starts_with("FAIL"), "a ring with no near point changed shows no bounce");
        let short = LaneBooks { written: vec![false, true, false], ..ring.clone() };
        let missed = LaneVerdict::of(&got, &entry, &texels, 1, atlas, &[SEED, 0, SEED], &short, false).unwrap();
        assert!(!missed.passed() && missed.missed == 1);
        // The closing in the entry's light: the whole atlas the entry's again.
        let closing = LaneBooks { check: LaneCheck::Closing { light: 4 }, written: vec![true, true, true], must: vec![true, true, false] };
        let back = LaneVerdict::of(&entry, &entry, &texels, 1, atlas, &[0, 0, 0], &closing, true).unwrap();
        assert!(back.passed(), "{back:?}");
        assert!(back.text().starts_with("PASS: coverage 2 touched, 3 written, 0 missed, 0 mismatched; 3 points"), "{}", back.text());
        assert!(back.text().ends_with("the entry's light: within 1 % at p95 and 5 % at most: yes"), "{}", back.text());
        let not = LaneVerdict::of(&got, &entry, &texels, 1, atlas, &[0, 0, 0], &closing, true).unwrap();
        assert!(!not.passed() && not.text().ends_with(": no"), "a point not the entry's again");
        assert!(LaneVerdict::of(&entry, &entry, &texels, 1, atlas, &[0, 0, 0], &LaneBooks { written: vec![true], ..closing }, true).is_err(), "books of every point");
    }

    /// The verdict waits for its closing check, its gate and its window (and a ring check taken);
    /// PASS only where all passed and the window had no batch.
    #[test]
    fn the_final_verdict() {
        let gate = GateSummary { active: 12, measured: 12, over: 0, most: 0.4, missing: 0 };
        let all = Pending { check: Some(CheckStatus::Pass), ring: Some(CheckStatus::Pass), ring_awaited: false, gate: Some(gate), quiet: Some(0) };
        let line = verdict_line(all).unwrap();
        assert_eq!(line, "PASS: ring check PASS, closing check PASS, budget PASS (0 of 12 without a measure, 0 over 1.0 ms, max 0.400 ms), quiet 0 batches");
        let unmeasured = Pending { gate: Some(GateSummary { measured: 10, missing: 2, ..gate }), ..all };
        assert_eq!(
            verdict_line(unmeasured).unwrap(),
            "INCONCLUSIVE: ring check PASS, closing check PASS, budget INCONCLUSIVE (2 of 12 without a measure, 0 over 1.0 ms, max 0.400 ms), quiet 0 batches",
            "frames without a measure: never PASS, the gate not loosened"
        );
        assert!(verdict_line(Pending { gate: Some(GateSummary { measured: 0, missing: 12, ..gate }), ..all }).unwrap().starts_with("INCONCLUSIVE"), "nothing measured");
        assert!(verdict_line(Pending { gate: Some(GateSummary { over: 1, most: 1.2, ..gate }), ..all }).unwrap().starts_with("FAIL: ring check PASS, closing check PASS, budget FAIL"), "a frame over the budget");
        assert!(verdict_line(Pending { gate: Some(GateSummary { over: 1, missing: 2, ..gate }), ..all }).unwrap().starts_with("FAIL"), "an overrun fails, measures missing or not");
        assert!(verdict_line(Pending { quiet: Some(1), ..unmeasured }).unwrap().starts_with("FAIL"), "a batch in the window fails, whatever the budget");
        assert_eq!(verdict_line(Pending { check: None, ..all }), None, "the closing check awaited");
        assert_eq!(verdict_line(Pending { gate: None, ..all }), None, "the drain awaited");
        assert_eq!(verdict_line(Pending { quiet: None, ..all }), None, "the window awaited");
        assert_eq!(verdict_line(Pending { ring: None, ring_awaited: true, ..all }), None, "the ring check awaited");
        assert!(verdict_line(Pending { ring: Some(CheckStatus::Incomplete), ..all }).unwrap().starts_with("FAIL"));
        assert!(verdict_line(Pending { ring: None, ..all }).unwrap().starts_with("FAIL: ring check INCOMPLETE"), "a ring check never taken");
        let unasked = Pending { check: Some(CheckStatus::NotAsked), ring: None, ..all };
        assert!(verdict_line(unasked).unwrap().starts_with("PASS: ring check not asked, closing check not asked"));
    }

    #[test]
    fn the_ring_aid() {
        assert_eq!(ring_aid("1"), Some(1));
        assert_eq!(ring_aid(" 4 "), Some(4));
        assert_eq!(ring_aid("0"), None);
        assert_eq!(ring_aid("1.5"), None);
        assert_eq!(ring_aid("x"), None);
    }
}

/// A measure under the floor for a batch of the fewest points or more (a batch that ran beside the
/// frame before's last work shows a microsecond) is none: it counts as a frame without a timestamp,
/// in the room's books and in a departing visit's, and moves no size.
#[test]
fn an_implausible_measure_counts_as_none() {
    assert!(!plausible(223, 0.001), "the smoke run's 223 points in a microsecond");
    assert!(!plausible(295, 0.001));
    assert!(plausible(512, 0.185));
    assert!(plausible(LEAST_POINTS, FLOOR_MS));
    assert!(!plausible(LEAST_POINTS, FLOOR_MS * 0.5));
    assert!(plausible(10, 0.001), "a tail of a few points may be that quick");
    assert!(!plausible(10, 0.0) && !plausible(512, f32::NAN) && !plausible(512, -1.0));
    let mut d = Departing { at: String::new(), place: doc(0), epoch: 0, gate: Gate::default(), waited: 0, closed: true, guard: None };
    let mut t = tag(30, 0);
    t.count = 223;
    assert!(d.step(&[(t, Some(0.001)), (tag(31, 0), Some(0.2))], &[]));
    assert_eq!((d.gate.missing.clone(), d.gate.spans.clone()), (vec![30], vec![(31, 0.2)]));
    assert!(!d.gate.passed(), "a frame without a measure fails the gate");
}

/// The lines aid (`NVF_PLAY_DEBUG_RTGI_LIVE_LINES`): the frequent acceptances of the Pip-Boy light
/// (turned, moved, rested, its power) are said only with it; a lamp that came or went, the Pip-Boy
/// light's coming and going and the entry's light again always. In the render world every line of
/// a batch or of a light of an episode goes through `lane_line!`, which says it only with the aid.
#[test]
fn the_lines_gate() {
    for t in [Torch::Turned, Torch::Moved, Torch::Rested, Torch::Power] {
        assert!(!acceptance_said(Change::Torch(t), false, false), "{t:?} without the aid");
        assert!(acceptance_said(Change::Torch(t), false, true), "{t:?} with the aid");
    }
    for why in [Change::Members, Change::Switched, Change::Values, Change::Torch(Torch::Came), Change::Torch(Torch::Went), Change::Torch(Torch::LeftOut)] {
        assert!(acceptance_said(why, false, false), "{why:?} always");
    }
    assert!(acceptance_said(Change::Torch(Torch::Turned), true, false), "the entry's light again always");
    let text = include_str!("render.rs");
    let lines: Vec<&str> = text.lines().collect();
    for words in ["transient: frame {", "first batch in frame", "transient: ring of light", "during the sweep", "the ring starts again", "transient: sweep done in frame"] {
        let at: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains(words) && !l.trim_start().starts_with("//")).map(|(i, _)| i).collect();
        assert!(!at.is_empty(), "{words:?} is said somewhere");
        for i in at {
            let gated = lines[i].contains("lane_line!(") || (i > 0 && lines[i - 1].trim_end().ends_with("lane_line!("));
            assert!(gated, "render.rs line {}: {words:?} said without the lines aid", i + 1);
        }
    }
}

/// The full lane's batch timestamps enforce nothing (its guard on whole frames does); the small
/// variant keeps its rule, sample for sample.
#[test]
fn the_full_lane_enforces_no_single_sample() {
    for sample in [Sample::Fine, Sample::Fewer(256), Sample::Fewer(LEAST_POINTS), Sample::Refuse] {
        assert_eq!(enforced(true, sample), Sample::Fine, "the full lane: {sample:?} is a diagnostic");
        assert_eq!(enforced(false, sample), sample, "the small variant: {sample:?} as it is");
    }
    assert_eq!(enforced(false, lane_sample(LEAST_POINTS, 1.01)), Sample::Refuse);
    assert_eq!(enforced(true, lane_sample(LEAST_POINTS, 1.01)), Sample::Fine);
}

/// One window of the guard's frames: a frame it holds back takes `other_ms`, one with a batch
/// `batch_ms`; what the window asks once it is full.
fn guard_window(g: &mut Guard, batch_ms: f32, other_ms: f32) -> Act {
    let mut act = Act::Keep;
    for _ in 0..WINDOW_FRAMES {
        let dispatched = !g.skip(false);
        act = g.sample(0, Some(if dispatched { batch_ms } else { other_ms }), dispatched).0;
    }
    act
}

/// A window's cost: the median of its frames with a batch less the median of those without, only
/// with `SIDE` frames a side.
#[test]
fn the_guard_window() {
    let frames = |batch: usize, other: usize| [vec![(12.0, true); batch], vec![(10.0, false); other]].concat();
    let c = window_cost(&frames(WINDOW_FRAMES - SIDE, SIDE)).expect("conclusive");
    assert_eq!((c.batches, c.others), (WINDOW_FRAMES - SIDE, SIDE));
    assert!((c.cost() - 2.0).abs() < 1e-6);
    assert!((c.duty() - 2.0 * (WINDOW_FRAMES - SIDE) as f32 / WINDOW_FRAMES as f32).abs() < 1e-5);
    assert_eq!(window_cost(&frames(WINDOW_FRAMES - SIDE + 1, SIDE - 1)), None, "too few without a batch");
    assert_eq!(window_cost(&frames(SIDE - 1, WINDOW_FRAMES - SIDE + 1)), None, "too few with one");
    // Medians, not means: a hitch in either side moves nothing.
    let mut f = frames(32, 32);
    f[0].0 = 500.0;
    f[40].0 = 0.0;
    assert!((window_cost(&f).unwrap().cost() - 2.0).abs() < 1e-6);
    let even = [(1.0, true), (3.0, true), (1.0, true), (3.0, true), (1.0, true), (3.0, true), (1.0, false), (1.0, false), (1.0, false), (1.0, false), (1.0, false), (1.0, false)];
    assert!((window_cost(&even).unwrap().batch_ms - 2.0).abs() < 1e-6, "an even side's median is its middle two's mean");
}

/// At a batch a frame the guard probes (holds back a frame of every eight), enough for a window
/// to be conclusive; fewer than a window's frames decide nothing.
#[test]
fn the_guard_probes_at_a_batch_a_frame() {
    let mut g = Guard::default();
    let mut held = 0;
    for i in 0..WINDOW_FRAMES - 1 {
        let skip = g.skip(false);
        held += usize::from(skip);
        assert_eq!(g.sample(0, Some(if skip { 1.0 } else { 9.0 }), !skip).0, Act::Keep, "frame {i}: no window yet");
    }
    assert!(held >= SIDE, "{held} probes in the first window");
    assert_eq!(g.pace, 1);
}

/// Over the budget in two conclusive windows running: a step of pace (a batch every 1, 2, 4
/// frames); at 4, three running refuse the lane; under half the budget in two running steps back.
#[test]
fn the_guard_paces_and_refuses() {
    let mut g = Guard::default();
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep, "one window over: no step");
    assert!(matches!(guard_window(&mut g, 12.0, 10.0), Act::Pace { from: 1, to: 2, .. }));
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep);
    assert!(matches!(guard_window(&mut g, 12.0, 10.0), Act::Pace { from: 2, to: MOST_PACE, .. }));
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep);
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep, "two at the most pace: not yet");
    match guard_window(&mut g, 12.0, 10.0) {
        Act::Refuse(c) => assert!(c.batches >= SIDE && c.others >= SIDE && c.cost() > BUDGET_MS),
        other => panic!("refused at a batch every {MOST_PACE} frames, not {other:?}"),
    }
    // Back down: under half the budget twice running at each step.
    let mut g = Guard::default();
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    assert_eq!(g.pace, MOST_PACE);
    assert_eq!(guard_window(&mut g, 10.2, 10.0), Act::Keep);
    assert!(matches!(guard_window(&mut g, 10.2, 10.0), Act::Pace { from: 4, to: 2, .. }));
    assert_eq!(guard_window(&mut g, 10.2, 10.0), Act::Keep);
    assert!(matches!(guard_window(&mut g, 10.2, 10.0), Act::Pace { from: 2, to: 1, .. }));
    assert_eq!(guard_window(&mut g, 10.2, 10.0), Act::Keep, "at a batch a frame: nowhere further down");
    // Between half the budget and the budget a window breaks a run either way.
    let mut g = Guard::default();
    guard_window(&mut g, 12.0, 10.0);
    guard_window(&mut g, 10.7, 10.0);
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep, "the run was broken");
    // A vsync-pinned frame shows no cost: nothing is done.
    let mut g = Guard::default();
    for _ in 0..8 {
        assert_eq!(guard_window(&mut g, 16.7, 16.7), Act::Keep);
    }
    assert_eq!(g.pace, 1);
}

/// An inconclusive window (too few frames on a side) moves nothing and breaks no run.
#[test]
fn the_guard_skips_inconclusive_windows() {
    let mut g = Guard::default();
    assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep);
    // A window in which the lane had nothing to dispatch (a settled torch, its episode still on):
    // no frame with a batch, nothing asked of the guard.
    for _ in 0..WINDOW_FRAMES {
        assert_eq!(g.sample(0, Some(30.0), false).0, Act::Keep);
    }
    assert!(matches!(guard_window(&mut g, 12.0, 10.0), Act::Pace { from: 1, to: 2, .. }), "the two conclusive windows over count as running");
}

/// The guard's windows belong to their episode: at its end its summary is frozen, a window not full
/// and the runs of windows forgotten; the pace stays for the visit's next episode.
#[test]
fn the_guard_episodes() {
    let mut g = Guard::default();
    assert!(!g.counted());
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    for _ in 0..40 {
        let d = !g.skip(false);
        g.sample(0, Some(if d { 12.0 } else { 10.0 }), d);
    }
    let (epoch, s) = g.end().unwrap();
    assert_eq!(epoch, 0);
    assert_eq!((s.frames, s.windows, s.conclusive, s.ups, s.downs, s.pace), (4 * WINDOW_FRAMES as u32 + 40, 4, 4, 2, 0, MOST_PACE));
    assert!(s.held > 0 && s.last.is_some());
    assert!(!g.counted() && g.pace == MOST_PACE, "the pace kept");
    for _ in 0..WINDOW_FRAMES - 1 {
        let d = !g.skip(false);
        g.sample(0, Some(if d { 12.0 } else { 10.0 }), d);
    }
    assert_eq!(g.end().unwrap().1.windows, 0, "the 40 frames before the end are in no window of the next episode");
    // Its runs of windows start afresh: two over at the most pace and an end, then two more,
    // refuse nothing.
    for _ in 0..2 {
        assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep);
    }
    g.end();
    for _ in 0..2 {
        assert_eq!(guard_window(&mut g, 12.0, 10.0), Act::Keep);
    }
    // An episode ended before any conclusive window: nothing was done.
    let mut g = Guard::default();
    for _ in 0..WINDOW_FRAMES - 1 {
        g.sample(0, Some(50.0), true);
    }
    let (_, s) = g.end().unwrap();
    assert_eq!(g.end(), None, "nothing since: no summary");
    assert_eq!((s.windows, s.conclusive, s.pace, s.last), (0, 0, 1, None));
}

/// What the guard holds back: paced, frames until `pace` have passed since the last batch; never
/// the first batch of an episode or a closing; in a closing never once `CLOSING_SPACING` frames
/// have passed.
#[test]
fn the_guard_holds_back() {
    let mut g = Guard::default();
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    assert_eq!(g.pace, MOST_PACE);
    g.sample(0, Some(12.0), true);
    let mut dispatched = Vec::new();
    for _ in 0..8 {
        let d = !g.skip(false);
        dispatched.push(d);
        g.sample(0, Some(10.0), d);
    }
    assert_eq!(dispatched, [false, false, false, true, false, false, false, true], "a batch every {MOST_PACE} frames");
    g.begin(false);
    assert!(!g.skip(false), "an episode's (or a closing's) first batch, a frame after the last");
    assert!(!g.skip(false), "still due until it is dispatched");
    g.sample(0, Some(12.0), true);
    assert!(g.skip(false), "after it, paced again");
    // A closing: at a batch a frame, a probe due is not taken once the spacing passed.
    let mut g = Guard::default();
    for i in 1..=8 {
        g.sample(0, Some(10.0), i <= 8 - (CLOSING_SPACING - 1));
    }
    assert!(!g.skip(true), "{CLOSING_SPACING} frames since the last batch in a closing");
    assert!(g.skip(false), "the probe outside a closing");
}

/// The full lane's batch size from the entry's measured speed: the points within half the budget,
/// the lamps counted as the estimate counts them, at least the fewest, the dispatch's hard limit
/// winning; no size of a speed that is no time (the estimate then).
#[test]
fn the_full_lane_sized_from_the_entry() {
    // 1 ns a ray at 512 rays: 0.512 us a point, 976 points in 0.5 ms; the cap at 512.
    assert_eq!(measured_points(1.0, 0, 512, 0, 512), Some(512), "the hard limit wins");
    assert_eq!(measured_points(1.0, 0, 512, 0, 4096), Some((f64::from(SHARE_MS) / (512.0 * 1e-6)).floor() as u32));
    // A lamp more than at the entry: an eighth more a point.
    let more = measured_points(1.0, 0, 512, 1, 4096).unwrap();
    assert_eq!(more, (f64::from(SHARE_MS) / (512.0 * 1.125 * 1e-6)).floor() as u32);
    assert_eq!(measured_points(1.0, 1, 512, 1, 4096), measured_points(1.0, 0, 512, 0, 4096), "the same lamps as measured");
    // A slow device: the fewest points, never fewer.
    assert_eq!(measured_points(100.0, 0, 512, 0, 512), Some(LEAST_POINTS));
    // A cap under the fewest (many rays, many shadow rays) still wins.
    assert_eq!(measured_points(0.01, 0, 512, 0, 16), Some(16));
    for ns in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(measured_points(ns, 0, 512, 0, 512), None, "{ns} ns a ray");
    }
    // Within the budget's share at the measured speed, whatever it is.
    for ns in [0.05, 0.4, 2.0, 4.0] {
        let p = measured_points(ns, 0, 512, 0, u32::MAX).unwrap();
        let ms = f64::from(p) * 512.0 * ns * 1e-6;
        assert!(p == LEAST_POINTS || ms <= f64::from(SHARE_MS), "{ns} ns: {p} points take {ms} ms");
    }
}

/// Only a frame with a batch to dispatch is held back: frames with nothing to do (a settled torch,
/// its episode still on) are ordinary frames without a batch, take no probe and count as none held.
#[test]
fn the_guard_counts_only_held_batches() {
    let mut g = Guard::default();
    for _ in 0..PROBE_EVERY {
        g.sample(0, Some(10.0), true);
    }
    for _ in 0..20 {
        assert_eq!(g.sample(0, Some(10.0), false).0, Act::Keep, "nothing to dispatch: the guard is not asked");
    }
    assert!(g.skip(false), "the probe still due at the next frame with a batch");
    g.sample(0, Some(10.0), false);
    assert!(!g.skip(false), "one probe taken");
    let (_, s) = g.end().unwrap();
    assert_eq!((s.held, s.frames), (1, PROBE_EVERY + 21));
}

/// Sustained turning at a batch every four frames: a light accepted every frame, the latest
/// dispatched at the next frame the pace allows; the episode's first batch at once; enough frames
/// without a batch for every window to be conclusive; then a closing, its first batch at once and
/// none more than four frames apart, a readback in its way too.
#[test]
fn the_guard_paces_sustained_turning() {
    use super::rounds::{Lane, LaneLight};
    let (n, per) = (1100u32, 64u32);
    let mut g = Guard::default();
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    assert_eq!(g.pace, MOST_PACE);
    g.end();
    let ring = |r: u32| (0..64).map(|i| (r * 7 + i) % n).collect::<Vec<u32>>();
    let light = |revision: u32, turned: bool| LaneLight { revision: u64::from(revision), torch: true, turned, room_changed: false, ring: ring(revision) };
    let mut lane = Lane::new(n);
    assert!(lane.accept(light(1, false), || (0..n).collect()).began);
    g.begin(false);
    let frames = 3 * WINDOW_FRAMES as u32;
    let mut batches = Vec::new();
    for frame in 0..frames {
        if frame > 0 {
            // A turn every frame: each accepted, none of them a first batch.
            lane.accept(light(frame + 1, true), Vec::new);
        }
        let dispatched = lane.has_work() && !g.skip(false);
        if dispatched {
            let p = lane.propose(per).expect("work to do");
            lane.commit(p);
            assert_eq!(lane.latest, u64::from(frame + 1), "the latest light is the one dispatched");
            batches.push(frame);
        }
        // Each batch costs its frame 0.7 ms: no step either way.
        let (act, frozen) = g.sample(0, Some(if dispatched { 10.7 } else { 10.0 }), dispatched);
        assert_eq!((act, frozen), (Act::Keep, None), "frame {frame}");
    }
    assert_eq!(batches[0], 0, "the episode's first batch in its first frame");
    assert!(batches.windows(2).all(|w| w[1] - w[0] == MOST_PACE), "a turn every frame, a batch every {MOST_PACE}: {batches:?}");
    let (_, s) = g.end().unwrap();
    assert_eq!((s.windows, s.conclusive, s.pace), (3, 3, MOST_PACE), "every window conclusive while turning");
    assert_eq!(s.held, frames - batches.len() as u32);
    // The closing: the Pip-Boy light off.
    let got = lane.accept(LaneLight { revision: u64::from(frames + 2), ..LaneLight::default() }, Vec::new);
    assert!(got.closing.is_some());
    g.begin(true);
    let mut closing = Vec::new();
    let mut frame = 0;
    while lane.has_work() {
        // Frames 1 and 2 of the closing: a readback in the way, nothing to dispatch.
        let ready = !(1..=2).contains(&frame);
        let dispatched = ready && !g.skip(true);
        if dispatched {
            let p = lane.propose(per).expect("work to do");
            lane.commit(p);
            closing.push(frame);
        }
        g.sample(1, Some(10.0), dispatched);
        frame += 1;
        assert!(frame < 10_000);
    }
    assert_eq!(closing[0], 0, "the closing's first batch at once");
    assert!(closing.windows(2).all(|w| w[1] - w[0] <= CLOSING_SPACING), "no batch of a closing more than {CLOSING_SPACING} frames apart: {closing:?}");
}

/// Whether the lane has a batch to propose: exactly where it proposes one.
#[test]
fn the_lane_has_work() {
    use super::rounds::{Lane, LaneLight};
    let (n, per) = (100u32, 16u32);
    let mut lane = Lane::new(n);
    assert!(!lane.has_work() && lane.propose(per).is_none(), "idle");
    lane.accept(LaneLight { revision: 1, torch: true, ring: (0..20).collect(), ..LaneLight::default() }, || (0..n).collect());
    let mut steps = 0;
    while let Some(p) = lane.propose(per) {
        assert!(lane.has_work());
        lane.commit(p);
        steps += 1;
    }
    assert!(steps > 0 && !lane.has_work(), "the episode's work done, the episode still on");
    lane.accept(LaneLight { revision: 2, ..LaneLight::default() }, Vec::new);
    assert!(lane.has_work());
    while let Some(p) = lane.propose(per) {
        assert!(lane.has_work());
        lane.commit(p);
    }
    assert!(!lane.has_work(), "the closing done");
}

/// FRAME_GPU's ` batch` marks the lane's batches alone: a static round of 8a2 (all a control arm
/// has) is none.
#[test]
fn the_frame_gpu_marks_lane_batches() {
    let mut f = LaneFrame::default();
    f.dispatched(Path::Round);
    assert!(!f.batch, "a static round in the control arm");
    f.dispatched(Path::Small);
    assert!(f.batch, "the small variant's");
    let mut f = LaneFrame::default();
    f.dispatched(Path::Full);
    f.dispatched(Path::Round);
    assert!(f.batch, "the full lane's, a round beside it");
}

/// A closing given up before its first batch (its seed waiting for a readback, the Pip-Boy light
/// back) leaves no first batch due for the episode that goes on: between two paced batches the
/// pace holds.
#[test]
fn a_closing_given_up_keeps_the_pace() {
    use super::rounds::{Lane, LaneLight};
    let n = 400u32;
    let mut g = Guard::default();
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    g.end();
    let torch = |revision: u64| LaneLight { revision, torch: true, ring: (0..64).collect(), ..LaneLight::default() };
    let mut lane = Lane::new(n);
    assert!(lane.accept(torch(1), || (0..n).collect()).began);
    g.begin(false);
    let mut batches = Vec::new();
    for frame in 0..10u32 {
        let mut ready = lane.has_work();
        if frame == 5 {
            // The Pip-Boy light off: a closing, its seed waiting for a readback.
            assert!(lane.accept(LaneLight { revision: 2, ..LaneLight::default() }, Vec::new).closing.is_some());
            g.begin(true);
        }
        if frame == 5 || frame == 6 {
            ready = false;
        }
        if frame == 7 {
            // The Pip-Boy light back before the closing's first batch: the episode goes on.
            let got = lane.accept(torch(3), Vec::new);
            assert!(!got.began && got.closing.is_none());
            ready = lane.has_work();
        }
        let dispatched = ready && !g.skip(false);
        if dispatched {
            let p = lane.propose(16).expect("work");
            lane.commit(p);
            batches.push(frame);
        }
        g.sample(0, Some(10.0), dispatched);
    }
    assert_eq!(batches, [0, 4, 8], "no early batch at frame 7");
}

/// The order upload's bytes are admitted before the guard is asked: refused, the frame has no
/// batch, no probe is taken and none counts as held back.
#[test]
fn the_upload_is_admitted_before_the_guard() {
    let mut g = Guard::default();
    for _ in 0..PROBE_EVERY {
        g.sample(0, Some(10.0), true);
    }
    let budget = nvf_rtgi_live::Budget::new(1024);
    let refused = offer(&mut g, true, false, || budget.reserve("live writes", 4096).map_err(|e| e.to_string()));
    assert!(matches!(refused, Offer::Refused(_)), "the bytes not admitted");
    g.sample(0, Some(10.0), false);
    assert_eq!(offer(&mut g, false, false, || -> Result<(), ()> { panic!("nothing to dispatch: nothing admitted") }), Offer::Nothing);
    g.sample(0, Some(10.0), false);
    let held = offer(&mut g, true, false, || budget.reserve("live writes", 512).map_err(|e| e.to_string()));
    assert!(matches!(held, Offer::Held), "the probe still due");
    assert_eq!(budget.usage().held, 0, "a batch held back lets its bytes go");
    g.sample(0, Some(10.0), false);
    assert!(matches!(offer(&mut g, true, false, || budget.reserve("live writes", 512).map_err(|e| e.to_string())), Offer::Go(_)));
    let (_, s) = g.end().unwrap();
    assert_eq!(s.held, 1, "only the frame actually held back");
}

/// A room's batches as the tests model them: up to `cap` points a batch (the Pip-Boy light's lamp
/// lowers it), the uniforms' bytes, a slot a batch, admitted in a real budget before they replace
/// the last.
struct Batched {
    points: u32,
    asked: u32,
    cap: u32,
    budget: nvf_rtgi_live::Budget,
    held: Option<nvf_rtgi_live::Reservation>,
}

impl Batched {
    /// The points a batch has: the request within the cap (as a rebind leaves it).
    fn per(&self) -> u32 {
        self.asked.min(self.cap).max(1)
    }
}

impl Batches for Batched {
    fn asked(&self) -> u32 {
        self.asked
    }

    fn ask(&mut self, points: u32) -> Result<(u32, u32), String> {
        let per = points.min(self.cap).max(1);
        let batches = self.points.div_ceil(per);
        let held = self.budget.reserve("live batches", 256 * u64::from(batches)).map_err(|e| e.to_string())?;
        (self.held, self.asked) = (Some(held), points);
        Ok((per, batches))
    }
}

/// 8a2's request across the lane's takeover goes through the same steps as the room's: where the
/// Pip-Boy light's lamp caps the batches (asked 512, 340 a batch) at the very size the lane chose,
/// the lane's size is still asked (so that a later light with a higher cap cannot grow the batches
/// in the episode or the closing) and 512 kept; its give-back refused once (its bytes not admitted
/// while another holds the budget), kept, said once; the retry asks 512 again, only then.
#[test]
fn the_static_request_comes_back() {
    let budget = nvf_rtgi_live::Budget::new(4096);
    let mut room = Batched { points: 1100, asked: 512, cap: 340, budget: budget.clone(), held: None };
    room.ask(512).unwrap();
    assert_eq!(room.per(), 340, "the torch lamp's cap");
    let mut req = StaticRequest::default();
    assert_eq!(take_over_request(&mut req, &mut room, 340), Some(Ok((340, 4))), "the cap equals the lane's size: still asked");
    assert_eq!((req.kept(), room.asked), (Some(512), 340), "512 kept, as asked");
    // A later light with a higher cap while the lane owns the room: its batches stay the lane's.
    room.cap = 512;
    assert_eq!(room.per(), 340, "no growth in the episode or the closing");
    assert_eq!(take_over_request(&mut req, &mut room, 340), None, "the request is the lane's already");
    assert_eq!(req.kept(), Some(512), "still kept");
    // The lane idle; another holds the budget: the give-back's bytes are not admitted.
    let other = budget.reserve("another", 3072).unwrap();
    let (back, done, say) = give_back_request(&mut req, &mut room).expect("due");
    assert!(back == 512 && done.is_err() && say, "refused, said");
    assert_eq!((req.kept(), room.per()), (Some(512), 340), "kept; the lane's size meanwhile");
    let (_, done, say) = give_back_request(&mut req, &mut room).expect("tried again");
    assert!(done.is_err() && !say, "said once");
    drop(other);
    let (back, done, _) = give_back_request(&mut req, &mut room).expect("tried again");
    assert_eq!((back, done), (512, Ok((512, 3))), "the original request back at the hand-back");
    assert_eq!((req.kept(), room.asked, room.per()), (None, 512, 512));
    assert_eq!(give_back_request(&mut req, &mut room), None, "nothing kept any more");
    // A second takeover keeps 512 again, not the lane's last size.
    take_over_request(&mut req, &mut room, 128).unwrap().unwrap();
    assert_eq!(req.kept(), Some(512));
}

/// The Pip-Boy bounce's play-test switch: a refusal outranks it; off, the Pip-Boy light is left
/// out (a light at once if it was in: its round closes the episode, and the room's light without
/// it is the entry's again); while off, nothing of it is taken; on again, its next frame comes and
/// begins an episode. A light a refusal left out stays out whatever the switch says.
#[test]
fn the_pip_boy_bounce_switch() {
    assert_eq!(torch_rule(true, false), TorchRule::Refused);
    assert_eq!(torch_rule(true, true), TorchRule::Refused, "a refusal outranks the switch");
    assert_eq!(torch_rule(false, true), TorchRule::SwitchedOff);
    assert_eq!(torch_rule(false, false), TorchRule::Watched);
    let mut w = TorchWatch::default();
    w.switch_on(0);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came), "on: watched as ever");
    assert_eq!(w.switch_off(), Some(Torch::SwitchedOff), "off with the light in: a light without it at once");
    assert_eq!(w.switch_off(), None, "once");
    assert_eq!(w.frame(Some(torch_at(100.0, AHEAD)), DT), None, "off: nothing of it taken");
    assert!(w.accepted().is_none());
    assert!(lane_as_entry(true, w.accepted().is_some()), "the room's light alone: the entry's again");
    w.switch_on(2);
    assert_eq!(w.frame(Some(torch_at(100.0, AHEAD)), DT), Some(Torch::Came), "on again: it comes, an episode begins");
    let mut idle = TorchWatch::default();
    assert_eq!(idle.switch_off(), None, "off with the light out: nothing to accept");
    idle.switch_on(2);
    assert_eq!(idle.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came));
    let mut refused = TorchWatch::default();
    refused.frame(Some(torch_at(0.0, AHEAD)), DT);
    assert_eq!(refused.leave_out(), Some(Torch::LeftOut));
    refused.switch_off();
    refused.switch_on(2);
    assert_eq!(refused.frame(Some(torch_at(0.0, AHEAD)), DT), None, "a refusal's leaving out stays");
    assert!(!Change::Torch(Torch::SwitchedOff).text().contains("refused"), "the smoke runs' refusal forbids do not read it");
}

/// The Pip-Boy bounce switch through packing and the render world: a light with the Pip-Boy light
/// accepted before a press is neither handed on (packed after it) nor taken (published before it);
/// a light without it always is. A quick off and on keeps the closing light queued before the
/// next light with the Pip-Boy light.
#[test]
fn the_bounce_switch_through_packing() {
    assert!(torch_taken(false, 0, true, 7), "a light without the Pip-Boy light: always");
    assert!(torch_taken(true, 3, false, 3), "with it, the bounce on, no press since");
    assert!(!torch_taken(true, 3, true, 4), "pressed off since");
    assert!(!torch_taken(true, 3, false, 5), "off and on again since: stale");
    assert!(!torch_taken(true, 4, true, 4), "accepted while off");
    // (revision, torch, presses when accepted, closes by the switch)
    type L = (u64, bool, u32, bool);
    let closes = |l: &L| l.3;
    let mut queue: VecDeque<L> = VecDeque::new();
    // A light with the Pip-Boy light packing; F7 off (press 1): the light without it is queued.
    let packing: L = (1, true, 0, false);
    let (mut off, mut gen) = (true, 1);
    enqueue(&mut queue, (2, false, gen, true), closes);
    // The pack in flight finishes after the press: not handed on; the closing light packs next.
    assert!(!torch_taken(packing.1, packing.2, off, gen), "the pack in flight is dropped");
    let next = queue.pop_front().unwrap();
    assert!(torch_taken(next.1, next.2, off, gen) && next.0 == 2, "the closing light handed on and taken");
    // A quick off and on: the closing light (press 3) queued while another packs, then on (press 4)
    // and the Pip-Boy light comes again before it is packed.
    let _packing: L = (3, true, gen, false);
    gen = 3;
    enqueue(&mut queue, (4, false, gen, true), closes);
    (off, gen) = (false, 4);
    enqueue(&mut queue, (5, true, gen, false), closes);
    enqueue(&mut queue, (6, true, gen, false), closes);
    let order: Vec<u64> = queue.iter().map(|l| l.0).collect();
    assert_eq!(order, [4, 6], "the closing light kept before the latest light with the Pip-Boy light");
    let taken: Vec<u64> = queue.drain(..).filter(|l| torch_taken(l.1, l.2, off, gen)).map(|l| l.0).collect();
    assert_eq!(taken, [4, 6], "the episode closes, then the next begins");
    // Without a closing light waiting, the latest alone waits.
    enqueue(&mut queue, (7, true, gen, false), closes);
    enqueue(&mut queue, (8, true, gen, false), closes);
    assert_eq!(queue.iter().map(|l| l.0).collect::<Vec<_>>(), [8]);
}

/// A light that closed an episode by the bounce switch is held by the render world until the room
/// has it: its upload refused, a light with the Pip-Boy light published after a quick off and on
/// does not overwrite it; once the room has it, the later light comes.
#[test]
fn the_switch_closing_light_is_held() {
    let closing = |revision| {
        let mut r = relit(doc(0), revision);
        r.why = Change::Torch(Torch::SwitchedOff);
        Arc::new(r)
    };
    let torch = |revision| {
        let mut r = relit(doc(0), revision);
        (r.why, r.torch, r.gen) = (Change::Torch(Torch::Came), true, 2);
        Arc::new(r)
    };
    let mut kept = None;
    // The room has light 4; the closing light 5 is published and its upload refused.
    assert_eq!(pick(&mut kept, Some(&closing(5)), doc(0), 4).map(|r| r.revision), Some(5));
    // F7 on again: light 6, with the Pip-Boy light, published before the retry.
    assert_eq!(pick(&mut kept, Some(&torch(6)), doc(0), 4).map(|r| r.revision), Some(5), "the closing light retried first");
    // The retry takes: the room has 5, and 6 comes.
    assert_eq!(pick(&mut kept, Some(&torch(6)), doc(0), 5).map(|r| r.revision), Some(6));
    assert!(kept.is_none(), "let go once the room has it");
    // A newer closing light replaces an older one held; another visit's or an old one is let go.
    pick(&mut kept, Some(&closing(7)), doc(0), 6);
    assert_eq!(pick(&mut kept, Some(&closing(9)), doc(0), 6).map(|r| r.revision), Some(9));
    assert!(pick(&mut kept, None, doc(1), 6).is_none(), "another visit's: let go");
    assert!(kept.is_none());
    assert_eq!(pick(&mut kept, Some(&closing(3)), doc(0), 6).map(|r| r.revision), Some(3), "not newer: the latest as ever, not held");
    assert!(kept.is_none());
}

/// F7 pressed off and on while F8 pauses the writes, the first light with the Pip-Boy light still
/// packing: that pack is not handed on (a press came after it), and on resume the watch, which never
/// met the presses, starts again from nothing, so the stationary Pip-Boy light comes again.
#[test]
fn the_switch_pressed_in_a_pause() {
    let mut w = TorchWatch::default();
    w.switch_on(0);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came), "accepted, its pack outstanding");
    // Paused: off and on (two presses) without a frame of the watch.
    let gen = 2;
    assert!(!torch_taken(true, 0, false, gen), "the pack outstanding is not handed on");
    w.switch_on(gen);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came), "the stationary light comes again");
    w.switch_on(gen);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), None, "no press since: held as ever");
}

/// The closing's first batch goes at once on the way into it alone: a static light again and again
/// during the closing (each a closing attempt anew) keeps a batch every four frames.
#[test]
fn the_closing_keeps_its_pace_through_static_lights() {
    use super::rounds::{Lane, LaneLight};
    let (n, per) = (400u32, 4u32);
    let mut g = Guard::default();
    for _ in 0..4 {
        guard_window(&mut g, 12.0, 10.0);
    }
    assert_eq!(g.pace, MOST_PACE);
    g.end();
    let mut lane = Lane::new(n);
    assert!(lane.accept(LaneLight { revision: 1, torch: true, ring: (0..64).collect(), ..LaneLight::default() }, || (0..n).collect()).began);
    g.begin(false);
    let mut closing = Vec::new();
    for frame in 0..41u32 {
        if frame == 5 {
            let got = lane.accept(LaneLight { revision: 2, ..LaneLight::default() }, Vec::new);
            assert!(got.closing.is_some() && got.entered_closing, "into the closing");
            g.begin(true);
        } else if frame > 5 && (frame - 5) % 2 == 0 {
            // A static light again every two frames (the room's light changed: the whole room).
            let got = lane.accept(LaneLight { revision: u64::from(frame), room_changed: true, ..LaneLight::default() }, Vec::new);
            assert!(got.closing.is_some() && !got.entered_closing, "frame {frame}: a closing attempt anew, not the way into it");
            if got.entered_closing {
                g.begin(true);
            }
        }
        let in_closing = frame >= 5;
        let dispatched = lane.has_work() && !g.skip(in_closing);
        if dispatched {
            lane.commit(lane.propose(per).expect("work"));
            if in_closing {
                closing.push(frame);
            }
        }
        g.sample(0, Some(10.0), dispatched);
    }
    assert_eq!(closing[0], 5, "the closing's first batch at once");
    assert!(closing.windows(2).all(|w| w[1] - w[0] == MOST_PACE), "a batch every {MOST_PACE} frames through the static lights: {closing:?}");
}

/// A held switch-closing light whose upload stays refused does not block a newer light without the
/// Pip-Boy light: that closes the episode as well, and is held in its place; a light with the
/// Pip-Boy light still waits behind it.
#[test]
fn a_newer_static_light_closes_in_place_of_the_held_one() {
    let closing = {
        let mut r = relit(doc(0), 5);
        r.why = Change::Torch(Torch::SwitchedOff);
        Arc::new(r)
    };
    let stat = Arc::new(relit(doc(0), 7));
    let torch = {
        let mut r = relit(doc(0), 8);
        (r.why, r.torch) = (Change::Torch(Torch::Came), true);
        Arc::new(r)
    };
    let mut kept = None;
    assert_eq!(pick(&mut kept, Some(&closing), doc(0), 4).map(|r| r.revision), Some(5), "held; its upload refused");
    assert_eq!(pick(&mut kept, Some(&stat), doc(0), 4).map(|r| r.revision), Some(7), "a newer static light takes its place");
    assert_eq!(kept.as_ref().map(|k| k.revision), Some(7), "and is held in turn");
    assert_eq!(pick(&mut kept, Some(&torch), doc(0), 4).map(|r| r.revision), Some(7), "the Pip-Boy light's waits behind it");
    assert_eq!(pick(&mut kept, Some(&torch), doc(0), 7).map(|r| r.revision), Some(8), "the room has it: the next comes");
    assert!(kept.is_none());
    // Without a close pending, a static light is the latest as ever, not held.
    assert_eq!(pick(&mut kept, Some(&Arc::new(relit(doc(0), 9))), doc(0), 8).map(|r| r.revision), Some(9));
    assert!(kept.is_none());
}

/// The Pip-Boy light put out by the player while F8 paused the writes and F7 was pressed off and
/// on, the render world having it: on resume the watch, which kept what it accepted, says it went
/// (the room's light without it), never leaving the room lit by it.
#[test]
fn the_switch_pressed_in_a_pause_with_the_light_put_out() {
    let mut w = TorchWatch::default();
    w.switch_on(0);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came), "accepted and handed on");
    w.switch_on(2);
    assert_eq!(w.frame(None, DT), Some(Torch::Went), "put out in the pause: it goes");
    assert_eq!(w.frame(None, DT), None);
    assert_eq!(w.frame(Some(torch_at(0.0, AHEAD)), DT), Some(Torch::Came), "on again later: it comes");
}

/// A lamp that keeps flipping dark and bright (a light its model's loop drives) is taken FLIPS
/// times within GAP, then waits for the gap, taken then as it stands (#8342); another lamp's switch
/// is not held for it.
#[test]
fn a_lamp_that_keeps_flipping_is_rate_limited() {
    let mut w = Watch::new(room(), 0);
    let mut dark = room();
    dark.lamps[0].lamp.display = [0.0; 3];
    let lights = [dark.clone(), room()];
    // Flipping every 0.1 s for 2 s.
    let mut taken = 0;
    let mut t = 0.0;
    for i in 0..20 {
        if w.frame(lights[i % 2].clone(), 0.1, 0) == Some(Change::Switched) {
            taken += 1;
        }
        t += 0.1;
    }
    assert!(taken >= FLIPS as usize, "{taken}");
    assert!(taken <= (FLIPS as f32 * (t / GAP).ceil()) as usize + 1, "{taken} rounds in {t} s");
    assert!(taken < 20, "not every flip");
    // Another lamp's switch in the same window is taken at once.
    let mut w = Watch::new(room(), 0);
    for (i, l) in [dark.clone(), room()].into_iter().enumerate() {
        assert_eq!(w.frame(l, 0.01, 0), Some(Change::Switched), "flip {i}");
    }
    assert_eq!(w.frame(dark.clone(), 0.01, 0), None, "the third within the gap waits");
    let mut other = room();
    other.lamps[1].lamp.display = [0.0; 3];
    assert_eq!(w.frame(other, 0.01, 0), Some(Change::Switched), "another lamp's");
    // After the gap, the flipping lamp's state is taken as it stands.
    let mut w = Watch::new(room(), 0);
    w.frame(dark.clone(), 0.01, 0);
    w.frame(room(), 0.01, 0);
    assert_eq!(w.frame(dark.clone(), 0.01, 0), None);
    assert_eq!(w.frame(dark.clone(), GAP, 0), Some(Change::Switched), "after the gap");
}

/// A slow pan (each frame under the stillness, adding up) and an idle sway about the accepted pose
/// start no rest after rest (#8342): a slow pan is taken once it stops, a sway within the rest's
/// threshold never.
#[test]
fn the_pip_boy_light_does_not_rest_while_panning_or_swaying() {
    let turned = |deg: f32| {
        let r = deg.to_radians();
        [r.sin(), r.cos(), 0.0]
    };
    // A pan of 0.05 degrees a frame (3 a second): turned at TORCH_TURNED_DEG, never "rested" on the way.
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    let got: Vec<_> = (1..=120).map(|i| w.frame(Some(torch_at(0.0, turned(i as f32 * 0.05))), DT)).collect();
    assert!(!got.contains(&Some(Torch::Rested)), "{got:?}");
    assert!(got.iter().filter(|g| g.is_some()).all(|g| *g == Some(Torch::Turned)), "{got:?}");
    // A sway of a twentieth of a degree and a tenth of a unit about the accepted pose: nothing.
    let mut w = TorchWatch::default();
    w.frame(Some(torch_at(0.0, AHEAD)), DT);
    for i in 0..600 {
        let s = (i as f32 * 0.2).sin();
        assert_eq!(w.frame(Some(torch_at(0.1 * s, turned(0.05 * s))), DT), None, "sway {i}");
    }
    // Stopped past the rest's threshold: rested once.
    let at = torch_at(TORCH_REST_MOVED + 0.5, turned(TORCH_REST_DEG + 0.1));
    let got: Vec<_> = (0..((TORCH_SETTLE / DT).ceil() as usize + 30)).map(|_| w.frame(Some(at), DT)).collect();
    assert_eq!(got.iter().filter(|g| g.is_some()).collect::<Vec<_>>(), vec![&Some(Torch::Rested)], "{got:?}");
}
