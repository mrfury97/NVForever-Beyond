//! The check before the safe-drop retry (#3273, `crate::reach`) on synthetic navmeshes.

use super::{edges_at, flat, graph, grid, link, W};
use crate::graph::{DoorLock, NavGraph, Space};
use crate::path::{PathError, PathParams, Place};
use crate::record::{link_kind, tri_flags, DoorLink, NavMeshRecord};

/// Safe drops up to 300 units, as an actor without ALLOW_FALLS asks (#2532).
fn safe() -> PathParams {
    PathParams { safe_drop_max: Some(300.0), ..PathParams::default() }
}

/// `a`'s east edge (at x = `x`) dropping onto `b`'s west edge, one way.
fn drop_onto(a: &mut NavMeshRecord, b: &NavMeshRecord, x: f32) {
    let (ea, eb) = (edges_at(a, x), edges_at(b, x));
    for &(at, ae, ..) in &ea {
        link(a, at, ae, b.form_id, eb[0].0, link_kind::LEDGE_DOWN);
    }
}

/// A floor of 1,800 triangles dropping 300 onto a lower one as large, and far off an
/// island of 200 triangles nothing leads to: more than the first backwards check inside
/// A* takes in, fewer than wait for the second, so without the check the retry searched
/// both floors whole.
#[test]
fn a_goal_no_drop_or_door_leads_to_is_settled_without_a_search() {
    let mut a = grid(1, [0.0, 0.0], 30, 30, 100.0, &[], flat);
    let b = grid(2, [3000.0, 0.0], 30, 30, 100.0, &[], |_, _| -300.0);
    let c = grid(3, [10_000.0, 0.0], 10, 10, 100.0, &[], |_, _| -300.0);
    drop_onto(&mut a, &b, 3000.0);
    let g = graph(&[(a, W), (b, W), (c, W)]);
    let from = Place { space: W, pos: [50.0, 50.0, 0.0] };
    let island = Place { space: W, pos: [10_500.0, 500.0, -300.0] };
    let lower = Place { space: W, pos: [4000.0, 500.0, -300.0] };
    assert!(matches!(g.find_path(from, island, &PathParams::default()), Err(PathError::Unreachable { .. })));
    assert_eq!(g.find_path(from, island, &safe()), Err(PathError::Unreachable { expanded: 0 }));
    // What the retry's A* spends on it: every triangle the drop opens (the same search
    // with ledges, which the check leaves alone).
    match g.find_path(from, island, &PathParams { ledges: true, ..PathParams::default() }) {
        Err(PathError::Unreachable { expanded }) => assert!(expanded >= 3_000, "{expanded}"),
        other => panic!("{other:?}"),
    }
    // Where the drop does lead, the retry runs and finds it.
    let p = g.find_path(from, lower, &safe()).unwrap();
    assert_eq!(p.legs[0].hops.len(), 1);
    // The drop is one way: nothing leads back up.
    assert_eq!(g.find_path(lower, from, &safe()), Err(PathError::Unreachable { expanded: 0 }));
}

/// A floor in the world, a door into an interior, a drop inside it onto a lower floor.
fn door_then_drop() -> (NavGraph, Place, Place) {
    let inside = Space::Interior(0x77);
    let mut a = grid(1, [0.0, 0.0], 4, 4, 100.0, &[], flat);
    let mut b = grid(2, [5000.0, 5000.0], 3, 3, 100.0, &[], flat);
    let c = grid(3, [5300.0, 5000.0], 3, 3, 100.0, &[], |_, _| -200.0);
    drop_onto(&mut b, &c, 5300.0);
    a.door_links.push(DoorLink { door: 0xD1, triangle: 0 });
    a.triangles[0].flags |= tri_flags::DOOR;
    b.door_links.push(DoorLink { door: 0xD2, triangle: 0 });
    let meshes = [(a, W), (b, inside), (c, inside)];
    let input: Vec<_> = meshes.iter().map(|(m, s)| (m, Some(0), Some(*s))).collect();
    let mut g = NavGraph::assemble(&input);
    g.join_doors(&input, |door| match door {
        0xD1 => Some((0xD2, [5050.0, 5030.0, 0.0], 0.0, inside)),
        0xD2 => Some((0xD1, [40.0, 30.0, 0.0], 0.0, W)),
        _ => None,
    });
    (g, Place { space: W, pos: [350.0, 350.0, 0.0] }, Place { space: inside, pos: [5500.0, 5200.0, -200.0] })
}

#[test]
fn a_way_through_a_door_and_down_a_drop_is_still_searched() {
    let (mut g, from, to) = door_then_drop();
    assert!(matches!(g.find_path(from, to, &PathParams::default()), Err(PathError::Unreachable { .. })));
    let p = g.find_path(from, to, &safe()).unwrap();
    assert_eq!(p.legs.len(), 2);
    assert_eq!(p.legs[0].door.map(|d| d.door), Some(0xD1));
    assert_eq!(p.legs[1].hops.len(), 1);
    // A locked door still counts for the check (it cannot know the actor's keys): the
    // search itself says no. Since #5547 that search is the door route with the drops
    // joining areas, which refuses the locked door before any triangle is searched, so
    // the check is asked directly.
    g.door_locks.insert(0xD1, DoorLock { level: 50, key: None });
    let (start, goal) = (g.nearest(from.space, from.pos, 256.0).unwrap().0, g.nearest(to.space, to.pos, 256.0).unwrap().0);
    assert!(!g.no_drop_or_door_reaches(start, goal), "the check leaves a locked door's way to the search");
    assert!(matches!(g.find_path(from, to, &safe()), Err(PathError::Unreachable { .. })));
    assert!(g.find_path(from, to, &PathParams { open_locked: true, ..safe() }).is_ok());
}

/// The links follow the area labels: a navmesh switched off and on again closes and
/// opens the way they give.
#[test]
fn the_check_follows_navmeshes_switched_off_and_on() {
    let mut a = grid(1, [0.0, 0.0], 3, 3, 100.0, &[], flat);
    let mut b = grid(2, [300.0, 0.0], 3, 3, 100.0, &[], |_, _| -300.0);
    let mut bridge = grid(3, [600.0, 0.0], 1, 3, 100.0, &[], |_, _| -300.0);
    let mut c = grid(4, [700.0, 0.0], 3, 3, 100.0, &[], |_, _| -300.0);
    drop_onto(&mut a, &b, 300.0);
    super::seam(&mut b, &mut bridge, link_kind::PORTAL);
    super::seam(&mut bridge, &mut c, link_kind::PORTAL);
    let mut g = graph(&[(a, W), (b, W), (bridge, W), (c, W)]);
    let from = Place { space: W, pos: [50.0, 50.0, 0.0] };
    let to = Place { space: W, pos: [950.0, 150.0, -300.0] };
    assert!(g.find_path(from, to, &safe()).is_ok());
    assert!(g.set_enabled(3, false));
    assert_eq!(g.find_path(from, to, &safe()), Err(PathError::Unreachable { expanded: 0 }));
    assert!(g.set_enabled(3, true));
    assert_eq!(g.find_path(from, to, &safe()).unwrap().legs[0].hops.len(), 1);
}
