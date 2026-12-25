//! Room for a body larger than its character (issue #9290, physics.md §6.8.2) on hand-built
//! collision (no game data).

use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::*;

fn block(w: &mut PhysWorld, form_id: u32, position: [f32; 3], half_extents: [f32; 3]) {
    let object = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: 1,
        mass: 10.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    w.add_ref(&RefPose { form_id, position, rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[object]);
}

/// A floor at z = 0; a roof `under` units over it past x = 200; a corridor along y between
/// walls 90 apart, about x = -200.
fn world(under: f32) -> (PhysWorld, Character) {
    let mut w = PhysWorld::new(PhysParams::default());
    block(&mut w, 1, [0.0, 0.0, -10.0], [2000.0, 2000.0, 10.0]);
    block(&mut w, 2, [400.0, 0.0, under + 50.0], [200.0, 500.0, 50.0]);
    block(&mut w, 3, [-255.0, 0.0, 150.0], [10.0, 500.0, 150.0]);
    block(&mut w, 4, [-145.0, 0.0, 150.0], [10.0, 500.0, 150.0]);
    let c = w.add_character(1, CharacterParams::default(), [0.0, 0.0, 1.0]);
    (w, c)
}

#[test]
fn a_roof_over_the_character_and_under_the_body_leaves_no_room() {
    let (mut w, c) = world(140.0);
    let under = [400.0, 0.0, 0.0];
    assert!(w.character_spot(&c, under).is_ok(), "the character itself fits under 140");
    assert_eq!(w.body_spot(&c, 35.0, 150.0, under), Err(SpotRefused::NoRoom));
    assert!(w.body_spot(&c, 35.0, 150.0, [0.0, 0.0, 0.0]).is_ok(), "in the open");
    assert_eq!(w.body_spot(&c, 35.0, 150.0, [0.0, 0.0, 900.0]), Err(SpotRefused::NoSupport));
    // The character is as it was.
    assert_eq!(c.params, CharacterParams::default());
    assert!(w.character_spot(&c, under).is_ok());
    // Room enough under a higher roof.
    let (mut w, c) = world(170.0);
    assert!(w.body_spot(&c, 35.0, 150.0, under).is_ok());
}

#[test]
fn a_corridor_wide_enough_for_the_body_has_room() {
    let (mut w, c) = world(300.0);
    assert!(w.body_spot(&c, 40.0, 200.0, [-200.0, 0.0, 0.0]).is_ok(), "80 wide between walls 90 apart");
    assert_eq!(w.body_spot(&c, 40.0, 200.0, [-180.0, 0.0, 0.0]), Err(SpotRefused::NoRoom), "20 nearer to one of them");
}

#[test]
fn a_low_wide_body_keeps_its_height() {
    // Two cones of radius 40 would take 116 units: more than this body's height. As a
    // capsule it would be as tall as it is wide.
    let (mut w, c) = world(70.0);
    assert!(w.body_spot(&c, 40.0, 60.0, [400.0, 0.0, 0.0]).is_ok());
    assert_eq!(w.body_spot(&c, 40.0, 80.0, [400.0, 0.0, 0.0]), Err(SpotRefused::NoRoom));
}
