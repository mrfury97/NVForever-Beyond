//! The crosshair on cell water (#8372): the view ray meets the water surface before
//! anything solid, the water type names an actor effect, so Drink is offered and E drinks.
use super::crosshair_water_tests::{group, rec};
use super::*;
use crate::script::ScriptState;
use fnv_phys::WaterArea;

const WATER: u32 = 0xF01;
const DRINK: u32 = 0xF02;
/// A water type with no actor effect and a leftover test name.
const PLAIN_WATER: u32 = 0xF05;

/// The scene's player, 100 north of the origin (off the cell's edge at y 0), looking down
/// 45° east over cell water of `water` at height 40: the ray meets the surface 60 east of
/// the player, 84.85 along it.
fn over_water(water: u32) -> App {
    let header = rec(*b"TES4", 0, &[(*b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    let spel = rec(*b"SPEL", DRINK, &[(*b"EDID", b"WaterHeal1Purified\0".to_vec()), (*b"SPIT", vec![0; 16])]);
    let waters = [
        rec(*b"WATR", WATER, &[(*b"EDID", b"LakeWater\0".to_vec()), (*b"XNAM", DRINK.to_le_bytes().to_vec())]),
        rec(*b"WATR", PLAIN_WATER, &[(*b"EDID", b"PlainWater\0".to_vec()), (*b"FULL", b"TestGrantWater\0".to_vec())]),
    ]
    .concat();
    let bytes = [header, group(*b"SPEL", 0, &spel), group(*b"WATR", 0, &waters)].concat();
    let plugins = [fnv_esm::Plugin::parse(&bytes, "OpenWater.esm".into()).unwrap()];
    let mut script = ScriptState::over_plugins(&plugins);
    script.rt.as_mut().unwrap().game.cfg.strict = true;
    let mut a = scene(&[]);
    a.insert_resource(script);
    let mut ix = WorldIndex::default();
    ix.cells.insert(CELL_EXT, Cell { form_id: CELL_EXT, world: Some(WORLD), grid: Some((0, 0)), water_type: Some(water), ..Default::default() });
    let mut ws = fnv_world::Worldspace { form_id: WORLD, ..Default::default() };
    ws.grid.insert((0, 0), CELL_EXT);
    ix.worldspaces.insert(WORLD, ws);
    a.insert_resource(PlayWorld(play_data(Box::leak(Box::new(ix)))));
    {
        let mut phys = a.world_mut().resource_mut::<PhysState>();
        phys.worldspace = WORLD;
        phys.world.set_water(WaterArea::Exterior(0, 0), Some(40.0));
    }
    let mut p = a.world_mut().resource_mut::<Player>();
    (p.pitch, p.feet) = (-std::f32::consts::FRAC_PI_4, [0.0, 100.0, 0.0]);
    a
}

#[test]
fn cell_water_under_the_crosshair_offers_drink_and_e_drinks_it() {
    let mut a = over_water(WATER);
    {
        let p = a.world().resource::<Player>();
        let (eye, dir) = (p.eye(), p.look_dir());
        let phys = a.world().resource::<PhysState>();
        assert_eq!(phys.world.water_on_ray(eye, dir, REACH).map(|(_, r)| r), Some(0), "the ray meets the cell water");
        let play = a.world().resource::<PlayWorld>();
        assert_eq!(crate::radiation::cell_water_type(phys, play.index, 60.0, 100.0), Some(WATER));
        let script = a.world().resource::<ScriptState>();
        assert!(script.rt.as_ref().unwrap().game.open_water(FormId(WATER)), "a water type with an actor effect");
    }
    a.update();
    let t = a.world().resource::<Target>().0.clone().expect("the water is the target");
    assert_eq!((t.form_id, t.source, &t.action, t.name.as_str()), (WATER, Source::Water, &Action::Drink, "Water"));
    assert!((t.distance - 60.0 * std::f32::consts::SQRT_2).abs() < 0.01, "{}", t.distance);
    press_e(&mut a);
    let script = a.world().resource::<ScriptState>();
    assert_eq!(script.rt.as_ref().unwrap().game.activating(FormId::PLAYER_REF), Some(FormId(WATER)), "drunk from: what the player activates");
}

#[test]
fn water_without_an_actor_effect_offers_nothing() {
    let mut a = over_water(PLAIN_WATER);
    a.update();
    assert_eq!(target(&a), None);
}

#[test]
fn water_out_of_reach_or_behind_something_solid_is_not_the_target() {
    // Looking down less steeply: the surface is 60 below the eye and 200 along the view.
    let mut a = over_water(WATER);
    a.world_mut().resource_mut::<Player>().pitch = -(0.3f32.asin());
    a.update();
    assert_eq!(target(&a), None, "out of activation reach");
    // A Stimpak's box on the way down to the water keeps the crosshair.
    let mut a = over_water(WATER);
    let stim = RefPose { form_id: STIM_REF, position: [30.0, 100.0, 75.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
    a.world_mut().resource_mut::<PhysState>().world.add_ref(&stim, &[boxed(10.0)]);
    a.update();
    assert_eq!(target(&a), Some((STIM_REF, Source::Collision)));
}

/// #9450: water at the player's feet is in reach at an ordinary downward look, though
/// more than the reach along the view: the eye 110 over the surface looking down 45°
/// meets it 155.6 along the view, 110 across the ground (Megaton's bomb pool, wading).
#[test]
fn water_at_the_feet_is_in_reach_across_the_ground() {
    let mut a = over_water(WATER);
    a.world_mut().resource_mut::<Player>().feet = [0.0, 100.0, 50.0];
    a.update();
    let t = a.world().resource::<Target>().0.clone().expect("the water at the feet is the target");
    assert_eq!((t.form_id, &t.action), (WATER, &Action::Drink));
    assert!((t.distance - 110.0 * std::f32::consts::SQRT_2).abs() < 0.01, "{}", t.distance);
}
