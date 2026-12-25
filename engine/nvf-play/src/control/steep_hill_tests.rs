/// Compass heading of uphill is 0 on [`hill`].
const UPHILL: f32 = 0.0;

/// The player on a made-up plane slope of 46°, uphill to the north (a cell of terrain),
/// third person with Toggle POV held, the head as the drawn body's.
fn hill() -> App {
    let mut app = app();
    let grade = 46f32.to_radians().tan();
    let mut heights = [0.0; 33 * 33];
    for (i, h) in heights.iter_mut().enumerate() {
        *h = (i / 33) as f32 * 128.0 * grade;
    }
    let mut phys = PhysState::default();
    phys.world.add_terrain((0, 0), &heights);
    phys.world.update_queries();
    let feet = [2048.0, 2048.0, 2048.0 * grade];
    app.insert_resource(phys)
        .insert_resource(Player { heading: UPHILL, pitch: 0.0, eye_height: 118.0, feet, body_eye: None, body_view: None, placed: None })
        .insert_resource(BodyView { pivot: Some([feet[0], feet[1], feet[2] + 123.0]) })
        .add_systems(Update, place_camera.after(read_controls));
    app.world_mut().spawn((Transform::default(), PlayerCamera));
    let mut c = app.world_mut().resource_mut::<PlayerControl>();
    c.pov = Pov::Third;
    // The original's distance with Toggle POV held.
    c.distance = 126.0;
    c.orbit.held = true;
    app
}

/// The camera circled `yaw` round and tilted `pitch`: its place from the player's feet.
fn circled(app: &mut App, yaw: f32, pitch: f32) -> Vec3 {
    let mut c = app.world_mut().resource_mut::<PlayerControl>();
    (c.orbit.yaw, c.orbit.pitch) = (yaw.to_radians(), pitch.to_radians());
    app.update();
    let mut q = app.world_mut().query_filtered::<&Transform, With<PlayerCamera>>();
    let at = space::to_game(q.single(app.world()).unwrap().translation);
    let feet = app.world().resource::<Player>().feet;
    Vec3::new(at[0] - feet[0], at[1] - feet[1], at[2] - feet[2])
}

/// #6043: circled into a steep hill, the camera comes nearer along its line, as the original's
/// does (controls.md §3.1). From the point the original's turns around, 117.7 above the feet:
/// with a level view about the original's 100 straight uphill and all of its distance 40° to
/// the side; tilted low, nearer. The slope here is a plane, the original's hill is not, so the
/// nearest distance and the gap to the slope are ours, not the original's (85, and 9.5 to 12).
#[test]
fn the_camera_circled_into_a_steep_hill_keeps_most_of_its_distance() {
    let mut app = hill();
    let from = |v: Vec3| (v - Vec3::Z * 117.7).length();
    // Square to the slope.
    let gap = |v: Vec3| (v.z - v.y * 46f32.to_radians().tan()) * 46f32.to_radians().cos();
    let level = circled(&mut app, 180.0, 0.0);
    assert!((from(level) - 100.5).abs() < 4.0, "straight uphill: {level}");
    assert!((level.z - 113.0).abs() < 0.1, "at an unchanged height: {level}");
    for side in [140.0, 220.0] {
        let v = circled(&mut app, side, 0.0);
        assert!((from(v) - 126.0).abs() < 1.0, "40° off uphill: {v}");
    }
    let mut before = level.z;
    let mut nearest = f32::MAX;
    for tilt in 0..=89 {
        let v = circled(&mut app, 180.0, tilt as f32);
        assert!(gap(v) > 5.5 && gap(v) < 8.5, "{tilt}°: {} off the slope at {v}", gap(v));
        assert!(v.z <= before, "{tilt}°: down the slope: {v}");
        (before, nearest) = (v.z, nearest.min(from(v)));
    }
    assert!((nearest - 73.9).abs() < 1.0, "nearest: {nearest}");
}
