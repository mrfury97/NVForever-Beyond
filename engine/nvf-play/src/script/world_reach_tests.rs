//! #7915: an extender event dispatched outside `run_scripts` (SaveGame, ExitToMainMenu,
//! the kill camera's, VATS', the console's) reaches the world as the frame's scripts do:
//! a ray function and MenuMode answer there as under `run_scripts`' lending. The
//! fixture here is shared by each dispatch site's own test.
use super::*;
use fnv_collide::{CollisionObject, Iso, Motion, Shape};

/// A handler for `event` that prints what a ray and MenuMode read.
pub(crate) fn handler(event: &str) -> String {
    format!(
        r#"SetEventHandler "{event}" (Begin Function {{}}
float d
float m
let d := GetP2PRayCastRange 0 0 64 1024 0 64
let m := MenuMode 1008
PrintC "ray %g menu %g" d m
End)"#
    )
}

/// What [`handler`] prints when the ray meets the fixture's wall (30 units ahead) under
/// the container menu.
pub(crate) const REACHED: &str = "ray 30 menu 1";

/// A script state with [`handler`] registered for each event and the container menu
/// open, and its simulation.
pub(crate) fn scripts(events: &[&str]) -> (ScriptState, SimState) {
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    for event in events {
        game.run_source(&handler(event), Default::default()).unwrap();
    }
    game.open_menu(menus::CONTAINER);
    let (forms, refs) = (game.world.forms, game.world.placed);
    let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    (script, sim)
}

/// A physics world with one static wall across the x axis at x = 31 (its near face at 30).
pub(crate) fn walled() -> (PhysState, Place) {
    let mut phys = PhysState::default();
    let wall = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: fnv_phys::layers::STATIC,
        mass: 20.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: [1.0, 100.0, 100.0] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    let report = phys.world.add_ref(&fnv_phys::RefPose { form_id: 0xE80, position: [31.0, 0.0, 64.0], rotation: Iso::IDENTITY.rotation, scale: 1.0 }, &[wall]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    (phys, Place { play: crate::script_draw::tests::play_over(&[]).0, worldspace: 0 })
}

/// The handler's lines as `run_scripts` lends the world to the frame's scripts (the
/// console's lines and `Game::tick` run under `with_ray_and_p2b` in `with_world`).
pub(crate) fn as_run_scripts(script: &mut ScriptState, sim: &mut SimState, phys: &mut PhysState, place: Place, event: &str) -> Vec<String> {
    let rt = script.rt.as_mut().unwrap();
    with_world(rt, sim, |rt| with_ray_and_p2b(phys, &place.play, place.worldspace, &[], None, || rt.game.dispatch_event(event, Vec::new(), None)));
    std::mem::take(&mut rt.game.console_out)
}

#[test]
fn the_shared_entry_lends_the_ray_caster_and_the_spatial_queries_with_the_world() {
    let (mut script, mut sim) = scripts(&[]);
    let (mut phys, place) = walled();
    let rt = script.rt.as_mut().unwrap();
    let (ray, spatial) = with_script_world(rt, &mut sim, WorldReach::new(Some(&mut phys), Some(place)), |_| {
        (fnv_game::ray::has_caster(), crate::codemod_p2b::live_phase2b_queries_lent())
    });
    assert!(ray && spatial);
    assert!(!fnv_game::ray::has_caster() && !crate::codemod_p2b::live_phase2b_queries_lent(), "both are taken back");
    // Without a physics world only the world is lent, as before.
    assert!(!with_script_world(rt, &mut sim, None, |_| fnv_game::ray::has_caster()));
}

#[test]
fn the_fixture_tells_a_lent_caster_from_none() {
    let (mut script, mut sim) = scripts(&["ITR:Fixture"]);
    let (mut phys, place) = walled();
    assert_eq!(as_run_scripts(&mut script, &mut sim, &mut phys, place, "ITR:Fixture"), [REACHED]);
    let rt = script.rt.as_mut().unwrap();
    with_world(rt, &mut sim, |rt| rt.game.dispatch_event("ITR:Fixture", Vec::new(), None));
    assert_eq!(std::mem::take(&mut rt.game.console_out), ["ray 0 menu 1"], "the world alone (the old dispatch) casts nothing");
}

/// ExitToMainMenu (`exit_to_main_menu_event`) as a system.
#[test]
fn exit_to_main_menu_handlers_reach_the_world_as_under_run_scripts() {
    let (mut reference, mut ref_sim) = scripts(&["ExitToMainMenu"]);
    let (mut phys, place) = walled();
    let expected = as_run_scripts(&mut reference, &mut ref_sim, &mut phys, place, "ExitToMainMenu");
    assert_eq!(expected, [REACHED]);

    let (script, sim) = scripts(&["ExitToMainMenu"]);
    let (phys, place) = walled();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(script)
        .insert_resource(sim)
        .insert_resource(phys)
        .insert_resource(PlayWorld(place.play))
        .insert_resource(Location { world: place.worldspace, interior: None })
        .add_message::<crate::pause::MainMenuRequest>()
        .add_systems(Update, exit_to_main_menu_event);
    app.world_mut().write_message(crate::pause::MainMenuRequest);
    app.update();
    let got = std::mem::take(&mut app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.console_out);
    assert_eq!(got, expected);
}
