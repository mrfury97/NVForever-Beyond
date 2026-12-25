use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::{
    BlendOp, CharacterInput, CharacterParams, Filter, ModGrabError, ModLayer, ModLayerKey, Owner,
    PhysParams, PhysWorld, RadialFalloff, RefPose, TetherError, TetherMode, TetherSpec,
};

fn static_box(half_extents: [f32; 3], material: Option<u32>) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: 1,
        mass: 0.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents }.into(),
        shell: 0.0,
        material,
        wind: false,
    }
}

fn dynamic_box(half_extents: [f32; 3], mass: f32) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Dynamic,
        layer: 4,
        mass,
        friction: 0.5,
        restitution: 0.1,
        shape: Shape::Box { half_extents }.into(),
        shell: 0.0,
        material: Some(7),
        wind: false,
    }
}

fn pose(id: u32, position: [f32; 3]) -> RefPose {
    RefPose {
        form_id: id,
        position,
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
    }
}

fn pose_tilted_x(id: u32, position: [f32; 3], angle_deg: f32) -> RefPose {
    let (s, c) = angle_deg.to_radians().sin_cos();
    RefPose {
        form_id: id,
        position,
        rotation: [c, 0.0, s, 0.0, 1.0, 0.0, -s, 0.0, c],
        scale: 1.0,
    }
}

#[test]
fn empty_layer_fast_path_preserves_vanilla_movement_exactly() {
    let mut w_vanilla = PhysWorld::new(PhysParams::default());
    let mut w_mod = PhysWorld::new(PhysParams::default());
    for w in [&mut w_vanilla, &mut w_mod] {
        w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([1000.0, 1000.0, 50.0], Some(1))]);
    }
    let mut a = w_vanilla.add_character(1, CharacterParams::default(), [0.0, 0.0, 2.0]);
    let mut b = w_mod.add_character(1, CharacterParams::default(), [0.0, 0.0, 2.0]);

    // Add and retire a layer on `b` to prove empty-layer state returns to exact vanilla parity.
    b.modifiers.gravity_scale.set(
        ModLayerKey::new("mod_a", "low_g"),
        ModLayer { priority: 10, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 0.25 },
    );
    assert_eq!(b.retire_owner("mod_a"), 1);
    assert!(b.modifiers.is_empty());

    for i in 0..90 {
        let input = CharacterInput {
            velocity: if i < 40 { [250.0, 0.0] } else { [0.0, 180.0] },
            jump: i == 15,
            vertical: 0.0,
            view: Some([1.0, 0.0]),
            ..Default::default()
        };
        let sa = w_vanilla.move_character(&mut a, input);
        let sb = w_mod.move_character(&mut b, input);
        w_vanilla.step();
        w_mod.step();
        assert_eq!(sa.feet.map(f32::to_bits), sb.feet.map(f32::to_bits), "step {i} feet diverged");
        assert_eq!(sa.grounded, sb.grounded);
        assert_eq!(sa.landed_speed.map(f32::to_bits), sb.landed_speed.map(f32::to_bits));
        assert_eq!(a.velocity.map(f32::to_bits), b.velocity.map(f32::to_bits));
        assert_eq!(a.vertical_speed.to_bits(), b.vertical_speed.to_bits());
    }
}

#[test]
fn layered_gravity_speed_and_air_control_fold_deterministically_and_revert() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([2000.0, 2000.0, 50.0], Some(2))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    for _ in 0..5 {
        w.move_character(&mut c, CharacterInput::default());
    }

    // Two layers on speed_multiplier: priority 0 Multiply 2.0, priority 10 Add 0.5 -> 2.5x.
    assert!(c.modifiers.speed_multiplier.set(
        ModLayerKey::new("mod_b", "boost"),
        ModLayer { priority: 10, load_ordinal: 2, weight: 1.0, mode: BlendOp::Add, value: 0.5 },
    ));
    assert!(c.modifiers.speed_multiplier.set(
        ModLayerKey::new("mod_a", "double"),
        ModLayer { priority: 0, load_ordinal: 1, weight: 1.0, mode: BlendOp::Multiply, value: 2.0 },
    ));
    assert!((c.modifiers.effective_speed_multiplier() - 2.5).abs() < 1e-5);

    let start_x = c.feet[0];
    w.move_character(&mut c, CharacterInput { velocity: [100.0, 0.0], ..Default::default() });
    let dx = c.feet[0] - start_x;
    let expected = 250.0 * w.params.dt;
    assert!((dx - expected).abs() < 0.2, "speed_multiplier did not scale walk: dx={dx} expected={expected}");

    // Low gravity (0.25x) slows falling acceleration in air.
    c.modifiers.gravity_scale.set(
        ModLayerKey::new("mod_a", "moon"),
        ModLayer { priority: 0, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 0.25 },
    );
    w.place_character(&mut c, [0.0, 0.0, 500.0]);
    w.move_character(&mut c, CharacterInput::default());
    let expected_vz = -w.params.gravity * 0.25 * w.params.dt;
    assert!((c.vertical_speed - expected_vz).abs() < 1e-2, "vz={} expected={expected_vz}", c.vertical_speed);

    // High air_control_scale lets a stationary mid-air character steer faster than vanilla 14.7 u/s.
    c.modifiers.air_control_scale.set(
        ModLayerKey::new("mod_a", "agile_air"),
        ModLayer { priority: 0, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 3.0 },
    );
    c.velocity = [0.0, 0.0];
    c.air_full = false;
    c.air_time = 1.0;
    w.move_character(&mut c, CharacterInput { velocity: [200.0, 0.0], ..Default::default() });
    assert!(c.velocity[0] > 20.0, "scaled air control should exceed vanilla 0.3 * 14.7 = 4.41: got {}", c.velocity[0]);

    // Retiring mod_a leaves only mod_b's Add +0.5 -> 1.5x speed, vanilla 1.0x gravity & air control.
    assert_eq!(c.retire_owner("mod_a"), 3);
    assert!((c.modifiers.effective_speed_multiplier() - 1.5).abs() < 1e-5);
    assert_eq!(c.modifiers.effective_gravity_scale(), 1.0);
    assert_eq!(c.modifiers.effective_air_control_scale(), 1.0);
}

#[test]
fn explicit_velocity_and_impulse_persist_across_substep_and_work_on_rigid_refs() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([1000.0, 1000.0, 50.0], Some(1))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    for _ in 0..5 {
        w.move_character(&mut c, CharacterInput::default());
    }
    assert!(c.grounded);

    // Reject non-finite inputs cleanly.
    assert!(!c.set_velocity([f32::NAN, 0.0, 0.0]));
    assert!(!c.add_impulse([0.0, f32::INFINITY, 0.0]));

    // set_velocity must not be overwritten by opposing walking input on the same substep.
    assert!(c.set_velocity([420.0, 0.0, 350.0]));
    assert_eq!(c.get_velocity(), [420.0, 0.0, 350.0]);
    let start = c.feet;
    let step = w.move_character(&mut c, CharacterInput { velocity: [-200.0, 0.0], ..Default::default() });
    assert!(!step.grounded, "upward explicit velocity should lift off ground");
    assert!(step.feet[0] > start[0] + 5.0, "explicit horizontal velocity survived walk input");
    assert!(step.feet[2] > start[2] + 4.0, "explicit upward velocity moved feet up");

    // add_impulse adds to current velocity and lifts off again cleanly.
    let before_v = c.get_velocity();
    assert!(c.add_impulse([0.0, 300.0, 200.0]));
    w.move_character(&mut c, CharacterInput::default());
    assert!(c.velocity[1] > before_v[1] + 250.0, "horizontal impulse applied: {:?}", c.velocity);
    assert!(c.vertical_speed > before_v[2] + 150.0, "vertical impulse applied: {}", c.vertical_speed);

    // Rigid ref velocity, impulse, and gravity scale APIs (placed clear of the character).
    w.add_ref(&pose(99, [300.0, 300.0, 200.0]), &[dynamic_box([10.0, 10.0, 10.0], 5.0)]);
    assert_eq!(w.set_ref_velocity_vec(99, [100.0, -50.0, 25.0]), 1);
    let rv = w.ref_velocity(99).expect("dynamic ref has velocity");
    assert!((rv[0] - 100.0).abs() < 1e-2 && (rv[1] + 50.0).abs() < 1e-2 && (rv[2] - 25.0).abs() < 1e-2);
    let dv = w.add_ref_impulse_vec(99, [0.0, 100.0, 0.0], 80.0).expect("impulse applied");
    assert!((dv - 80.0).abs() < 1e-2, "impulse clamped to max_dv=80: got {dv}");
    let rv2 = w.ref_velocity(99).unwrap();
    assert!((rv2[1] - 30.0).abs() < 1e-2, "y velocity should be -50 + 80 = 30, got {}", rv2[1]);
    assert_eq!(w.set_ref_gravity_scale(99, 0.0), 1);
    let z_before = w.ref_center(99).unwrap()[2];
    assert_eq!(w.set_ref_velocity_vec(99, [0.0, 0.0, 0.0]), 1);
    for _ in 0..10 {
        w.step();
    }
    let z_after = w.ref_center(99).unwrap()[2];
    assert!((z_after - z_before).abs() < 0.1, "zero gravity scale kept rigid ref hovering: {z_before} -> {z_after}");
}

#[test]
fn sweep_capsule_returns_distance_normal_owner_and_material() {
    let mut w = PhysWorld::new(PhysParams::default());
    // Wall spanning x in [100, 120] with material 42.
    w.add_ref(&pose(55, [110.0, 0.0, 100.0]), &[static_box([10.0, 200.0, 200.0], Some(42))]);
    let q = w.queries();
    let hit = q
        .sweep_capsule([0.0, 0.0, 0.0], [200.0, 0.0, 0.0], 20.0, 120.0, &Filter::default())
        .expect("capsule sweep should hit wall at x=100");
    assert!(matches!(hit.owner, Owner::Ref { form_id: 55, .. }));
    assert!((hit.distance - 80.0).abs() < 1.0, "expected travel ~80 (100 - radius 20), got {}", hit.distance);
    assert!(hit.normal[0] < -0.95, "normal should point -X, got {:?}", hit.normal);
    assert_eq!(hit.material, Some(42));
    // Invalid inputs rejected.
    assert!(q.sweep_capsule([f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0], 20.0, 120.0, &Filter::default()).is_none());
    assert!(q.sweep_capsule([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 40.0, 50.0, &Filter::default()).is_none());
}

#[test]
fn find_ledge_detects_climbable_ledge_and_rejects_blocked_top_or_ceiling() {
    let mut w = PhysWorld::new(PhysParams::default());
    // Ground floor at z=0.
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([1000.0, 1000.0, 50.0], Some(1))]);
    // Climbable ledge block: x in [50, 250], z in [0, 90] (height 90 units).
    w.add_ref(&pose(20, [150.0, 0.0, 45.0]), &[static_box([100.0, 200.0, 45.0], Some(9))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    for _ in 0..5 {
        w.move_character(&mut c, CharacterInput::default());
    }

    let hit = w
        .find_ledge(&c, [1.0, 0.0], 120.0, 90.0, None)
        .expect("should detect climbable 90-unit ledge ahead");
    assert!(matches!(hit.owner, Owner::Ref { form_id: 20, .. }));
    assert!(hit.surface_normal[2] > 0.95);
    assert!((hit.ledge_height - 90.0).abs() < 3.0, "ledge height ~90, got {}", hit.ledge_height);
    assert_eq!(hit.material, Some(9));
    assert!(hit.target_point[0] > 50.0, "target point stands on ledge top: {:?}", hit.target_point);

    // Add a low blocker on top of the ledge so the character cannot stand there -> must reject!
    w.add_ref(&pose(21, [150.0, 0.0, 160.0]), &[static_box([100.0, 200.0, 30.0], Some(3))]);
    assert!(
        w.find_ledge(&c, [1.0, 0.0], 120.0, 90.0, None).is_none(),
        "blocked landing room on top of ledge must be rejected"
    );
    w.remove_ref(21);

    // Add a low ceiling right above the character's head -> stage 2 upper clearance rejects!
    w.add_ref(&pose(22, [0.0, 0.0, 140.0]), &[static_box([40.0, 200.0, 5.0], Some(4))]);
    assert!(
        w.find_ledge(&c, [1.0, 0.0], 120.0, 90.0, None).is_none(),
        "low overhead ceiling must reject ledge mantle"
    );
}

#[test]
fn ground_info_publishes_slope_material_and_wall_contact_normal() {
    let mut w = PhysWorld::new(PhysParams::default());
    // 25-degree tilted ramp with material 17.
    w.add_ref(&pose_tilted_x(30, [0.0, 0.0, -50.0], 25.0), &[static_box([500.0, 500.0, 50.0], Some(17))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 50.0]);
    // Unmodded default (`track_ground_info == false`): skips extra material lookups.
    for _ in 0..40 {
        w.move_character(&mut c, CharacterInput::default());
    }
    assert!(c.ground_info().grounded);
    assert_eq!(c.ground_info().surface_material, None, "unmodded character must skip material lookup");

    // Enabling `track_ground_info` publishes exact slope angle and surface material.
    c.set_track_ground_info(true);
    w.move_character(&mut c, CharacterInput::default());
    let gi = c.ground_info();
    assert!(gi.grounded);
    assert!((gi.slope_angle_deg - 25.0).abs() < 2.0, "expected ~25 deg slope, got {}", gi.slope_angle_deg);
    assert_eq!(gi.surface_material, Some(17));
    assert!(gi.wall_contact_normal.is_none(), "no wall touched on open ramp");

    // Flat world with a vertical wall at x=40; walk into it to publish wall_contact_normal.
    let mut w2 = PhysWorld::new(PhysParams::default());
    w2.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([500.0, 500.0, 50.0], Some(5))]);
    w2.add_ref(&pose(11, [60.0, 0.0, 100.0]), &[static_box([20.0, 200.0, 100.0], Some(8))]);
    let mut c2 = w2.add_character(2, CharacterParams::default(), [0.0, 0.0, 1.0]);
    c2.set_track_ground_info(true);
    for _ in 0..5 {
        w2.move_character(&mut c2, CharacterInput::default());
    }
    let mut wall_seen = None;
    for _ in 0..20 {
        w2.move_character(&mut c2, CharacterInput { velocity: [250.0, 0.0], ..Default::default() });
        if let Some(n) = c2.ground_info().wall_contact_normal {
            wall_seen = Some(n);
            break;
        }
    }
    let n = wall_seen.expect("pressing into wall at x=40 should publish wall_contact_normal");
    assert!(n[0] < -0.9, "wall normal should point -X, got {n:?}");
}

#[test]
fn tether_pendulum_and_spring_physics_behave_accurately_and_sweep_collisions() {
    // 1. Validation rejects degenerate / NaN specs.
    assert_eq!(
        TetherSpec::new("", [0.0, 0.0, 500.0], 200.0, 10.0, 2.0, TetherMode::Pendulum, 90.0),
        Err(TetherError::EmptyOwner)
    );
    assert_eq!(
        TetherSpec::new("web", [f32::NAN, 0.0, 500.0], 200.0, 10.0, 2.0, TetherMode::Pendulum, 90.0),
        Err(TetherError::NonFinite)
    );
    assert_eq!(
        TetherSpec::new("web", [0.0, 0.0, 500.0], 0.0, 10.0, 2.0, TetherMode::Pendulum, 90.0),
        Err(TetherError::InvalidLength)
    );

    // 2. Pendulum swing: anchored at (0, 0, 1000) with rest_length=300; actor starts at
    //    (300, 0, 1000 - attach_height) with downward/tangential velocity -> swings through bottom!
    let mut w = PhysWorld::new(PhysParams::default());
    let mut c = w.add_character(1, CharacterParams::default(), [300.0, 0.0, 910.0]);
    let attach_h = 90.0;
    let anchor = [0.0, 0.0, 1000.0];
    let rest_len = 300.0;
    let spec = TetherSpec::new("web_mod", anchor, rest_len, 4.0, 0.5, TetherMode::Pendulum, attach_h).unwrap();
    c.attach_tether(spec).unwrap();
    c.set_velocity([0.0, 0.0, -350.0]);

    for _ in 0..90 {
        w.move_character(&mut c, CharacterInput::default());
        w.step();
    }
    let state = c.tether_state().expect("tether still attached");
    assert_eq!(state.committed_anchor_pos, anchor);
    assert!(
        state.current_length <= rest_len + 25.0,
        "pendulum must hold near rest_length {rest_len}, got {}",
        state.current_length
    );
    assert!(
        c.feet[0] < 100.0,
        "pendulum should have swung inward along -X from x=300, feet={:?}",
        c.feet
    );
    assert!(
        c.feet[2] > 550.0,
        "pendulum should not free-fall past rope bottom (z ~610), feet={:?}",
        c.feet
    );

    // 3. Slack tether (dist < rest_length) exerts zero tension.
    let mut w_slack = PhysWorld::new(PhysParams::default());
    let mut c_slack = w_slack.add_character(2, CharacterParams::default(), [0.0, 0.0, 900.0]);
    let mut c_free = w_slack.add_character(3, CharacterParams::default(), [500.0, 0.0, 900.0]);
    let slack_spec = TetherSpec::new("web_mod", [0.0, 0.0, 1000.0], 500.0, 20.0, 5.0, TetherMode::Spring, 90.0).unwrap();
    c_slack.attach_tether(slack_spec).unwrap();
    w_slack.move_character(&mut c_slack, CharacterInput::default());
    w_slack.move_character(&mut c_free, CharacterInput::default());
    assert!(!c_slack.tether_state().unwrap().taut);
    assert!((c_slack.feet[2] - c_free.feet[2]).abs() < 1e-4, "slack tether must not pull");

    // 4. Taut Spring mode pulls upward toward anchor above.
    let mut w_spring = PhysWorld::new(PhysParams::default());
    let mut c_spring = w_spring.add_character(4, CharacterParams::default(), [0.0, 0.0, 400.0]);
    let spring_spec = TetherSpec::new("web_mod", [0.0, 0.0, 1000.0], 200.0, 15.0, 2.0, TetherMode::Spring, 90.0).unwrap();
    c_spring.attach_tether(spring_spec).unwrap();
    for _ in 0..10 {
        w_spring.move_character(&mut c_spring, CharacterInput::default());
    }
    assert!(c_spring.tether_state().unwrap().taut);
    assert!(c_spring.vertical_speed > 0.0, "taut spring above should pull actor upward: vz={}", c_spring.vertical_speed);

    // 5. Collision-swept pendulum correction never teleports through a blocking wall.
    let mut w_wall = PhysWorld::new(PhysParams::default());
    // Solid wall at x in [50, 70] blocking direct path from x=200 to anchor at x=-200.
    w_wall.add_ref(&pose(77, [60.0, 0.0, 500.0]), &[static_box([10.0, 400.0, 400.0], Some(1))]);
    let mut c_wall = w_wall.add_character(5, CharacterParams::default(), [200.0, 0.0, 410.0]);
    let wall_spec = TetherSpec::new("web_mod", [-200.0, 0.0, 500.0], 100.0, 10.0, 1.0, TetherMode::Pendulum, 90.0).unwrap();
    c_wall.attach_tether(wall_spec).unwrap();
    for _ in 0..30 {
        w_wall.move_character(&mut c_wall, CharacterInput::default());
        w_wall.step();
    }
    assert!(
        c_wall.feet[0] >= 70.0 + c_wall.params.radius - 2.0,
        "pendulum correction must stop at wall x=70+radius, not tunnel through: feet={:?}",
        c_wall.feet
    );

    // 6. Owner retirement cleanly detaches tether.
    assert_eq!(c_wall.retire_owner("other_mod"), 0);
    assert!(c_wall.tether_state().is_some());
    assert_eq!(c_wall.retire_owner("web_mod"), 1);
    assert!(c_wall.tether_state().is_none());
}

#[test]
fn friction_scale_enables_ice_glide_and_downhill_slides_and_reverts_cleanly() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([2000.0, 2000.0, 50.0], Some(1))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    for _ in 0..5 {
        w.move_character(&mut c, CharacterInput::default());
    }

    // Build up walking velocity, then drop friction to 0.0 (ice) and release movement keys.
    w.move_character(&mut c, CharacterInput { velocity: [300.0, 0.0], ..Default::default() });
    assert!(c.velocity[0] > 250.0);
    assert!(c.modifiers.friction_scale.set(
        ModLayerKey::new("ice_mod", "skate"),
        ModLayer { priority: 10, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 0.0 },
    ));
    let x_before = c.feet[0];
    for _ in 0..10 {
        w.move_character(&mut c, CharacterInput::default());
    }
    assert!(
        c.feet[0] > x_before + 30.0 && c.velocity[0] > 250.0,
        "zero friction must preserve momentum on release: dx={}, vx={}",
        c.feet[0] - x_before,
        c.velocity[0]
    );

    // Owner retirement immediately reverts to vanilla full traction (stops on first step).
    assert_eq!(c.retire_owner("ice_mod"), 1);
    w.move_character(&mut c, CharacterInput::default());
    assert!(c.velocity[0].abs() < 1e-2, "vanilla traction stops immediately: vx={}", c.velocity[0]);

    // Low friction on a 25-degree slope accelerates downhill (downhill slide).
    let mut w_ramp = PhysWorld::new(PhysParams::default());
    w_ramp.add_ref(&pose_tilted_x(30, [0.0, 0.0, -50.0], 25.0), &[static_box([1000.0, 1000.0, 50.0], Some(1))]);
    let mut s = w_ramp.add_character(2, CharacterParams::default(), [0.0, 0.0, 50.0]);
    for _ in 0..35 {
        w_ramp.move_character(&mut s, CharacterInput::default());
    }
    assert!(s.grounded);
    s.modifiers.friction_scale.set(
        ModLayerKey::new("slide_mod", "downhill"),
        ModLayer { priority: 10, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 0.05 },
    );
    let ramp_x0 = s.feet[0];
    for _ in 0..30 {
        w_ramp.move_character(&mut s, CharacterInput::default());
    }
    assert!(
        (s.feet[0] - ramp_x0).abs() > 20.0 && s.velocity[0].hypot(s.velocity[1]) > 50.0,
        "low-friction downhill slide should gain downhill speed: dx={}, speed={}",
        s.feet[0] - ramp_x0,
        s.velocity[0].hypot(s.velocity[1])
    );
}

#[test]
fn air_drag_and_glide_lift_damp_velocity_cap_sink_and_glide_forward() {
    let mut w_free = PhysWorld::new(PhysParams::default());
    let mut w_glide = PhysWorld::new(PhysParams::default());
    let mut c_free = w_free.add_character(1, CharacterParams::default(), [0.0, 0.0, 2000.0]);
    let mut c_glide = w_glide.add_character(1, CharacterParams::default(), [0.0, 0.0, 2000.0]);

    c_glide.modifiers.air_drag.set(
        ModLayerKey::new("glider", "drag"),
        ModLayer { priority: 0, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 0.8 },
    );
    c_glide.modifiers.glide_lift.set(
        ModLayerKey::new("glider", "lift"),
        ModLayer { priority: 0, load_ordinal: 1, weight: 1.0, mode: BlendOp::Override, value: 1.0 },
    );

    for _ in 0..60 {
        let input = CharacterInput { view: Some([1.0, 0.0]), ..Default::default() };
        w_free.move_character(&mut c_free, input);
        w_glide.move_character(&mut c_glide, input);
    }
    assert!(
        c_glide.feet[2] > c_free.feet[2] + 150.0,
        "paraglider must descend far slower than free fall: glide_z={} free_z={}",
        c_glide.feet[2],
        c_free.feet[2]
    );
    assert!(
        c_glide.vertical_speed > -140.0,
        "paraglider sink speed should be gently capped: vz={}",
        c_glide.vertical_speed
    );
    assert!(
        c_glide.feet[0] > 100.0,
        "glide_lift should produce forward glide distance along view: x={}",
        c_glide.feet[0]
    );
}

#[test]
fn radial_impulse_pushes_rigid_refs_and_characters_with_falloff_and_lift() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([2000.0, 2000.0, 50.0], Some(1))]);
    // Near box at x=50, far box at x=150, out-of-range box at x=400.
    w.add_ref(&pose(101, [50.0, 0.0, 40.0]), &[dynamic_box([10.0, 10.0, 10.0], 2.0)]);
    w.add_ref(&pose(102, [150.0, 0.0, 40.0]), &[dynamic_box([10.0, 10.0, 10.0], 2.0)]);
    w.add_ref(&pose(103, [400.0, 0.0, 40.0]), &[dynamic_box([10.0, 10.0, 10.0], 2.0)]);
    let mut c = w.add_character(1, CharacterParams::default(), [-80.0, 0.0, 1.0]);
    for _ in 0..5 {
        w.move_character(&mut c, CharacterInput::default());
    }

    // Non-finite inputs are no-ops.
    let bad = w.apply_radial_impulse([f32::NAN, 0.0, 0.0], 250.0, 1000.0, RadialFalloff::Linear, 150.0, None);
    assert_eq!(bad.rigid_bodies_hit, 0);

    let report = w.apply_radial_impulse(
        [0.0, 0.0, 40.0],
        250.0,
        2000.0,
        RadialFalloff::Linear,
        220.0,
        Some(&mut [&mut c]),
    );
    assert_eq!(report.rigid_bodies_hit, 2, "only boxes within radius 250 hit");
    assert_eq!(report.characters_hit, 1, "character within radius 250 hit");

    let v_near = w.ref_velocity(101).unwrap();
    let v_far = w.ref_velocity(102).unwrap();
    let v_out = w.ref_velocity(103).unwrap();
    assert!(v_near[0] > v_far[0] && v_far[0] > 50.0, "linear falloff: near={} far={}", v_near[0], v_far[0]);
    assert!(v_near[2] > 100.0, "upward lift applied to near box: vz={}", v_near[2]);
    assert!(v_out[0].abs() < 1e-3, "box outside radius unaffected: {:?}", v_out);

    let cv = c.get_velocity();
    assert!(cv[0] < -10.0 && cv[2] > 80.0, "character pushed radially (-X) and lifted (+Z): {cv:?}");
}

#[test]
fn spring_damped_grab_holds_moves_throws_and_retires_cleanly() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([2000.0, 2000.0, 50.0], Some(1))]);
    w.add_ref(&pose(200, [0.0, 0.0, 100.0]), &[dynamic_box([10.0, 10.0, 10.0], 5.0)]);

    // Validation & non-dynamic rejection.
    assert_eq!(w.grab_ref("", 200, [0.0, 0.0, 150.0], 12.0, 10.0), Err(ModGrabError::EmptyOwner));
    assert_eq!(w.grab_ref("gg", 10, [0.0, 0.0, 150.0], 12.0, 10.0), Err(ModGrabError::NoDynamicBody));
    assert_eq!(w.grab_ref("gg", 200, [f32::NAN, 0.0, 150.0], 12.0, 10.0), Err(ModGrabError::NonFinite));

    // Grab box and hold it at (0, 0, 220) against gravity for 60 fixed steps.
    let h = w.grab_ref("gg", 200, [0.0, 0.0, 220.0], 12.0, 10.0).unwrap();
    assert_eq!(w.mod_grab_count(), 1);
    for _ in 0..60 {
        w.step();
    }
    let pos = w.ref_center(200).unwrap();
    assert!(
        (pos[2] - 220.0).abs() < 15.0,
        "spring-damped grab hold must suspend crate near z=220 against gravity, got {pos:?}"
    );

    // Move hold point horizontally to (120, 0, 220).
    assert!(w.update_grab("gg", h, [120.0, 0.0, 220.0]).unwrap());
    assert!(!w.update_grab("other_mod", h, [999.0, 0.0, 220.0]).unwrap(), "wrong owner cannot hijack grab");
    for _ in 0..60 {
        w.step();
    }
    let pos2 = w.ref_center(200).unwrap();
    assert!(pos2[0] > 95.0 && (pos2[2] - 220.0).abs() < 15.0, "crate tracked updated hold_point: {pos2:?}");

    // Release with throw impulse punts crate forward!
    assert!(!w.release_grab("other_mod", h, Some([900.0, 0.0, 0.0])), "wrong owner cannot release");
    assert!(w.release_grab("gg", h, Some([800.0, 0.0, 120.0])));
    assert_eq!(w.mod_grab_count(), 0);
    let thrown_v = w.ref_velocity(200).unwrap();
    assert!(thrown_v[0] > 700.0, "throw impulse launched crate: {thrown_v:?}");

    // Owner retirement releases any active grabs automatically.
    let _h2 = w.grab_ref("gg", 200, [0.0, 0.0, 220.0], 12.0, 10.0).unwrap();
    assert_eq!(w.retire_grab_owner("gg"), 1);
    assert_eq!(w.mod_grab_count(), 0);
}

#[test]
fn velocity_and_impulse_clamping_prevents_f32_overflow_on_characters_and_refs() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([5000.0, 5000.0, 50.0], Some(1))]);
    w.add_ref(&pose(300, [500.0, 500.0, 100.0]), &[dynamic_box([10.0, 10.0, 10.0], 5.0)]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 50.0]);

    // Repeated 3e38 impulses must stay finite and bounded to MAX_CHAR_SPEED (never Inf/NaN!).
    assert!(c.add_impulse([3e38, 0.0, 0.0]));
    assert!(c.add_impulse([3e38, 3e38, 3e38]));
    let v = c.get_velocity();
    assert!(v.iter().all(|x| x.is_finite()), "summed huge impulses must remain finite: {v:?}");
    let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    assert!(
        speed <= fnv_phys::movement_mod::MAX_CHAR_SPEED + 1e-2,
        "character velocity must be clamped to MAX_CHAR_SPEED, got {speed}"
    );
    w.move_character(&mut c, CharacterInput::default());
    assert!(c.feet.iter().all(|x| x.is_finite()), "character feet stayed finite after step: {:?}", c.feet);
    assert!(c.get_velocity().iter().all(|x| x.is_finite()));

    // set_velocity with huge finite vector also clamps cleanly.
    assert!(c.set_velocity([3e38, -3e38, 3e38]));
    let v2 = c.get_velocity();
    let speed2 = (v2[0] * v2[0] + v2[1] * v2[1] + v2[2] * v2[2]).sqrt();
    assert!(v2.iter().all(|x| x.is_finite()) && speed2 <= fnv_phys::movement_mod::MAX_CHAR_SPEED + 1e-2);

    // Rigid ref set_ref_velocity_vec and repeated add_ref_impulse_vec stay bounded and finite.
    assert_eq!(w.set_ref_velocity_vec(300, [3e38, 0.0, 3e38]), 1);
    let rv = w.ref_velocity(300).unwrap();
    let rspeed = (rv[0] * rv[0] + rv[1] * rv[1] + rv[2] * rv[2]).sqrt();
    assert!(rv.iter().all(|x| x.is_finite()) && rspeed <= fnv_phys::movement_mod::MAX_CHAR_SPEED + 1e-1, "rv={rv:?}");
    for _ in 0..5 {
        assert!(w.add_ref_impulse_vec(300, [3e38, 3e38, 0.0], 3e38).is_some());
    }
    let rv2 = w.ref_velocity(300).unwrap();
    let rspeed2 = (rv2[0] * rv2[0] + rv2[1] * rv2[1] + rv2[2] * rv2[2]).sqrt();
    assert!(rv2.iter().all(|x| x.is_finite()) && rspeed2 <= fnv_phys::movement_mod::MAX_CHAR_SPEED + 1e-1, "rv2={rv2:?}");
    w.step();
    assert!(w.ref_center(300).unwrap().iter().all(|x| x.is_finite()));
}

#[test]
fn pendulum_free_swing_conserves_energy_without_pullback_velocity_injection() {
    let mut w = PhysWorld::new(PhysParams::default());
    let g = w.params.gravity;
    let attach_h = 90.0;
    let anchor = [0.0, 0.0, 2000.0];
    let rest_len = 300.0;
    // Start slightly stretched beyond rest_len (by 12u) so positional pull-back fires on step 1!
    let start_attach_x = rest_len + 12.0;
    let mut c = w.add_character(1, CharacterParams::default(), [start_attach_x, 0.0, anchor[2] - attach_h]);
    let spec = TetherSpec::new("web_mod", anchor, rest_len, 0.0, 0.0, TetherMode::Pendulum, attach_h).unwrap();
    c.attach_tether(spec).unwrap();

    // Mechanical energy per unit mass: E = 0.5 * v^2 + g * (attach_z - bottom_z)
    let bottom_z = anchor[2] - rest_len;
    let initial_attach_z = c.feet[2] + attach_h;
    let initial_energy = g * (initial_attach_z - bottom_z);

    let mut max_energy = initial_energy;
    let mut max_inward_radial = 0.0f32;
    let mut max_outward_radial = 0.0f32;
    let mut max_speed = 0.0f32;
    let mut min_x = c.feet[0];

    for step_idx in 0..90 {
        w.move_character(&mut c, CharacterInput::default());
        let attach = [c.feet[0], c.feet[1], c.feet[2] + attach_h];
        let v = c.get_velocity();
        let speed_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        let speed = speed_sq.sqrt();
        if speed > max_speed {
            max_speed = speed;
        }
        let energy = 0.5 * speed_sq + g * (attach[2] - bottom_z);
        if energy > max_energy {
            max_energy = energy;
        }
        let to_anchor = [anchor[0] - attach[0], anchor[1] - attach[1], anchor[2] - attach[2]];
        let dist = (to_anchor[0] * to_anchor[0] + to_anchor[1] * to_anchor[1] + to_anchor[2] * to_anchor[2]).sqrt();
        if dist > 1e-3 {
            let v_in = (v[0] * to_anchor[0] + v[1] * to_anchor[1] + v[2] * to_anchor[2]) / dist;
            if step_idx == 0 {
                // Step 1 pulls back 12u of stretch; without the fix this injected ~720 u/s inward!
                assert!(
                    v_in.abs() < 5.0,
                    "positional pull-back must NOT inject inward velocity on step 1: v_in={v_in:.2}"
                );
            }
            if v_in > max_inward_radial {
                max_inward_radial = v_in;
            }
            let v_out = (-v_in).max(0.0);
            if v_out > max_outward_radial {
                max_outward_radial = v_out;
            }
        }
        if c.feet[0] < min_x {
            min_x = c.feet[0];
        }
    }

    assert!(min_x < -100.0, "pendulum must actually swing past bottom to -X, min_x={min_x}");
    assert!(
        max_energy <= initial_energy * 1.12,
        "pendulum must not gain artificial energy from positional pull-back: initial={initial_energy:.1}, max={max_energy:.1}"
    );
    assert!(
        max_inward_radial < 10.0,
        "pendulum must not bounce inward from positional pull-back: max_inward={max_inward_radial:.2}"
    );
    // At step end, moving tangentially by `v * dt` rotates the rope vector by `v * dt / r`,
    // yielding a bounded geometric chord projection `v^2 * dt / r`; verify it never grows past that!
    let chord_bound = (max_speed * max_speed * w.params.dt / rest_len) * 1.5 + 5.0;
    assert!(
        max_outward_radial <= chord_bound,
        "outward radial velocity exceeded single-step chord bound: max_outward={max_outward_radial:.2}, bound={chord_bound:.2}"
    );
}

#[test]
fn sweep_capsule_and_find_ledge_reject_unbounded_inputs() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([500.0, 500.0, 50.0], Some(1))]);
    let c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    assert!(w.find_ledge(&c, [1.0, 0.0], 1500.0, 90.0, None).is_none());
    assert!(w.find_ledge(&c, [1.0, 0.0], 90.0, 1500.0, None).is_none());
    assert!(w.queries().sweep_capsule([0.0, 0.0, 10.0], [100.0, 0.0, 10.0], 600.0, 1500.0, &Filter::default()).is_none());
    assert!(w.queries().sweep_capsule([0.0, 0.0, 10.0], [200_000.0, 0.0, 10.0], 20.0, 100.0, &Filter::default()).is_none());
}

/// A character launched up by a mod's velocity falls back along its arc: the controller
/// does not take the launch for walking off a ledge and pull it down onto the ground it
/// left once it falls within a step's height of it (a skateboard's ollie lost the last
/// third of its fall in one step, #8100).
#[test]
fn a_mod_launch_falls_its_whole_arc_without_a_step_down_snap() {
    let mut w = PhysWorld::new(PhysParams::default());
    w.add_ref(&pose(10, [0.0, 0.0, -50.0]), &[static_box([5000.0, 5000.0, 50.0], Some(1))]);
    let mut c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    for _ in 0..10 {
        w.move_character(&mut c, CharacterInput::default());
    }
    assert!(c.grounded);
    let ground = c.feet[2];
    assert!(c.set_velocity([200.0, 0.0, 220.0]));
    let mut last = c.feet[2];
    let mut top = last;
    let mut worst_drop = 0.0f32;
    for _ in 0..120 {
        let step = w.move_character(&mut c, CharacterInput::default());
        let z = step.feet[2];
        top = top.max(z);
        worst_drop = worst_drop.max(last - z);
        last = z;
        if step.grounded && z <= ground + 0.5 && top > ground + 10.0 {
            break;
        }
    }
    assert!(top > ground + 20.0, "the launch rose: top {top}, ground {ground}");
    assert!((last - ground).abs() < 1.0, "landed back on the ground: {last} vs {ground}");
    // Falling from ~25 units the speed is under 250 units/s: under 5 units a step.
    assert!(worst_drop < 6.0, "no snap down in one step: worst drop {worst_drop}");
}
