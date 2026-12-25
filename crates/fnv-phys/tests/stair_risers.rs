//! A stair's taller riser (issue #5797, physics.md §6.9.6) on hand-built collision (no
//! game data): the neoclassical free stairs (`neormpitfreestairs01.nif`, Tenpenny Tower,
//! the Museum of Technology, Hoover Dam, The Pitt) rise 24 per tread for twelve treads
//! and then 32 onto the landing [observed: the collision's up-facing triangles, issue
//! #5797]. Their tread depth is not in the issue, so several depths are walked.

use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::*;
use fnv_world::land::SIDE;

const ID: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

fn object(shape: Shape) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: 1,
        mass: 10.0,
        friction: 0.5,
        restitution: 0.0,
        shape: shape.into(),
        shell: 0.0,
        material: None,
        wind: false,
    }
}

fn at(form_id: u32, position: [f32; 3]) -> RefPose {
    RefPose { form_id, position, rotation: ID, scale: 1.0 }
}

/// Flat terrain at z = 0 over the four cells around the origin, physics at `hz`.
fn ground(hz: f32) -> PhysWorld {
    let mut w = PhysWorld::new(PhysParams { dt: 1.0 / hz, ..Default::default() });
    for x in -1..=0 {
        for y in -1..=0 {
            w.add_terrain((x, y), &vec![0.0; SIDE * SIDE]);
        }
    }
    w
}

/// A box block from `west` to x = 1200, its top at `top`, 400 wide.
fn block(w: &mut PhysWorld, id: u32, west: f32, top: f32) {
    w.add_ref(&at(id, [(west + 1200.0) / 2.0, 0.0, top / 2.0]), &[object(Shape::Box { half_extents: [(1200.0 - west) / 2.0, 200.0, top / 2.0] })]);
}

/// Risers from x = 100, one tread `depth` apart: `rises` are the risers' heights in order.
/// Returns the top's height and where its riser stands.
fn stairs(w: &mut PhysWorld, rises: &[f32], depth: f32, mesh: bool) -> (f32, f32) {
    let mut z = 0.0;
    let mut x = 100.0;
    if mesh {
        // One triangle mesh, as the packed tri-strip collision is: a riser and a tread per
        // step, each two triangles, then the landing out to x = 1200.
        let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
        let mut quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
            let i = vertices.len() as u32;
            vertices.extend([a, b, c, d]);
            triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
        };
        for (i, &rise) in rises.iter().enumerate() {
            // The riser faces -x; the tread faces up.
            quad([x, 200.0, z], [x, -200.0, z], [x, -200.0, z + rise], [x, 200.0, z + rise]);
            z += rise;
            let end = if i + 1 == rises.len() { 1200.0 } else { x + depth };
            quad([x, -200.0, z], [end, -200.0, z], [end, 200.0, z], [x, 200.0, z]);
            x = end;
        }
        let n = triangles.len();
        w.add_ref(&at(10, [0.0, 0.0, 0.0]), &[object(Shape::TriMesh { vertices, triangles, materials: vec![0; n] })]);
        let top_x = 100.0 + depth * (rises.len() - 1) as f32;
        return (z, top_x);
    }
    let mut top_x = x;
    for (i, &rise) in rises.iter().enumerate() {
        z += rise;
        block(w, 10 + i as u32, x, z);
        top_x = x;
        x += depth;
    }
    (z, top_x)
}

/// The neoclassical free stairs' risers: twelve of 24, then 32 onto the landing.
fn neoclassical() -> Vec<f32> {
    let mut r = vec![24.0; 12];
    r.push(32.0);
    r
}

fn walk(w: &mut PhysWorld, c: &mut Character, velocity: [f32; 2], steps: usize) -> Vec<CharacterStep> {
    (0..steps)
        .map(|_| {
            let s = w.move_character(c, CharacterInput { velocity, ..Default::default() });
            w.step();
            s
        })
        .collect()
}

fn settle(w: &mut PhysWorld, c: &mut Character) {
    walk(w, c, [0.0, 0.0], 30);
}

/// The player's and a person's parameters (`npc_params`: the actors' slope limit).
fn walkers() -> Vec<(&'static str, CharacterParams)> {
    let player = CharacterParams::default();
    let npc = CharacterParams { max_slope_deg: fnv_phys::character::ACTOR_MAX_SLOPE_DEG, ..player };
    vec![("player", player), ("npc", npc)]
}

/// Walks `p` east from x = `start` for `secs` and returns the steps.
fn run(w: &mut PhysWorld, p: CharacterParams, start: f32, speed: f32, hz: f32, secs: f32) -> (Character, Vec<CharacterStep>) {
    let mut c = w.add_character(1, p, [start, 0.0, 1.0]);
    settle(w, &mut c);
    let steps = walk(w, &mut c, [speed, 0.0], (secs * hz) as usize);
    (c, steps)
}

#[test]
fn the_neoclassical_stairs_are_climbed_onto_the_landing_without_a_jump() {
    let rises = neoclassical();
    for (who, p) in walkers() {
        for mesh in [false, true] {
            for depth in [16.0f32, 20.0, 24.0, 32.0] {
                for (speed, hz) in [(115.5f32, 60.0f32), (150.0, 60.0), (344.0, 60.0), (115.5, 30.0), (344.0, 144.0)] {
                    for start in [0.0f32, 4.0, 9.0] {
                        let mut w = ground(hz);
                        let (top, top_x) = stairs(&mut w, &rises, depth, mesh);
                        let secs = (top_x + 200.0) / speed + 1.0;
                        let (c, steps) = run(&mut w, p, start, speed, hz, secs);
                        let case = format!("{who}, mesh {mesh}, tread {depth}, speed {speed} at {hz} Hz, start {start}");
                        assert!(c.feet[0] > top_x + 60.0 && (c.feet[2] - top).abs() < 2.0, "{case}: on the landing ({top} from x {top_x}), {:?}", c.feet);
                        assert!(steps.iter().all(|s| s.landed_speed.is_none_or(|v| v < 100.0)), "{case}: no fall onto the steps");
                    }
                }
            }
        }
    }
}

#[test]
fn without_the_stair_riser_the_top_step_needs_a_jump() {
    // The issue's report, kept as the rule's switch: with `stair_step_height` no higher
    // than `step_height` the walk stops on the twelfth tread, facing the 32-unit riser.
    let p = CharacterParams { stair_step_height: 24.0, ..CharacterParams::default() };
    let mut w = ground(60.0);
    let (top, top_x) = stairs(&mut w, &neoclassical(), 24.0, false);
    let (c, _) = run(&mut w, p, 0.0, 150.0, 60.0, 6.0);
    assert!(c.feet[0] < top_x && (c.feet[2] - (top - 32.0)).abs() < 2.0, "stopped on the twelfth tread: {:?}", c.feet);
}

/// The same parameters with the stair rule switched off (`stair_step_height` at
/// `step_height`): the controller as it was before issue #5797.
fn without_stair_rule(p: CharacterParams) -> CharacterParams {
    CharacterParams { stair_step_height: p.step_height, ..p }
}

/// Where a walk east from x = 0 ends in a world `build` makes, after `secs`.
fn walk_end(build: &dyn Fn(&mut PhysWorld), p: CharacterParams, speed: f32, secs: f32) -> [f32; 3] {
    let mut w = ground(60.0);
    build(&mut w);
    run(&mut w, p, 0.0, speed, 60.0, secs).0.feet
}

const SPEEDS: [f32; 7] = [30.0, 77.0, 115.5, 150.0, 200.0, 250.0, 344.0];

#[test]
fn a_ledge_met_from_level_ground_is_walked_as_before() {
    // No stair climb behind it: a ledge of 26 to 36 with a deep top (a counter, a loading
    // dock) ends the walk where it did without the stair rule, at every speed. (Whether
    // the walk gets onto it then depends on the speed: the cone's perch on the edge
    // climbs 28 at a walk and more at a run, physics.md §6.9.6; that is not this rule's.)
    // At a walk the 32-unit riser of the neoclassical stairs stays a wall from the ground.
    for (who, p) in walkers() {
        for height in [26.0f32, 28.0, 30.0, 32.0, 34.0, 36.0] {
            for speed in SPEEDS {
                let build = |w: &mut PhysWorld| block(w, 1, 100.0, height);
                let (with, before) = (walk_end(&build, p, speed, 3.0), walk_end(&build, without_stair_rule(p), speed, 3.0));
                assert_eq!(with, before, "{who}, ledge {height}, speed {speed}");
            }
        }
        let c = walk_end(&|w: &mut PhysWorld| block(w, 1, 100.0, 32.0), p, 115.5, 3.0);
        assert!(c[0] < 100.0 && c[2] < 8.0, "{who}: stopped at the 32 ledge at a walk: {c:?}");
    }
}

#[test]
fn a_tall_riser_far_past_the_last_step_is_walked_as_before() {
    // Two 24-unit steps, a landing 300 deep, then a ledge: the climb is over (`STAIR_RUN`)
    // by the time the character reaches it, so the stair rule plays no part.
    for (who, p) in walkers() {
        for height in [28.0f32, 30.0, 32.0, 34.0] {
            for speed in SPEEDS {
                let build = |w: &mut PhysWorld| {
                    block(w, 1, 100.0, 24.0);
                    block(w, 2, 124.0, 48.0);
                    block(w, 3, 424.0, 48.0 + height);
                };
                let secs = 900.0 / speed;
                let (with, before) = (walk_end(&build, p, speed, secs), walk_end(&build, without_stair_rule(p), speed, secs));
                assert_eq!(with, before, "{who}, ledge {height} on the landing, speed {speed}");
            }
        }
        let c = walk_end(
            &|w: &mut PhysWorld| {
                block(w, 1, 100.0, 24.0);
                block(w, 2, 124.0, 48.0);
                block(w, 3, 424.0, 80.0);
            },
            p,
            115.5,
            8.0,
        );
        assert!(c[0] < 424.0 && (c[2] - 48.0).abs() < 2.0, "{who}: stopped at the ledge on the landing at a walk: {c:?}");
    }
}

#[test]
fn a_riser_above_the_stair_limit_or_a_thin_wall_on_a_stair_stays_a_wall() {
    for (who, p) in walkers() {
        // A riser of 40 at the top of the stairs: over `stair_step_height`.
        let mut w = ground(60.0);
        let (top, top_x) = stairs(&mut w, &[24.0, 24.0, 24.0, 40.0], 24.0, false);
        let (c, _) = run(&mut w, p, 0.0, 150.0, 60.0, 5.0);
        assert!(c.feet[0] < top_x && (c.feet[2] - (top - 40.0)).abs() < 2.0, "{who}: stopped below the 40 riser: {:?}", c.feet);

        // A zero-thickness wall 28 or 32 high standing on a tread just after a step (a
        // railing's panel, a kerb with no top): no walkable top, so no tall step.
        for height in [28.0f32, 32.0] {
            for speed in [30.0f32, 115.5, 344.0] {
                let mut w = ground(60.0);
                block(&mut w, 1, 100.0, 24.0);
                block(&mut w, 2, 124.0, 48.0);
                let vertices = vec![[160.0, -200.0, 48.0], [160.0, 200.0, 48.0], [160.0, 200.0, 48.0 + height], [160.0, -200.0, 48.0 + height]];
                w.add_ref(&at(3, [0.0, 0.0, 0.0]), &[object(Shape::TriMesh { vertices, triangles: vec![[0, 1, 2], [0, 2, 3]], materials: vec![0; 2] })]);
                let (c, steps) = run(&mut w, p, 0.0, speed, 60.0, 400.0 / speed + 1.0);
                let peak = steps.iter().map(|s| s.feet[2]).fold(f32::MIN, f32::max);
                assert!(c.feet[0] < 160.0 && peak < 48.0 + 8.0, "{who}, thin wall {height}, speed {speed}: {:?}, peak {peak}", c.feet);
            }
        }

        // A wall 32 high and 10 thick on a tread: its top is too narrow to stand on.
        let mut w = ground(60.0);
        block(&mut w, 1, 100.0, 24.0);
        block(&mut w, 2, 124.0, 48.0);
        w.add_ref(&at(3, [165.0, 0.0, 48.0 + 16.0]), &[object(Shape::Box { half_extents: [5.0, 200.0, 16.0] })]);
        let (c, _) = run(&mut w, p, 0.0, 115.5, 60.0, 4.0);
        assert!(c.feet[0] < 160.0 && (c.feet[2] - 48.0).abs() < 2.0, "{who}: stopped at the narrow wall: {:?}", c.feet);
    }
}

#[test]
fn the_neoclassical_stairs_are_walked_down_from_the_landing() {
    for (who, p) in walkers() {
        for speed in [115.5f32, 344.0] {
            let mut w = ground(60.0);
            let (top, _) = stairs(&mut w, &neoclassical(), 20.0, true);
            let mut c = w.add_character(1, p, [500.0, 0.0, top + 1.0]);
            settle(&mut w, &mut c);
            walk(&mut w, &mut c, [-speed, 0.0], (700.0 / speed * 60.0) as usize);
            assert!(c.feet[0] < 60.0 && c.feet[2] < 4.0, "{who}, speed {speed}: down on the ground, {:?}", c.feet);
        }
    }
}
