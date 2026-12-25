//! Straightening keeps to what the search paid for (#9838) on synthetic navmeshes.

use super::{flat, graph, grid, W};
use crate::graph::NavGraph;
use crate::path::{Path, PathParams, Place};
use crate::record::{link_kind, tri_flags};

fn at(x: f32, y: f32) -> Place {
    Place { space: W, pos: [x, y, 0.0] }
}

/// `n` by `n` squares of 100, water wherever `wet` says so of a triangle's middle.
fn land(n: usize, wet: impl Fn(f32, f32) -> bool) -> NavGraph {
    let mut m = grid(1, [0.0, 0.0], n, n, 100.0, &[], flat);
    for t in &mut m.triangles {
        let c = |k: usize| t.v.iter().map(|&v| m.vertices[v as usize][k]).sum::<f32>() / 3.0;
        if wet(c(0), c(1)) {
            t.flags |= tri_flags::WATER;
        }
    }
    graph(&[(m, W)])
}

/// Units of the way that lie over water, by samples a unit apart.
fn swum(g: &NavGraph, p: &Path) -> f32 {
    // A way along the shore is on the land side of it.
    let wet = |q: [f32; 3]| [(1.0, 0.3), (-1.0, 0.3), (0.3, 1.0), (0.3, -1.0)].iter().all(|(dx, dy)| g.locate(W, [q[0] + dx, q[1] + dy, 0.0], 100.0).is_some_and(|t| g.tris[t as usize].has(tri_flags::WATER)));
    p.legs.iter().flat_map(|l| l.points.windows(2)).map(|w| {
        let len = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        let n = len.ceil().max(1.0) as usize;
        let hit = (0..n).filter(|&k| { let s = (k as f32 + 0.5) / n as f32; wet([w[0][0] + (w[1][0] - w[0][0]) * s, w[0][1] + (w[1][1] - w[0][1]) * s, 0.0]) }).count();
        hit as f32 * len / n as f32
    }).sum()
}

fn dry() -> PathParams {
    PathParams { water_cost: 50.0, ..PathParams::default() }
}

/// A pond on the straight line: gone round, and the way stays round it. For an actor to
/// whom water costs nothing more the line is straight, as before.
#[test]
fn a_way_round_water_is_not_cut_through_it() {
    let g = land(20, |x, y| (600.0..1400.0).contains(&x) && y < 1200.0);
    let (from, to) = (at(150.0, 550.0), at(1850.0, 550.0));
    let round = g.find_path(from, to, &dry()).unwrap();
    assert_eq!(swum(&g, &round), 0.0, "{:?}", round.legs[0].points);
    assert!(round.length > 2000.0 && round.length < 2700.0, "{}", round.length);
    // Straightened on land all the same: the pond's corners and little else.
    assert!(round.legs[0].points.len() <= 8, "{:?}", round.legs[0].points);
    let swimmer = g.find_path(from, to, &PathParams { water_cost: 1.0, ..PathParams::default() }).unwrap();
    assert_eq!(swimmer.legs[0].points.len(), 2);
}

/// A river from side to side: the way must cross it, does so at its narrow place, and is
/// not straightened across the wide part.
#[test]
fn a_way_that_must_cross_water_crosses_where_it_is_narrow() {
    let g = land(20, |x, y| (900.0..if (1200.0..1500.0).contains(&y) { 1000.0 } else { 1500.0 }).contains(&x));
    let (from, to) = (at(150.0, 350.0), at(1850.0, 350.0));
    let p = g.find_path(from, to, &dry()).unwrap();
    let wet = swum(&g, &p);
    assert!((90.0..150.0).contains(&wet), "{wet}: {:?}", p.legs[0].points);
    // A river as wide everywhere is crossed straight.
    let even = land(20, |x, _| (900.0..1200.0).contains(&x));
    let p = even.find_path(from, to, &dry()).unwrap();
    assert!((p.length - 1700.0).abs() < 1.0, "{}: {:?}", p.length, p.legs[0].points);
}

/// Preferred ground is cheap, not dear: lines are straightened off it as before.
#[test]
fn preferred_ground_does_not_hold_a_line() {
    let mut g = land(10, |_, _| false);
    for t in 0..g.tris.len() {
        if g.centre(t as u32)[1] < 200.0 {
            g.tris[t].flags |= tri_flags::PREFERRED;
        }
    }
    let p = g.find_path(at(150.0, 150.0), at(850.0, 350.0), &dry()).unwrap();
    assert_eq!(p.legs[0].points.len(), 2, "{:?}", p.legs[0].points);
}

/// Over made-up ground of every kind, a way never costs more than the corridor it came
/// from, walked by the middles of its portals as the search counted it.
#[test]
fn no_way_costs_more_than_its_corridor() {
    let mut seed = 9838u32;
    let mut roll = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    let (mut straightened, mut waded) = (0, 0);
    for round in 0..60 {
        let ponds: Vec<(f32, f32, f32)> = (0..12).map(|_| (roll(3_000) as f32, roll(3_000) as f32, 100.0 + roll(400) as f32)).collect();
        let g = land(30, |x, y| ponds.iter().any(|&(px, py, r)| (x - px).hypot(y - py) < r));
        let mut p = PathParams { water_cost: [3.0, 50.0][round % 2], ..PathParams::default() };
        if round % 3 == 0 {
            (p.avoid, p.avoid_cost) = (vec![([1_500.0, 1_500.0, 0.0], 400.0)], 8.0);
        }
        // On triangle `t`; the search's own rule.
        let factor = |t: u32| {
            let c = g.centre(t);
            let water = if g.tris[t as usize].has(tri_flags::WATER) { p.water_cost } else { 1.0 };
            water * if p.avoid.iter().any(|(a, r)| (c[0] - a[0]).hypot(c[1] - a[1]) <= *r) { p.avoid_cost } else { 1.0 }
        };
        let d = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
        for _ in 0..8 {
            let mut end = || at(roll(2_900) as f32 + 50.3, roll(2_900) as f32 + 50.7);
            let (from, to) = (end(), end());
            let way = g.find_path(from, to, &p).unwrap();
            let leg = &way.legs[0];
            let mut here = from.pos;
            let mut corridor = 0.0;
            for w in leg.corridor.windows(2) {
                let e = (0..3).find(|&e| g.tris[w[0] as usize].next[e] == w[1]).unwrap();
                let (l, r) = g.portal(w[0], e);
                let mid = [(l[0] + r[0]) / 2.0, (l[1] + r[1]) / 2.0, 0.0];
                corridor += d(here, mid) * factor(w[0]);
                here = mid;
            }
            corridor += d(here, to.pos) * factor(*leg.corridor.last().unwrap());
            // By samples; along an edge the cheaper side's.
            let cost: f32 = leg.points.windows(2).map(|w| {
                let n = (d(w[0], w[1]) * 2.0).ceil().max(1.0) as usize;
                (0..n).map(|k| {
                    let s = (k as f32 + 0.5) / n as f32;
                    let q = [w[0][0] + (w[1][0] - w[0][0]) * s, w[0][1] + (w[1][1] - w[0][1]) * s];
                    [(0.5, 0.1), (-0.5, 0.1), (0.1, 0.5), (0.1, -0.5)].iter().filter_map(|(dx, dy)| g.locate(W, [q[0] + dx, q[1] + dy, 0.0], 100.0)).map(factor).fold(f32::INFINITY, f32::min)
                }).sum::<f32>() * d(w[0], w[1]) / n as f32
            }).sum();
            assert!(cost <= corridor * 1.005 + 30.0, "{cost} against {corridor}, round {round}: {from:?} {to:?} {:?}", leg.points);
            straightened += usize::from(leg.points.len() < leg.corridor.len() / 2);
            waded += usize::from(swum(&g, &way) > 0.0);
        }
    }
    assert!(straightened > 300 && waded > 50, "{straightened} {waded}");
}

/// What straightening costs, by hand: `cargo test --release -p fnv-nav --lib -- --ignored
/// --nocapture straightening_timings`. A world of 160,000 triangles in five strips.
#[test]
#[ignore = "prints timings"]
fn straightening_timings() {
    let wall = |i: usize, j: usize| (i * 7 + j * 13).is_multiple_of(11);
    let holes: Vec<_> = (0..40).flat_map(|i| (0..400).map(move |j| (i, j))).filter(|&(i, j)| wall(i, j)).collect();
    for (name, wet) in [("no water", 0u32), ("ponds", 1), ("a river", 2), ("all water", 3)] {
        let mut meshes: Vec<_> = (0..5).map(|i| grid(i + 1, [i as f32 * 4_000.0, 0.0], 40, 400, 100.0, &holes, flat)).collect();
        for i in 0..4 {
            let (l, r) = meshes.split_at_mut(i + 1);
            super::seam(&mut l[i], &mut r[0], link_kind::PORTAL);
        }
        for m in &mut meshes {
            for t in &mut m.triangles {
                let c = |k: usize| t.v.iter().map(|&v| m.vertices[v as usize][k]).sum::<f32>() / 3.0;
                let (x, y) = (c(0), c(1));
                let w = match wet {
                    1 => (x % 2_500.0 - 1_250.0).hypot(y % 2_500.0 - 1_250.0) < 700.0,
                    2 => (10_000.0..10_600.0).contains(&x),
                    3 => true,
                    _ => false,
                };
                if w {
                    t.flags |= tri_flags::WATER;
                }
            }
        }
        let g = graph(&meshes.into_iter().map(|m| (m, W)).collect::<Vec<_>>());
        for (cost, p) in [(3.0, PathParams::default()), (50.0, dry())] {
            let ends: Vec<_> = (0..40).map(|k| (at(160.0 + (k % 7) as f32 * 300.0, 1_060.0 + k as f32 * 900.0), at(19_060.0 - (k % 5) as f32 * 300.0, 1_160.0 + ((k * 17) % 40) as f32 * 900.0))).collect();
            let run = || { let t = std::time::Instant::now(); let n: usize = ends.iter().filter_map(|&(a, b)| g.find_path(a, b, &p).ok()).map(|p| p.legs[0].points.len()).sum(); (t.elapsed().as_secs_f64() * 1e3 / 40.0, n) };
            let best = (0..5).map(|_| run()).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            println!("{name}, water at {cost}: {:.3} ms a path, {} corners in all", best.0, best.1);
        }
    }
}
