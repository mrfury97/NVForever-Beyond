use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{Subrecord, write_subrecords};

const WORLD: u32 = 0x801;
const PERSISTENT: u32 = 0x802;
const ADJACENT: u32 = 0x803;
const OTHER_WORLD: u32 = 0x813;
const OTHER_CELL: u32 = 0x814;
const DOOR: u32 = 0x804;
const POD: u32 = 0x805;
const PARENT: u32 = 0x806;
const SAME_CELL: u32 = 0x807;
const DOOR_BASE: u32 = 0x808;
const PANEL_BASE: u32 = 0x809;
const DIRECT_BASE: u32 = 0x80A;
const SCRIPT: u32 = 0x80B;
const DIRECT_SCRIPT: u32 = 0x80C;
const ACTOR: u32 = 0x817;
const ACTOR_BASE: u32 = 0x818;
const ACTOR_POS: [f32; 3] = [4025.0, 0.0, 0.0];
const POD_POS: [f32; 3] = [4200.0, 0.0, 0.0];

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord { sig, data: data.into(), extended: false }
}

fn record(sig: &[u8; 4], id: u32, flags: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [sig.as_slice(), &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 8], &body].concat()
}

fn group(label: [u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
    [b"GRUP".as_slice(), &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}

fn reference(id: u32, base: u32, flags: u32, pos: [f32; 3], extra: &[Subrecord]) -> Vec<u8> {
    placed(b"REFR", id, base, flags, pos, extra)
}

fn placed(sig: &[u8; 4], id: u32, base: u32, flags: u32, pos: [f32; 3], extra: &[Subrecord]) -> Vec<u8> {
    let transform: Vec<u8> = pos.into_iter().chain([0.0; 3]).flat_map(f32::to_le_bytes).collect();
    let mut fields = vec![sub(*b"NAME", base.to_le_bytes()), sub(*b"DATA", transform)];
    fields.extend_from_slice(extra);
    record(sig, id, flags, &fields)
}

fn script(id: u32, named_door: bool) -> Vec<u8> {
    // ScriptName, Begin OnActivate, and End, with no game-derived bytecode.
    let code = [0x1D, 0, 0, 0, 0x10, 0, 6, 0, 2, 0, 4, 0, 0, 0, 0x11, 0, 0, 0];
    let header = [[0; 4], u32::from(named_door).to_le_bytes(), (code.len() as u32).to_le_bytes(), [0; 4], [0, 0, 1, 0]].concat();
    let mut fields = vec![sub(*b"SCHR", header), sub(*b"SCDA", code)];
    if named_door {
        fields.push(sub(*b"SCRO", DOOR.to_le_bytes()));
    }
    record(b"SCPT", id, 0, &fields)
}

fn pod_script() -> Vec<u8> {
    use fnv_script::compile::{Env, FormInfo, compile};
    use fnv_script::unit::{RefSlot, VarDecl};

    struct NoNames;
    impl Env for NoNames {
        fn form(&self, _: &str) -> Option<FormInfo> { None }
        fn info(&self, _: u32) -> Option<FormInfo> { None }
        fn editor_id(&self, _: u32) -> Option<String> { None }
        fn local_form(&self, _: u32) -> Option<u32> { None }
        fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> { None }
    }

    let schema = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let table = fnv_script::FunctionTable::load(&schema).unwrap();
    let unit = compile(
        "scn TestControlPod\nref linkedDoor\nBegin OnActivate\nset linkedDoor to GetLinkedRef\nlinkedDoor.Unlock\nlinkedDoor.SetOpenState 1\nEnd\n",
        &table, &NoNames, None,
    );
    assert!(unit.errors().next().is_none(), "{:?}", unit.diags);
    let header = [[0; 4], (unit.refs.len() as u32).to_le_bytes(), (unit.bytes.len() as u32).to_le_bytes(),
        (unit.variables.len() as u32).to_le_bytes(), [0, 0, 1, 0]].concat();
    let mut fields = vec![sub(*b"EDID", b"TestControlPod\0"), sub(*b"SCHR", header), sub(*b"SCDA", unit.bytes)];
    for var in unit.variables {
        fields.push(sub(*b"SLSD", [var.index.to_le_bytes().as_slice(), &[0; 20]].concat()));
        fields.push(sub(*b"SCVR", [var.name.as_bytes(), &[0]].concat()));
    }
    for reference in unit.refs {
        let RefSlot::Local(index) = reference else { panic!("unexpected external reference {reference:?}") };
        fields.push(sub(*b"SCRV", index.to_le_bytes()));
    }
    record(b"SCPT", SCRIPT, 0, &fields)
}

fn cell(id: u32, x: Option<i32>, refs: &[u8]) -> Vec<u8> {
    let mut fields = vec![sub(*b"DATA", [0])];
    if let Some(x) = x {
        fields.push(sub(*b"XCLC", [x.to_le_bytes(), [0; 4]].concat()));
    }
    let refs = group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), if x.is_some() { 9 } else { 8 }, refs));
    [record(b"CELL", id, 0, &fields), refs].concat()
}

fn exterior(cells: &[u8]) -> Vec<u8> {
    group([0; 4], 4, &group([0; 4], 5, cells))
}

fn world(id: u32, cells: &[u8]) -> Vec<u8> {
    [record(b"WRLD", id, 0, &[]), group(id.to_le_bytes(), 1, cells)].concat()
}

fn fixture(same_cell: bool, activate_parent: bool) -> ScriptState {
    fixture_at(same_cell, activate_parent, POD_POS, false)
}

fn fixture_at(same_cell: bool, activate_parent: bool, pod: [f32; 3], scripted_actor: bool) -> ScriptState {
    let mut door_fields = Vec::new();
    if activate_parent {
        door_fields.push(sub(*b"XAPR", [PARENT.to_le_bytes(), 0f32.to_le_bytes()].concat()));
    }
    let mut persistent = reference(DOOR, DOOR_BASE, 0x400, [4000.0, 0.0, 0.0], &door_fields);
    if same_cell {
        persistent.extend(reference(SAME_CELL, DIRECT_BASE, 0x400, [4025.0, 0.0, 0.0], &[]));
    }
    if scripted_actor {
        persistent.extend(placed(b"ACHR", ACTOR, ACTOR_BASE, 0x400, ACTOR_POS, &[]));
    }
    let linked = |target: u32| sub(*b"XLKR", target.to_le_bytes());
    persistent.extend(reference(0x816, PANEL_BASE, 0xC00, [4040.0, 0.0, 0.0], &[linked(DOOR)]));
    let near = [
        reference(POD, PANEL_BASE, 0, pod, &[linked(DOOR)]),
        reference(0x810, PANEL_BASE, 0x800, [4100.0, 0.0, 0.0], &[linked(DOOR)]),
        reference(0x811, PANEL_BASE, 0, [4100.0, 0.0, 0.0], &[linked(0x899)]),
        reference(0x812, PANEL_BASE, 0, [7999.0, 0.0, 500.0], &[linked(DOOR)]),
        reference(PARENT, PANEL_BASE, 0, [4400.0, 0.0, 0.0], &[]),
    ].concat();
    let other_world = cell(OTHER_CELL, Some(1), &reference(0x815, PANEL_BASE, 0, POD_POS, &[linked(DOOR)]));
    let worlds = [
        world(WORLD, &[cell(PERSISTENT, None, &persistent), exterior(&cell(ADJACENT, Some(1), &near))].concat()),
        world(OTHER_WORLD, &exterior(&other_world)),
    ].concat();
    let activators = [
        record(b"ACTI", PANEL_BASE, 0, &[sub(*b"SCRI", SCRIPT.to_le_bytes())]),
        record(b"ACTI", DIRECT_BASE, 0, &[sub(*b"SCRI", DIRECT_SCRIPT.to_le_bytes())]),
    ].concat();
    let bytes = [
        record(b"TES4", 0, 1, &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]),
        group(*b"WRLD", 0, &worlds),
        group(*b"DOOR", 0, &record(b"DOOR", DOOR_BASE, 0, &[])),
        group(*b"ACTI", 0, &activators),
        group(*b"NPC_", 0, &record(b"NPC_", ACTOR_BASE, 0, &[
            sub(*b"SCRI", DIRECT_SCRIPT.to_le_bytes()),
            sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
        ])),
        group(*b"SCPT", 0, &[pod_script(), script(DIRECT_SCRIPT, true)].concat()),
    ].concat();
    let plugin = fnv_esm::Plugin::parse(&bytes, "PilotDoorControls.esm".into()).unwrap();
    nvf_play::script::fixtures::over_plugins(&[plugin])
}

#[test]
fn linked_pod_in_an_adjacent_cell_is_found_for_a_persistent_door() {
    let fixture = fixture(false, false);
    let g = &fixture.rt.as_ref().unwrap().game;
    assert_eq!(where_is(g, FormId(DOOR)).unwrap().0, Some(FormId(PERSISTENT)));
    assert_eq!(g.linked_ref(FormId(POD)), Some(FormId(DOOR)));
    assert_eq!(door_switch(g, &indexed_world(), DOOR, &[], |_, _, _, _| true), Some((FormId(POD), Some(FormId(ADJACENT)), POD_POS, 200.0, LINKED_DOOR)));
}

#[test]
fn a_same_cell_script_naming_the_door_still_works() {
    let fixture = fixture(true, false);
    let g = &fixture.rt.as_ref().unwrap().game;
    let (reference, cell, _, _, reason) = door_switch(g, &indexed_world(), DOOR, &[], |_, _, _, _| true).unwrap();
    assert_eq!((reference, cell, reason), (FormId(SAME_CELL), Some(FormId(PERSISTENT)), WORKS_DOOR));
}

#[test]
fn the_doors_activate_parent_still_takes_precedence() {
    let fixture = fixture(false, true);
    let g = &fixture.rt.as_ref().unwrap().game;
    let (reference, cell, _, _, reason) = door_switch(g, &indexed_world(), DOOR, &[], |_, _, _, _| true).unwrap();
    assert_eq!((reference, cell, reason), (FormId(PARENT), Some(FormId(ADJACENT)), "the door's activate parent"));
}

#[test]
fn disabled_distant_unrelated_and_other_world_links_are_ignored() {
    let fixture = fixture(false, false);
    let g = &fixture.rt.as_ref().unwrap().game;
    assert!(door_switch(g, &indexed_world(), DOOR, &[(POD, DOOR)], |_, _, _, _| true).is_none());
}

fn with_panel(pod: [f32; 3], feet: [f32; 3], mesh: Option<fnv_nav::record::NavMeshRecord>, solid_floor: bool, check: impl FnOnce(&mut Pilot, &mut Walk, &mut Hands<'_, '_>)) {
    with_control(fixture_at(false, false, pod, false), feet, mesh, solid_floor, |pilot, route, hands| {
        assert!(try_beside(pilot, &mut route.poked, &mut route.side, &mut route.errand, hands, DOOR, feet, route.target, &route.switch_ancestors));
        check(pilot, route, hands);
    });
}

fn indexed_world() -> crate::world::WorldData {
    let mut world = crate::outfits::tests::empty_world_data();
    let mut index = fnv_world::WorldIndex::default();
    for form_id in [PERSISTENT, ADJACENT] {
        index.cells.insert(form_id, fnv_world::index::Cell { form_id, world: Some(WORLD), ..Default::default() });
    }
    index.cells.insert(OTHER_CELL, fnv_world::index::Cell {
        form_id: OTHER_CELL, world: Some(OTHER_WORLD), ..Default::default()
    });
    world.index = Box::leak(Box::new(index));
    world
}

fn with_control(mut script: ScriptState, feet: [f32; 3], mesh: Option<fnv_nav::record::NavMeshRecord>, solid_floor: bool, check: impl FnOnce(&mut Pilot, &mut Walk, &mut Hands<'_, '_>)) {
    let g = &mut script.rt.as_mut().unwrap().game;
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(ADJACENT));
    g.player_entered(Some(FormId(ADJACENT)));
    g.world.lock(FormId(DOOR), Some(50)).unwrap();
    let (forms, refs) = (g.world.forms, g.world.placed);
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    std::mem::swap(&mut g.world, &mut sim.world);

    let world = indexed_world();
    let space = Space::World(WORLD);
    let mesh = mesh.unwrap_or(fnv_nav::record::NavMeshRecord {
        form_id: 0x821,
        cell: Some(ADJACENT),
        vertices: vec![[3700.0, -600.0, 0.0], [5100.0, -600.0, 0.0], [4000.0, 1100.0, 0.0]],
        triangles: vec![fnv_nav::record::Triangle { v: [0, 1, 2], edges: [-1; 3], flags: 0, cover: 0 }],
        ..Default::default()
    });
    let mut nav = crate::nav::NavState::without_graph();
    nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&mesh, Some(ADJACENT), Some(space))]));

    let mut app = App::new();
    app.add_message::<nvf_play::wait::OpenWait>()
        .add_message::<nvf_play::wait::WaitInput>()
        .add_message::<nvf_play::terminal::TerminalInput>()
        .add_message::<TravelRequest>()
        .add_message::<nvf_play::world_sounds::Activated>();
    let mut writers = SystemState::<(
        MessageWriter<nvf_play::wait::OpenWait>, MessageWriter<nvf_play::wait::WaitInput>,
        MessageWriter<nvf_play::terminal::TerminalInput>, MessageWriter<TravelRequest>,
        MessageWriter<nvf_play::world_sounds::Activated>,
    )>::new(app.world_mut());
    let (mut wait_open, mut wait_input, mut terminal_input, mut travel, mut activated) =
        writers.get_mut(app.world_mut()).unwrap();
    let mut phys = PhysState::default();
    if solid_floor {
        let heights = vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE];
        phys.world.add_terrain((1, 0), &heights);
    }
    let mut hands = Hands {
        script: &mut script, sim: &mut sim, phys: &mut phys,
        player: &mut Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 64.0,
            feet, body_eye: None, body_view: None, placed: None },
        intent: &mut MoveIntent::default(), control: &mut PlayerControl::default(), locks: &ControlLocks::default(),
        location: &Location { world: WORLD, interior: None }, target: &Target::default(),
        nav: Some(&nav), world: &world, doors: &nvf_play::doors::Doors::default(), in_menu: false,
        wait_menu: &nvf_play::wait::WaitMenu::default(), wait_open: &mut wait_open, wait_input: &mut wait_input,
        terminal: &nvf_play::terminal::TerminalScreen::default(), terminal_input: &mut terminal_input,
        travel: &mut travel, activated: &mut activated, combat: None, object_hits: None, hud: None, next_state: None, dt: 1.0 / 60.0,
    };
    let mut pilot = Pilot::new(vec![], None, false);
    let mut route = walk_to(Place { space, pos: [4000.0, 0.0, 0.0] }, Some(FormId(DOOR)), NEAR_TARGET, pilot.now, feet);
    check(&mut pilot, &mut route, &mut hands);
}

fn door_state(hands: &mut Hands<'_, '_>) -> (bool, bool) {
    hands.game(|g| {
        let door = FormId(DOOR);
        (g.world.lock_of(door).unwrap().locked, g.world.get(door).unwrap().open)
    }).unwrap()
}

#[test]
fn vertically_separated_panels_require_a_detour_even_at_the_same_horizontal_position() {
    for z in [-300.0, 300.0] {
        let pod = [POD_POS[0], POD_POS[1], z];
        with_panel(pod, POD_POS, None, false, |_, route, hands| {
            assert_eq!(door_state(hands), (true, false));
            let (switch, door, approach) = route.side.as_ref().expect("must approach a different floor");
            assert_eq!((*switch, *door, approach.goal.pos), (FormId(POD), DOOR, pod));
        });
    }
}

#[test]
fn cross_cell_detour_activates_the_pod_and_unlocks_and_opens_the_linked_door() {
    let start = [3900.0, 0.0, 0.0];
    with_panel(POD_POS, start, None, false, |pilot, route, hands| {
        assert_eq!(door_state(hands), (true, false));
        assert!(route.side.is_some());
        for frame in 1..=120 {
            pilot.now = f64::from(frame) * f64::from(hands.dt);
            *hands.intent = MoveIntent::default();
            assert!(matches!(walk(pilot, route, hands), Walked::Going));
            if route.side.is_none() { break }
            // Integrate the walking intent on the flat test navmesh.
            let dir = hands.player.look_dir();
            let stride = hands.intent.forward * 200.0 * hands.dt;
            let feet = hands.feet();
            hands.player.feet = [feet[0] + dir[0] * stride, feet[1] + dir[1] * stride, feet[2]];
        }
        assert!(route.side.is_none());
        assert!(hdist(hands.feet(), start) > 0.0);
        assert!(switch_in_reach(hands, FormId(POD), POD_POS));
        assert_eq!(door_state(hands), (false, true));
    });
}

#[test]
fn a_switch_moved_to_another_space_mid_detour_is_not_activated() {
    let start = [3900.0, 0.0, 0.0];
    with_panel(POD_POS, start, None, false, |pilot, route, hands| {
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        let (_, _, approach) = route.side.as_ref().expect("approach in progress");
        assert!(approach.follower.is_some());
        assert_eq!(approach.goal.space, Space::World(WORLD));

        hands.game(|g| g.world.get(FormId(POD)).unwrap().cell = Some(FormId(OTHER_CELL))).unwrap();
        hands.player.feet = POD_POS;
        assert!(switch_in_reach(hands, FormId(POD), POD_POS));
        assert_eq!(hands.game(|g| where_is(g, FormId(POD))).flatten(), Some((Some(FormId(OTHER_CELL)), POD_POS)));
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert!(route.side.is_none(), "the old detour ended");
        assert_eq!(door_state(hands), (true, false));
    });
}

#[test]
fn a_scripted_actor_can_be_reached_through_its_own_hit_volume() {
    use fnv_phys::world::{Filter, Owner};

    let feet = [ACTOR_POS[0] - 80.0, 0.0, 0.0];
    let fixture = fixture_at(false, false, POD_POS, true);
    with_control(fixture, feet, None, false, |pilot, route, hands| {
        let world = hands.world;
        let selected = hands.game(|g| door_switch(g, world, DOOR, &[], |_, _, _, _| true)).flatten().unwrap();
        assert_eq!((selected.0, selected.4), (FormId(ACTOR), WORKS_DOOR));
        hands.phys.world.set_actor_volume(ACTOR, fnv_phys::HitVolume {
            feet: ACTOR_POS, radius: 24.0, height: 100.0, dead: false,
        });
        let dir = bevy::math::Vec3::new(80.0, 0.0, -64.0);
        let hit = hands.phys.ray(hands.player.eye(), dir.normalize().to_array(), dir.length(), Filter::default()).unwrap();
        assert!(matches!(hit.owner, Owner::Actor { form_id: ACTOR, .. }));
        assert!(switch_in_reach(hands, selected.0, selected.2));
        assert!(!switch_in_reach(hands, FormId(POD), selected.2));
        assert!(try_beside(pilot, &mut route.poked, &mut route.side, &mut route.errand, hands, DOOR, feet, route.target, &route.switch_ancestors));
        assert!(route.side.is_none(), "the selected actor's collider must not force a detour");
    });
}

#[test]
fn a_panel_64_units_under_a_solid_floor_cannot_be_activated() {
    let feet = [POD_POS[0], 16.0, 0.0];
    let pod = [feet[0], feet[1], -64.0];
    with_panel(pod, feet, None, true, |pilot, route, hands| {
        assert_eq!(door_state(hands), (true, false));
        let (_, _, approach) = route.side.as_mut().expect("the floor blocks immediate activation");
        assert!(!switch_in_reach(hands, FormId(POD), pod));

        // The navmesh can snap the approach to the upper floor. Reaching that
        // endpoint must still leave the panel blocked.
        approach.goal.pos = feet;
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert!(route.side.is_none(), "the snapped approach ended");
        assert_eq!(door_state(hands), (true, false));
    });
}

#[test]
fn the_panel_below_the_player_is_reached_by_a_walk_down_the_ramp() {
    use fnv_nav::record::{NavMeshRecord, Triangle};

    let pod = [POD_POS[0], POD_POS[1], -120.0];
    let mesh = NavMeshRecord {
        form_id: 0x821,
        cell: Some(ADJACENT),
        // The upper and lower floors meet through a ramp that doubles back.
        vertices: vec![
            [4400.0, -100.0, 0.0], [4400.0, 100.0, 0.0], [4000.0, 0.0, 0.0],
            [4580.0, -100.0, -60.0], [4580.0, 100.0, -60.0],
            [4400.0, -100.0, -120.0], [4400.0, 100.0, -120.0], [4000.0, 0.0, -120.0],
        ],
        triangles: [
            ([0, 1, 2], [1, -1, -1]), ([1, 0, 3], [0, -1, 2]), ([1, 3, 4], [1, 3, -1]),
            ([4, 3, 5], [2, -1, 4]), ([4, 5, 6], [3, 5, -1]), ([6, 5, 7], [4, -1, -1]),
        ].into_iter().map(|(v, edges)| Triangle { v, edges, flags: 0, cover: 0 }).collect(),
        ..Default::default()
    };
    with_panel(pod, POD_POS, Some(mesh), false, |pilot, route, hands| {
        assert!(!switch_in_reach(hands, FormId(POD), pod));
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert_eq!(door_state(hands), (true, false));
        let (_, _, approach) = route.side.as_ref().expect("the detour must remain active");
        let path = &approach.follower.as_ref().expect("a route down to the panel").path;
        let steps = path.legs[0].points.clone();
        assert!(steps.iter().any(|point| hdist(*point, POD_POS) > 100.0), "{steps:?}");
        // Move the test player along the route's navmesh waypoints, including elevations.
        for point in steps.into_iter().skip(1) {
            pilot.now += f64::from(hands.dt);
            hands.player.feet = point;
            assert!(matches!(walk(pilot, route, hands), Walked::Going));
            if route.side.is_none() { break }
        }
        assert!(hands.feet()[2] < 0.0);
        assert!(switch_in_reach(hands, FormId(POD), pod));
        assert!(route.side.is_none());
        assert_eq!(door_state(hands), (false, true));
    });
}

#[test]
fn an_invalid_activate_parent_does_not_hide_a_reachable_linked_pod() {
    let feet = [4300.0, 0.0, 0.0];
    for cell in [None, Some(FormId(0x820))] {
        with_control(fixture(false, true), feet, None, false, |pilot, route, hands| {
            hands.game(|g| g.world.get(FormId(PARENT)).unwrap().cell = cell).unwrap();
            assert!(switch_in_reach(hands, FormId(PARENT), [4400.0, 0.0, 0.0]));
            assert!(switch_in_reach(hands, FormId(POD), POD_POS));
            assert!(try_beside(pilot, &mut route.poked, &mut route.side, &mut route.errand, hands, DOOR, feet, route.target, &route.switch_ancestors));
            assert_eq!(route.poked, [(POD, DOOR)]);
            assert!(route.side.is_none());
            assert_eq!(door_state(hands), (false, true));
        });
    }
}

#[test]
fn an_invalid_activate_parent_alone_cannot_activate() {
    let feet = [4400.0, 0.0, 0.0];
    for cell in [None, Some(FormId(0x820))] {
        with_control(fixture(false, true), feet, None, false, |pilot, route, hands| {
            hands.game(|g| {
                g.world.get(FormId(PARENT)).unwrap().cell = cell;
                g.world.set_enabled(FormId(POD), false).unwrap();
            }).unwrap();
            assert!(switch_in_reach(hands, FormId(PARENT), feet));
            assert!(!try_beside(pilot, &mut route.poked, &mut route.side, &mut route.errand, hands, DOOR, feet, route.target, &route.switch_ancestors));
            assert!(route.poked.is_empty());
            assert!(route.side.is_none());
            assert_eq!(door_state(hands), (true, false));
        });
    }
}
