//! A talking activator without collision is no crosshair target (#9466).
use super::*;

#[test]
fn a_talking_activator_without_collision_is_not_targeted() {
    let mut app = scene(&[]);
    visual(&mut app, HOLOGRAM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), None);
    press_e(&mut app);
    assert!(drain::<crate::world_sounds::Activated>(&mut app).is_empty());
}

#[test]
fn it_hides_nothing_behind_it() {
    let mut app = scene(&[(CHEST_REF, 100.0)]);
    visual(&mut app, HOLOGRAM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), Some((CHEST_REF, Source::Collision)));
}

#[test]
fn a_talking_activator_with_collision_is_targeted_as_before() {
    // By its collision.
    let mut app = scene(&[(HOLOGRAM_REF, 100.0)]);
    app.update();
    assert_eq!(target(&app), Some((HOLOGRAM_REF, Source::Collision)));
    // By its drawn box alone, its collision being out of reach.
    let mut app = scene(&[(HOLOGRAM_REF, 5000.0)]);
    app.update();
    assert_eq!(target(&app), None);
    visual(&mut app, HOLOGRAM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), Some((HOLOGRAM_REF, Source::Bounds)));
}

#[test]
fn an_activator_that_does_not_talk_keeps_its_box() {
    let mut app = scene(&[]);
    visual(&mut app, LEVER_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), Some((LEVER_REF, Source::Bounds)));
}
