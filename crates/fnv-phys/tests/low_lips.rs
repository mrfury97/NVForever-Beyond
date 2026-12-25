//! Low shapes with sloped sides (issue #9495, physics.md §6.9.7) on hand-built collision
//! (no game data): a raised tile's rim, a rubble heap, a stair's leaning riser. Their faces
//! are steeper than the slope limit (47° for the player) and flatter than the cone bottom's
//! own face (57.7°).

use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::*;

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

/// A level static floor with its top at z = 0, physics at `hz`.
fn floor(hz: f32) -> PhysWorld {
    let mut w = PhysWorld::new(PhysParams { dt: 1.0 / hz, ..Default::default() });
    w.add_ref(&at(1, [0.0, 0.0, -10.0]), &[object(Shape::Box { half_extents: [2000.0, 2000.0, 10.0] })]);
    w
}

/// One triangle mesh: the profile (x, z) drawn out along y, `half` each way.
fn extrude(w: &mut PhysWorld, id: u32, profile: &[[f32; 2]], half: f32) {
    let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
    for s in profile.windows(2) {
        let i = vertices.len() as u32;
        vertices.extend([[s[0][0], half, s[0][1]], [s[0][0], -half, s[0][1]], [s[1][0], -half, s[1][1]], [s[1][0], half, s[1][1]]]);
        triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
    }
    let n = triangles.len();
    w.add_ref(&at(id, [0.0; 3]), &[object(Shape::TriMesh { vertices, triangles, materials: vec![0; n] })]);
}

/// A bump from x = 100: up at `deg` to `height`, `top` wide, down at the same angle.
/// Returns where it ends.
fn bump(w: &mut PhysWorld, height: f32, deg: f32, top: f32) -> f32 {
    let side = height / deg.to_radians().tan();
    let end = 100.0 + 2.0 * side + top;
    extrude(w, 10, &[[100.0, 0.0], [100.0 + side, height], [100.0 + side + top, height], [end, 0.0]], 1500.0);
    end
}

/// Walks a new character from `start` at `velocity` for `secs`.
fn walk(w: &mut PhysWorld, p: CharacterParams, start: [f32; 2], velocity: [f32; 2], secs: f32, hz: f32) -> Character {
    let mut c = w.add_character(1, p, [start[0], start[1], 1.0]);
    for step in 0..30 + (secs * hz) as usize {
        let velocity = if step < 30 { [0.0, 0.0] } else { velocity };
        w.move_character(&mut c, CharacterInput { velocity, ..Default::default() });
        w.step();
    }
    c
}

fn heading(speed: f32, deg: f32) -> [f32; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    [speed * c, speed * s]
}

/// Speeds and physics rates: a walk at 144 steps a second, then a slow pace, a walk, a run
/// and a sprint at 60.
const GAITS: [(f32, f32); 5] = [(86.8, 144.0), (60.0, 60.0), (86.8, 60.0), (344.0, 60.0), (520.0, 60.0)];

#[test]
fn a_low_bump_with_steep_sides_is_walked_over() {
    let player = CharacterParams::default();
    let actor = CharacterParams { max_slope_deg: fnv_phys::character::ACTOR_MAX_SLOPE_DEG, ..player };
    for (who, p) in [("player", player), ("actor", actor)] {
        bumps_are_walked_over(who, p);
    }
}

fn bumps_are_walked_over(who: &str, p: CharacterParams) {
    for height in [4.0f32, 8.0, 12.0, 16.0, 20.0, 23.0] {
        for deg in [48.0f32, 50.0, 52.0, 55.0, 60.0, 75.0] {
            for top in [0.1f32, 3.0, 10.0, 30.0] {
                for (speed, hz) in GAITS {
                    for turn in [0.0f32, 30.0] {
                        let mut w = floor(hz);
                        let end = bump(&mut w, height, deg, top);
                        let v = heading(speed, turn);
                        let c = walk(&mut w, p, [0.0, 0.0], v, (end + 80.0) / v[0] + 0.5, hz);
                        assert!(c.feet[0] > end + 22.0, "{who}: height {height}, {deg}° sides, top {top}, speed {speed} at {hz} Hz, heading {turn}: stopped at {:?}, the bump ends at {end}", c.feet);
                    }
                }
            }
        }
    }
}

#[test]
fn stairs_with_leaning_risers_are_walked_up() {
    let p = CharacterParams::default();
    for rise in [8.0f32, 12.0, 16.0, 20.0, 24.0] {
        for deg in [48.0f32, 52.0, 56.0] {
            for tread in [10.0f32, 14.0, 20.0, 26.0] {
                for speed in [86.8f32, 344.0, 520.0] {
                    let (mut x, mut z) = (100.0, 0.0);
                    let mut profile = vec![[x, z]];
                    for i in 0..6 {
                        x += rise / deg.to_radians().tan();
                        z += rise;
                        profile.push([x, z]);
                        x += if i == 5 { 800.0 } else { tread };
                        profile.push([x, z]);
                    }
                    let landing = x - 800.0;
                    let mut w = floor(60.0);
                    extrude(&mut w, 10, &profile, 1500.0);
                    let c = walk(&mut w, p, [0.0, 0.0], [speed, 0.0], (landing + z + 120.0) / speed + 0.5, 60.0);
                    assert!(c.feet[0] > landing && c.feet[2] > z - 1.0, "rise {rise}, {deg}°, tread {tread}, speed {speed}: {:?}, the landing is {z} high from x {landing}", c.feet);
                }
            }
        }
    }
}

#[test]
fn a_low_bump_against_a_wall_is_walked_over_along_the_wall() {
    // The foot of a pillar: the bump runs into a wall along the way.
    let p = CharacterParams::default();
    for deg in [48.0f32, 52.0, 55.0] {
        for top in [3.0f32, 10.0, 40.0] {
            for turn in [0.0f32, 15.0, 30.0] {
                for speed in [86.8f32, 344.0] {
                    let mut w = floor(60.0);
                    let end = bump(&mut w, 10.0, deg, top);
                    w.add_ref(&at(11, [0.0, 60.0, 100.0]), &[object(Shape::Box { half_extents: [1500.0, 10.0, 100.0] })]);
                    let v = heading(speed, turn);
                    let c = walk(&mut w, p, [0.0, 20.0], v, 2.0 * (end + 80.0) / v[0] + 0.5, 60.0);
                    assert!(c.feet[0] > end + 22.0, "{deg}° sides, top {top}, heading {turn}, speed {speed}: stopped at {:?}, the bump ends at {end}", c.feet);
                }
            }
        }
    }
}

#[test]
fn an_inner_edge_of_a_level_floor_beside_a_wall_holds_nobody() {
    // Two level floors of one mesh, each quad two triangles, along a wall; the character
    // presses into the wall as it walks. Real corners still hold it
    // (`character_wedged_in_a_corner_stays_put`).
    let p = CharacterParams::default();
    for quad in [37.0f32, 64.0] {
        // Not the sprint: at 520 a step can still sink the feet into a floor without
        // thickness, another fault (physics.md §6.9.7, open).
        for (speed, hz) in GAITS.into_iter().filter(|g| g.0 < 500.0) {
            for turn in [15.0f32, 30.0, 45.0] {
                for start in [0.0f32, 3.0, 7.0] {
                    let mut w = floor(hz);
                    let profile: Vec<[f32; 2]> = (0..30).map(|i| [-60.0 + i as f32 * quad, 6.0]).collect();
                    extrude(&mut w, 10, &profile, 300.0);
                    w.add_ref(&at(11, [0.0, 60.0, 100.0]), &[object(Shape::Box { half_extents: [1500.0, 10.0, 100.0] })]);
                    let v = heading(speed, turn);
                    let mut c = w.add_character(1, p, [start, 20.0, 7.0]);
                    let secs = 300.0 / v[0];
                    for _ in 0..(secs * hz) as usize {
                        w.move_character(&mut c, CharacterInput { velocity: v, ..Default::default() });
                        w.step();
                    }
                    assert!(c.feet[0] > start + 270.0, "quads {quad}, speed {speed} at {hz} Hz, heading {turn}, from {start}: held at {:?}", c.feet);
                }
            }
        }
    }
}

#[test]
fn a_steep_face_higher_than_a_step_stays_too_steep() {
    let p = CharacterParams::default();
    for deg in [49.5f32, 52.0, 55.0] {
        for speed in [60.0f32, 86.8, 344.0] {
            for turn in [0.0f32, 30.0] {
                for (height, top) in [(26.0f32, 0.1f32), (26.0, 10.0), (30.0, 0.1), (30.0, 10.0), (40.0, 10.0), (200.0, 10.0)] {
                    // The step-ups of before #9495 already get onto a flat top of 26 or 30
                    // at a run or across the face; those are not this rule's.
                    if top > 1.0 && height <= 30.0 && (speed > 100.0 || turn > 0.0) {
                        continue;
                    }
                    let mut w = floor(60.0);
                    bump(&mut w, height, deg, top);
                    let v = heading(speed, turn);
                    let c = walk(&mut w, p, [0.0, 0.0], v, 500.0 / v[0], 60.0);
                    let crest = 100.0 + height / deg.to_radians().tan();
                    assert!(c.feet[0] < crest, "{deg}° face {height} high, top {top}, speed {speed}, heading {turn}: climbed, {:?}", c.feet);
                }
            }
        }
    }
}
