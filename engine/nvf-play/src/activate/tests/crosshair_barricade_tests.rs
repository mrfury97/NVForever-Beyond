//! #9056: a door standing behind boards nailed across its doorway is not picked through
//! them (`pick::door_behind`), while a door behind a building's own face still is
//! (#1339). The boards and the building are an unnamed activator here: collision the
//! player cannot activate, with a render box of its own.
use super::*;

/// A render entity of `form_id`: a box of half size `half` centred at game point `at`.
fn visual_sized(app: &mut App, form_id: u32, at: [f32; 3], half: f32) {
    let aabb = Aabb { center: Vec3::ZERO.into(), half_extents: Vec3::splat(half).into() };
    let gt = GlobalTransform::from_translation(space::to_bevy(at));
    app.world_mut().spawn((RefVisual(form_id), aabb, gt, InheritedVisibility::VISIBLE, Visibility::Inherited));
}

/// A thin collision slab of `id` across the view at `x` (2 units thick).
fn slab(app: &mut App, id: u32, x: f32) {
    let obj = CollisionObject { shape: Shape::Box { half_extents: [1.0, 40.0, 40.0] }.into(), ..boxed(1.0) };
    let pose = RefPose { form_id: id, position: [x, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
    app.world_mut().resource_mut::<PhysState>().world.add_ref(&pose, &[obj]);
}

/// The player at the origin looking east: boards hit at 80, their box 78-84 along the
/// ray, and the door's slab hit at 94, within `DOOR_SLACK` behind them.
#[test]
fn a_door_behind_boards_is_not_the_target() {
    let mut app = scene(&[]);
    slab(&mut app, TRIGGER_REF, 81.0);
    visual_sized(&mut app, TRIGGER_REF, [81.0, 0.0, 100.0], 3.0);
    slab(&mut app, DOOR_REF, 95.0);
    app.update();
    assert_eq!(target(&app), None);
}

/// The same face at 80, but the building's box runs from 60 to 140 and encloses the
/// door: the door is the target, as at the Nipton town hall (#1339).
#[test]
fn a_door_inside_a_building_s_box_is_still_the_target() {
    let mut app = scene(&[]);
    slab(&mut app, TRIGGER_REF, 81.0);
    visual_sized(&mut app, TRIGGER_REF, [100.0, 0.0, 100.0], 40.0);
    slab(&mut app, DOOR_REF, 95.0);
    app.update();
    assert_eq!(target(&app), Some((DOOR_REF, Source::Collision)));
}
