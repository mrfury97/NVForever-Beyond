use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::trace::EventKind;
use fnv_nav::record::{NavMeshRecord, Triangle};

const NPC: FormId = FormId(0x802);
const CELL: FormId = FormId(0x803);
const TOPIC: FormId = FormId(0x805);
const LINE: FormId = FormId(0x807);
const GREETING: FormId = FormId(0x80B);
const INTERCOM: FormId = FormId(0x80D);
const AT: [f32; 3] = [320.0, 0.0, 0.0];
const SPACE: Space = Space::Interior(CELL.0);

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord {
        sig,
        data: data.into(),
        extended: false,
    }
}

fn record(sig: &[u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [
        &sig[..],
        &(body.len() as u32).to_le_bytes(),
        &[0; 4],
        &id.0.to_le_bytes(),
        &[0; 4],
        &15u16.to_le_bytes(),
        &[0; 2],
        &body,
    ]
    .concat()
}

fn group(label: [u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
    [
        &b"GRUP"[..],
        &((24 + body.len()) as u32).to_le_bytes(),
        &label,
        &kind.to_le_bytes(),
        &[0; 8],
        body,
    ]
    .concat()
}

fn line_fixture() -> fnv_esm::Plugin {
    let actor = FormId(0x806);
    let header = record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]);
    let npc = |id, name: &[u8]| record(b"NPC_", id, &[
        sub(*b"EDID", name), sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
    ]);
    let pos = AT.into_iter().chain([0.0; 3]).flat_map(f32::to_le_bytes).collect::<Vec<_>>();
    let placed = record(b"ACHR", NPC, &[
        sub(*b"EDID", b"TalkRef\0"), sub(*b"NAME", actor.0.to_le_bytes()), sub(*b"DATA", pos.clone()),
    ]);
    let intercom = record(b"REFR", INTERCOM, &[
        sub(*b"EDID", b"TalkIntercom\0"), sub(*b"NAME", 0x80Eu32.to_le_bytes()), sub(*b"DATA", pos),
    ]);
    let placed = [placed, intercom].concat();
    let cell = record(b"CELL", CELL, &[sub(*b"EDID", b"TalkCell\0"), sub(*b"DATA", [1])]);
    let cell = [cell, group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &placed))].concat();
    let topic = record(b"DIAL", TOPIC, &[sub(*b"EDID", b"TestTopic\0")]);
    let line = record(b"INFO", LINE, &[sub(*b"DATA", [0; 4]), sub(*b"NAM1", b"Test line.\0")]);
    let greeting = record(b"DIAL", GREETING, &[sub(*b"EDID", b"GREETING\0")]);
    let hello = record(b"INFO", FormId(0x80C), &[sub(*b"DATA", [0; 4]), sub(*b"NAM1", b"Hello.\0")]);
    let dialogue = [topic, group(TOPIC.0.to_le_bytes(), 7, &line), greeting, group(GREETING.0.to_le_bytes(), 7, &hello)].concat();
    let bytes = [
        header,
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE, b"Player\0"), npc(actor, b"TestNpc\0")].concat()),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"TACT", 0, &record(b"TACT", FormId(0x80E), &[sub(*b"EDID", b"TestIntercom\0")])),
        group(*b"DIAL", 0, &dialogue),
    ].concat();
    fnv_esm::Plugin::parse(&bytes, "SayInfoTest.esm".into()).unwrap()
}

fn with_speaker(closed: bool, test: impl for<'a, 'w> FnOnce(&mut Pilot, &mut Hands<'a, 'w>, &'a crate::nav::NavState)) {
    with_speaker_on_mesh(closed, None, test);
}

fn with_speaker_on_mesh(closed: bool, mesh: Option<NavMeshRecord>, test: impl for<'a, 'w> FnOnce(&mut Pilot, &mut Hands<'a, 'w>, &'a crate::nav::NavState)) {
    let mut script = nvf_play::script::fixtures::over_plugins(&[line_fixture()]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
    game.player_entered(Some(CELL));
    let mut world = crate::outfits::tests::empty_world_data();
    let mut index = fnv_world::WorldIndex::default();
    index.cells.insert(CELL.0, fnv_world::index::Cell { form_id: CELL.0, data_flags: 1, ..Default::default() });
    world.index = Box::leak(Box::new(index));
    let mesh = mesh.unwrap_or_else(|| NavMeshRecord {
        form_id: 0x809,
        vertices: vec![[-200.0, -400.0, 0.0], [1600.0, 0.0, 0.0], [-200.0, 400.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1; 3], flags: 0, cover: 0 }],
        ..Default::default()
    });
    let mut nav = crate::nav::NavState::without_graph();
    nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&mesh, Some(CELL.0), Some(SPACE))]));
    let mut closed_nav = crate::nav::NavState::without_graph();
    let island = NavMeshRecord {
        form_id: 0x80A,
        vertices: vec![[-20.0, -20.0, 0.0], [20.0, -20.0, 0.0], [0.0, 40.0, 0.0]],
        triangles: mesh.triangles.clone(),
        ..Default::default()
    };
    closed_nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&island, Some(CELL.0), Some(SPACE))]));
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState {
        forms,
        refs,
        world: fnv_sim::World::new(forms, refs, Default::default()),
    };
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
    let mut hands = Hands {
        script: &mut script,
        sim: &mut sim,
        phys: &mut PhysState::default(),
        player: &mut Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 0.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        },
        intent: &mut MoveIntent::default(),
        control: &mut PlayerControl::default(),
        locks: &ControlLocks::default(),
        location: &Location {
            world: 0,
            interior: Some(CELL.0),
        },
        target: &Target::default(),
        nav: Some(if closed { &closed_nav } else { &nav }),
        world: &world,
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
        dt: 0.0,
    };
    let mut pilot = Pilot::new(vec![], None, true);
    pilot.actions.push(Action::SayInfo { info: format!("0x{:08X}", LINE.0), speaker: Some("TalkRef".into()), force: false });
    test(&mut pilot, &mut hands, &nav);
}

fn speak(hands: &mut Hands<'_, '_>) {
    assert_eq!(hands.game(|g| g.say_by_script(NPC, None, TOPIC, false)), Some(Some(LINE)));
}

#[test]
fn repeated_frames_after_a_near_zero_put_do_not_rebuild_the_spent_walk() {
    with_speaker(false, |pilot, hands, _| {
        let observed = [320.0, 330.0, 0.0];
        hands.game(|g| g.world.get(NPC).unwrap().pos = observed);
        let goal = Place { space: SPACE, pos: observed };
        let path = hands.nav.unwrap().graph.find_path(hands.here(), goal, &Default::default()).unwrap();
        assert!(path.goal_snap > 16.0);
        let snapped = Place { pos: path.end().unwrap(), ..goal };
        let mut spent = walk_to(snapped, Some(NPC), NEAR_TARGET, 0.0, hands.feet());
        spent.follower = Some(Follower::new(path));
        spent.snapped = Some([1.0, 0.0, 0.0]);
        spent.replans = REPLANS + 1;
        pilot.phase = Phase::Walk(spent);

        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
        assert_eq!(hands.feet()[0], 1.0);
        for frame in 1..=240 {
            pilot.now = f64::from(frame) / 60.0;
            assert_eq!(step(pilot, hands), None);
            assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
        }
        assert_eq!(pilot.findings.iter().filter(|finding| finding["kind"] == "stuck").count(), 1);
        speak(hands);
        assert_eq!(step(pilot, hands), Some(None));
    });
}

#[test]
fn normal_approach_resumes_when_the_speaker_moves_and_completes_on_speech() {
    with_speaker(false, |pilot, hands, _| {
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::Walk(_)));
        hands.put(Place { space: SPACE, pos: AT });
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));

        let next = [AT[0] + 300.0, 0.0, 0.0];
        hands.game(|g| g.world.get(NPC).unwrap().pos = next);
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::Walk(_)));
        hands.put(Place { space: SPACE, pos: next });
        assert_eq!(step(pilot, hands), None);
        speak(hands);
        assert_eq!(step(pilot, hands), Some(None));
        assert!(pilot.findings.is_empty());
    });
}

#[test]
fn a_far_recovery_put_keeps_probing_without_greeting_until_a_late_route_opens() {
    with_speaker(true, |pilot, hands, open_nav| {
        let goal = Place { space: SPACE, pos: AT };
        let path = open_nav.graph.find_path(hands.here(), goal, &Default::default()).unwrap();
        let mut spent = walk_to(goal, Some(NPC), NEAR_TARGET, 0.0, hands.feet());
        spent.follower = Some(Follower::new(path));
        spent.snapped = Some([1.0, 0.0, 0.0]);
        spent.replans = REPLANS + 1;
        pilot.phase = Phase::Walk(spent);
        assert_eq!(step(pilot, hands), None);
        assert_eq!(hands.feet()[0], 1.0);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { probe: Some(_), why: None, .. }));
        assert!(say_info_moved(hands.here(), goal, NEAR_TARGET));
        for probe in 1..=7 {
            pilot.now = f64::from(probe);
            assert_eq!(step(pilot, hands), None);
            assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
            assert_eq!(activation_count(hands), 0);
            assert_eq!(pilot.part, 0);
        }
        hands.nav = Some(open_nav);
        pilot.now = 8.0;
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::Walk(_)));
        assert!(pilot.say_info_retried);
        assert_eq!(activation_count(hands), 0);
        hands.put(goal);
        assert_eq!(step(pilot, hands), None);
        speak(hands);
        assert_eq!(step(pilot, hands), Some(None));
    });
}

fn activation_count(hands: &mut Hands<'_, '_>) -> usize {
    hands.game(|g| g.events.iter().filter(|event| matches!(&event.kind,
        EventKind::Activated { by: FormId::PLAYER_REF, .. })).count()).unwrap()
}

#[test]
fn six_seconds_beside_the_speaker_attempts_one_greeting() {
    with_speaker(false, |pilot, hands, _| {
        assert_eq!(step(pilot, hands), None);
        pilot.now = 2.0;
        assert_eq!(step(pilot, hands), None);
        hands.put(Place { space: SPACE, pos: AT });
        pilot.now = 20.0;
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
        assert_eq!(activation_count(hands), 0);
        pilot.now = 20.0 + STILL_SECS - 0.01;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(activation_count(hands), 0);
        pilot.now = 20.0 + STILL_SECS;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(activation_count(hands), 1);
        assert_eq!(hands.game(|g| g.dialogue.as_ref().map(|c| c.actor)), Some(Some(NPC)));
        hands.game(|g| g.end_dialogue());
        pilot.now += STILL_SECS + 1.0;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(activation_count(hands), 1);
    });
}

#[test]
fn a_quiet_conversation_through_the_waited_for_intercom_stays_open() {
    with_speaker(false, |pilot, hands, _| {
        pilot.actions[0] = Action::SayInfo { info: format!("0x{:08X}", LINE.0), speaker: Some("TalkIntercom".into()), force: false };
        hands.game(|g| g.extra.entry(INTERCOM).or_default().talking_actor = Some(NPC));
        hands.put(Place { space: SPACE, pos: AT });
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { speaker: INTERCOM, .. }));
        let serial = hands.game(|g| {
            g.start_dialogue(INTERCOM, Some(GREETING)).unwrap();
            g.dialogue_serial
        }).unwrap();
        assert_eq!(step(pilot, hands), None);
        hands.game(|g| {
            let c = g.dialogue.as_mut().unwrap();
            c.line = None;
            c.topic_list = true;
            c.choices.clear();
        });
        for now in [1.0, 2.0, 7.0] {
            pilot.now = now;
            assert_eq!(step(pilot, hands), None);
            assert_eq!(hands.game(|g| g.dialogue.as_ref().map(|c| (g.dialogue_serial, c.actor, c.through))),
                Some(Some((serial, NPC, Some(INTERCOM)))));
            assert_eq!(pilot.talk_picks, 0);
            assert!(pilot.stuck_talk.is_none());
        }
    });
}

#[test]
fn a_distant_conversation_leaves_an_open_approach_to_resume_after_it_ends() {
    with_speaker(false, |pilot, hands, _| {
        let goal = Place { space: SPACE, pos: AT };
        let start = hands.here();
        assert!(say_info_moved(start, goal, NEAR_TARGET));
        assert!(say_info_route(hands, goal));
        hands.player.heading = std::f32::consts::FRAC_PI_2;
        assert_eq!(step(pilot, hands), None);
        assert!(hands.intent.forward > 0.0);

        hands.game(|g| g.start_dialogue(NPC, Some(GREETING)).unwrap());
        *hands.intent = MoveIntent::default();
        pilot.now = 1.0;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(hands.intent.forward, 0.0);
        assert_eq!(hands.game(|g| g.dialogue.is_some()), Some(true));

        hands.game(|g| g.end_dialogue());
        pilot.now = 2.0;
        assert_eq!(hands.here().pos, start.pos);
        assert_eq!(hands.place_of("TalkRef").unwrap().1.pos, goal.pos);
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::Walk(_)));
        assert!(hands.intent.forward > 0.0);
        assert_eq!(activation_count(hands), 0);

        hands.put(goal);
        assert_eq!(step(pilot, hands), None);
        speak(hands);
        assert_eq!(step(pilot, hands), Some(None));
    });
}

fn two_floor_mesh() -> NavMeshRecord {
    NavMeshRecord {
        form_id: 0x809,
        // The route turns back on the way down, ending directly below its start.
        vertices: vec![
            [400.0, -100.0, 0.0], [400.0, 100.0, 0.0], [0.0, 0.0, 0.0],
            [590.0, -100.0, -60.0], [590.0, 100.0, -60.0],
            [400.0, -100.0, -120.0], [400.0, 100.0, -120.0], [0.0, 0.0, -120.0],
        ],
        triangles: [
            ([0, 1, 2], [1, -1, -1]), ([1, 0, 3], [0, -1, 2]), ([1, 3, 4], [1, 3, -1]),
            ([4, 3, 5], [2, -1, 4]), ([4, 5, 6], [3, 5, -1]), ([6, 5, 7], [4, -1, -1]),
        ].into_iter().map(|(v, edges)| Triangle { v, edges, flags: 0, cover: 0 }).collect(),
        ..Default::default()
    }
}

#[test]
fn stationary_speaker_below_the_player_stays_on_the_open_route_after_dialogue() {
    with_speaker_on_mesh(false, Some(two_floor_mesh()), |pilot, hands, _| {
        let goal = Place { space: SPACE, pos: [0.0, 0.0, -120.0] };
        let start = hands.here();
        hands.game(|g| g.world.get(NPC).unwrap().pos = goal.pos);
        assert!(say_info_route(hands, goal));
        assert!(say_info_moved(start, goal, NEAR_TARGET));
        hands.player.heading = std::f32::consts::FRAC_PI_2;

        hands.game(|g| g.start_dialogue(NPC, Some(GREETING)).unwrap());
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::Walk(_)));
        assert_eq!(hands.intent.forward, 0.0);

        hands.game(|g| g.end_dialogue());
        pilot.now = 1.0;
        assert_eq!(hands.here(), start);
        assert_eq!(hands.place_of("TalkRef").unwrap().1, goal);
        assert_eq!(step(pilot, hands), None);
        let Phase::Walk(walk) = &pilot.phase else { panic!("the open approach was consumed") };
        assert!(walk.follower.is_some(), "the ramp route should be followed");
        assert!(hands.intent.forward > 0.0);
        assert_eq!(activation_count(hands), 0);

        hands.player.feet = goal.pos;
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
        speak(hands);
        assert_eq!(step(pilot, hands), Some(None));
    });
}

#[test]
fn finishing_the_old_approach_replans_when_the_speaker_changes_floors() {
    with_speaker_on_mesh(false, Some(two_floor_mesh()), |pilot, hands, _| {
        let old = Place { space: SPACE, pos: [320.0, 0.0, 0.0] };
        let live = Place { pos: [old.pos[0], old.pos[1], -120.0], ..old };
        hands.game(|g| g.world.get(NPC).unwrap().pos = old.pos);
        assert_eq!(step(pilot, hands), None);
        let Phase::Walk(walk) = &pilot.phase else { panic!("expected an approach") };
        let end = walk.follower.as_ref().unwrap().path.end().unwrap();
        assert!(!say_info_moved(Place { space: old.space, pos: end }, old, 0.01));

        hands.game(|g| g.world.get(NPC).unwrap().pos = live.pos);
        hands.player.feet = old.pos;
        assert!(say_info_route(hands, live));
        assert!(say_info_moved(hands.here(), live, NEAR_TARGET));
        pilot.now = 1.0;
        assert_eq!(step(pilot, hands), None);
        let Phase::Walk(walk) = &pilot.phase else { panic!("consumed the old approach") };
        assert_eq!(walk.goal, live);

        pilot.now = 2.0;
        assert_eq!(step(pilot, hands), None);
        let Phase::Walk(walk) = &pilot.phase else { panic!("did not follow the new route") };
        let end = walk.follower.as_ref().unwrap().path.end().unwrap();
        assert!(!say_info_moved(Place { space: live.space, pos: end }, live, 0.01));
        assert_eq!(activation_count(hands), 0);

        hands.player.feet = live.pos;
        assert_eq!(step(pilot, hands), None);
        assert!(matches!(pilot.phase, Phase::SayInfoWait { .. }));
    });
}
