use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::trace::EventKind;

const SCRIPT: FormId = FormId(0x801);
const NPC: FormId = FormId(0x802);
const CELL: FormId = FormId(0x803);
const READY: FormId = FormId(0x804);
const TOPIC: FormId = FormId(0x805);
const INTERCOM: FormId = FormId(0x80A);
const OTHER: FormId = FormId(0x808);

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

fn talk_plugin(scripted: bool, goodbye: bool) -> fnv_esm::Plugin {
    let actor = FormId(0x806);
    let header = record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]);
    // Synthetic OnActivate: if Ready == 1, Activate.
    let statement = |opcode: u16, body: &[u8]| {
        [opcode.to_le_bytes().as_slice(), &(body.len() as u16).to_le_bytes(), body].concat()
    };
    let expr = b" G\x01\x00 1 ==";
    let condition = statement(0x16, &[2u16.to_le_bytes().as_slice(), &(expr.len() as u16).to_le_bytes(), expr].concat());
    let body = [condition, statement(0x100d, &[0, 0]), statement(0x19, &[]), statement(0x11, &[])].concat();
    let begin = statement(0x10, &[fnv_game::game::event::ON_ACTIVATE.to_le_bytes().as_slice(), &(body.len() as u32).to_le_bytes()].concat());
    let code = [statement(0x1d, &[]), begin, body].concat();
    let mut script_header = [0; 20];
    script_header[4..8].copy_from_slice(&1u32.to_le_bytes());
    script_header[8..12].copy_from_slice(&(code.len() as u32).to_le_bytes());
    script_header[18] = 1;
    let script = record(b"SCPT", SCRIPT, &[
        sub(*b"EDID", b"TalkScript\0"), sub(*b"SCHR", script_header), sub(*b"SCDA", code),
        sub(*b"SCRO", READY.0.to_le_bytes()),
    ]);
    let ready = record(b"GLOB", READY, &[sub(*b"EDID", b"Ready\0"), sub(*b"FNAM", b"s"), sub(*b"FLTV", 0.0f32.to_le_bytes())]);
    let npc = |id, name: &[u8], scripted| {
        let mut fields = vec![
            sub(*b"EDID", name),
            sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
        ];
        if scripted {
            fields.push(sub(*b"SCRI", SCRIPT.0.to_le_bytes()));
        }
        record(b"NPC_", id, &fields)
    };
    let placed = record(b"ACHR", NPC, &[
        sub(*b"EDID", b"TalkRef\0"), sub(*b"NAME", actor.0.to_le_bytes()), sub(*b"DATA", [0; 24]),
    ]);
    let other = record(b"ACHR", OTHER, &[
        sub(*b"EDID", b"OtherRef\0"), sub(*b"NAME", 0x809u32.to_le_bytes()), sub(*b"DATA", [0; 24]),
    ]);
    let intercom = record(b"REFR", INTERCOM, &[
        sub(*b"NAME", 0x80Bu32.to_le_bytes()), sub(*b"DATA", [0; 24]),
    ]);
    let placed = [placed, other, intercom].concat();
    let cell = record(b"CELL", CELL, &[sub(*b"EDID", b"TalkCell\0"), sub(*b"DATA", [1])]);
    let cell = [cell, group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &placed))].concat();
    let topic = record(b"DIAL", TOPIC, &[sub(*b"EDID", b"GREETING\0")]);
    let flags = if goodbye { fnv_game::data::info_flag::GOODBYE as u8 } else { 0 };
    let line = record(b"INFO", FormId(0x807), &[sub(*b"DATA", [0, 0, flags, 0]), sub(*b"NAM1", b"Hello.\0")]);
    let dialogue = [topic, group(TOPIC.0.to_le_bytes(), 7, &line)].concat();
    let bytes = [
        header,
        group(*b"SCPT", 0, &script),
        group(*b"GLOB", 0, &ready),
        group(*b"TACT", 0, &record(b"TACT", FormId(0x80B), &[sub(*b"EDID", b"TestIntercom\0")])),
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE, b"Player\0", false), npc(actor, b"TestNpc\0", scripted), npc(FormId(0x809), b"OtherNpc\0", false)].concat()),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"DIAL", 0, &dialogue),
    ].concat();
    fnv_esm::Plugin::parse(&bytes, "PilotTalk.esm".into()).unwrap()
}

fn with_talk_hands(scripted: bool, goodbye: bool, test: impl FnOnce(&mut Hands<'_, '_>, &mut Pilot)) {
    let mut script = nvf_play::script::fixtures::over_plugins(&[talk_plugin(scripted, goodbye)]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
    game.player_entered(Some(CELL));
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
    let mut world = crate::outfits::tests::empty_world_data();
    let mut index = fnv_world::WorldIndex::default();
    index.cells.insert(CELL.0, fnv_world::index::Cell { form_id: CELL.0, data_flags: 1, ..Default::default() });
    world.index = Box::leak(Box::new(index));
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
        target: &Target(Some(nvf_play::activate::Targeted {
            form_id: NPC.0, name: "Test NPC".into(), action: nvf_play::activate::outcome::Action::Talk,
            distance: 0.0, source: nvf_play::activate::pick::Source::Collision, crime: false, empty: false, through: None,
        })),
        nav: None,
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
    let mut pilot = Pilot::new(vec![], None, false);
    pilot.actions.push(Action::Talk { actor: "TalkRef".into(), topic: None, label: None });
    pilot.phase = Phase::Aim(Aim { target: NPC, candidate: 0, since: 0.0, had: None });
    test(&mut hands, &mut pilot);
}

fn on_activate_runs(hands: &mut Hands<'_, '_>) -> usize {
    hands.game(|g| g.events.iter().filter(|e| {
        matches!(&e.kind, EventKind::BlockRun { block, on: Some(NPC), .. } if block == "OnActivate")
    }).count()).unwrap()
}

#[test]
fn a_scripted_exchange_defers_retries_for_its_speaker_and_listener() {
    with_talk_hands(true, false, |hands, pilot| {
        assert_eq!(step(pilot, hands), None);
        hands.game(|g| {
            g.set_global_by_script(READY, 1.0).unwrap();
            assert!(g.say_by_script(NPC, Some(OTHER), TOPIC, true).is_some());
        });
        pilot.now = 1.0;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(on_activate_runs(hands), 1);

        hands.game(|g| {
            for _ in 0..300 { g.tick(); }
            assert!(g.speech.is_empty());
            assert!(g.say_by_script(OTHER, Some(NPC), TOPIC, true).is_some());
        });
        pilot.now = 5.0;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(on_activate_runs(hands), 1);

        hands.game(|g| {
            for _ in 0..300 { g.tick(); }
            assert!(g.speech.is_empty());
        });
        pilot.now = 9.0;
        assert_eq!(step(pilot, hands), Some(None));
        assert_eq!(on_activate_runs(hands), 2);
        assert_eq!(hands.game(|g| talk_is_with(g, NPC)), Some(true));
    });
}

#[test]
fn unrelated_greeting_neither_completes_nor_prevents_a_due_retry() {
    with_talk_hands(true, false, |hands, pilot| {
        assert_eq!(step(pilot, hands), None);
        hands.game(|g| {
            g.force_greet(OTHER, None).unwrap();
            g.set_global_by_script(READY, 1.0).unwrap();
        });
        pilot.now = 0.99;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(on_activate_runs(hands), 1);
        assert_eq!(hands.game(|g| talk_is_with(g, OTHER)), Some(true));

        pilot.now = 1.0;
        assert_eq!(step(pilot, hands), Some(None));
        assert_eq!(on_activate_runs(hands), 2);
        assert_eq!(hands.game(|g| talk_is_with(g, NPC)), Some(true));
    });
}

#[test]
fn normal_talk_opens_dialogue_with_one_activation() {
    with_talk_hands(false, false, |hands, pilot| {
        assert_eq!(step(pilot, hands), Some(None));
        assert_eq!(hands.game(|g| g.dialogue.as_ref().map(|c| c.actor)), Some(Some(NPC)));
        let activations = hands.game(|g| g.events.iter().filter(|e| {
            matches!(&e.kind, EventKind::Activated { by: FormId::PLAYER_REF, .. })
        }).count());
        assert_eq!(activations, Some(1));
    });
}

#[test]
fn an_open_conversation_preempts_a_retry_and_a_closed_gate_expires() {
    with_talk_hands(true, false, |hands, pilot| {
        assert_eq!(step(pilot, hands), None);
        hands.game(|g| g.start_dialogue(NPC, None).unwrap());
        pilot.now = 1.0;
        assert_eq!(step(pilot, hands), Some(None));
        assert_eq!(on_activate_runs(hands), 1);
    });
    with_talk_hands(true, false, |hands, pilot| {
        assert_eq!(step(pilot, hands), None);
        pilot.now = 10.0;
        assert!(matches!(step(pilot, hands), Some(Some(_))));
        assert_eq!(on_activate_runs(hands), 1);
    });
}

fn open_intercom(hands: &mut Hands<'_, '_>) {
    hands.game(|g| {
        g.extra.entry(INTERCOM).or_default().talking_actor = Some(NPC);
        g.start_dialogue(INTERCOM, None).unwrap();
        assert_eq!(g.dialogue.as_ref().map(|c| (c.actor, c.through)), Some((NPC, Some(INTERCOM))));
    });
}

#[test]
fn starting_talk_ignores_the_same_actor_speaking_through_another_reference() {
    with_talk_hands(false, false, |hands, pilot| {
        open_intercom(hands);
        pilot.phase = Phase::Begin;
        assert_eq!(step(pilot, hands), None);
        assert_eq!(pilot.part, 0);
        assert_eq!(hands.game(|g| talk_is_with(g, INTERCOM)), Some(true));
    });
}

#[test]
fn ordinary_and_named_talk_replace_the_same_actor_at_a_different_reference() {
    for topic in [None, Some("GREETING".into())] {
        with_talk_hands(false, false, |hands, pilot| {
            open_intercom(hands);
            pilot.actions[0] = Action::Talk { actor: "TalkRef".into(), topic, label: None };
            assert!(matches!(pilot.phase, Phase::Aim(_)));
            assert_eq!(step(pilot, hands), Some(None));
            assert_eq!(hands.game(|g| talk_is_with(g, NPC)), Some(true));
        });
    }
}

#[test]
fn a_pending_talk_ignores_the_same_actor_speaking_through_another_reference() {
    with_talk_hands(false, false, |hands, pilot| {
        // A pending Talk waiting for NPC to open dialogue must ignore the same actor at INTERCOM.
        (pilot.part, pilot.phase) = (2, Phase::Wait { until: 5.0 });
        assert_eq!(hands.game(|g| g.dialogue.is_none()), Some(true));
        // The same actor speaking through an intercom opens a conversation at that reference.
        open_intercom(hands);
        for now in [0.0, 4.99] {
            pilot.now = now;
            assert_eq!(step(pilot, hands), None);
            assert_eq!(hands.game(|g| talk_is_with(g, INTERCOM)), Some(true));
        }
        pilot.now = 5.0;
        assert!(matches!(step(pilot, hands), Some(Some(why)) if why.contains("no conversation")));
        assert_eq!(hands.game(|g| talk_is_with(g, INTERCOM)), Some(true));
    });
}
