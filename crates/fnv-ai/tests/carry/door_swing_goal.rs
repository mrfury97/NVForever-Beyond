//! #7226: a package's place inside the bounds of a door that opens in place and is
//! locked against the actor. Synthetic data: the runner (RunToA, MarkA at (350, 350))
//! starts at (50, 50) in cell A (400 × 400); door M1 is placed across the cell.

use super::*;

/// Door M1 at `x` across cell A, locked at level 255 with no key; its bounds run from
/// `back` behind the leaf to `front` before it (model x, the door's normal; the leaf at
/// x = 0) and across the whole cell.
fn locked_door_at(x: f32, back: f32, front: f32) -> (Fixture, fnv_nav::InPlaceDoor) {
    let mut f = fixture();
    f.refs.refs.get_mut(&FormId(M1)).unwrap().lock = Some(fnv_sim::refs::Lock { level: 255, key: None, leveled: false });
    let door = fnv_nav::InPlaceDoor {
        door: M1,
        space: A,
        position: [x, 200.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([back, -300.0, 0.0], [front, 300.0, 200.0]),
    };
    (f, door)
}

fn sim_with<'a>(f: &'a Fixture, door: &fnv_nav::InPlaceDoor) -> Sim<'a> {
    let mut s = sim(f, &[R_RUN]);
    s.nav.set_in_place_doors(vec![door.clone()], |_| Some(DoorLock { level: 255, key: None }));
    s.ai.apply_door_locks(&mut s.game, &mut s.nav);
    s
}

/// The marker lies inside the locked door's bounds, in the space the leaf swings
/// through on the runner's side (the leaf at x = 400, the bounds reaching 122 units
/// towards the runner, as `DLC04MDoorSmL01`'s do; the marker 50 units before the leaf).
/// The runner goes to the door, just outside its bounds on its own side, and arrives
/// there once; it is not set aside as out of reach, and the lock stays.
#[test]
fn a_place_inside_a_locked_doors_swing_is_reached_at_the_door() {
    let (f, door) = locked_door_at(400.0, -122.0, 8.0);
    let mut s = sim_with(&f, &door);
    let place = Place { space: A, pos: [350.0, 350.0, 0.0] };
    let params = PathParams::default();
    assert!(s.nav.find_path(Place { space: A, pos: START }, place, &params).is_err(), "the marker itself is out of reach");
    assert_eq!(s.nav.doors_holding(place, &params), vec![M1]);
    s.run(30.0);
    let events = s.events(R_RUN);
    assert!(!events.iter().any(|e| matches!(e, AiEvent::Unreachable { .. } | AiEvent::DoorRefused { .. })), "{events:?}");
    assert_eq!(events.iter().filter(|e| matches!(e, AiEvent::Trip { .. })).count(), 1, "{events:?}");
    assert_eq!(events.iter().filter(|e| matches!(e, AiEvent::Arrived { .. })).count(), 1, "{events:?}");
    let a = &s.ai.agents[&FormId(R_RUN)];
    assert_eq!(a.activity, Activity::There);
    assert_eq!(a.walker.space, A);
    // In front of the bounds' face on its side (x = 278), level with the marker.
    let feet = s.feet(R_RUN);
    assert!(feet[0] < 278.0 && feet[0] > 278.0 - 100.0, "{feet:?}");
    assert!((feet[1] - 350.0).abs() < 10.0, "{feet:?}");
    assert!(!door.holds(feet), "{feet:?}");
    assert!(s.game.world.lock_of(FormId(M1)).unwrap().locked);
}

/// The marker behind the locked door's leaf, outside its bounds: no door holds it and it
/// stays out of reach, as before (the package is set aside, the door named).
#[test]
fn a_place_behind_a_locked_door_stays_out_of_reach() {
    let (f, door) = locked_door_at(300.0, -8.0, 8.0);
    let mut s = sim_with(&f, &door);
    let place = Place { space: A, pos: [350.0, 350.0, 0.0] };
    assert!(s.nav.doors_holding(place, &PathParams::default()).is_empty());
    s.run(30.0);
    let events = s.events(R_RUN);
    assert!(events.iter().any(|e| matches!(e, AiEvent::Unreachable { .. })), "{events:?}");
    assert!(!events.iter().any(|e| matches!(e, AiEvent::Arrived { .. } | AiEvent::Trip { .. })), "{events:?}");
    assert!(s.feet(R_RUN)[0] < 292.0, "{:?}", s.feet(R_RUN));
}

/// Unlocked, the same door holds nothing: the runner goes to the marker itself.
#[test]
fn a_place_inside_an_unlocked_doors_swing_is_reached_itself() {
    let (mut f, door) = locked_door_at(400.0, -122.0, 8.0);
    f.refs.refs.get_mut(&FormId(M1)).unwrap().lock = None;
    let mut s = sim(&f, &[R_RUN]);
    s.nav.set_in_place_doors(vec![door], |_| None);
    s.run(30.0);
    let events = s.events(R_RUN);
    assert!(events.iter().any(|e| matches!(e, AiEvent::Arrived { .. })), "{events:?}");
    assert!(dist(s.feet(R_RUN), [350.0, 350.0, 0.0]) < 5.0, "{:?}", s.feet(R_RUN));
}
