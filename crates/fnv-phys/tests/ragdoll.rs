//! Ragdolls on hand-built worlds (no game data): the joint conventions against
//! `fnv_collide::ragdoll`'s angles, a jointed figure dropped on flat ground, contacts.

use fnv_collide::ragdoll::{JointKind, Ragdoll, RagdollBody, RagdollJoint};
use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::ragdoll::calm::{all_calm, calm_for, net_motion, Past, CALM_TIME, CALM_WINDOW};
use fnv_phys::*;
use fnv_world::land::SIDE;
use std::sync::Arc;

const ID: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
const X: [f32; 3] = [1.0, 0.0, 0.0];
const Y: [f32; 3] = [0.0, 1.0, 0.0];
const Z: [f32; 3] = [0.0, 0.0, 1.0];

/// Flat ground at z = 0 around the origin.
fn ground() -> PhysWorld {
    let mut w = PhysWorld::new(PhysParams::default());
    for x in -1..=0 {
        for y in -1..=0 {
            w.add_terrain((x, y), &vec![0.0; SIDE * SIDE]);
        }
    }
    w
}

fn at(p: [f32; 3]) -> Iso {
    Iso { translation: p, rotation: ID }
}

/// A body whose bone stands at `rest` in the bind pose.
fn body(name: &str, shape: Shape, mass: f32, rest: [f32; 3]) -> RagdollBody {
    RagdollBody {
        object: CollisionObject {
            node: Some(name.into()),
            node_block: 0,
            node_transform: at(rest),
            body_transform: Iso::IDENTITY,
            motion: Motion::Keyframed,
            layer: layers::BIPED,
            mass,
            friction: 0.3,
            restitution: 0.8,
            shape: shape.into(),
            shell: 0.0,
            material: None,
            wind: false,
        },
        linear_damping: 0.1,
        angular_damping: 0.05,
        stored: at(rest),
        unit: 7.0,
        inertia: None,
    }
}

fn joint(a: usize, b: usize, pivot_a: [f32; 3], pivot_b: [f32; 3], kind: JointKind) -> RagdollJoint {
    RagdollJoint { block: 0, a, b, pivot_a, pivot_b, kind, max_friction: 100.0, strength: None }
}

fn start<'a>(form_id: u32, ragdoll: &'a Arc<Ragdoll>, nodes: &'a [Iso]) -> RagdollStart<'a> {
    RagdollStart { form_id, ragdoll, scale: 1.0, nodes, velocity: [0.0; 3], parts: &[], asleep: false }
}

fn nodes(w: &PhysWorld, id: u32) -> Vec<Iso> {
    w.ragdoll_nodes(id).unwrap().into_iter().map(|b| b.map(|b| Iso { translation: b.translation, rotation: b.rotation }).unwrap()).collect()
}

/// A heavy block on the ground with an arm sticking out level along +y from a joint on
/// its side: gravity turns the arm down about the world x axis until the joint stops it.
/// Returns the joint's angles after `seconds`.
fn arm_on_block(kind: JointKind, seconds: f32) -> fnv_collide::ragdoll::JointAngles {
    arm_of_mass_on_block(kind, 1.0, 100.0, seconds)
}

/// [`arm_on_block`] with an arm of `mass` kg and a joint whose stored `max_friction` is
/// `max_friction`.
fn arm_of_mass_on_block(kind: JointKind, mass: f32, max_friction: f32, seconds: f32) -> fnv_collide::ragdoll::JointAngles {
    let mut w = ground();
    let rag = Arc::new(Ragdoll {
        bodies: vec![
            body("arm", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 30.0, 0.0], radius: 3.0 }, mass, [0.0, 25.0, 39.0]),
            body("block", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]),
        ],
        joints: vec![RagdollJoint { max_friction, ..joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], kind) }],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    let r = w.add_ragdoll(&start(7, &rag, &rest));
    assert_eq!((r.bodies, r.joints, r.errors.len()), (2, 1, 0));
    for _ in 0..(seconds * 60.0) as usize {
        w.step();
    }
    let n = nodes(&w, 7);
    assert!(rag.joints[0].pivot_gap(&n[0], &n[1]) < 0.5, "the joint holds: gap {}", rag.joints[0].pivot_gap(&n[0], &n[1]));
    rag.joints[0].angles(&n[0], &n[1])
}

#[test]
fn non_finite_joints_and_damping_are_left_out() {
    let mut w = ground();
    let mut arm = body("arm", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 30.0, 0.0], radius: 3.0 }, 1.0, [0.0, 25.0, 39.0]);
    arm.linear_damping = f32::NAN;
    arm.angular_damping = f32::INFINITY;
    let rag = Arc::new(Ragdoll {
        bodies: vec![arm, body("block", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0])],
        joints: vec![
            joint(0, 1, [f32::NAN; 3], [0.0, 25.0, 15.0], JointKind::Ball),
            joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], JointKind::Spring { length: f32::NAN }),
        ],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    let r = w.add_ragdoll(&RagdollStart { velocity: [f32::NAN; 3], ..start(7, &rag, &rest) });
    assert_eq!((r.bodies, r.joints, r.errors.len()), (2, 0, 2));
    for _ in 0..60 {
        w.step();
    }
    assert!(nodes(&w, 7).iter().all(|n| n.translation.iter().all(|v| v.is_finite())));
}

#[test]
fn a_hinge_stops_at_the_limit_on_its_side() {
    let hinge = |limits| JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some(limits) };
    // Falling is a negative turn about x (y towards −z).
    let a = arm_on_block(hinge([-0.2, 1.2]), 4.0);
    assert!((a.twist + 0.2).abs() < 0.06, "{a:?}");
    let a = arm_on_block(hinge([-1.2, 0.2]), 4.0);
    assert!((a.twist + 1.2).abs() < 0.06, "{a:?}");
}

#[test]
fn a_ragdoll_joint_stops_at_its_plane_limit() {
    // Twist along the arm, plane axis up: falling leans the twist axis away from it.
    let rag = |plane_min, plane_max| JointKind::Ragdoll {
        twist_a: Y,
        plane_a: Z,
        twist_b: Y,
        plane_b: Z,
        cone_max: 1.4,
        plane_min,
        plane_max,
        twist_min: -0.1,
        twist_max: 0.1,
    };
    let a = arm_on_block(rag(-0.3, 0.9), 4.0);
    assert!((a.plane + 0.3).abs() < 0.06 && a.twist.abs() < 0.15, "{a:?}");
    let a = arm_on_block(rag(-0.9, 0.3), 4.0);
    assert!((a.plane + 0.9).abs() < 0.06, "{a:?}");
}

#[test]
fn a_ragdoll_joint_stops_at_its_cone_and_twist_limits() {
    // Plane limits wider than the cone: the cone stops the fall.
    let cone = JointKind::Ragdoll { twist_a: Y, plane_a: Z, twist_b: Y, plane_b: Z, cone_max: 0.5, plane_min: -1.2, plane_max: 1.2, twist_min: -0.1, twist_max: 0.1 };
    let a = arm_on_block(cone, 4.0);
    assert!((a.cone - 0.5).abs() < 0.06, "{a:?}");
    // Twist about x with the arm out along the plane axis: falling is a negative twist.
    let twist = |twist_min, twist_max| JointKind::Ragdoll { twist_a: X, plane_a: Y, twist_b: X, plane_b: Y, cone_max: 0.3, plane_min: -0.3, plane_max: 0.3, twist_min, twist_max };
    let a = arm_on_block(twist(-0.2, 0.6), 4.0);
    assert!((a.twist + 0.2).abs() < 0.06 && a.cone < 0.1, "{a:?}");
    let a = arm_on_block(twist(-0.6, 0.2), 4.0);
    assert!((a.twist + 0.6).abs() < 0.06, "{a:?}");
}

/// An actor's joints hold their stored friction (#2083, `fnv_phys::ragdoll::joint_friction`:
/// `max_friction` 100 is 1 N·m on a person-sized ragdoll). An arm whose weight turns its
/// joint by less than that comes to a stop out near level; a heavier one falls to its
/// limit as before; one without stored friction falls under the joint's damping alone.
/// [observed: the light arm sags about 0.23 rad in its first 0.6 s and then holds; it
/// sags as much under a friction 10⁵ times larger or a fully stiff motor, so the sag is
/// the solve, not the friction's size]
#[test]
fn joint_friction_holds_a_light_limb_and_lets_a_heavy_one_fall() {
    assert_eq!(fnv_phys::ragdoll::joint_friction(100.0, 0.1), 1.0);
    assert_eq!(fnv_phys::ragdoll::joint_friction(f32::NAN, 0.1), 0.0);
    assert_eq!(fnv_phys::ragdoll::joint_friction(-5.0, 0.1), 0.0);
    // The arm's centre is 17 units (0.24 m) out: 0.3 kg pulls 0.7 N·m, 1 kg 2.4 N·m.
    let hinge = JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some([-1.2, 0.2]) };
    let (light, later) = (arm_of_mass_on_block(hinge, 0.3, 100.0, 2.0), arm_of_mass_on_block(hinge, 0.3, 100.0, 5.0));
    assert!(light.twist > -0.35 && (later.twist - light.twist).abs() < 0.01, "a light arm stops out near level: {light:?}, then {later:?}");
    let heavy = arm_of_mass_on_block(hinge, 1.0, 100.0, 2.0);
    assert!((heavy.twist + 1.2).abs() < 0.06, "a heavy arm falls to its limit: {heavy:?}");
    let free = arm_of_mass_on_block(hinge, 0.3, 0.0, 2.0);
    assert!((free.twist + 1.2).abs() < 0.06, "without stored friction a light arm falls too: {free:?}");
}

/// The cone is a cone: an arm falling in a direction between the joint's plane axis and the
/// axis square to it stops at `cone_max` from the joint's twist axis, as one falling along
/// either axis does. (Limited about each axis apart, as before 2026-11-13, it went past
/// the cone on the diagonal.)
#[test]
fn a_ragdoll_joint_holds_its_cone_in_every_direction() {
    let diagonal = [std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2];
    let cone = JointKind::Ragdoll { twist_a: Y, plane_a: diagonal, twist_b: Y, plane_b: diagonal, cone_max: 0.5, plane_min: -1.2, plane_max: 1.2, twist_min: -0.1, twist_max: 0.1 };
    let a = arm_on_block(cone, 4.0);
    assert!((a.cone - 0.5).abs() < 0.06, "{a:?}");
}

/// A small standing figure: pelvis, chest, head, two thighs, two calves; the bones'
/// x axes are the world's (identity rotations), limbs hang along −z.
fn figure() -> Arc<Ragdoll> {
    let cap = |a: [f32; 3], b: [f32; 3], radius: f32| Shape::Capsule { a, b, radius };
    let ball = |cone: f32, twist: f32| JointKind::Ragdoll { twist_a: Z, plane_a: X, twist_b: Z, plane_b: X, cone_max: cone, plane_min: -cone, plane_max: cone, twist_min: -twist, twist_max: twist };
    let knee = JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some([-0.1, 2.2]) };
    Arc::new(Ragdoll {
        bodies: vec![
            body("pelvis", cap([-6.0, 0.0, 0.0], [6.0, 0.0, 0.0], 7.0), 12.0, [0.0, 0.0, 66.0]),
            body("chest", cap([0.0, 0.0, 6.0], [0.0, 0.0, 26.0], 9.0), 20.0, [0.0, 0.0, 74.0]),
            body("head", Shape::Sphere { radius: 8.0 }, 4.0, [0.0, 0.0, 120.0]),
            body("l thigh", cap([0.0, 0.0, -4.0], [0.0, 0.0, -28.0], 5.0), 7.0, [-8.0, 0.0, 62.0]),
            body("l calf", cap([0.0, 0.0, -3.0], [0.0, 0.0, -24.0], 4.0), 4.0, [-8.0, 0.0, 32.0]),
            body("r thigh", cap([0.0, 0.0, -4.0], [0.0, 0.0, -28.0], 5.0), 7.0, [8.0, 0.0, 62.0]),
            body("r calf", cap([0.0, 0.0, -3.0], [0.0, 0.0, -24.0], 4.0), 4.0, [8.0, 0.0, 32.0]),
        ],
        joints: vec![
            joint(1, 0, [0.0; 3], [0.0, 0.0, 8.0], ball(0.4, 0.2)),
            joint(2, 1, [0.0, 0.0, -9.0], [0.0, 0.0, 37.0], ball(0.5, 0.6)),
            joint(3, 0, [0.0; 3], [-8.0, 0.0, -4.0], ball(0.9, 0.2)),
            joint(4, 3, [0.0; 3], [0.0, 0.0, -30.0], knee),
            joint(5, 0, [0.0; 3], [8.0, 0.0, -4.0], ball(0.9, 0.2)),
            joint(6, 5, [0.0; 3], [0.0, 0.0, -30.0], knee),
        ],
        problems: vec![],
    })
}

/// Drop the figure from standing (feet a little above the ground, leaning a little so
/// it does not balance) and step until it sleeps or `seconds` pass.
fn drop_figure(w: &mut PhysWorld, id: u32, origin: [f32; 3], seconds: f32) -> (Arc<Ragdoll>, RagdollReport, bool) {
    let rag = figure();
    let lean = Iso { translation: origin, rotation: { let (s, c) = 0.12f32.sin_cos(); [1.0, 0.0, 0.0, 0.0, c, -s, 0.0, s, c] } };
    let poses: Vec<Iso> = rag.bodies.iter().map(|b| lean.compose(&b.rest())).collect();
    let report = w.add_ragdoll(&start(id, &rag, &poses));
    let mut slept = false;
    for _ in 0..(seconds * 60.0) as usize {
        w.step();
        if w.ragdoll_asleep(id) {
            slept = true;
            break;
        }
    }
    (rag, report, slept)
}

#[test]
fn a_figure_falls_and_comes_to_rest_on_the_ground() {
    let mut w = ground();
    let (rag, report, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert_eq!((report.bodies, report.joints), (7, 6));
    assert!(report.errors.is_empty());
    assert!(slept, "the figure comes to rest");
    let n = nodes(&w, 0x10);
    // Lying on the ground: nothing below it, the head no longer up at 120.
    for (i, p) in n.iter().enumerate() {
        assert!(p.translation[2] > 0.0 && p.translation[2] < 45.0, "body {i} at {:?}", p.translation);
    }
    // The joints hold and stay near their limits.
    for j in &rag.joints {
        let (a, b) = (&n[j.a], &n[j.b]);
        assert!(j.pivot_gap(a, b) < 1.5, "joint {}–{} gap {}", j.a, j.b, j.pivot_gap(a, b));
        assert!(j.within(&j.angles(a, b), 0.25), "joint {}–{} at {:?}", j.a, j.b, j.angles(a, b));
    }
    // It did not slide far.
    assert!((n[0].translation[0] - 100.0).abs() < 80.0 && (n[0].translation[1] - 100.0).abs() < 120.0, "{:?}", n[0].translation);
}

#[test]
fn falls_repeat_exactly() {
    let run = || {
        let mut w = ground();
        drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 3.0);
        w.state_digest()
    };
    assert_eq!(run(), run());
}

#[test]
fn rays_find_the_corpse_and_characters_walk_through_it() {
    let mut w = ground();
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let pelvis = nodes(&w, 0x10)[0].translation;
    // A ray from above the pelvis hits the corpse on the dead layer; floor rays skip it.
    let from = [pelvis[0], pelvis[1], pelvis[2] + 60.0];
    let hit = w.queries().ray(from, [0.0, 0.0, -1.0], 200.0, &Filter::default()).unwrap();
    assert!(matches!(hit.owner, Owner::Actor { form_id: 0x10, layer: layers::DEAD_BIP, .. }), "{:?}", hit.owner);
    let floor = Filter { exclude_layers: layers::actor_volumes(), ..Default::default() };
    assert!(matches!(w.queries().ray(from, [0.0, 0.0, -1.0], 200.0, &floor).unwrap().owner, Owner::Terrain { .. }));
    // A character walking across the corpse neither stops nor moves it.
    let before = nodes(&w, 0x10);
    let mut c = w.add_character(1, CharacterParams::default(), [pelvis[0] - 120.0, pelvis[1], 3.5]);
    for _ in 0..180 {
        w.move_character(&mut c, CharacterInput { velocity: [100.0, 0.0], ..Default::default() });
        w.step();
    }
    assert!(c.feet[0] > pelvis[0] + 100.0, "walked through: {:?}", c.feet);
    let after = nodes(&w, 0x10);
    for (a, b) in before.iter().zip(&after) {
        let d: f32 = (0..3).map(|i| (a.translation[i] - b.translation[i]).powi(2)).sum::<f32>().sqrt();
        assert!(d < 0.5, "the corpse stayed: moved {d}");
    }
}

#[test]
fn a_corpses_bounds_and_body_centres_hold_every_body() {
    // What a blast reaches a corpse by (#2346): the trunk's centre, a radius out past every
    // body, and each body's centre with the heaviest (the chest, 20) first.
    let mut w = ground();
    let (rag, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let (center, radius) = w.ragdoll_bounds(0x10).expect("an actor's ragdoll has bounds");
    // The chest's bounds' middle: its mass centre too (a capsule).
    let trunk = w.ragdoll_center(0x10).unwrap();
    assert!((0..3).all(|i| (center[i] - trunk[i]).abs() < 1.0), "{center:?} {trunk:?}");
    let centers = w.ragdoll_body_centers(0x10);
    assert_eq!(centers.len(), rag.bodies.len());
    assert_eq!(centers[0], center, "the heaviest body first");
    let dist = |p: [f32; 3]| (0..3).map(|i| (p[i] - center[i]).powi(2)).sum::<f32>().sqrt();
    for (i, n) in nodes(&w, 0x10).iter().enumerate() {
        assert!(dist(n.translation) < radius, "body {i}'s bone at {:?} inside {radius}", n.translation);
    }
    // A man-sized figure: not a point, not the whole cell.
    assert!(radius > 20.0 && radius < 150.0, "{radius}");
    // A placed object's jointed bodies are not a corpse; no ragdoll, nothing.
    let poses: Vec<Iso> = rag.bodies.iter().map(|b| at([400.0, 100.0, 6.0]).compose(&b.rest())).collect();
    w.add_object_ragdoll(&start(0x20, &rag, &poses));
    assert!(w.has_ragdoll(0x20) && w.ragdoll_bounds(0x20).is_none() && w.ragdoll_body_centers(0x20).is_empty());
    assert!(w.ragdoll_bounds(0x30).is_none() && w.ragdoll_body_centers(0x30).is_empty());
}

/// Drop a flat dynamic pile (an ash pile's shape) into the resting figure's pelvis, set
/// to pass through that figure's ragdoll or not (or `away` along x, clear of it); step
/// `seconds`. Returns where the pile started and where it is.
fn pile_in_corpse(passes: bool, away: f32, seconds: f32) -> ([f32; 3], [f32; 3]) {
    let mut w = ground();
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let pelvis = nodes(&w, 0x10)[0].translation;
    let pile = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Dynamic,
        layer: layers::DEBRIS_SMALL,
        mass: 5.0,
        friction: 0.5,
        restitution: 0.1,
        shape: Shape::Box { half_extents: [15.0, 15.0, 2.0] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    let start = [pelvis[0] + away, pelvis[1], pelvis[2]];
    w.add_ref(&RefPose { form_id: 0xFF00_0001, position: start, rotation: ID, scale: 1.0 }, &[pile]);
    if passes {
        w.set_ref_passes_ragdoll(0xFF00_0001, 0x10);
        assert_eq!(w.ref_passes_ragdoll(0xFF00_0001), Some(0x10));
    }
    for _ in 0..(seconds * 60.0) as usize {
        w.step();
    }
    (start, w.ref_bodies(0xFF00_0001)[0].translation)
}

#[test]
fn a_pile_set_to_pass_its_corpse_drops_straight_to_the_ground() {
    // Where a pile clear of the corpse lies on the ground.
    let ground_z = pile_in_corpse(false, 200.0, 3.0).1[2];
    let (start, end) = pile_in_corpse(true, 0.0, 3.0);
    assert!((end[2] - ground_z).abs() < 0.5, "on the ground ({ground_z}): {start:?} to {end:?}");
    let slid = ((end[0] - start[0]).powi(2) + (end[1] - start[1]).powi(2)).sqrt();
    assert!(slid < 1.0, "not shoved: slid {slid} from {start:?} to {end:?}");
    // Otherwise the corpse holds it up or shoves it aside.
    let (start, end) = pile_in_corpse(false, 0.0, 3.0);
    let slid = ((end[0] - start[0]).powi(2) + (end[1] - start[1]).powi(2)).sqrt();
    assert!(end[2] > ground_z + 1.0 || slid > 1.0, "the corpse meets the pile: {start:?} to {end:?}");
}

#[test]
fn removing_a_reference_forgets_its_pass() {
    let mut w = ground();
    let o = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Dynamic,
        layer: layers::DEBRIS_SMALL,
        mass: 5.0,
        friction: 0.5,
        restitution: 0.1,
        shape: Shape::Box { half_extents: [5.0, 5.0, 2.0] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    // Not in the world: nothing to set.
    w.set_ref_passes_ragdoll(7, 0x10);
    assert_eq!(w.ref_passes_ragdoll(7), None);
    w.add_ref(&RefPose { form_id: 7, position: [0.0, 0.0, 10.0], rotation: ID, scale: 1.0 }, &[o]);
    w.set_ref_passes_ragdoll(7, 0x10);
    assert_eq!(w.ref_passes_ragdoll(7), Some(0x10));
    w.remove_ref(7);
    assert_eq!(w.ref_passes_ragdoll(7), None);
}

#[test]
fn a_push_wakes_and_moves_a_resting_corpse() {
    let mut w = ground();
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let before = nodes(&w, 0x10)[0].translation;
    assert_eq!(w.ragdoll_speed(0x10), Some((0.0, 0.0)));
    assert!(w.push_ragdoll(0x10, before, [400.0, 0.0, 150.0]));
    assert!(!w.push_ragdoll(0x11, before, [400.0, 0.0, 150.0]));
    assert!(w.ragdoll_speed(0x10).unwrap().0 > 100.0);
    for _ in 0..30 {
        w.step();
    }
    assert!(!w.ragdoll_asleep(0x10));
    assert!(nodes(&w, 0x10)[0].translation[0] > before[0] + 5.0);
    assert!(w.ragdoll_center(0x10).is_some() && w.ragdoll_center(0x11).is_none());
}

#[test]
fn a_corpse_put_back_asleep_stays_as_it_lay() {
    let mut w = ground();
    let (rag, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let lay = nodes(&w, 0x10);
    // Taken out and put back asleep (its ground unloaded, or its cell drawn again), in
    // another world too.
    for mut w in [w, ground()] {
        w.remove_ragdoll(0x10);
        w.add_ragdoll(&RagdollStart { asleep: true, ..start(0x10, &rag, &lay) });
        // A query before the next step (the game casts rays every frame) does not wake it.
        let from = [lay[0].translation[0], lay[0].translation[1], lay[0].translation[2] + 60.0];
        assert!(matches!(w.queries().ray(from, [0.0, 0.0, -1.0], 200.0, &Filter::default()).unwrap().owner, Owner::Actor { form_id: 0x10, .. }));
        for _ in 0..120 {
            w.step();
        }
        assert!(w.ragdoll_asleep(0x10));
        for (a, b) in lay.iter().zip(&nodes(&w, 0x10)) {
            assert!((0..3).all(|i| (a.translation[i] - b.translation[i]).abs() < 1e-2), "{:?} {:?}", a.translation, b.translation);
        }
        // A push still wakes it.
        w.push_ragdoll(0x10, lay[0].translation, [300.0, 0.0, 100.0]);
        for _ in 0..10 {
            w.step();
        }
        assert!(!w.ragdoll_asleep(0x10));
        // Set at rest by hand it holds still at once, until a blast throws it.
        assert!(w.set_ragdoll_at_rest(0x10) && w.ragdoll_asleep(0x10) && !w.set_ragdoll_at_rest(0x11));
        let held = nodes(&w, 0x10);
        for _ in 0..60 {
            w.step();
        }
        assert!(w.ragdoll_asleep(0x10) && w.ragdoll_speed(0x10) == Some((0.0, 0.0)));
        assert_eq!(held[0].translation, nodes(&w, 0x10)[0].translation);
        let c = w.ragdoll_center(0x10).unwrap();
        assert!(w.push_dynamic([c[0] + 30.0, c[1], c[2] - 10.0], 300.0, 600.0) >= 1);
        for _ in 0..10 {
            w.step();
        }
        assert!(!w.ragdoll_asleep(0x10) && w.ragdoll_center(0x10).unwrap()[0] < c[0] - 5.0);
    }
}

#[test]
fn bodies_of_one_ragdoll_collide_only_when_apart_and_unjoined() {
    let mut w = ground();
    let far = |x: f32| body("b", Shape::Sphere { radius: 5.0 }, 1.0, [x, 0.0, 50.0]);
    // Three balls in a row: 0–1 joined, 1–2 touching in the bind pose, 0–2 apart.
    let rag = Arc::new(Ragdoll { bodies: vec![far(0.0), far(20.0), far(29.0)], joints: vec![joint(0, 1, [10.0, 0.0, 0.0], [-10.0, 0.0, 0.0], JointKind::Ball)], problems: vec![] });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    assert_eq!(w.add_ragdoll(&start(5, &rag, &rest)).self_pairs, 1);
    assert!(w.has_ragdoll(5) && w.ragdolls().eq([5]));
    assert_eq!(w.stats().bodies_dynamic, 3);
    // Adding it again replaces it; removing it leaves nothing.
    w.add_ragdoll(&start(5, &rag, &rest));
    assert_eq!(w.stats().bodies_dynamic, 3);
    assert!(w.remove_ragdoll(5) && !w.remove_ragdoll(5));
    assert_eq!(w.stats().bodies_dynamic, 0);
    assert!(w.ragdoll_nodes(5).is_none());
}

#[test]
fn bone_poses_come_back_as_given() {
    let mut w = ground();
    // A body whose frame is turned and moved against its bone, on a scaled actor.
    let mut b = body("b", Shape::Sphere { radius: 5.0 }, 1.0, [0.0; 3]);
    b.object.body_transform = Iso { translation: [3.0, 0.0, 1.0], rotation: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] };
    let rag = Arc::new(Ragdoll { bodies: vec![b], joints: vec![], problems: vec![] });
    let bone = Iso { translation: [40.0, -20.0, 300.0], rotation: [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0] };
    w.add_ragdoll(&RagdollStart { scale: 1.5, asleep: true, ..start(9, &rag, &[bone]) });
    let n = nodes(&w, 9);
    for i in 0..3 {
        assert!((n[0].translation[i] - bone.translation[i]).abs() < 1e-2, "{:?}", n[0].translation);
    }
    for i in 0..9 {
        assert!((n[0].rotation[i] - bone.rotation[i]).abs() < 1e-4, "{:?}", n[0].rotation);
    }
    // Started asleep, it stays where it was put.
    assert!(w.ragdoll_asleep(9));
    for _ in 0..30 {
        w.step();
    }
    assert!((nodes(&w, 9)[0].translation[2] - 300.0).abs() < 1e-2);
}

#[test]
fn a_roused_corpse_moves_sanely() {
    let mut w = ground();
    let (rag, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let lay = nodes(&w, 0x10);
    w.remove_ragdoll(0x10);
    w.add_ragdoll(&RagdollStart { asleep: true, ..start(0x10, &rag, &lay) });
    for _ in 0..30 {
        w.step();
    }
    let mut fastest: f32 = 0.0;
    for shot in 0..3 {
        // Queries between the changes and the next step, as the game makes them.
        let above = [lay[1].translation[0], lay[1].translation[1], 80.0];
        assert!(w.queries().ray(above, [0.0, 0.0, -1.0], 200.0, &Filter::default()).is_some());
        assert!(w.push_ragdoll(0x10, lay[1].translation, [0.0, 140.0, -20.0]));
        assert!(w.queries().ray(above, [0.0, 0.0, -1.0], 200.0, &Filter::default()).is_some());
        for i in 0..90 {
            w.step();
            let v = w.ragdoll_speed(0x10).unwrap();
            fastest = fastest.max(v.0);
            assert!(v.0 < 400.0 && v.1 < 30.0, "shot {shot} step {i}: speed {v:?}");
            for (k, p) in nodes(&w, 0x10).iter().enumerate() {
                assert!(p.translation[2] > -1.0 && p.translation[2] < 60.0, "shot {shot} step {i}: body {k} at {:?}", p.translation);
            }
        }
        w.set_ragdoll_at_rest(0x10);
    }
    // The shove is felt, through the joints and against the ground.
    assert!(fastest > 20.0, "fastest {fastest}");
}

/// Dismemberment (docs/spec-notes/dismemberment.md §5): cutting the joint between the left
/// thigh and the pelvis frees the leg, which falls apart from the body; the cut survives
/// the corpse being held at rest and roused again.
#[test]
fn a_cut_joint_lets_the_limb_fall_away() {
    let mut w = ground();
    let rag = figure();
    let poses: Vec<Iso> = rag.bodies.iter().map(|b| at([100.0, 100.0, 6.0]).compose(&b.rest())).collect();
    w.add_ragdoll(&start(0x10, &rag, &poses));
    // The left leg is bodies 3 and 4: one joint joins them to the rest.
    assert_eq!(w.cut_ragdoll(0x10, &[3, 4]), 1);
    assert_eq!(w.cut_ragdoll(0x10, &[3, 4]), 0);
    assert_eq!(w.ragdoll_cut(0x10), vec![2]);
    // Throw the leg sideways: free of the pelvis it travels far from it.
    w.push_ragdoll(0x10, nodes(&w, 0x10)[4].translation, [-400.0, 0.0, 200.0]);
    for _ in 0..120 {
        w.step();
    }
    let n = nodes(&w, 0x10);
    // A joint that holds keeps its pivots within 1.5 units (a_figure_falls_…).
    let hip = rag.joints[2].pivot_gap(&n[3], &n[0]);
    assert!(hip > 10.0, "the thigh left the pelvis: {hip}");
    // The knee still holds the calf to the thigh.
    assert!(rag.joints[3].pivot_gap(&n[4], &n[3]) < 1.5);
    assert!(w.set_ragdoll_at_rest(0x10));
    w.push_ragdoll(0x10, n[0].translation, [10.0, 0.0, 0.0]);
    assert_eq!(w.ragdoll_cut(0x10), vec![2]);
}

/// A corpse whose cut leg lies apart from it, set aside (its ground unloaded, or lifted
/// out of the terrain) and built again from that pose: the leg stays cut, nothing is
/// yanked together and flung (#6140: a dismembered radscorpion rebuilt whole flew
/// thousands of units). A plain removal forgets the cuts.
#[test]
fn a_ragdoll_set_aside_is_built_again_with_its_cuts() {
    let mut w = ground();
    let rag = figure();
    // Lying on its back, the left leg (bodies 3 and 4) 300 units away along x.
    let lying = Iso { translation: [0.0, 0.0, 12.0], rotation: [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0] };
    let poses: Vec<Iso> = rag
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let mut p = lying.compose(&b.rest());
            if i == 3 || i == 4 {
                p.translation[0] += 300.0;
            }
            p
        })
        .collect();
    w.add_ragdoll(&start(0x10, &rag, &poses));
    assert_eq!(w.cut_ragdoll(0x10, &[3, 4]), 1);
    assert!(w.set_ragdoll_aside(0x10));
    assert!(!w.has_ragdoll(0x10));
    assert_eq!(w.ragdoll_cut(0x10), vec![2], "kept while set aside");
    w.add_ragdoll(&start(0x10, &rag, &poses));
    assert_eq!(w.ragdoll_cut(0x10), vec![2], "cut again in the new build");
    for _ in 0..120 {
        w.step();
    }
    let n = nodes(&w, 0x10);
    for (i, (now, was)) in n.iter().zip(&poses).enumerate() {
        let moved = (0..3).map(|k| (now.translation[k] - was.translation[k]).powi(2)).sum::<f32>().sqrt();
        assert!(moved < 60.0, "body {i} moved {moved} units in 2 s");
    }
    // Removed for good (a cell reset, a revival): the next build is whole.
    assert!(w.set_ragdoll_aside(0x10));
    assert!(!w.remove_ragdoll(0x10), "nothing left in the world");
    assert!(w.ragdoll_cut(0x10).is_empty());
    let whole: Vec<Iso> = rag.bodies.iter().map(|b| at([100.0, 100.0, 6.0]).compose(&b.rest())).collect();
    w.add_ragdoll(&start(0x10, &rag, &whole));
    assert!(w.ragdoll_cut(0x10).is_empty());
}

/// A whole pose holds its joints' pivots together; a leg pulled away opens its hip,
/// unless that joint is cut.
#[test]
fn a_torn_pose_shows_in_its_widest_joint_gap() {
    let rag = figure();
    let whole: Vec<Option<Iso>> = rag.bodies.iter().map(|b| Some(at([5.0, 5.0, 0.0]).compose(&b.rest()))).collect();
    let (_, gap) = fnv_phys::ragdoll::widest_joint_gap(&rag, 1.0, &[], &whole).unwrap();
    assert!(gap < 1.0, "whole: {gap}");
    let mut torn = whole.clone();
    for i in [3, 4] {
        torn[i].as_mut().unwrap().translation[2] += 900.0;
    }
    assert_eq!(fnv_phys::ragdoll::widest_joint_gap(&rag, 1.0, &[], &torn).map(|g| (g.0, g.1 > 899.0)), Some((2, true)));
    let (_, cut) = fnv_phys::ragdoll::widest_joint_gap(&rag, 1.0, &[2], &torn).unwrap();
    assert!(cut < 1.0, "the hip cut: {cut}");
    // At twice the size the whole pose (twice as far apart) is still whole.
    let big: Vec<Option<Iso>> = rag.bodies.iter().map(|b| { let mut r = b.rest(); r.translation = r.translation.map(|v| v * 2.0); Some(r) }).collect();
    assert!(fnv_phys::ragdoll::widest_joint_gap(&rag, 2.0, &[], &big).unwrap().1 < 2.0);
}

/// A ragdoll's bodies slowed to a speed limit, its spin too; one held at rest is left.
#[test]
fn a_ragdolls_speed_is_capped() {
    let mut w = ground();
    let rag = figure();
    let poses: Vec<Iso> = rag.bodies.iter().map(|b| at([0.0, 0.0, 400.0]).compose(&b.rest())).collect();
    w.add_ragdoll(&RagdollStart { velocity: [3000.0, 0.0, 2000.0], ..start(0x10, &rag, &poses) });
    w.step();
    assert_eq!(w.cap_ragdoll_speed(0x10, 500.0, 6.0), rag.bodies.len());
    let (speed, _) = w.ragdoll_speed(0x10).unwrap();
    assert!(speed <= 500.0 + 1e-2, "{speed}");
    assert_eq!(w.cap_ragdoll_speed(0x10, 500.0, 6.0), 0);
    assert_eq!(w.cap_ragdoll_speed(0x99, 500.0, 6.0), 0);
}

/// Gore pieces (docs/spec-notes/dismemberment.md §6) fly, land on the ground and settle;
/// rays find the corpse they belong to; characters walk through them.
#[test]
fn gore_pieces_fly_land_and_belong_to_the_corpse() {
    use fnv_phys::gore::{GoreStart, GORE_PART};
    let mut w = ground();
    for i in 0..4u32 {
        w.add_gore(&GoreStart {
            id: i,
            actor: 0x10,
            translation: [100.0 + i as f32 * 3.0, 100.0, 60.0],
            rotation: ID,
            half_extents: [2.0, 1.5, 1.0],
            center: [0.0; 3],
            linvel: [150.0, 50.0 * i as f32, 200.0],
            angvel: [3.0, 1.0, 0.0],
            mass: 0.3,
        });
    }
    assert_eq!(w.gore_pieces().count(), 4);
    for _ in 0..(8.0 * 60.0) as usize {
        w.step();
    }
    for i in 0..4 {
        let s = w.gore_state(i).unwrap();
        assert!(s.translation[2] > -0.5 && s.translation[2] < 6.0, "piece {i} on the ground: {:?}", s.translation);
        assert!(s.translation[0] > 130.0, "piece {i} flew: {:?}", s.translation);
        let speed: f32 = s.linvel.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(speed < 5.0, "piece {i} settled: {speed}");
    }
    let p = w.gore_state(0).unwrap().translation;
    w.update_queries();
    let hit = w.queries().ray([p[0], p[1], p[2] + 30.0], [0.0, 0.0, -1.0], 60.0, &Filter::default()).unwrap();
    assert_eq!(hit.owner, Owner::Actor { form_id: 0x10, layer: layers::DEAD_BIP, part: GORE_PART });
    let mut c = w.add_character(1, CharacterParams::default(), [p[0] - 100.0, p[1], 3.5]);
    for _ in 0..120 {
        w.move_character(&mut c, CharacterInput { velocity: [100.0, 0.0], ..Default::default() });
        w.step();
    }
    assert!(c.feet[0] > p[0] + 50.0, "walked through: {:?}", c.feet);
    assert!(w.remove_gore(0) && !w.remove_gore(0));
}

#[test]
fn a_held_corpse_is_dragged_and_lies_again_when_let_go() {
    let mut w = ground();
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    assert!(w.set_ragdoll_at_rest(0x10));
    let grip = nodes(&w, 0x10)[0].translation;
    assert!(w.grip_mass(GripOn::Ragdoll(0x10), grip).is_some());
    assert!(w.grab(GripOn::Ragdoll(0x10), grip, HoldParams::default()).is_some());
    // Dragged 80 units along the ground, held 20 up.
    let target = [grip[0] + 80.0, grip[1], grip[2] + 20.0];
    w.set_grip_target(target);
    for _ in 0..120 {
        w.step();
    }
    let p = w.grip_point().unwrap();
    assert!((p[0] - target[0]).abs() < 10.0, "{p:?} {target:?}");
    w.release_grip(None);
    for _ in 0..600 {
        w.step();
    }
    assert!(nodes(&w, 0x10)[0].translation[0] > grip[0] + 50.0);
}

#[test]
fn a_held_corpse_is_not_put_at_rest() {
    let mut w = ground();
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept);
    let grip = nodes(&w, 0x10)[0].translation;
    assert!(w.grab(GripOn::Ragdoll(0x10), grip, HoldParams::default()).is_some());
    assert!(w.ragdoll_held(0x10) && !w.ragdoll_held(0x11));
    // The engine's rest guard fires while it is carried: refused, it still follows.
    for _ in 0..30 {
        w.step();
    }
    assert!(!w.set_ragdoll_at_rest(0x10) && !w.ragdoll_asleep(0x10));
    let target = [grip[0] + 80.0, grip[1], grip[2] + 20.0];
    w.set_grip_target(target);
    for _ in 0..120 {
        w.step();
    }
    let p = w.grip_point().unwrap();
    assert!((p[0] - target[0]).abs() < 10.0, "{p:?} {target:?}");
    w.release_grip(None);
    assert!(!w.ragdoll_held(0x10) && w.set_ragdoll_at_rest(0x10));
}

/// The highest and lowest point of the figure's bones.
fn span(w: &PhysWorld, id: u32) -> (f32, f32) {
    nodes(w, id).iter().map(|n| n.translation[2]).fold((f32::INFINITY, f32::NEG_INFINITY), |m, z| (m.0.min(z), m.1.max(z)))
}

#[test]
fn a_corpse_on_a_lake_bed_rises_and_floats_at_the_surface() {
    let mut w = ground();
    w.set_water(WaterArea::Exterior(0, 0), Some(400.0));
    let (_, report, _) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 0.0);
    assert_eq!(report.bodies, 7);
    assert!(w.ragdoll_in_water(0x10));
    let mut rose_at = None;
    for i in 0..(30.0 * 60.0) as usize {
        w.step();
        if rose_at.is_none() && span(&w, 0x10).1 > 380.0 {
            rose_at = Some(i as f32 / 60.0);
        }
    }
    let rose_at = rose_at.expect("the corpse reaches the surface");
    // Rising some 300 units at the drag-capped pace takes seconds, not a frame.
    assert!(rose_at > 2.0 && rose_at < 15.0, "reached the surface after {rose_at} s");
    // Floating: every bone near the surface, none sunk back or thrown out of the water.
    let (lo, hi) = span(&w, 0x10);
    assert!(lo > 340.0 && hi < 440.0, "bones between {lo} and {hi}");
    let (v, _) = w.ragdoll_speed(0x10).unwrap();
    assert!(v < 15.0, "still at the surface: {v} units/s");
    let c = w.ragdoll_center(0x10).unwrap();
    assert!((c[2] - 400.0).abs() < 30.0, "the trunk floats at the surface: {c:?}");
    // Straight up: water lifts, it does not push sideways.
    assert!((c[0] - 100.0).abs() < 60.0 && (c[1] - 100.0).abs() < 60.0, "drifted to {c:?}");
}

#[test]
fn a_corpse_dropped_into_water_sinks_no_further_than_the_bed_and_comes_back_up() {
    let mut w = ground();
    w.set_water(WaterArea::Exterior(0, 0), Some(400.0));
    // From 200 units above the surface: in at speed, slowed, back up.
    let (_, _, _) = drop_figure(&mut w, 0x10, [100.0, 100.0, 600.0], 0.0);
    let mut deepest = f32::INFINITY;
    for _ in 0..(30.0 * 60.0) as usize {
        w.step();
        deepest = deepest.min(span(&w, 0x10).0);
    }
    assert!(deepest < 380.0 && deepest > 0.0, "went under to {deepest}");
    let c = w.ragdoll_center(0x10).unwrap();
    assert!((c[2] - 400.0).abs() < 30.0, "floats again: {c:?}");
}

#[test]
fn out_of_water_nothing_floats() {
    let mut w = ground();
    // Water in the next square over only.
    w.set_water(WaterArea::Exterior(-1, -1), Some(400.0));
    let (_, _, slept) = drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 20.0);
    assert!(slept && !w.ragdoll_in_water(0x10));
    assert!(span(&w, 0x10).1 < 45.0, "lies on the ground");
}

#[test]
fn gore_pieces_float() {
    use fnv_phys::gore::GoreStart;
    let mut w = ground();
    w.set_water(WaterArea::Exterior(0, 0), Some(400.0));
    w.add_gore(&GoreStart { id: 1, actor: 0x10, translation: [100.0, 100.0, 50.0], rotation: ID, half_extents: [2.0, 1.5, 1.0], center: [0.0; 3], linvel: [0.0; 3], angvel: [0.0; 3], mass: 0.3 });
    for _ in 0..(20.0 * 60.0) as usize {
        w.step();
    }
    let z = w.gore_state(1).unwrap().translation[2];
    assert!((z - 400.0).abs() < 5.0, "the piece floats: z {z}");
}

/// A placed object's jointed bodies (a swinging trap, `add_object_ragdoll`): its
/// keyframed anchor stays fixed in the air while its dynamic arm, held out level, swings
/// down on the joint.
#[test]
fn an_object_ragdoll_swings_from_its_fixed_anchor() {
    let mut w = ground();
    let mut arm = body("arm", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 60.0, 0.0], radius: 3.0 }, 10.0, [0.0, 0.0, 300.0]);
    arm.object.motion = Motion::Dynamic;
    let anchor = body("anchor", Shape::Box { half_extents: [5.0, 5.0, 5.0] }, 0.0, [0.0, 0.0, 300.0]);
    let rag = Arc::new(Ragdoll { bodies: vec![arm, anchor], joints: vec![joint(0, 1, [0.0; 3], [0.0; 3], JointKind::Ball)], problems: vec![] });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    let r = w.add_object_ragdoll(&start(0x0016_5273, &rag, &rest));
    assert_eq!((r.bodies, r.joints), (2, 1));
    assert!(w.is_object_ragdoll(0x0016_5273));
    let mut lowest = f32::INFINITY;
    for _ in 0..90 {
        w.step();
        let n = nodes(&w, 0x0016_5273);
        // The arm's far end swings below the anchor.
        lowest = lowest.min(n[0].apply([0.0, 60.0, 0.0])[2]);
        assert!((n[1].translation[2] - 300.0).abs() < 1e-3, "the anchor stays: {:?}", n[1].translation);
    }
    assert!(lowest < 260.0, "the arm swung down: lowest end at z {lowest}");
}

/// A placed object's joint that starts outside its limits (the swinging log's rear chain
/// on its ram) is built without them, and its parts do not collide with each other; the
/// same joint on an actor's ragdoll keeps its limits.
#[test]
fn an_object_joint_starting_outside_its_limits_is_built_free() {
    let mut w = ground();
    let mut arm = body("arm", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 60.0, 0.0], radius: 3.0 }, 10.0, [0.0, 0.0, 300.0]);
    arm.object.motion = Motion::Dynamic;
    // The arm's node turned 90 degrees about x: the hinge's angle starts at 90 degrees,
    // past its limits of ±0.1.
    arm.object.node_transform.rotation = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];
    let anchor = body("anchor", Shape::Box { half_extents: [5.0, 5.0, 5.0] }, 0.0, [0.0, 0.0, 300.0]);
    let hinge = JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some([-0.1, 0.1]) };
    let rag = Arc::new(Ragdoll { bodies: vec![arm, anchor], joints: vec![joint(0, 1, [0.0; 3], [0.0; 3], hinge)], problems: vec![] });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    assert!(!rag.joints[0].within(&rag.joints[0].angles(&rest[0], &rest[1]), 0.05), "the test pose starts outside");
    let r = w.add_object_ragdoll(&start(0x0016_5273, &rag, &rest));
    assert_eq!((r.joints, r.freed.clone(), r.self_pairs), (1, vec![0], 0));
    let mut actor = ground();
    let r = actor.add_ragdoll(&start(7, &rag, &rest));
    assert!(r.freed.is_empty(), "an actor's joint keeps its limits");
}

/// A heap of corpses dropped in one spot (#910): 25 chains of three balls. Small ones
/// (28 units long) pass through each other and still land on the ground; the same chains
/// at three times the size (84 units, bigger than `SMALL_RAGDOLL_SPAN`) pile up. Prints the
/// heap's contact pairs and step time (`--nocapture`).
#[test]
fn small_corpses_pass_through_each_other_big_ones_pile_up() {
    let ball = |x: f32| body("b", Shape::Sphere { radius: 4.0 }, 2.0, [x, 0.0, 0.0]);
    let joints = vec![joint(0, 1, [-5.0, 0.0, 0.0], [5.0, 0.0, 0.0], JointKind::Ball), joint(1, 2, [-5.0, 0.0, 0.0], [5.0, 0.0, 0.0], JointKind::Ball)];
    let rag = Arc::new(Ragdoll { bodies: vec![ball(0.0), ball(10.0), ball(20.0)], joints, problems: vec![] });
    let heap = |scale: f32| {
        let mut w = ground();
        for i in 0..25u32 {
            // Stacked over one spot, each a little turned and shifted.
            let (s, c) = (i as f32 * 0.7).sin_cos();
            let lift = [(i % 3) as f32 * 2.0 * scale, (i % 2) as f32 * 2.0 * scale, (12.0 + i as f32 * 9.0) * scale];
            let nodes: Vec<Iso> = rag
                .bodies
                .iter()
                .map(|b| {
                    let p = b.rest().translation.map(|v| v * scale);
                    Iso { translation: [c * p[0] - s * p[1] + lift[0], s * p[0] + c * p[1] + lift[1], p[2] + lift[2]], rotation: [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0] }
                })
                .collect();
            w.add_ragdoll(&RagdollStart { scale, ..start(0x100 + i, &rag, &nodes) });
            assert_eq!(w.ragdoll_is_small(0x100 + i), scale < 2.0);
        }
        let (mut peak, mut sum, t) = (0, 0, std::time::Instant::now());
        for _ in 0..180 {
            w.step();
            let n = w.ragdoll_contacts_between();
            peak = peak.max(n);
            sum += n;
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 180.0;
        eprintln!("25 chains at scale {scale}: contact pairs between corpses peak {peak}, mean {:.1}; {ms:.3} ms per step", sum as f64 / 180.0);
        let lowest = (0..25).flat_map(|i| nodes(&w, 0x100 + i)).map(|n| n.translation[2]).fold(f32::INFINITY, f32::min);
        (peak, lowest)
    };
    let (small_peak, small_low) = heap(1.0);
    assert_eq!(small_peak, 0, "small corpses never touch each other");
    assert!(small_low > 0.0, "and still lie on the ground: lowest bone at z {small_low}");
    let (big_peak, big_low) = heap(3.0);
    assert!(big_peak > 10, "big corpses pile up: {big_peak} pairs");
    assert!(big_low > 0.0, "lowest bone at z {big_low}");
}

/// A falling corpse's bones are drawn between the last two steps (`fnv_phys::drawn`):
/// `alpha` 0 the bones before the last step, 1 after it, exactly; a ragdoll held at rest is
/// drawn where it lies.
#[test]
fn a_falling_corpse_is_drawn_between_its_last_two_steps() {
    let mut w = ground();
    drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 0.3);
    let before = w.ragdoll_nodes(0x10).unwrap();
    w.step();
    let after = w.ragdoll_nodes(0x10).unwrap();
    let pose = |b: &Option<BodyState>| b.map(|b| (b.translation, b.rotation));
    let drawn = |w: &PhysWorld, a: f32| w.drawn_ragdoll_nodes(0x10, a).unwrap();
    let moved = before.iter().zip(&after).filter(|(a, b)| pose(a) != pose(b)).count();
    assert!(moved >= 3, "the figure is falling: {moved} bodies moved");
    for (i, (d, b)) in drawn(&w, 0.0).iter().zip(&before).enumerate() {
        let (d, b) = (pose(d).unwrap(), pose(b).unwrap());
        for k in 0..3 {
            assert!((d.0[k] - b.0[k]).abs() < 1e-3, "body {i}: {d:?} against {b:?}");
        }
    }
    for (d, a) in drawn(&w, 1.0).iter().zip(&after) {
        assert_eq!(pose(d), pose(a));
    }
    // Half way: each bone's translation half way (a node's frame is its body's turned, so
    // within a hair).
    for (i, ((d, a), b)) in drawn(&w, 0.5).iter().zip(&before).zip(&after).enumerate() {
        let (d, a, b) = (pose(d).unwrap().0, pose(a).unwrap().0, pose(b).unwrap().0);
        for k in 0..3 {
            assert!((d[k] - (a[k] + b[k]) / 2.0).abs() < 0.05, "body {i}: {d:?} between {a:?} and {b:?}");
        }
    }
    assert!(w.drawn_refs().is_empty(), "a corpse's bodies are no reference's");
    // The trunk's centre (the kill camera's target) too.
    let (c0, c1, c) = (w.drawn_ragdoll_center(0x10, 0.0).unwrap(), w.drawn_ragdoll_center(0x10, 1.0).unwrap(), w.ragdoll_center(0x10).unwrap());
    assert!((0..3).all(|k| (c1[k] - c[k]).abs() < 1e-3), "{c1:?} {c:?}");
    assert!(c0 != c1, "falling: drawn behind");
    // Held at rest: fixed bodies built anew, drawn where they lie.
    assert!(w.set_ragdoll_at_rest(0x10));
    let rest = w.ragdoll_nodes(0x10).unwrap();
    assert_eq!(drawn(&w, 0.0).iter().map(pose).collect::<Vec<_>>(), rest.iter().map(pose).collect::<Vec<_>>());
    w.step();
    assert_eq!(drawn(&w, 0.0).iter().map(pose).collect::<Vec<_>>(), rest.iter().map(pose).collect::<Vec<_>>());
}

/// A flying gore piece is drawn between its last two steps.
#[test]
fn a_gore_piece_is_drawn_between_its_last_two_steps() {
    use fnv_phys::gore::GoreStart;
    let mut w = ground();
    w.add_gore(&GoreStart { id: 3, actor: 0x10, translation: [0.0, 0.0, 200.0], rotation: ID, half_extents: [2.0, 1.5, 1.0], center: [0.0; 3], linvel: [300.0, 0.0, 200.0], angvel: [0.0, 4.0, 0.0], mass: 0.3 });
    assert_eq!(w.drawn_gore_state(3, 0.0).unwrap().translation, w.gore_state(3).unwrap().translation, "new: where it is");
    w.step();
    let before = w.gore_state(3).unwrap();
    w.step();
    let after = w.gore_state(3).unwrap();
    assert_eq!(w.drawn_gore_state(3, 0.0).unwrap().translation, before.translation);
    assert_eq!(w.drawn_gore_state(3, 0.0).unwrap().rotation, before.rotation);
    assert_eq!(w.drawn_gore_state(3, 1.0).unwrap().translation, after.translation);
    let x = w.drawn_gore_state(3, 0.25).unwrap().translation[0];
    assert!((x - (before.translation[0] * 0.75 + after.translation[0] * 0.25)).abs() < 1e-3, "{x}");
    assert!(w.drawn_gore_state(4, 0.5).is_none());
}

/// A corpse whose body is given a NaN shove is quarantined by rapier: reported once, and
/// the whole ragdoll is held at rest where it lay (`fnv_phys::quarantine`).
#[test]
fn a_corpse_gone_nan_is_held_at_rest() {
    let mut w = ground();
    drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 0.5);
    assert!(!w.ragdoll_asleep(0x10));
    assert!(w.push_ragdoll(0x10, [100.0, 100.0, 40.0], [f32::NAN, 0.0, 0.0]));
    for _ in 0..10 {
        w.step();
    }
    let q = w.quarantined();
    assert_eq!(q.len(), 1, "{q:?}");
    assert!(matches!(q[0].owner, Some(Owner::Actor { form_id: 0x10, .. })) && q[0].remedy == Remedy::RagdollAtRest, "{q:?}");
    assert!(w.ragdoll_asleep(0x10));
    assert!(w.ragdoll_nodes(0x10).unwrap().iter().flatten().all(|b| b.translation.iter().all(|v| v.is_finite())));
    assert_eq!(w.stats().quarantined_bodies, 1);
}

/// A ragdoll settled over half a second (`PhysWorld::settle_ragdoll`, the share raised from
/// 0 to 1) has almost stopped by the end of it, where the same ragdoll left alone still
/// moves; a shove or a blast ends the settle, and a ragdoll at rest cannot settle.
#[test]
fn a_settling_ragdoll_slows_to_a_stop_until_a_push_ends_its_settle() {
    // The figure lying on the ground shoved along it, then left alone or settled over 30
    // steps.
    let run = |settle: bool| {
        let mut w = ground();
        drop_figure(&mut w, 0x10, [100.0, 100.0, 6.0], 3.0);
        let c = w.ragdoll_center(0x10).unwrap();
        assert!(w.push_ragdoll(0x10, c, [500.0, 150.0, 0.0]));
        for i in 0..30 {
            if settle {
                assert!(w.settle_ragdoll(0x10, i as f32 / 30.0));
            }
            w.step();
        }
        (w.ragdoll_speed(0x10).unwrap(), w)
    };
    let ((free_v, free_w), _) = run(false);
    let ((v, a), mut w) = run(true);
    assert!(free_v > 20.0 || free_w > 1.0, "left alone it still moves: {free_v} units/s, {free_w} rad/s");
    // Its sliding dies out as the damping says (about exp(-15 × 0.5 / 2), 2 %); its fastest
    // body's spin less, as a light body shivers against the ground and its joint, which
    // the solver drives anew each step (`SETTLE_DAMPING`) [observed: 191 → 3.4 units/s,
    // 4.7 → 0.48 rad/s].
    assert!(v < 0.05 * free_v.max(20.0) && a < 0.2 * free_w.max(1.0), "settled {v} units/s, {a} rad/s; left alone {free_v}, {free_w}");
    assert!(w.ragdoll_settling(0x10) && !w.ragdoll_settling(0x11) && !w.settle_ragdoll(0x11, 0.5));
    // A shove ends it: the body flies off as from a ragdoll that was not settling.
    let c = w.ragdoll_center(0x10).unwrap();
    assert!(w.push_ragdoll(0x10, c, [400.0, 0.0, 150.0]));
    assert!(!w.ragdoll_settling(0x10));
    for _ in 0..10 {
        w.step();
    }
    assert!(w.ragdoll_speed(0x10).unwrap().0 > 50.0);
    // So does a blast.
    assert!(w.settle_ragdoll(0x10, 1.0));
    let c = w.ragdoll_center(0x10).unwrap();
    assert!(w.push_dynamic([c[0] + 30.0, c[1], c[2] - 10.0], 300.0, 600.0) >= 1);
    assert!(!w.ragdoll_settling(0x10) && !w.unsettle_ragdoll(0x10));
    // Held at rest it does not settle.
    assert!(w.set_ragdoll_at_rest(0x10) && !w.settle_ragdoll(0x10, 0.5) && !w.ragdoll_settling(0x10));
}

/// A figure built like a person's ragdoll (docs/spec-notes/ragdoll.md §4, joint limits): a
/// pelvis, a chest, a light neck between the chest and a heavier head, thighs, calves, upper
/// arms and forearms, with a ragdoll constraint at the spine, neck, head, hips and shoulders
/// and hinges at the knees and elbows. Each body carries a stored inertia tensor
/// (`RagdollBody::inertia`) as the game's skeletons do: larger than its shape's about the
/// bone, isotropic for the pelvis, neck and head. Masses and moments are made up for the
/// test, in the proportions of a person.
fn person() -> Arc<Ragdoll> {
    let cap = |a: [f32; 3], b: [f32; 3], radius: f32| Shape::Capsule { a, b, radius };
    // kg·m² to kg·unit² (70 units a metre).
    let inertia = |x: f32, y: f32, z: f32| Some([x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, z].map(|v| v * 4900.0));
    let rag = |twist: [f32; 3], plane: [f32; 3], cone: f32, plane_lim: [f32; 2], twist_lim: f32| JointKind::Ragdoll {
        twist_a: twist,
        plane_a: plane,
        twist_b: twist,
        plane_b: plane,
        cone_max: cone,
        plane_min: plane_lim[0],
        plane_max: plane_lim[1],
        twist_min: -twist_lim,
        twist_max: twist_lim,
    };
    let hinge = |axis: [f32; 3], perp: [f32; 3], limits: [f32; 2]| JointKind::Hinge { axis_a: axis, perp_a: perp, axis_b: axis, perp_b: perp, limits: Some(limits) };
    let mut bodies = vec![
        body("pelvis", cap([-7.0, 0.0, 0.0], [7.0, 0.0, 0.0], 6.0), 8.0, [0.0, 0.0, 96.0]),
        body("chest", cap([0.0, 0.0, 6.0], [0.0, 0.0, 28.0], 9.0), 18.0, [0.0, 0.0, 100.0]),
        body("neck", cap([0.0, 0.0, 1.0], [0.0, 0.0, 6.0], 2.5), 1.0, [0.0, 0.0, 138.0]),
        body("head", Shape::Sphere { radius: 8.0 }, 3.0, [0.0, 0.0, 152.0]),
        body("l thigh", cap([0.0, 0.0, -4.0], [0.0, 0.0, -30.0], 5.0), 6.0, [-8.0, 0.0, 92.0]),
        body("l calf", cap([0.0, 0.0, -3.0], [0.0, 0.0, -28.0], 4.0), 4.0, [-8.0, 0.0, 60.0]),
        body("r thigh", cap([0.0, 0.0, -4.0], [0.0, 0.0, -30.0], 5.0), 6.0, [8.0, 0.0, 92.0]),
        body("r calf", cap([0.0, 0.0, -3.0], [0.0, 0.0, -28.0], 4.0), 4.0, [8.0, 0.0, 60.0]),
        body("l upperarm", cap([-4.0, 0.0, 0.0], [-22.0, 0.0, 0.0], 3.5), 4.0, [-14.0, 0.0, 128.0]),
        body("l forearm", cap([-3.0, 0.0, 0.0], [-20.0, 0.0, 0.0], 3.0), 3.0, [-40.0, 0.0, 128.0]),
        body("r upperarm", cap([4.0, 0.0, 0.0], [22.0, 0.0, 0.0], 3.5), 4.0, [14.0, 0.0, 128.0]),
        body("r forearm", cap([3.0, 0.0, 0.0], [20.0, 0.0, 0.0], 3.0), 3.0, [40.0, 0.0, 128.0]),
    ];
    let moments = [
        inertia(0.25, 0.25, 0.25),
        inertia(0.4, 0.4, 0.4),
        inertia(0.018, 0.018, 0.018),
        inertia(0.018, 0.018, 0.018),
        inertia(0.15, 0.15, 0.09),
        inertia(0.08, 0.08, 0.012),
        inertia(0.15, 0.15, 0.09),
        inertia(0.08, 0.08, 0.012),
        inertia(0.02, 0.035, 0.035),
        inertia(0.003, 0.018, 0.018),
        inertia(0.02, 0.035, 0.035),
        inertia(0.003, 0.018, 0.018),
    ];
    for (b, m) in bodies.iter_mut().zip(moments) {
        b.inertia = m;
    }
    Arc::new(Ragdoll {
        bodies,
        joints: vec![
            joint(1, 0, [0.0; 3], [0.0, 0.0, 4.0], rag(Z, X, 0.3, [-0.17, 0.17], 0.17)),
            joint(2, 1, [0.0; 3], [0.0, 0.0, 38.0], rag(Z, X, 0.12, [-0.06, 0.11], 0.0)),
            joint(3, 2, [0.0, 0.0, -7.0], [0.0, 0.0, 7.0], rag(Z, X, 0.38, [-0.26, 0.26], 0.7)),
            joint(4, 0, [0.0; 3], [-8.0, 0.0, -4.0], rag([0.0, 0.0, -1.0], Y, 0.79, [-0.88, 0.52], 0.17)),
            joint(5, 4, [0.0; 3], [0.0, 0.0, -32.0], hinge(X, Y, [-0.1, 2.2])),
            joint(6, 0, [0.0; 3], [8.0, 0.0, -4.0], rag([0.0, 0.0, -1.0], Y, 0.79, [-0.52, 0.52], 0.17)),
            joint(7, 6, [0.0; 3], [0.0, 0.0, -32.0], hinge(X, Y, [-0.1, 2.2])),
            joint(8, 1, [0.0; 3], [-14.0, 0.0, 28.0], rag([-1.0, 0.0, 0.0], Y, 1.31, [-1.31, 0.09], 0.17)),
            joint(9, 8, [0.0; 3], [-26.0, 0.0, 0.0], hinge(Y, Z, [-2.27, 0.0])),
            joint(10, 1, [0.0; 3], [14.0, 0.0, 28.0], rag(X, Y, 1.31, [-1.31, 0.09], 0.17)),
            joint(11, 10, [0.0; 3], [26.0, 0.0, 0.0], hinge(Y, Z, [-2.27, 0.0])),
        ],
        problems: vec![],
    })
}

/// The most any joint of `rag` lies outside its stored limits (radians): the plane, twist
/// and hinge angles and the cone (`RagdollJoint::angles`), and which joint. Joints in
/// `cut` are left out.
fn worst_violation(rag: &Ragdoll, n: &[Iso], cut: &[usize]) -> (f32, usize) {
    let over = |v: f32, lo: f32, hi: f32| (lo - v).max(v - hi).max(0.0);
    rag.joints
        .iter()
        .enumerate()
        .filter(|(i, _)| !cut.contains(i))
        .map(|(i, j)| {
            let a = j.angles(&n[j.a], &n[j.b]);
            let out = match j.kind {
                JointKind::Ragdoll { cone_max, plane_min, plane_max, twist_min, twist_max, .. } => over(a.cone, 0.0, cone_max).max(over(a.plane, plane_min, plane_max)).max(over(a.twist, twist_min, twist_max)),
                JointKind::Hinge { limits: Some([lo, hi]), .. } => over(a.twist, lo, hi),
                _ => 0.0,
            };
            (out, i)
        })
        .fold((0.0, 0), |m, x| if x.0 > m.0 { x } else { m })
}

/// A ragdoll's joints keep their stored limits through a fall and hard shoves (a critical
/// hit's on the head, another on an arm), at 60 and 160 steps a second, with the head cut
/// off before the shoves or not, and it is held at rest inside them. Before 2026-11-13 the
/// bodies had the inertia rapier works out from their shapes (the neck's a seventeenth to
/// a sixtieth of the stored one, the pelvis's a thirty-sixth) and the cone and plane
/// limits were per-axis rows: heads came to rest turned round and bent back, hips and
/// shoulders far past their limits (ragdoll.md §4).
#[test]
fn joints_hold_their_limits_through_hard_shoves() {
    let rag = person();
    let mut failed = Vec::new();
    for hz in [60.0f32, 160.0] {
        for (k, dir) in [0.0f32, 1.7, 3.1, 4.6].into_iter().enumerate() {
            for cut in [false, true] {
                let mut w = PhysWorld::new(PhysParams { dt: 1.0 / hz, ..PhysParams::default() });
                for x in -1..=0 {
                    for y in -1..=0 {
                        w.add_terrain((x, y), &vec![0.0; SIDE * SIDE]);
                    }
                }
                let (s, c) = (0.15 + 0.1 * k as f32).sin_cos();
                let lean = Iso { translation: [100.0, 100.0, 4.0], rotation: [1.0, 0.0, 0.0, 0.0, c, -s, 0.0, s, c] };
                let poses: Vec<Iso> = rag.bodies.iter().map(|b| lean.compose(&b.rest())).collect();
                assert_eq!(w.add_ragdoll(&start(0x10, &rag, &poses)).joints, 11);
                let steps = |secs: f32| (secs * hz).round() as usize;
                // The neck's joint to the head (stored joint 2) goes with a cut head.
                let gone: &[usize] = if cut { &[2] } else { &[] };
                let mut moving = 0.0f32;
                for i in 0..steps(5.0) {
                    if i == steps(1.0) {
                        if cut {
                            assert_eq!(w.cut_ragdoll(0x10, &[3]), 1);
                        }
                        let n = nodes(&w, 0x10);
                        let (dx, dy) = (dir.cos(), dir.sin());
                        assert!(w.push_ragdoll(0x10, n[3].translation, [1000.0 * dx, 1000.0 * dy, 300.0]));
                        assert!(w.push_ragdoll(0x10, n[8].translation, [-700.0 * dy, 700.0 * dx, 0.0]));
                    }
                    w.step();
                    if i >= steps(1.0) {
                        moving = moving.max(worst_violation(&rag, &nodes(&w, 0x10), gone).0);
                    }
                }
                for i in 0..steps(1.0) {
                    w.settle_ragdoll(0x10, i as f32 / steps(1.0) as f32);
                    w.step();
                }
                assert!(w.set_ragdoll_at_rest(0x10));
                let (rest, joint) = worst_violation(&rag, &nodes(&w, 0x10), gone);
                let case = format!("{hz} Hz, shove {k}, cut {cut}");
                eprintln!("{case}: most out of its limits after the shoves {:.1} deg, at rest {:.1} deg (joint {joint})", moving.to_degrees(), rest.to_degrees());
                failed.extend((rest >= 0.12).then(|| format!("{case}: joint {joint} at rest {:.1} deg outside its limits", rest.to_degrees())));
                let room = if hz < 100.0 { 1.0 } else { 0.6 };
                failed.extend((moving >= room).then(|| format!("{case}: a joint went {:.1} deg outside its limits after the shoves", moving.to_degrees())));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// What a ragdoll touches, by kind (#2083's probe, `PhysWorld::ragdoll_contacts`): a figure
/// lying on the ground and a second one dropped flat on top of it. The lower one touches
/// the terrain and the upper one; the upper one touches the lower one (moving, then held
/// at rest once the lower is set at rest); one body alone sees only its own pairs.
#[test]
fn a_ragdoll_reports_what_it_touches_by_kind() {
    let mut w = ground();
    let rag = figure();
    // Turned a quarter about x: lying along y, its widest body 9 units round.
    let lying = |z: f32| Iso { translation: [100.0, 100.0, z], rotation: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0] };
    let poses = |z: f32| rag.bodies.iter().map(|b| lying(z).compose(&b.rest())).collect::<Vec<Iso>>();
    let (low, high) = (poses(10.0), poses(40.0));
    w.add_ragdoll(&start(0x20, &rag, &low));
    w.add_ragdoll(&start(0x21, &rag, &high));
    assert_eq!(w.ragdoll_contacts(0x99, None), RagdollContacts::default(), "no ragdoll, nothing touched");
    let mut met = false;
    for _ in 0..90 {
        w.step();
        let (a, b) = (w.ragdoll_contacts(0x20, None), w.ragdoll_contacts(0x21, None));
        if b.moving_ragdolls.pairs > 0 {
            met = true;
            assert_eq!(b.ragdolls, vec![0x20]);
            assert!(a.moving_ragdolls.pairs > 0 && a.ragdolls == vec![0x21], "the lower one is touched back: {}", a.summary());
            assert!(a.terrain.pairs > 0, "and lies on the ground: {}", a.summary());
            assert_eq!(b.resting_ragdolls.pairs, 0);
            assert!(b.summary().contains("moving ragdolls ") && b.summary().ends_with("touching [00000020], refs []"), "{}", b.summary());
            // One body's contacts are a share of the whole ragdoll's.
            let parts: usize = (0..rag.bodies.len()).map(|i| w.ragdoll_contacts(0x21, Some(i)).moving_ragdolls.pairs).sum();
            assert_eq!(parts, b.moving_ragdolls.pairs);
            break;
        }
    }
    assert!(met, "the upper figure lands on the lower one");
    assert!(w.set_ragdoll_at_rest(0x20));
    let mut held = false;
    for _ in 0..30 {
        w.step();
        let b = w.ragdoll_contacts(0x21, None);
        if b.resting_ragdolls.pairs > 0 {
            held = true;
            assert_eq!((b.moving_ragdolls.pairs, b.ragdolls.clone()), (0, vec![0x20]), "{}", b.summary());
            break;
        }
    }
    assert!(held, "the lower figure held at rest is still met, as a ragdoll at rest");
}

/// [`arm_on_block`] with the arm's joint powered towards `target` (the arm
/// bone's rotation relative to the block's, `None`: limp) at every step.
fn arm_powered(target: Option<[f32; 4]>, stiffness: f32, seconds: f32) -> fnv_collide::ragdoll::JointAngles {
    let mut w = ground();
    let hinge = JointKind::Hinge { axis_a: X, perp_a: Y, axis_b: X, perp_b: Y, limits: Some([-1.5, 1.5]) };
    let rag = Arc::new(Ragdoll {
        bodies: vec![
            body("arm", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 30.0, 0.0], radius: 3.0 }, 1.0, [0.0, 25.0, 39.0]),
            body("block", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]),
        ],
        joints: vec![joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], hinge)],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    w.add_ragdoll(&start(7, &rag, &rest));
    let mode = if target.is_some() { BodyMode::Powered } else { BodyMode::Limp };
    assert!(w.set_ragdoll_body_mode(7, 0, mode));
    for _ in 0..(seconds * 60.0) as usize {
        if let Some(rel) = target {
            let t = MotorTarget { body: 0, rel, stiffness, damping: stiffness * 0.1, max_torque: f32::INFINITY };
            assert_eq!(w.set_ragdoll_motors(7, &[t]), 1);
        }
        w.step();
    }
    let n = nodes(&w, 7);
    rag.joints[0].angles(&n[0], &n[1])
}

#[test]
fn a_powered_joint_holds_its_target_against_gravity() {
    let limp = arm_powered(None, 0.0, 3.0);
    assert!(limp.twist < -1.3, "limp, the arm falls to its limit: {limp:?}");
    let held = arm_powered(Some([0.0, 0.0, 0.0, 1.0]), 2000.0, 3.0);
    assert!(held.twist.abs() < 0.1, "powered, it stays level: {held:?}");
    // Raised half a radian about x.
    let (s, c) = (0.25f32.sin(), 0.25f32.cos());
    let raised = arm_powered(Some([s, 0.0, 0.0, c]), 2000.0, 3.0);
    assert!((raised.twist - 0.5).abs() < 0.1, "powered to 0.5 rad: {raised:?}");
}

#[test]
fn a_kinematic_body_follows_the_pose_it_is_given() {
    let (mut w, id) = (ground(), 9);
    let rag = Arc::new(Ragdoll {
        bodies: vec![body("block", Shape::Box { half_extents: [10.0, 10.0, 10.0] }, 50.0, [0.0, 0.0, 100.0])],
        joints: vec![],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    w.add_ragdoll(&start(id, &rag, &rest));
    assert!(!w.set_ragdoll_kinematic_pose(id, 0, &at([0.0, 0.0, 150.0])), "not kinematic yet");
    assert!(w.set_ragdoll_body_mode(id, 0, BodyMode::Kinematic));
    for _ in 0..30 {
        assert!(w.set_ragdoll_kinematic_pose(id, 0, &at([0.0, 0.0, 150.0])));
        w.step();
    }
    let z = nodes(&w, id)[0].translation[2];
    assert!((z - 150.0).abs() < 0.5, "held in the air where it was put: {z}");
    // Limp again, it falls.
    assert!(w.set_ragdoll_body_mode(id, 0, BodyMode::Limp));
    for _ in 0..60 {
        w.step();
    }
    assert!(nodes(&w, id)[0].translation[2] < 140.0);
    assert!(!w.set_ragdoll_body_mode(42, 0, BodyMode::Limp), "no such ragdoll");
}

#[test]
fn a_living_ragdoll_starts_kinematic_on_the_living_layer() {
    let (mut w, id) = (ground(), 11);
    let rag = Arc::new(Ragdoll {
        bodies: vec![body("block", Shape::Box { half_extents: [10.0, 10.0, 10.0] }, 50.0, [0.0, 0.0, 100.0])],
        joints: vec![],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    assert_eq!(w.add_living_ragdoll(&start(id, &rag, &rest)).bodies, 1);
    assert_eq!(w.ragdoll_body_kinematic(id, 0), Some(true));
    assert!(w.has_ragdoll(id) && w.has_living_ragdoll(id), "a living actor's rig, not a corpse's");
    let mut corpse = ground();
    corpse.add_ragdoll(&start(id, &rag, &rest));
    assert!(corpse.has_ragdoll(id) && !corpse.has_living_ragdoll(id) && !corpse.has_living_ragdoll(99));
    for _ in 0..30 {
        assert!(w.set_ragdoll_kinematic_pose(id, 0, &at([0.0, 0.0, 100.0])));
        w.step();
    }
    assert!((nodes(&w, id)[0].translation[2] - 100.0).abs() < 0.5, "held, not fallen");
    let hit = w.queries().ray([0.0, 0.0, 300.0], [0.0, 0.0, -1.0], 400.0, &Filter::default()).unwrap();
    assert!(matches!(hit.owner, Owner::Actor { form_id: 11, layer: layers::BIPED, .. }), "alive: {:?}", hit.owner);
    let spins = w.ragdoll_spins(id).unwrap();
    assert_eq!(spins.len(), 1);
    assert!(w.set_ragdoll_body_mode(id, 0, BodyMode::Limp));
    assert_eq!(w.ragdoll_body_kinematic(id, 0), Some(false));
}

#[test]
fn an_impulse_moves_only_a_dynamic_body() {
    let (mut w, id) = (ground(), 12);
    let rag = Arc::new(Ragdoll {
        bodies: vec![body("block", Shape::Box { half_extents: [10.0, 10.0, 10.0] }, 50.0, [0.0, 0.0, 100.0])],
        joints: vec![],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    w.add_living_ragdoll(&start(id, &rag, &rest));
    assert!(!w.ragdoll_impulse(id, 0, [0.0, 0.0, 100.0], [5000.0, 0.0, 0.0]), "kinematic");
    assert!(w.set_ragdoll_body_mode(id, 0, BodyMode::Powered));
    assert!(!w.ragdoll_impulse(id, 0, [0.0, 0.0, 100.0], [f32::NAN, 0.0, 0.0]));
    assert!(w.ragdoll_impulse(id, 0, [0.0, 0.0, 100.0], [5000.0, 0.0, 0.0]));
    w.step();
    let v = w.ragdoll_nodes(id).unwrap()[0].unwrap().linvel;
    assert!(v[0] > 1.0, "pushed along x: {v:?}");
    assert!(!w.ragdoll_impulse(id, 3, [0.0; 3], [1.0, 0.0, 0.0]), "no such body");
}

#[test]
fn a_living_rig_reports_its_mass_centre_and_what_it_stands_on() {
    let (mut w, id) = (ground(), 13);
    let rag = Arc::new(Ragdoll {
        bodies: vec![
            body("low", Shape::Box { half_extents: [10.0, 10.0, 10.0] }, 30.0, [0.0, 0.0, 30.0]),
            body("high", Shape::Box { half_extents: [10.0, 10.0, 10.0] }, 10.0, [0.0, 0.0, 70.0]),
        ],
        joints: vec![],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    w.add_living_ragdoll(&start(id, &rag, &rest));
    let (at, vel, mass) = w.ragdoll_mass_center(id).unwrap();
    let masses = w.ragdoll_masses(id).unwrap();
    assert!((masses.iter().sum::<f32>() - mass).abs() < 1e-3 && masses[0] > masses[1], "{masses:?}");
    assert!((at[2] - 40.0).abs() < 0.5, "weighed by mass: {at:?}");
    assert!(vel.iter().all(|v| v.abs() < 1e-3) && mass > 0.0);
    assert!(w.ragdoll_touches(id).is_empty(), "kinematic and above the ground: no touch");
    // The low block let fall onto the ground: it touches the terrain, pushed up.
    assert!(w.set_ragdoll_body_mode(id, 0, BodyMode::Limp));
    // One second: landed, its weight on the ground (a body asleep keeps its last
    // contacts' impulses).
    for _ in 0..60 {
        w.step();
    }
    let touches = w.ragdoll_touches(id);
    let ground = touches.iter().find(|t| t.body == 0 && t.other.is_none()).unwrap_or_else(|| panic!("{touches:?}"));
    assert!(ground.normal[2] > 0.9, "up from the ground: {ground:?}");
    // On the body's face, the ground's contact shell below it.
    assert!(ground.point[2] > -1.0 && ground.point[2] < 5.0 && ground.impulse > 0.0, "{ground:?}");
    assert!(w.ragdoll_mass_center(id).unwrap().0[2] < 40.0, "the low block dropped");
    assert!(w.ragdoll_mass_center(99).is_none() && w.ragdoll_touches(99).is_empty());
}

/// What [`calm_by`] judges a corpse by.
#[derive(Clone, Copy, PartialEq)]
enum Rule {
    /// The flat limits before #9261: every bone under 12 units/s and 0.6 rad/s.
    Flat,
    /// The game's calm rule, its limbs left where furniture holds them (before #8921).
    Limbs,
    /// All of it, as the game does each window.
    Game,
}

/// How long after it starts a ragdoll is calm by the game's rule (ragdoll.md §4 "Rest");
/// `None` when not within `seconds`.
fn calm_after(w: &mut PhysWorld, id: u32, hz: f32, seconds: f32) -> Option<f32> {
    calm_by(Rule::Game, w, id, hz, seconds)
}

fn calm_by(rule: Rule, w: &mut PhysWorld, id: u32, hz: f32, seconds: f32) -> Option<f32> {
    let window = (CALM_WINDOW * hz).round() as usize;
    let some = |w: &PhysWorld| nodes(w, id).into_iter().map(Some).collect::<Vec<_>>();
    let (mut prev, mut past, mut calm) = (some(w), Past::default(), 0.0);
    for i in 1..=(seconds * hz) as usize {
        w.step();
        if i % window != 0 {
            continue;
        }
        let now = some(w);
        let moved = net_motion(&prev, &now, CALM_WINDOW);
        let reach = if rule == Rule::Flat { Vec::new() } else { w.ragdoll_reach(id) };
        let nowhere = rule != Rule::Flat && past.going_nowhere(&now, CALM_WINDOW, &reach);
        if rule == Rule::Game {
            w.free_parted_limbs(id);
        }
        calm = calm_for(calm, CALM_WINDOW, all_calm(&moved, &reach), nowhere);
        prev = now;
        if calm >= CALM_TIME {
            return Some(i as f32 / hz);
        }
    }
    None
}

/// A person dropped onto flat ground comes to rest by itself (#2083): its joints hold their
/// stored friction, so a light end body (the round head, a hand) does not creep on for
/// seconds after the trunk lies still. Before, with only viscous damping on the joints,
/// the head rolled on the ground about its own axis until its twist limit and rocked there:
/// of the shipped human skeleton's 50 headless drops 7 were calm by 3 s (the time limit of
/// a corpse in a crowd), 24 with the friction [observed, ragdoll.md §4].
#[test]
fn a_dropped_person_comes_to_rest_by_itself() {
    let rag = person();
    let mut times = Vec::new();
    for k in 0..16 {
        let mut w = ground();
        let (heading, tilt) = (k as f32 * 0.83, 0.1 + 0.03 * k as f32);
        let (sh, ch) = heading.sin_cos();
        let (st, ct) = tilt.sin_cos();
        // Turned about z by the heading, then leant about x by the tilt.
        let rotation = [ch, -sh * ct, sh * st, sh, ch * ct, -ch * st, 0.0, st, ct];
        let place = Iso { translation: [100.0, 100.0, 4.0 + (k % 4) as f32 * 5.0], rotation };
        let poses: Vec<Iso> = rag.bodies.iter().map(|b| place.compose(&b.rest())).collect();
        w.add_ragdoll(&start(0x10, &rag, &poses));
        times.push(calm_after(&mut w, 0x10, 60.0, 8.0).unwrap_or(f32::INFINITY));
    }
    let by = |t: f32| times.iter().filter(|&&x| x <= t).count();
    eprintln!("calm by 3 s: {} of 16, by 4 s: {}; {times:?}", by(3.0), by(4.0));
    assert!(by(3.0) >= 10, "calm by 3 s: {} of 16 ({times:?})", by(3.0));
}

fn rot_angle(a: &Iso, b: &Iso) -> f32 {
    let trace: f32 = a.rotation.iter().zip(&b.rotation).map(|(x, y)| x * y).sum();
    ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos()
}

/// Displacement of body a's pivot from body b's pivot, split into the signed component along
/// body b's world sliding axis and the perpendicular lateral drift (game units).
fn prismatic_offset(a: &Iso, b: &Iso, j: &RagdollJoint, scale: f32, sliding_b: [f32; 3]) -> (f32, f32) {
    let pa = a.apply(j.pivot_a.map(|v| v * scale));
    let pb = b.apply(j.pivot_b.map(|v| v * scale));
    let axis = b.rotate(sliding_b);
    let d = [pa[0] - pb[0], pa[1] - pb[1], pa[2] - pb[2]];
    let along = d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2];
    let lat = [d[0] - along * axis[0], d[1] - along * axis[1], d[2] - along * axis[2]];
    let lateral = (lat[0] * lat[0] + lat[1] * lat[1] + lat[2] * lat[2]).sqrt();
    (along, lateral)
}

#[test]
fn prismatic_zero_limits_locks_rotation_and_translation() {
    use rapier3d::prelude::JointAxesMask;

    // 90 degrees about +Z: local +X -> world +Y, local -Y -> world +X, local +Z -> world +Z.
    let rot_z_90 = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let cases = [
        (
            "aligned",
            ID,
            Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 26.0, 0.0], radius: 3.0 },
            JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: 0.0, max_distance: 0.0 },
        ),
        (
            "rotated_90",
            rot_z_90,
            Shape::Capsule { a: [4.0, 0.0, 0.0], b: [26.0, 0.0, 0.0], radius: 3.0 },
            JointKind::Prismatic { sliding_a: Z, rotation_a: [0.0, -1.0, 0.0], sliding_b: Z, rotation_b: X, min_distance: 0.0, max_distance: 0.0 },
        ),
    ];

    for (label, rot_a, shape_a, kind) in cases {
        let j = joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], kind);
        let built = fnv_phys::ragdoll::joint(&j, 1.0 / 70.0, true);
        assert_eq!(built.locked_axes, JointAxesMask::LOCKED_FIXED_AXES, "{label}: zero limits must lock all 6 axes");

        let mut w = ground();
        let mut head = body("upper", shape_a, 2.0, [0.0, 25.0, 39.0]);
        head.object.node_transform.rotation = rot_a;
        let base = body("base", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]);
        let rag = Arc::new(Ragdoll { bodies: vec![head, base], joints: vec![j], problems: vec![] });
        let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
        let rel0 = rest[1].inverse().compose(&rest[0]);
        let r = w.add_ragdoll(&start(11, &rag, &rest));
        assert_eq!((r.bodies, r.joints, r.errors.len()), (2, 1, 0), "{label}");
        for _ in 0..120 {
            w.step();
        }
        let n = nodes(&w, 11);
        let gap = rag.joints[0].pivot_gap(&n[0], &n[1]);
        let rel = n[1].inverse().compose(&n[0]);
        let turn = rot_angle(&rel, &rel0);
        assert!(gap < 0.5, "{label}: pivot gap drifted to {gap}");
        assert!(turn < 0.05, "{label}: relative orientation rotated by {turn} rad");
    }
}

#[test]
fn prismatic_slides_along_axis_within_limits_without_rotating() {
    use rapier3d::prelude::JointAxesMask;

    let run = |sliding: [f32; 3], min_distance: f32, max_distance: f32, scale: f32| {
        let kind = JointKind::Prismatic { sliding_a: sliding, rotation_a: X, sliding_b: sliding, rotation_b: X, min_distance, max_distance };
        let j = joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], kind);
        let built = fnv_phys::ragdoll::joint(&j, scale / 70.0, true);
        assert_eq!(built.locked_axes, JointAxesMask::LOCKED_PRISMATIC_AXES);

        let mut w = ground();
        // Off-centre capsule puts torque on the joint so any unlocked rotation shows up immediately.
        let slider = body("slider", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 20.0, 0.0], radius: 3.0 }, 2.0, [0.0, 25.0, 39.0]);
        let base = body("base", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]);
        let rag = Arc::new(Ragdoll { bodies: vec![slider, base], joints: vec![j], problems: vec![] });
        let base_pos = [0.0, 0.0, 20.0 * scale + 4.0];
        let pivot_world = [base_pos[0], base_pos[1] + 25.0 * scale, base_pos[2] + 15.0 * scale];
        let start_nodes = [at(pivot_world), at(base_pos)];
        let rel0 = start_nodes[1].inverse().compose(&start_nodes[0]);
        let r = w.add_ragdoll(&RagdollStart { scale, ..start(12, &rag, &start_nodes) });
        assert_eq!((r.bodies, r.joints, r.errors.len()), (2, 1, 0));
        for _ in 0..120 {
            w.step();
        }
        let n = nodes(&w, 12);
        let (along, lateral) = prismatic_offset(&n[0], &n[1], &rag.joints[0], scale, sliding);
        let turn = rot_angle(&n[1].inverse().compose(&n[0]), &rel0);
        (along, lateral, turn)
    };

    // Gravity along -Z slides in the negative direction along +Z to min_distance.
    let (along_neg, lat_neg, turn_neg) = run(Z, -14.0, 0.0, 1.0);
    assert!((along_neg - (-14.0)).abs() < 0.8, "negative travel: {along_neg}");
    assert!(lat_neg < 0.5 && turn_neg < 0.05, "lateral {lat_neg}, turn {turn_neg}");

    // Flipping the sliding axis to -Z makes gravity slide in the positive direction to max_distance.
    let (along_pos, lat_pos, turn_pos) = run([0.0, 0.0, -1.0], 0.0, 14.0, 1.0);
    assert!((along_pos - 14.0).abs() < 0.8, "positive travel: {along_pos}");
    assert!(lat_pos < 0.5 && turn_pos < 0.05, "lateral {lat_pos}, turn {turn_pos}");

    // Actor scale 2.0 doubles the travel distance along the sliding axis.
    let (along_2x, lat_2x, turn_2x) = run(Z, -14.0, 0.0, 2.0);
    assert!((along_2x - (-28.0)).abs() < 1.2, "scaled travel: {along_2x}");
    assert!(lat_2x < 1.0 && turn_2x < 0.05, "scaled lateral {lat_2x}, turn {turn_2x}");
}

#[test]
fn prismatic_edge_cases_equal_nonzero_inverted_degenerate_nonfinite() {
    use rapier3d::prelude::JointAxesMask;

    let step_locked = |min_distance: f32, max_distance: f32, expected_mid: f32| {
        let kind = JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance, max_distance };
        let j = joint(0, 1, [0.0; 3], [0.0, 25.0, 15.0], kind);
        assert_eq!(fnv_phys::ragdoll::joint(&j, 1.0 / 70.0, true).locked_axes, JointAxesMask::LOCKED_FIXED_AXES);

        let mut w = ground();
        let slider = body("slider", Shape::Capsule { a: [0.0, 4.0, 0.0], b: [0.0, 20.0, 0.0], radius: 3.0 }, 2.0, [0.0, 25.0, 39.0 + expected_mid]);
        let base = body("base", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]);
        let rag = Arc::new(Ragdoll { bodies: vec![slider, base], joints: vec![j], problems: vec![] });
        let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
        let rel0 = rest[1].inverse().compose(&rest[0]);
        let r = w.add_ragdoll(&start(13, &rag, &rest));
        assert_eq!((r.bodies, r.joints, r.errors.len()), (2, 1, 0));
        for _ in 0..120 {
            w.step();
        }
        let n = nodes(&w, 13);
        assert!(n.iter().all(|p| p.translation.iter().all(|v| v.is_finite())));
        let (along, lateral) = prismatic_offset(&n[0], &n[1], &rag.joints[0], 1.0, Z);
        let turn = rot_angle(&n[1].inverse().compose(&n[0]), &rel0);
        assert!((along - expected_mid).abs() < 0.6, "locked offset {along} vs expected {expected_mid}");
        assert!(lateral < 0.5 && turn < 0.05, "lateral {lateral}, turn {turn}");
    };

    // Equal non-zero limits lock rigidly at that offset.
    step_locked(10.5, 10.5, 10.5);
    // Inverted limits lock stably at the midpoint without blowing up.
    step_locked(12.0, 4.0, 8.0);

    // Degenerate axes fall back to a ball joint.
    let zero_sliding = joint(
        0,
        1,
        [0.0; 3],
        [0.0; 3],
        JointKind::Prismatic { sliding_a: [0.0; 3], rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: 0.0, max_distance: 5.0 },
    );
    let collinear_rot = joint(
        0,
        1,
        [0.0; 3],
        [0.0; 3],
        JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: [0.0, 0.0, -3.0], min_distance: 0.0, max_distance: 5.0 },
    );
    assert_eq!(fnv_phys::ragdoll::joint(&zero_sliding, 1.0 / 70.0, true).locked_axes, JointAxesMask::LOCKED_SPHERICAL_AXES);
    assert_eq!(fnv_phys::ragdoll::joint(&collinear_rot, 1.0 / 70.0, true).locked_axes, JointAxesMask::LOCKED_SPHERICAL_AXES);

    // Non-finite limits are rejected by joint_is_finite and skipped with ConvertError::BadDimension.
    let nan_min = joint(
        0,
        1,
        [0.0; 3],
        [0.0, 25.0, 15.0],
        JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: f32::NAN, max_distance: 5.0 },
    );
    let inf_max = joint(
        0,
        1,
        [0.0; 3],
        [0.0, 25.0, 15.0],
        JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: 0.0, max_distance: f32::INFINITY },
    );
    assert!(!fnv_phys::ragdoll::joint_is_finite(&nan_min, 1.0 / 70.0));
    assert!(!fnv_phys::ragdoll::joint_is_finite(&inf_max, 1.0 / 70.0));
    assert_eq!(fnv_phys::ragdoll::joint(&nan_min, 1.0 / 70.0, true).locked_axes, JointAxesMask::LOCKED_FIXED_AXES);

    let mut w = ground();
    let rag = Arc::new(Ragdoll {
        bodies: vec![
            body("a", Shape::Sphere { radius: 4.0 }, 2.0, [0.0, 25.0, 39.0]),
            body("b", Shape::Box { half_extents: [20.0, 20.0, 20.0] }, 2000.0, [0.0, 0.0, 24.0]),
        ],
        joints: vec![nan_min, inf_max],
        problems: vec![],
    });
    let rest: Vec<Iso> = rag.bodies.iter().map(|b| b.rest()).collect();
    let r = w.add_ragdoll(&start(14, &rag, &rest));
    assert_eq!((r.bodies, r.joints), (2, 0));
    assert_eq!(r.errors, vec![ConvertError::BadDimension, ConvertError::BadDimension]);
    for _ in 0..60 {
        w.step();
    }
    assert!(nodes(&w, 14).iter().all(|n| n.translation.iter().all(|v| v.is_finite())));
}

/// A prismatic joint's sliding axis is damped, never held by the stored friction, on an
/// actor's ragdoll and a placed object's alike (ragdoll.md, Prismatic).
#[test]
fn prismatic_sliding_axis_is_damped_not_held() {
    use rapier3d::prelude::JointAxis;
    let kind = JointKind::Prismatic { sliding_a: Z, rotation_a: X, sliding_b: Z, rotation_b: X, min_distance: -1.0, max_distance: 1.0 };
    let lin_x = JointAxis::LinX as usize;
    let j = joint(0, 1, [0.0; 3], [0.0; 3], kind);
    assert_eq!(j.max_friction, 100.0);
    for friction in [true, false] {
        let built = fnv_phys::ragdoll::joint(&j, 2.0 / 70.0, friction);
        assert_eq!(built.motors[lin_x].damping, fnv_phys::ragdoll::JOINT_DAMPING, "friction {friction}");
        assert_eq!(built.motors[lin_x].max_force, f32::MAX, "friction {friction}");
    }
}

/// A small insect's corpse (made-up sizes and masses): a trunk, a head, two pairs of thin
/// legs, and light arms and antennae of two short bones each, its joints with stored
/// friction; no longer than a hand on any side.
fn insect() -> Arc<Ragdoll> {
    let cap = |a: [f32; 3], b: [f32; 3], radius: f32| Shape::Capsule { a, b, radius };
    let rag = |twist: [f32; 3], plane: [f32; 3], cone: f32| JointKind::Ragdoll { twist_a: twist, plane_a: plane, twist_b: twist, plane_b: plane, cone_max: cone, plane_min: -cone, plane_max: cone, twist_min: -0.3, twist_max: 0.3 };
    let hinge = |axis: [f32; 3], perp: [f32; 3]| JointKind::Hinge { axis_a: axis, perp_a: perp, axis_b: axis, perp_b: perp, limits: Some([-1.0, 1.0]) };
    let mut bodies = vec![
        body("trunk", cap([0.0, -7.0, 0.0], [0.0, 7.0, 0.0], 3.0), 4.0, [0.0, 0.0, 12.0]),
        body("head", Shape::Sphere { radius: 2.5 }, 0.5, [0.0, 13.0, 14.0]),
    ];
    let mut joints = vec![joint(1, 0, [0.0, -3.0, 0.0], [0.0, 10.0, 2.0], rag(Y, Z, 0.5))];
    for side in [-1.0f32, 1.0] {
        for y in [-5.0f32, 2.0] {
            let i = bodies.len();
            bodies.push(body("thigh", cap([0.0; 3], [side * 6.0, 0.0, 0.0], 0.8), 0.2, [side * 4.0, y, 12.0]));
            bodies.push(body("shin", cap([0.0; 3], [side * 1.0, 0.0, -9.0], 0.6), 0.1, [side * 11.0, y, 12.0]));
            joints.push(joint(i, 0, [0.0; 3], [side * 4.0, y, 0.0], rag([side, 0.0, 0.0], Z, 0.7)));
            joints.push(joint(i + 1, i, [0.0; 3], [side * 7.0, 0.0, 0.0], hinge(Y, Z)));
        }
        let arm = bodies.len();
        bodies.push(body("arm", cap([0.0; 3], [side, 5.0, 0.0], 0.7), 0.15, [side * 3.0, 8.0, 13.0]));
        bodies.push(body("claw", cap([0.0; 3], [0.0, 6.0, -1.0], 0.6), 0.1, [side * 4.0, 14.0, 13.0]));
        joints.push(joint(arm, 0, [0.0; 3], [side * 3.0, 8.0, 1.0], rag(Y, Z, 0.9)));
        joints.push(joint(arm + 1, arm, [0.0; 3], [side, 6.0, 0.0], hinge(X, Z)));
        let feeler = bodies.len();
        bodies.push(body("antenna 1", cap([0.0; 3], [side * 0.5, 4.0, 1.0], 0.4), 0.05, [side, 15.0, 16.0]));
        bodies.push(body("antenna 2", cap([0.0; 3], [side * 0.5, 4.0, 0.0], 0.4), 0.05, [side * 1.6, 20.0, 17.0]));
        joints.push(joint(feeler, 1, [0.0; 3], [side, 2.0, 2.0], rag(Y, Z, 0.8)));
        joints.push(joint(feeler + 1, feeler, [0.0; 3], [side * 0.6, 5.0, 1.0], rag(Y, Z, 0.8)));
    }
    Arc::new(Ragdoll { bodies, joints, problems: vec![] })
}

fn placed(rag: &Ragdoll, heading: f32, tilt: f32, to: [f32; 3]) -> Vec<Iso> {
    let ((sh, ch), (st, ct)) = (heading.sin_cos(), tilt.sin_cos());
    let place = Iso { translation: to, rotation: [ch, -sh * ct, sh * st, sh, ch * ct, -ch * st, 0.0, st, ct] };
    rag.bodies.iter().map(|b| place.compose(&b.rest())).collect()
}


/// #9261: a small insect's corpse comes to rest by itself within its 8 s, all but the odd
/// one before the settle at their end would take over (6 s). By the flat limit on the spin its antennae, claws and
/// shins, no longer than a finger, broke the calm spell again and again, and some of the
/// corpses were never calm.
#[test]
fn a_small_insects_corpse_comes_to_rest_whatever_its_antennae_do() {
    let mut never = 0;
    let mut times = Vec::new();
    for friction in [100.0f32, 5.0, 0.0] {
        let mut rag = (*insect()).clone();
        rag.joints.iter_mut().for_each(|j| j.max_friction = friction);
        let rag = Arc::new(rag);
        for scale in [1.0f32, 0.6] {
            for k in 0..16 {
                let drop = |rule: Rule| {
                    let mut w = ground();
                    let mut poses = placed(&rag, k as f32 * 0.83, 0.2 * k as f32, [100.0, 100.0, 34.0 + (k % 5) as f32 * 6.0]);
                    poses.iter_mut().for_each(|p| p.translation = p.translation.map(|v| v * scale));
                    w.add_ragdoll(&RagdollStart { scale, velocity: [40.0, 0.0, 0.0], ..start(0x10, &rag, &poses) });
                    calm_by(rule, &mut w, 0x10, 60.0, 8.0)
                };
                never += usize::from(drop(Rule::Flat).is_none());
                times.push(drop(Rule::Game).unwrap_or(f32::INFINITY));
            }
        }
    }
    times.sort_by(f32::total_cmp);
    println!("{never} of {} never calm by the flat limits; calm after {times:?}", times.len());
    assert!(never > 0, "the flat limits leave some moving, or the corpse shows nothing");
    assert!(times[times.len() - 2] < 6.0 && times[times.len() - 1] <= 8.0, "{times:?}");
}

/// [`PhysWorld::ragdoll_reach`]: from the bone to its shape's farthest point, whatever its
/// pose, at the ragdoll's scale.
#[test]
fn a_bones_reach_is_to_the_far_end_of_its_shape() {
    let rag = insect();
    for (scale, turn) in [(1.0f32, 0.0f32), (0.5, 1.2)] {
        let mut w = ground();
        let poses = placed(&rag, turn, turn, [100.0, 100.0, 60.0]);
        w.add_ragdoll(&RagdollStart { scale, ..start(0x10, &rag, &poses) });
        let reach = w.ragdoll_reach(0x10);
        // The trunk (7 and its round end of 3, either way), the head (a ball of 2.5 round
        // its bone), a thigh (from its bone out 6, and 0.8).
        for (i, far) in [(0, 10.0), (1, 2.5), (2, 6.8)] {
            assert!((reach[i] - far * scale).abs() < 0.01, "body {i} at {scale}: {reach:?}");
        }
    }
    assert!(ground().ragdoll_reach(0x10).is_empty());
}

/// A fixed box of a piece of furniture, `half` round `at`.
fn slab(w: &mut PhysWorld, id: u32, at: [f32; 3], half: [f32; 3]) {
    let o = CollisionObject {
        node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
        motion: Motion::Static, layer: layers::STATIC, mass: 0.0, friction: 0.5, restitution: 0.1,
        shape: Shape::Box { half_extents: half }.into(), shell: 0.0, material: None, wind: false,
    };
    w.add_ref(&RefPose { form_id: id, position: at, rotation: ID, scale: 1.0 }, &[o]);
}

/// A shelf against a wall at y 100: a back, four boards 12 deep, two sides.
fn shelf(w: &mut PhysWorld, z0: f32) {
    slab(w, 0x500, [100.0, 104.0, z0 + 64.0], [40.0, 1.0, 64.0]);
    for (i, z) in [4.0f32, 40.0, 76.0, 112.0].into_iter().enumerate() {
        slab(w, 0x501 + i as u32, [100.0, 92.0, z0 + z], [40.0, 12.0, 1.0]);
    }
    slab(w, 0x510, [59.0, 92.0, z0 + 64.0], [1.0, 12.0, 64.0]);
    slab(w, 0x511, [141.0, 92.0, z0 + 64.0], [1.0, 12.0, 64.0]);
}

/// The lowest point of a person's bodies.
fn lowest(w: &PhysWorld, rag: &Ragdoll) -> f32 {
    let low = |n: &Iso, of: &RagdollBody| match &*of.object.shape {
        Shape::Capsule { a, b, radius } => n.apply(*a)[2].min(n.apply(*b)[2]) - radius,
        Shape::Sphere { radius } => n.translation[2] - radius,
        s => panic!("{s:?}"),
    };
    nodes(w, 0x10).iter().zip(&rag.bodies).map(|(n, b)| low(n, b)).fold(f32::MAX, f32::min)
}

/// A room's floor that is a placed reference, not terrain, its top at `z`.
const FLOOR: u32 = 0x600;
fn floor(w: &mut PhysWorld, z: f32) {
    slab(w, FLOOR, [100.0, 100.0, z - 1.0], [2000.0, 2000.0, 1.0]);
}

/// A person killed standing against or partly in a shelf that stands on a reference's
/// floor, 200 ways: by [`Rule`], how many were calm within 8 s, how many lie with a part
/// more than 1.5 units under the floor, and how many had a body freed of the floor.
fn killed_at_a_shelf(rule: Rule) -> (usize, usize, usize) {
    let rag = person();
    let (mut calm, mut under, mut freed) = (0, 0, 0);
    for (y, push) in [(50.0f32, 60.0f32), (60.0, 60.0), (66.0, 60.0), (72.0, 60.0), (80.0, 0.0)] {
        for k in 0..40 {
            let mut w = ground();
            floor(&mut w, 200.0);
            shelf(&mut w, 200.0);
            let poses = placed(&rag, k as f32 * 1.4, 0.12 * (k % 5) as f32, [75.0 + 1.4 * k as f32, y, 202.0]);
            w.add_ragdoll(&RagdollStart { velocity: [0.0, push, 0.0], ..start(0x10, &rag, &poses) });
            calm += usize::from(calm_by(rule, &mut w, 0x10, 60.0, 8.0).is_some());
            under += usize::from(lowest(&w, &rag) < 200.0 - 1.5);
            freed += usize::from(w.ragdoll_passes(0x10).iter().any(|p| p.1 == FLOOR));
        }
    }
    (calm, under, freed)
}

/// #8921: a corpse against a shelf comes to rest. Its arms and head start across the thin
/// boards from the trunk; held apart by the board and drawn together by the joint they
/// shook, up to a tenth of a radian and more a frame, for as long as the corpse moved. The
/// floor, a reference as the shelf is, stays solid to it: no more corpses end under it
/// than with no limb freed (the fall itself drives the odd one through its thin box).
#[test]
fn a_corpse_against_a_shelf_comes_to_rest() {
    let (before, now) = (killed_at_a_shelf(Rule::Limbs), killed_at_a_shelf(Rule::Game));
    println!("of 200 (calm within 8 s, under the floor, freed of it): {before:?} with the limbs held, {now:?} with them freed");
    assert!(before.0 < 185, "some shake on while a board holds their limbs off: {before:?}");
    assert!(now.0 >= 192, "{now:?}");
    assert!(now.1 <= before.1 && now.2 == 0, "{before:?} {now:?}");
}

/// A person lying on a reference's floor with an arm on the other side of a wall, on the
/// floor too: the arm comes back through the wall and stays on the floor. Freed of all
/// that touched either body, the arm and the chest sank into the floor by up to 10 units.
#[test]
fn an_arm_behind_a_wall_is_freed_of_the_wall_and_not_the_floor() {
    let rag = person();
    for half in [4.0f32, 5.0, 6.0, 7.0] {
        for back in [1.0f32, -1.0] {
            let mut w = ground();
            floor(&mut w, 200.0);
            slab(&mut w, 0x601, [100.0 - 9.5 - half, 100.0, 240.0], [half, 200.0, 40.0]);
            let mut poses = placed(&rag, 0.0, std::f32::consts::FRAC_PI_2, [100.0, 200.0, 209.0]);
            // The left arm along the wall's other side, toward the head or the feet.
            let rotation = [0.0, back, 0.0, -back, 0.0, 0.0, 0.0, 0.0, 1.0];
            poses[8] = Iso { translation: [100.0 - 9.5 - 2.0 * half - 4.0, poses[8].translation[1], 204.0], rotation };
            poses[9] = Iso { translation: poses[8].apply([-26.0, 0.0, 0.0]), rotation };
            w.add_ragdoll(&start(0x10, &rag, &poses));
            let calm = calm_after(&mut w, 0x10, 60.0, 8.0);
            let (low, passes) = (lowest(&w, &rag) - 200.0, w.ragdoll_passes(0x10).to_vec());
            assert!(calm.is_some() && low > -0.5, "wall {half}, {back}: calm {calm:?}, {low} over the floor, {passes:?}");
            assert!(!passes.is_empty() && passes.iter().all(|&(i, r)| i != 0 && r == 0x601), "wall {half}, {back}: {passes:?}");
        }
    }
}

/// A person dropped on a reference's floor has nothing to free, and lies on it.
#[test]
fn a_corpse_on_a_floor_is_freed_of_nothing() {
    let rag = person();
    let mut w = ground();
    floor(&mut w, 60.0);
    w.add_ragdoll(&start(0x10, &rag, &placed(&rag, 0.3, 0.2, [100.0, 100.0, 70.0])));
    for i in 1..=480 {
        w.step();
        if i % 15 == 0 {
            assert_eq!(w.free_parted_limbs(0x10), 0);
        }
    }
    assert!(lowest(&w, &rag) > 59.0);
}
