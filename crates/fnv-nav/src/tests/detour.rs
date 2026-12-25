//! What a long way round goes round (#9535, `crate::detour`) on synthetic navmeshes.

use super::{flat, graph, grid, W};
use crate::detour::is_detour;
use crate::graph::NavGraph;
use crate::obstacles::Obstacle;
use crate::path::{PathParams, Place};
use crate::record::tri_flags;

const BLOCK: u32 = 0x5B0;

/// Two long strips side by side, joined at the near end (the direct way) and 11,000 units
/// off at the far end, with an obstacle that comes and goes on the near join.
fn two_joins() -> (NavGraph, Place, Place) {
    let wall: Vec<(usize, usize)> = (1..11).map(|j| (1, j)).collect();
    let mut g = graph(&[(grid(1, [0.0, 0.0], 3, 12, 1000.0, &wall, flat), W)]);
    let block = Obstacle { reference: BLOCK, space: W, position: [1500.0, 500.0, 0.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0, bounds: ([-300.0, -300.0, 0.0], [300.0, 300.0, 90.0]), initially_enabled: false };
    g.set_obstacles(vec![block], |o| o.initially_enabled);
    (g, Place { space: W, pos: [500.0, 500.0, 0.0] }, Place { space: W, pos: [2500.0, 500.0, 0.0] })
}

#[test]
fn the_obstacle_a_long_way_round_goes_round_is_named() {
    let (mut g, from, to) = two_joins();
    let p = PathParams::default();
    let short = g.find_path(from, to, &p).unwrap();
    assert!(!is_detour(&short, from, to), "{}", short.length);
    g.sync_obstacles([(BLOCK, true)]);
    let long = g.find_path(from, to, &p).unwrap();
    assert!(long.length > 15_000.0 && is_detour(&long, from, to), "{}", long.length);
    let d = g.direct_way(from, to, &p).unwrap();
    assert_eq!(d.obstacles, [BLOCK]);
    assert!((d.length - 2000.0).abs() < 50.0, "{}", d.length);
    assert_eq!((d.doors.len(), d.navmeshes.len(), d.large, d.water, d.steep, d.narrow, d.avoided), (0, 0, 0, 0, 0, 0, 0));
    // Asking changes nothing: the walk still goes round.
    assert_eq!(g.find_path(from, to, &p).unwrap(), long);
}

#[test]
fn ground_an_actor_keeps_off_is_named_too() {
    let (mut g, from, to) = two_joins();
    // The near join's two triangles.
    let join: Vec<usize> = (0..g.tris.len()).filter(|&t| { let c = g.centre(t as u32); (1000.0..2000.0).contains(&c[0]) && c[1] < 1000.0 }).collect();
    assert_eq!(join.len(), 2);
    for &t in &join {
        g.tris[t].flags |= tri_flags::NO_LARGE_CREATURES | tri_flags::WATER;
    }
    let big = PathParams { large: true, ..PathParams::default() };
    assert!(is_detour(&g.find_path(from, to, &big).unwrap(), from, to));
    let d = g.direct_way(from, to, &big).unwrap();
    assert_eq!((d.large, d.water, d.obstacles.len()), (2, 2, 0));
    // Not to swim: water costs it more than land, so the direct way's is named.
    let dry = PathParams { water_cost: 50.0, ..PathParams::default() };
    let d = g.direct_way(from, to, &dry).unwrap();
    assert_eq!((d.large, d.water), (0, 2));
}

#[test]
fn a_navmesh_with_no_direct_way_blames_nothing() {
    let wall: Vec<(usize, usize)> = (0..11).map(|j| (1, j)).collect();
    let g = graph(&[(grid(1, [0.0, 0.0], 3, 12, 1000.0, &wall, flat), W)]);
    let (from, to) = (Place { space: W, pos: [500.0, 500.0, 0.0] }, Place { space: W, pos: [2500.0, 500.0, 0.0] });
    let p = PathParams::default();
    let long = g.find_path(from, to, &p).unwrap();
    assert!(is_detour(&long, from, to));
    let d = g.direct_way(from, to, &p).unwrap();
    assert!((d.length - long.length).abs() < 1.0, "the long way is the only one");
    assert_eq!((d.obstacles.len(), d.doors.len(), d.large, d.water), (0, 0, 0, 0));
}
