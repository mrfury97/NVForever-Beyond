//! The ledges a search looks at (#8592, `crate::reach::Drops`) on synthetic navmeshes:
//! only those of the areas it comes to, with the same routes as when it looked at all.

use super::{edges_at, flat, graph, grid, link, W};
use crate::graph::{NavGraph, Space, NONE};
use crate::path::{PathParams, Place};
use crate::reach::Drops;
use crate::record::{link_kind, tri_flags, DoorLink, NavMeshRecord};
use std::collections::HashMap;

const CELLAR: Space = Space::Interior(0x77);

/// Safe drops up to 300 units, as an actor without ALLOW_FALLS asks (#2532).
fn safe() -> PathParams {
    PathParams { safe_drop_max: Some(300.0), ..PathParams::default() }
}

/// Every ledge link of the graph `p` allows, by area: what each search made for itself
/// before #8592, and how many ledge edges it asked about.
fn whole(g: &NavGraph, p: &PathParams) -> (HashMap<u32, Vec<u32>>, usize) {
    let (mut out, mut asked): (HashMap<u32, Vec<u32>>, usize) = (HashMap::new(), 0);
    let climbs = if p.ledges { g.ledge_up_edges.as_slice() } else { &[] };
    for &(t, e) in g.ledge_down_edges.iter().chain(climbs) {
        if g.area[t as usize] == NONE {
            continue;
        }
        asked += 1;
        let Some(n) = g.passable(t, e as usize, p) else { continue };
        let (a, b) = (g.area[t as usize], g.area[n as usize]);
        if b != NONE && a != b && !out.entry(a).or_default().contains(&b) {
            out.entry(a).or_default().push(b);
        }
    }
    (out, asked)
}

/// `area` and all it reaches over `links`, in the order the old search took them.
fn reached(links: &HashMap<u32, Vec<u32>>, area: u32) -> Vec<u32> {
    let mut out = vec![area];
    let mut at = 0;
    while at < out.len() {
        for &b in links.get(&out[at]).into_iter().flatten() {
            if !out.contains(&b) {
                out.push(b);
            }
        }
        at += 1;
    }
    out
}

/// The cheapest way by doors as the search had it before: every area, every ledge and
/// every door, nothing left out. Its cost (`None`: no way).
fn cheapest(g: &NavGraph, (start, s_at): (u32, [f32; 3]), (goal, g_at): (u32, [f32; 3]), p: &PathParams) -> Option<f32> {
    let (links, _) = whole(g, p);
    let dist = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    let a_g = g.area[goal as usize];
    let doors: Vec<(u32, usize)> = g.doors.iter().flat_map(|(&f, l)| (0..l.len()).map(move |i| (f, i))).collect();
    let leave = |area: u32, at: [f32; 3], c: f32, cost: &mut HashMap<(u32, usize), f32>| {
        let from = reached(&links, area);
        let mut better = false;
        for &(f, i) in &doors {
            if from.contains(&g.area[f as usize]) && g.door_open(&g.doors[&f][i], p) {
                let n = c + dist(at, g.centre(f)) + p.door_cost;
                if cost.get(&(f, i)).is_none_or(|o| n < *o) {
                    cost.insert((f, i), n);
                    better = true;
                }
            }
        }
        better
    };
    if reached(&links, g.area[start as usize]).contains(&a_g) {
        return Some(0.0);
    }
    let mut cost = HashMap::new();
    leave(g.area[start as usize], s_at, 0.0, &mut cost);
    // Until nothing gets cheaper.
    while doors.iter().fold(false, |any, k| {
        let Some(&c) = cost.get(k) else { return any };
        let d = g.doors[&k.0][k.1];
        leave(g.area[d.to as usize], d.arrival, c, &mut cost) || any
    }) {}
    cost.iter()
        .filter_map(|(k, c)| {
            let d = g.doors[&k.0][k.1];
            reached(&links, g.area[d.to as usize]).contains(&a_g).then(|| c + dist(d.arrival, g_at))
        })
        .min_by(f32::total_cmp)
}

/// Numbers from a seed (a linear congruential generator), so the made-up worlds are the
/// same in every run.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

/// Floors of 2 by 2 squares over three spaces, with ledges and doors between them drawn
/// from `seed`.
fn floors(seed: u64) -> NavGraph {
    const N: usize = 24;
    let mut dice = Dice(seed);
    let space = |i: usize| if i.is_multiple_of(3) { W } else { Space::Interior(0x70 + (i % 3) as u32) };
    let spot = |i: usize| [i as f32 * 1000.0, 0.0];
    let mut z = Vec::new();
    let mut meshes: Vec<NavMeshRecord> = (0..N)
        .map(|i| {
            let h = dice.below(5) as f32 * 60.0;
            z.push(h);
            grid(i as u32 + 1, spot(i), 2, 2, 100.0, &[], |_, _| h)
        })
        .collect();
    for i in 0..N {
        let edges = edges_at(&meshes[i], spot(i)[0] + 200.0);
        for &(t, e, ..) in &edges {
            let to = (i + 3 * (1 + dice.below(N / 3 - 1))) % N;
            if z[to] != z[i] && dice.below(3) > 0 {
                let kind = if z[to] < z[i] { link_kind::LEDGE_DOWN } else { link_kind::LEDGE_UP };
                link(&mut meshes[i], t, e, to as u32 + 1, 0, kind);
            }
        }
    }
    // Door `k` stands on one floor and comes out on another, one way.
    let mut out = HashMap::new();
    for k in 0..18u32 {
        let (from, to, t) = (dice.below(N), dice.below(N), dice.below(8));
        meshes[from].door_links.push(DoorLink { door: 0xD00 + k, triangle: t as _ });
        meshes[from].triangles[t].flags |= tri_flags::DOOR;
        out.insert(0xD00 + k, (0xE00 + k, [spot(to)[0] + 60.0 + dice.below(3) as f32 * 7.0, 30.0, z[to]], 0.0, space(to)));
    }
    let input: Vec<_> = meshes.iter().enumerate().map(|(i, m)| (m, Some(0), Some(space(i)))).collect();
    let mut g = NavGraph::assemble(&input);
    g.join_doors(&input, |d| out.get(&d).copied());
    g
}

/// Over many made-up worlds: each area leads by ledges where it did when every search
/// went through every ledge, in the same order, and the way by doors is the same whether
/// doors that lead away from the goal are left out or not, and as cheap as can be.
#[test]
fn the_ledges_of_the_areas_met_give_the_same_ways_as_every_ledge() {
    let (mut ways, mut with_doors, mut none) = (0, 0, 0);
    for seed in 0..60 {
        let g = floors(seed);
        let first = |mesh: usize| g.meshes[mesh].first_tri;
        for p in [safe(), PathParams { safe_drop_max: Some(100.0), ..safe() }, PathParams { ledges: true, ..PathParams::default() }] {
            let (links, _) = whole(&g, &p);
            let (mut every, mut pruned) = (Drops::new(&g, &p), Drops::new(&g, &p));
            (every.prune_after, pruned.prune_after) = (usize::MAX, 0);
            for a in 0..g.area_space.len() as u32 {
                assert_eq!(*every.reach(a), *reached(&links, a), "seed {seed}, area {a}");
                let mut into = pruned.leading_to(a);
                into.sort_unstable();
                into.dedup();
                let mut want: Vec<u32> = links.iter().filter(|(_, to)| to.contains(&a)).map(|(&f, _)| f).collect();
                want.sort_unstable();
                assert_eq!(into, want, "seed {seed}, area {a}");
            }
            for (from, to) in (0..24).flat_map(|i| (0..24).map(move |j| (i, j))) {
                let (s, t) = (first(from), first(to));
                let (s_at, t_at) = (g.centre(s), g.centre(t));
                let a = g.route_between_with(s, s_at, t, t_at, &p, &[], Some(&every));
                let b = g.route_between_with(s, s_at, t, t_at, &p, &[], Some(&pruned));
                assert_eq!(a, b, "seed {seed}, {from} to {to}");
                let best = cheapest(&g, (s, s_at), (t, t_at), &p);
                assert_eq!(a.is_some(), best.is_some(), "seed {seed}, {from} to {to}");
                match a {
                    None => none += 1,
                    Some(r) => {
                        ways += 1;
                        with_doors += usize::from(!r.is_empty());
                        // What the way costs, door by door.
                        let dist = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                        let (mut at, mut c) = (s_at, 0.0);
                        for &(f, i) in &r {
                            c += dist(at, g.centre(f)) + p.door_cost;
                            at = g.doors[&f][i].arrival;
                        }
                        if !r.is_empty() {
                            c += dist(at, t_at);
                        }
                        assert!((c - best.unwrap()).abs() < 1.0, "seed {seed}, {from} to {to}: {c} against {best:?}");
                    }
                }
            }
        }
    }
    // The worlds are such that all three come up.
    assert!(ways > 1_000 && with_doors > 1_000 && none > 1_000, "{ways} {with_doors} {none}");
}

/// A cellar of two floors, one dropping onto the other, below a world of `steps` floors
/// each dropping onto the next: the REPCONN basement and the Mojave (#8592).
fn cellar_below_a_world(steps: usize) -> (NavGraph, Place, Place) {
    let mut meshes = Vec::new();
    for i in 0..steps {
        let mut m = grid(i as u32 + 10, [i as f32 * 1000.0, 0.0], 1, 40, 100.0, &[], flat);
        if i + 1 < steps {
            for (t, e, ..) in edges_at(&m, i as f32 * 1000.0 + 100.0) {
                link(&mut m, t, e, i as u32 + 11, 0, link_kind::LEDGE_DOWN);
            }
        }
        meshes.push((m, W));
    }
    let mut high = grid(1, [0.0, 0.0], 12, 12, 100.0, &[], |_, _| 100.0);
    let low = grid(2, [1200.0, 0.0], 12, 12, 100.0, &[], flat);
    let landing = edges_at(&low, 1200.0)[0].0;
    for (t, e, ..) in edges_at(&high, 1200.0) {
        link(&mut high, t, e, 2, landing, link_kind::LEDGE_DOWN);
    }
    meshes.extend([(high, CELLAR), (low, CELLAR)]);
    (graph(&meshes), Place { space: CELLAR, pos: [50.0, 550.0, 100.0] }, Place { space: CELLAR, pos: [2050.0, 650.0, 0.0] })
}

#[test]
fn a_search_asks_only_about_the_ledges_of_the_areas_it_meets() {
    let (g, from, to) = cellar_below_a_world(200);
    let p = safe();
    assert_eq!(g.find_path(from, to, &p).unwrap().legs[0].hops.len(), 1);
    let (_, before) = whole(&g, &p);
    let drops = Drops::new(&g, &p);
    let area = |at: Place| g.area[g.locate(at.space, at.pos, 64.0).unwrap() as usize];
    assert!(drops.reach(area(from)).contains(&area(to)));
    // The cellar's ledge has 12 edges, the world's 7,960 more.
    assert_eq!((before, drops.asked.get()), (7_972, 12));
}

/// What nine actors alarmed in one frame cost (#8592), by hand: `cargo test --release -p
/// fnv-nav --lib -- --ignored --nocapture alarm_timings`.
#[test]
#[ignore = "prints timings"]
fn alarm_timings() {
    for steps in [500, 2_500] {
        let (g, from, to) = cellar_below_a_world(steps);
        let p = safe();
        let path = g.find_path(from, to, &p).unwrap();
        let ms = |f: &dyn Fn()| {
            let t = std::time::Instant::now();
            (0..9).for_each(|_| f());
            t.elapsed().as_secs_f64() * 1e3
        };
        let (_, ledges) = whole(&g, &p);
        println!(
            "{ledges} ledge edges: nine searches ({} triangles each) {:.2} ms; the look at every ledge each of them made before {:.2} ms more",
            path.expanded,
            ms(&|| drop(g.find_path(from, to, &p))),
            ms(&|| drop(whole(&g, &p))),
        );
    }
}
