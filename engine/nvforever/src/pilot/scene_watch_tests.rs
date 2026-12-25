use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{Subrecord, write_subrecords};

const CELL: FormId = FormId(0x801);
const TARGET: FormId = FormId(0x802);
const BYSTANDER: FormId = FormId(0x803);
const TOPIC: FormId = FormId(0x804);
const LINE: FormId = FormId(0x805);
const ACTOR: FormId = FormId(0x806);
const GOAL: [f32; 3] = [256.0, 0.0, 0.0];

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord { sig, data: data.into(), extended: false }
}

fn record(sig: &[u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [sig.as_slice(), &(body.len() as u32).to_le_bytes(), &[0; 4], &id.0.to_le_bytes(), &[0; 8], &body].concat()
}

fn group(label: [u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
    [b"GRUP".as_slice(), &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}

fn scene() -> fnv_esm::Plugin {
    let npc = |id| {
        record(b"NPC_", id, &[sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat())])
    };
    let placed = |id, pos: [f32; 3]| {
        let transform: Vec<u8> = pos.into_iter().chain([0.0; 3]).flat_map(f32::to_le_bytes).collect();
        record(b"ACHR", id, &[sub(*b"NAME", ACTOR.0.to_le_bytes()), sub(*b"DATA", transform)])
    };
    let refs = [placed(TARGET, GOAL), placed(BYSTANDER, [64.0, 64.0, 0.0])].concat();
    let cell = [
        record(b"CELL", CELL, &[sub(*b"DATA", [1])]),
        group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &refs)),
    ].concat();
    let line = record(b"INFO", LINE, &[sub(*b"DATA", [0; 4]), sub(*b"NAM1", b"An opening scene.\0")]);
    let topic = [
        record(b"DIAL", TOPIC, &[sub(*b"EDID", b"IntroScene\0")]),
        group(TOPIC.0.to_le_bytes(), 7, &line),
    ].concat();
    let bytes = [
        record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]),
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE), npc(ACTOR)].concat()),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"DIAL", 0, &topic),
    ].concat();
    fnv_esm::Plugin::parse(&bytes, "PilotScene.esm".into()).unwrap()
}

fn walk_scene(check: impl FnOnce(&mut Pilot, &mut Walk, &mut Hands<'_, '_>)) {
    let mut script = nvf_play::script::fixtures::over_plugins(&[scene()]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
    game.player_entered(Some(CELL));
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    std::mem::swap(&mut game.world, &mut sim.world);

    let mut app = App::new();
    app.add_message::<nvf_play::wait::OpenWait>()
        .add_message::<nvf_play::wait::WaitInput>()
        .add_message::<nvf_play::terminal::TerminalInput>()
        .add_message::<TravelRequest>()
        .add_message::<nvf_play::world_sounds::Activated>();
    let mut writers = SystemState::<(
        MessageWriter<nvf_play::wait::OpenWait>,
        MessageWriter<nvf_play::wait::WaitInput>,
        MessageWriter<nvf_play::terminal::TerminalInput>,
        MessageWriter<TravelRequest>,
        MessageWriter<nvf_play::world_sounds::Activated>,
    )>::new(app.world_mut());
    let (mut wait_open, mut wait_input, mut terminal_input, mut travel, mut activated) =
        writers.get_mut(app.world_mut()).unwrap();

    let space = Space::Interior(CELL.0);
    let mesh = fnv_nav::record::NavMeshRecord {
        form_id: 0x807,
        cell: Some(CELL.0),
        vertices: vec![[-512.0, -512.0, 0.0], [1024.0, -512.0, 0.0], [-512.0, 1024.0, 0.0]],
        triangles: vec![fnv_nav::record::Triangle { v: [0, 1, 2], edges: [-1; 3], flags: 0, cover: 0 }],
        ..Default::default()
    };
    let mut nav = crate::nav::NavState::without_graph();
    nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&mesh, None, Some(space))]));
    let mut hands = Hands {
        script: &mut script,
        sim: &mut sim,
        phys: &mut PhysState::default(),
        player: &mut Player {
            heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3],
            body_eye: None, body_view: None, placed: None,
        },
        intent: &mut MoveIntent { forward: 1.0, ..Default::default() },
        control: &mut PlayerControl::default(),
        locks: &ControlLocks::default(),
        location: &Location { world: 0, interior: Some(CELL.0) },
        target: &Target(None),
        nav: Some(&nav),
        world: &crate::outfits::tests::empty_world_data(),
        doors: &nvf_play::doors::Doors::default(),
        in_menu: false,
        wait_menu: &nvf_play::wait::WaitMenu::default(),
        wait_open: &mut wait_open,
        wait_input: &mut wait_input,
        terminal: &nvf_play::terminal::TerminalScreen::default(),
        terminal_input: &mut terminal_input,
        travel: &mut travel,
        activated: &mut activated,
        combat: None,
        object_hits: None,
        hud: None,
        next_state: None,
        dt: 0.1,
    };
    let mut pilot = Pilot::new(vec![], None, false);
    let mut route = walk_to(Place { space, pos: GOAL }, Some(TARGET), NEAR_TARGET, pilot.now, hands.feet());
    check(&mut pilot, &mut route, &mut hands);
}

fn speak(g: &mut Game, speaker: FormId, listener: FormId) {
    assert_eq!(g.say(speaker, Some(listener), TOPIC, true), Some(LINE));
}

#[test]
fn peaceful_talk_target_pauses_the_walk() {
    walk_scene(|pilot, route, hands| {
        hands.game(|g| speak(g, TARGET, BYSTANDER)).unwrap();
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert!(route.scene_held > 0.0);
        assert_eq!(hands.intent.forward, 0.0);
    });
}

#[test]
fn speaking_target_fighting_the_player_does_not_hold_the_walk() {
    walk_scene(|pilot, route, hands| {
        hands.game(|g| speak(g, TARGET, BYSTANDER)).unwrap();
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        let paused = route.scene_held;
        assert!(paused > 0.0);

        hands.game(|g| {
            g.start_combat(TARGET, FormId::PLAYER_REF);
            assert_eq!(g.combat_target_of(TARGET), Some(FormId::PLAYER_REF));
            speak(g, TARGET, BYSTANDER);
        }).unwrap();
        pilot.now += 0.1;
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert_eq!(route.scene_held, paused);
        assert!(route.scene_last.is_none());
        assert!(route.follower.is_some());
    });
}

#[test]
fn qualifying_bystander_pauses_the_walk_even_when_the_hostile_target_speaks_first() {
    walk_scene(|pilot, route, hands| {
        hands.game(|g| {
            g.start_combat(TARGET, FormId::PLAYER_REF);
            speak(g, TARGET, BYSTANDER);
            speak(g, BYSTANDER, TARGET);
        }).unwrap();
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        assert_eq!(route.scene_last_speaker, Some(BYSTANDER));
        assert_eq!(hands.intent.forward, 0.0);
    });
}

#[test]
fn switch_detour_ignores_its_hostile_target_and_the_inherited_foe() {
    walk_scene(|pilot, route, hands| {
        let detour_pos = [256.0, 64.0, 0.0];
        let detour = walk_to(Place { space: route.goal.space, pos: detour_pos }, Some(BYSTANDER), 16.0, pilot.now, hands.feet());
        route.side = Some((BYSTANDER, 0x808, Box::new(detour)));
        hands.game(|g| {
            g.world.get(BYSTANDER).unwrap().pos = detour_pos;
            for actor in [TARGET, BYSTANDER] {
                g.start_combat(actor, FormId::PLAYER_REF);
                assert_eq!(g.combat_target_of(actor), Some(FormId::PLAYER_REF));
            }
            speak(g, TARGET, BYSTANDER);
            speak(g, BYSTANDER, TARGET);
        }).unwrap();
        assert!(matches!(walk(pilot, route, hands), Walked::Going));
        let (_, _, detour) = route.side.as_ref().expect("detour is still walking");
        assert!(detour.follower.is_some(), "the detour must keep walking");
        assert_eq!(detour.scene_held, 0.0);
        assert!(detour.scene_last.is_none());
    });
}
