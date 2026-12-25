//! Searches that ran into their triangle budget (#9493) on synthetic navmeshes.

use super::{edges_at, flat, graph, grid, link, seam, W};
use crate::graph::{NavGraph, Space};
use crate::path::{PathError, PathParams, Place};
use crate::record::{link_kind, tri_flags, DoorLink, NavMeshRecord};

const VAULT: Space = Space::Interior(0x77);
const SHIP: Space = Space::Interior(0x78);

/// A vault and a ship's hold, each behind a load door of a world of `n` by `n` squares:
/// the vault's door comes out in its middle, the ship's is at its east edge.
fn vault_world_ship(n: usize) -> (NavGraph, Place, Place) {
    let mut world = grid(1, [0.0, 0.0], n, n, 100.0, &[], flat);
    let mut vault = grid(2, [0.0, 0.0], 3, 3, 100.0, &[], flat);
    let mut ship = grid(3, [0.0, 0.0], 3, 3, 100.0, &[], flat);
    let (mid, east) = ((n / 2, n / 2), (n - 1, n / 2));
    // A place on the south-east triangle of its square.
    let at = |(i, j): (usize, usize)| [i as f32 * 100.0 + 60.0, j as f32 * 100.0 + 30.0, 0.0];
    let door = |m: &mut NavMeshRecord, door: u32, t: usize| {
        m.door_links.push(DoorLink { door, triangle: t as _ });
        m.triangles[t].flags |= tri_flags::DOOR;
    };
    // The south-east triangle of a square, by its middle.
    let find = |m: &NavMeshRecord, (i, j): (usize, usize)| {
        let want = [i as f32 * 100.0 + 200.0 / 3.0, j as f32 * 100.0 + 100.0 / 3.0];
        let middle = |t: usize| (0..2).map(|k| m.triangles[t].v.iter().map(|&v| m.vertices[v as usize][k]).sum::<f32>() / 3.0).collect::<Vec<_>>();
        (0..m.triangles.len()).find(|&t| middle(t).iter().zip(want).all(|(c, q)| (c - q).abs() < 1.0)).expect("a triangle there")
    };
    let (tm, te) = (find(&world, mid), find(&world, east));
    door(&mut world, 0xD2, tm);
    door(&mut world, 0xD3, te);
    door(&mut vault, 0xD1, 0);
    door(&mut ship, 0xD4, 0);
    let meshes = [(world, W), (vault, VAULT), (ship, SHIP)];
    let input: Vec<_> = meshes.iter().map(|(m, s)| (m, Some(0), Some(*s))).collect();
    let mut g = NavGraph::assemble(&input);
    let inside = [50.0, 30.0, 0.0];
    g.join_doors(&input, |d| match d {
        0xD1 => Some((0xD2, at(mid), 0.0, W)),
        0xD2 => Some((0xD1, inside, 0.0, VAULT)),
        0xD3 => Some((0xD4, inside, 0.0, SHIP)),
        0xD4 => Some((0xD3, at(east), 0.0, W)),
        _ => None,
    });
    (g, Place { space: VAULT, pos: [250.0, 250.0, 0.0] }, Place { space: SHIP, pos: [250.0, 250.0, 0.0] })
}

/// An actor allowed over ledges (the package's Allow Falls) goes by the doors like any
/// other: one search over every space had no idea of the way in the vault and the world,
/// and took in all of both.
#[test]
fn an_actor_allowed_over_ledges_goes_by_the_doors_first() {
    let (g, from, to) = vault_world_ship(60);
    let walls = PathParams::default();
    let ledges = PathParams { ledges: true, ..PathParams::default() };
    let (a, b) = (g.find_path(from, to, &walls).unwrap(), g.find_path(from, to, &ledges).unwrap());
    assert_eq!(b.legs.iter().filter_map(|l| l.door).map(|d| d.door).collect::<Vec<_>>(), [0xD1, 0xD3]);
    assert_eq!(a, b);
    // The world has 7,200 triangles and its door is 30 squares off.
    assert!(b.expanded < 1_000, "{}", b.expanded);
    let few = PathParams { max_expanded: 1_000, ..ledges };
    assert!(g.find_path(from, to, &few).is_ok());
}

/// Climbs join areas for an actor allowed over ledges, within its reach.
#[test]
fn a_climb_joins_areas_for_an_actor_allowed_over_ledges() {
    let mut low = grid(1, [0.0, 0.0], 3, 3, 100.0, &[], flat);
    let high = grid(2, [300.0, 0.0], 3, 3, 100.0, &[], |_, _| 40.0);
    let (el, eh) = (edges_at(&low, 300.0), edges_at(&high, 300.0));
    for &(t, e, ..) in &el {
        link(&mut low, t, e, high.form_id, eh[0].0, link_kind::LEDGE_UP);
    }
    let g = graph(&[(low, W), (high, W)]);
    let (from, to) = (Place { space: W, pos: [50.0, 50.0, 0.0] }, Place { space: W, pos: [550.0, 150.0, 40.0] });
    let ledges = PathParams { ledges: true, ..PathParams::default() };
    let p = g.find_path(from, to, &ledges).unwrap();
    assert_eq!(p.legs[0].hops.iter().map(|h| h.up).collect::<Vec<_>>(), [true]);
    let low_jump = PathParams { ledge_rise_max: 10.0, ..ledges };
    assert_eq!(g.find_path(from, to, &low_jump), Err(PathError::Unreachable { expanded: 0 }));
}

/// Two lands with a river between, whose water costs as much as it does an actor that is
/// not to swim: the cheapest way is known only when all the near land is searched.
fn river(nx: usize, ny: usize) -> (NavGraph, Place, Place) {
    let mut meshes: Vec<NavMeshRecord> = Vec::new();
    for (i, w) in [(nx, false), (4, true), (nx, false)].into_iter().enumerate() {
        let x = meshes.iter().flat_map(|m| m.vertices.iter()).map(|v| v[0]).fold(0.0, f32::max);
        let mut m = grid(i as u32 + 1, [x, 0.0], w.0, ny, 100.0, &[], flat);
        if w.1 {
            m.triangles.iter_mut().for_each(|t| t.flags |= tri_flags::WATER);
        }
        meshes.push(m);
    }
    let [a, b, c] = &mut meshes[..] else { unreachable!() };
    seam(a, b, link_kind::PORTAL);
    seam(b, c, link_kind::PORTAL);
    let y = ny as f32 * 50.0 + 30.0;
    let from = Place { space: W, pos: [nx as f32 * 100.0 - 440.0, y, 0.0] };
    let to = Place { space: W, pos: [nx as f32 * 100.0 + 840.0, y, 0.0] };
    (graph(&meshes.into_iter().map(|m| (m, W)).collect::<Vec<_>>()), from, to)
}

#[test]
fn a_leg_out_of_budget_is_searched_once_more_straight_for_its_end() {
    let (g, from, to) = river(60, 60);
    let dear = PathParams { water_cost: 50.0, ..PathParams::default() };
    let whole = g.find_path(from, to, &dear).unwrap();
    // The first search takes in most of the land.
    assert!(whole.expanded > 5_000, "{}", whole.expanded);
    let some = PathParams { max_expanded: 3_000, ..dear.clone() };
    let p = g.find_path(from, to, &some).unwrap();
    // It says what both searches spent.
    assert!(p.expanded > 3_000 && p.expanded <= 6_001, "{}", p.expanded);
    assert!(p.length <= whole.length * 1.5, "{} against {}", p.length, whole.length);
    // A budget too small for both still ends, at twice the budget at most.
    let none = PathParams { max_expanded: 10, ..dear };
    assert_eq!(g.find_path(from, to, &none), Err(PathError::TooFar { expanded: 22 }));
}

/// What the second search costs (#9493), by hand: `cargo test --release -p fnv-nav --lib
/// -- --ignored --nocapture budget_timings`. A world of 416,000 triangles in strips (a
/// navmesh record holds at most 32,767), the river along its middle.
#[test]
#[ignore = "prints timings"]
fn budget_timings() {
    let mut meshes: Vec<NavMeshRecord> = (0..13).map(|i| grid(i + 1, [i as f32 * 4_000.0, 0.0], 40, 400, 100.0, &[], flat)).collect();
    for i in 0..12 {
        let (l, r) = meshes.split_at_mut(i + 1);
        seam(&mut l[i], &mut r[0], link_kind::PORTAL);
    }
    let wet: Vec<usize> = (0..meshes[6].triangles.len()).filter(|&t| meshes[6].triangles[t].v.iter().all(|&v| (25_600.0..=26_400.0).contains(&meshes[6].vertices[v as usize][0]))).collect();
    wet.iter().for_each(|&t| meshes[6].triangles[t].flags |= tri_flags::WATER);
    let g = graph(&meshes.into_iter().map(|m| (m, W)).collect::<Vec<_>>());
    let place = |x: f32, y: f32| Place { space: W, pos: [x, y, 0.0] };
    for (name, to) in [("near", place(3_050.0, 20_030.0)), ("over the river", place(50_050.0, 20_030.0))] {
        for max in [400_000, 200_000, 100_000] {
            let p = PathParams { water_cost: 50.0, max_expanded: max, ..PathParams::default() };
            let t = std::time::Instant::now();
            let r = g.find_path(place(1_050.0, 20_030.0), to, &p);
            println!("{name}, budget {max}: {:.1} ms, {:?}", t.elapsed().as_secs_f64() * 1e3, r.map(|p| (p.expanded, p.length)));
        }
    }
}
