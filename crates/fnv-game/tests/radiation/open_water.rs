//! Drinking from open water (#8372): a placed water (PWAT) and cell water (its water type)
//! are drunk from with no activator, applying the water's actor effect as a water
//! activator's drink does (`Game::drink_open_water`).

use super::*;

#[test]
fn a_placeable_waters_water_type_is_read() {
    let f = fixture();
    assert_eq!(f.data.placed_waters[&FormId(PWAT)], FormId(WATER));
    assert_eq!(f.data.placed_waters[&FormId(PLAIN_PWAT)], FormId(PLAIN_WATER));
    assert!(!f.data.drink_waters.contains_key(&FormId(PWAT)), "a placed water is no activator");
}

#[test]
fn a_drink_from_a_placed_water_applies_its_waters_effect() {
    let f = fixture();
    let mut g = game(&f, 5000.0, 0.0);
    let water = FormId(PWAT_REF);
    assert_eq!(g.drink_water(water), Some(FormId(WATER)));
    assert!(g.open_water(water));
    assert!(g.drink_open_water(P, water));
    g.tick();
    let after = rads(&mut g);
    assert!((after - 20.0).abs() < 1e-6, "WaterHeal5Terrible's 20 rads: {after}");
    // It is what the player is activating: IsWaterObject, the drinking idle (#2349).
    assert_eq!(g.activating(P), Some(water));
    assert_eq!(g.activate_idles, vec![P]);
}

#[test]
fn a_drink_from_cell_water_is_one_from_its_water_type() {
    let f = fixture();
    let mut g = game(&f, 5000.0, 0.0);
    let water = FormId(WATER);
    assert_eq!(g.drink_water(water), Some(water));
    assert!(g.open_water(water));
    assert!(g.drink_open_water(P, water));
    g.tick();
    assert!((rads(&mut g) - 20.0).abs() < 1e-6);
    assert_eq!(g.activating(P), Some(water));
}

#[test]
fn water_without_an_actor_effect_or_no_water_is_not_drunk_from() {
    let f = fixture();
    let mut g = game(&f, 5000.0, 0.0);
    for not in [FormId(PLAIN_PWAT_REF), FormId(PLAIN_WATER), FormId(PLAIN_REF), FormId(DIRTY)] {
        assert!(!g.open_water(not), "{not}");
        assert!(!g.drink_open_water(P, not), "{not}");
    }
    g.tick();
    assert_eq!(rads(&mut g), 0.0);
    assert_eq!(g.activating(P), None);
    assert!(g.activate_idles.is_empty());
}
