use super::*;
use crate::sim::test_world::placed;
use bevy::input::touch::TouchPhase;
use crate::pipboy::data::touch_map::tests as ui;

const FROM: FormId = FormId(0x900);
const TO: FormId = FormId(0x901);
const MARKER: u32 = 0xF811;
const ARRIVAL: u32 = 0x911;
const FEET: [f32; 3] = [5000.0, 0.0, 16.0];
const WORLD: u32 = 1;

const RELINKED: u32 = 0x912;
const RELINKED_FEET: [f32; 3] = [6000.0, 0.0, 16.0];

fn scenario(handler: Option<&str>) -> (usize, usize, [f32; 3], Option<FormId>, f32, Vec<String>) {
    scenario_relinked(handler, false)
}

/// `relink`: a script's SetLinkedReference moved the marker's link to `RELINKED`.
fn scenario_relinked(handler: Option<&str>, relink: bool) -> (usize, usize, [f32; 3], Option<FormId>, f32, Vec<String>) {
    let mut refs = fnv_sim::RefTable::default();
    refs.cell_world.insert(TO, FormId(WORLD));
    let mut target = placed(MARKER, 0x10);
    target.linked = Some(FormId(ARRIVAL));
    let mut arrival = placed(ARRIVAL, 0x810);
    arrival.cell = Some(TO);
    arrival.pos = FEET;
    refs.refs.insert(target.id, target);
    refs.refs.insert(arrival.id, arrival);
    let mut relinked = placed(RELINKED, 0x810);
    relinked.cell = Some(TO);
    relinked.pos = RELINKED_FEET;
    refs.refs.insert(relinked.id, relinked);
    let refs = Box::leak(Box::new(refs));
    let mut forms = fnv_sim::FormStore::default();
    let base_sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
    forms.bases.clone_from(&base_sim.forms.bases);
    for (i, (name, value)) in [("GameYear", 2281.0), ("GameMonth", 9.0), ("GameDay", 1.0), ("GameHour", 8.0), ("GameDaysPassed", 0.0)].into_iter().enumerate() {
        let id = FormId(0xA00 + i as u32);
        forms.edids.insert(name.to_ascii_lowercase(), id);
        forms.globals.insert(id, value);
    }
    let forms = Box::leak(Box::new(forms));
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FROM);
    let mut phys = PhysState::default();
    let mut player = phys.world.add_character(0, Default::default(), [0.0; 3]);
    player.grounded = true;
    phys.player = Some(player);
    let mut script = ScriptState::over_no_plugins();
    if relink {
        script.rt.as_mut().unwrap().game.jip2.links.insert(FormId(MARKER), FormId(RELINKED));
    }
    if let Some(line) = handler {
        script.rt.as_mut().unwrap().game.run_source(&format!(r#"SetEventHandler "ITR:OnPreFastTravel" (begin function {{ref rPlayer, ref rMarker, ref rWorld, float fDistance}}
PrintC "%i|%i|%i|%g" rPlayer rMarker rWorld fDistance
{line}
end)"#), Default::default()).unwrap();
    }
    let (mut app, window) = ui::scene(super::super::WORLD, 1.0, 1.0);
    app.insert_resource(sim).insert_resource(phys).insert_resource(script)
        .insert_resource(State::new(PlayState::Menu))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .init_resource::<crate::hitvol::HitVolumes>()
        .init_resource::<Pending>()
        .add_message::<FastTravelGo>()
        .add_message::<TravelRequest>().add_message::<HourPassed>()
        .add_systems(Update, systems().after(super::super::draw));
    let centre = ui::shown(&app).window.center();
    let point = ui::raw_point(&mut app, centre);
    ui::edge(&mut app, window, 50, TouchPhase::Started, point);
    ui::edge(&mut app, window, 50, TouchPhase::Ended, point);
    app.update();
    let state = app.world().resource::<DataState>();
    assert!(matches!(state.popup.as_ref().unwrap().ask, Ask::Travel(MARKER)));
    assert!(app.world().resource::<Messages<FastTravelGo>>().is_empty());

    app.world_mut().write_message(MenuInput(Command::One));
    app.update();
    // The confirmation and approval run while the map remains open. The real
    // departure system waits for the menu close to take effect.
    assert!(app.world().resource::<Messages<TravelRequest>>().is_empty());
    let accepted = app.world_mut().resource_mut::<Messages<MenuInput>>().drain()
        .filter(|input| matches!(input.0, Command::Close)).count();
    app.insert_resource(State::new(PlayState::Playing));
    app.update();
    let travels = app.world_mut().resource_mut::<Messages<TravelRequest>>().drain().count();
    let sim = app.world().resource::<SimState>();
    let player = sim.world.peek(FormId::PLAYER_REF).unwrap();
    let script = app.world().resource::<ScriptState>();
    (travels, accepted, player.pos, player.cell, sim.world.calendar().unwrap().hour, script.rt.as_ref().unwrap().game.console_out.clone())
}

#[test]
fn itr_pre_fast_travel_veto_leaves_the_player_and_clock_in_place() {
    let (travels, accepted, pos, cell, hour, log) = scenario(Some("SetFunctionValue 0"));
    assert_eq!((travels, accepted, pos, cell, hour), (0, 0, [0.0; 3], Some(FROM), 8.0));
    assert_eq!(log, ["00000014|0000F811|00000001|5000"]);
}

#[test]
fn itr_pre_fast_travel_void_and_nonzero_match_the_no_listener_trip() {
    let (travels, accepted, pos, cell, hour, log) = scenario(None);
    assert_eq!((travels, accepted, pos, cell), (1, 1, FEET, Some(TO)));
    assert!(hour > 8.0);
    assert!(log.is_empty());
    for handler in ["", "SetFunctionValue 1"] {
        let result = scenario(Some(handler));
        assert_eq!((result.0, result.1, result.2, result.3, result.4), (travels, accepted, pos, cell, hour));
        assert_eq!(result.5, ["00000014|0000F811|00000001|5000"]);
    }
}

/// A marker whose link a script moved with SetLinkedReference sends the player (and the
/// teammates brought beside them) to the new link, not the record's (#7058).
#[test]
fn fast_travel_arrives_at_set_linked_reference_link() {
    let (travels, accepted, pos, cell, _, _) = scenario_relinked(None, true);
    assert_eq!((travels, accepted, pos, cell), (1, 1, RELINKED_FEET, Some(TO)));
}

const BOTTLE: u32 = 0xB07;

/// #7555 (BUG-0116): a paid trip cannot be replaced by a second confirmation. After the Yes
/// that pays, the map keeps its input for one frame only: the menu reads the trip's Close in
/// the next frame and asks for `PlayState::Playing`, which takes effect (with the menu let go,
/// `crate::menu::close_menu`) at the start of the frame after, where `follow_menu` puts the
/// Pip-Boy down before the map reads input. The question box went with the Yes, and a new one
/// takes a frame to open and another to answer. Driven with the player's own inputs (a tap on
/// the marker, the confirm key) in every frame up to the departure: one bottle, one trip.
#[test]
fn a_second_confirmation_before_play_resumes_cannot_replace_the_paid_trip() {
    let mut refs = fnv_sim::RefTable::default();
    refs.cell_world.insert(TO, FormId(WORLD));
    let mut target = placed(MARKER, 0x10);
    target.linked = Some(FormId(ARRIVAL));
    let mut arrival = placed(ARRIVAL, 0x810);
    arrival.cell = Some(TO);
    arrival.pos = FEET;
    refs.refs.insert(target.id, target);
    refs.refs.insert(arrival.id, arrival);
    let refs = Box::leak(Box::new(refs));
    let mut forms = fnv_sim::FormStore::default();
    let base_sim = crate::sim::test_world::sim(vec![crate::sim::test_world::item_base(BOTTLE)], Vec::new());
    forms.bases.clone_from(&base_sim.forms.bases);
    forms.edids.insert("nukacolaquantum".into(), FormId(BOTTLE));
    let forms = Box::leak(Box::new(forms));
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FROM);
    sim.world.add_item(FormId::PLAYER_REF, FormId(BOTTLE), 2).unwrap();
    let pip_menu = crate::menu::model::MenuModel::open_inventory(&mut sim.world).unwrap();
    let mut phys = PhysState::default();
    let mut player = phys.world.add_character(0, Default::default(), [0.0; 3]);
    player.grounded = true;
    phys.player = Some(player);
    let mut tweaks = crate::tweaks::TweakSettings::default();
    tweaks.game.travel_costs_bottle = true;

    let (mut app, window) = ui::scene(super::super::WORLD, 1.0, 1.0);
    app.insert_resource(sim).insert_resource(phys).insert_resource(ScriptState::over_no_plugins())
        .insert_resource(tweaks)
        .insert_resource(State::new(PlayState::Menu))
        .insert_resource(crate::menu::ActiveMenu(Some(pip_menu)))
        .init_resource::<crate::control::PlayerControl>()
        .init_resource::<crate::pipboy::UsePipBoy>()
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .init_resource::<crate::hitvol::HitVolumes>()
        .init_resource::<Pending>()
        .add_message::<FastTravelGo>()
        .add_message::<TravelRequest>().add_message::<HourPassed>()
        .add_systems(Update, crate::pipboy::follow_menu.before(super::super::draw))
        .add_systems(Update, systems().after(super::super::draw));
    let bottles = |app: &mut App| app.world_mut().resource_mut::<SimState>().world.item_count(FormId::PLAYER_REF, FormId(BOTTLE)).unwrap();
    let goes = |app: &mut App| app.world_mut().resource_mut::<Messages<FastTravelGo>>().drain().count();
    // The marker's place on the screen, read once: a question box over the map hides it from
    // `ui::shown`, and the player's finger stays where it was.
    let centre = ui::shown(&app).window.center();
    let point = ui::raw_point(&mut app, centre);
    let tap = |app: &mut App| {
        ui::edge(app, window, 50, TouchPhase::Started, point);
        ui::edge(app, window, 50, TouchPhase::Ended, point);
    };

    // The first trip: the marker asked, then Yes. Paid now; the menu is asked to close.
    tap(&mut app);
    app.update();
    assert!(matches!(app.world().resource::<DataState>().popup.as_ref().unwrap().ask, Ask::Travel(MARKER)));
    app.world_mut().write_message(MenuInput(Command::One));
    app.update();
    assert_eq!((goes(&mut app), bottles(&mut app)), (1, 1), "one confirmation, one bottle");
    assert!(app.world().resource::<Pending>().0.is_some());
    assert!(app.world().resource::<DataState>().popup.is_none(), "the Yes took the box away");

    // The frame the menu reads the Close: still `Menu`, still open, the map still takes input.
    // A tap on the marker asks again, and the confirm key held down finds no box to answer.
    tap(&mut app);
    app.world_mut().write_message(MenuInput(Command::One));
    app.update();
    assert!(app.world().resource::<DataState>().popup.is_some(), "the second ask was admitted");
    assert_eq!((goes(&mut app), bottles(&mut app)), (0, 1), "but not yet answerable");

    // The next frame: `Playing`, the menu let go (`menu::close_menu`); the Pip-Boy goes down
    // before the map reads the Yes for the second box, and the paid trip departs.
    app.insert_resource(State::new(PlayState::Playing));
    app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
    app.world_mut().write_message(MenuInput(Command::One));
    tap(&mut app);
    app.update();
    assert!(!app.world().resource::<crate::pipboy::PipBoy>().open());
    assert!(app.world().resource::<DataState>().popup.is_none(), "the second box went with the Pip-Boy");
    let travels = app.world_mut().resource_mut::<Messages<TravelRequest>>().drain().count();
    assert_eq!((goes(&mut app), travels, bottles(&mut app)), (0, 1, 1), "one bottle, one trip");
    assert!(app.world().resource::<Pending>().0.is_none());
    let sim = app.world().resource::<SimState>();
    let player = sim.world.peek(FormId::PLAYER_REF).unwrap();
    assert_eq!((player.pos, player.cell), (FEET, Some(TO)));

    // And later frames: nothing more is asked, paid or taken.
    for _ in 0..3 {
        app.world_mut().write_message(MenuInput(Command::One));
        app.update();
    }
    let travels = app.world_mut().resource_mut::<Messages<TravelRequest>>().drain().count();
    assert_eq!((goes(&mut app), travels, bottles(&mut app)), (0, 0, 1));
}
