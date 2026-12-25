use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::trace::EventKind;

const NPC: FormId = FormId(0x802);
const CELL: FormId = FormId(0x803);
const GREETING: FormId = FormId(0x804);
const NAMED: FormId = FormId(0x805);
const TOP: FormId = FormId(0x806);
const PARENT: FormId = FormId(0x807);
const DEPART: FormId = FormId(0x808);
const GOODBYE: FormId = FormId(0x809);
const QUEST: FormId = FormId(0x810);
const CHEST: FormId = FormId(0x811);
const PACK: FormId = FormId(0x812);
const INTERCOM: FormId = FormId(0x815);
const INTERCOM_GREETING: FormId = FormId(0x827);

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

fn caravan(nested: bool) -> fnv_esm::Plugin {
    let npc = |id, name: &[u8]| record(b"NPC_", id, &[
        sub(*b"EDID", name),
        sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
    ]);
    let actor = FormId(0x813);
    let container = FormId(0x814);
    let intercom = FormId(0x816);
    let placed = |sig, id, base: FormId, name: &[u8]| record(sig, id, &[
        sub(*b"EDID", name), sub(*b"NAME", base.0.to_le_bytes()), sub(*b"DATA", [0; 24]),
    ]);
    let refs = [placed(b"ACHR", NPC, actor, b"TalkRef\0"), placed(b"REFR", CHEST, container, b"ChestRef\0"), placed(b"REFR", INTERCOM, intercom, b"IntercomRef\0")].concat();
    let cell = record(b"CELL", CELL, &[sub(*b"EDID", b"Passage\0"), sub(*b"DATA", [1])]);
    let cell = [cell, group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &refs))].concat();
    let quest = record(b"QUST", QUEST, &[
        sub(*b"EDID", b"TestHappyTrails\0"), sub(*b"DATA", [1, 0, 0, 0, 0, 0, 0, 0]),
        sub(*b"INDX", 30u16.to_le_bytes()), sub(*b"QSDT", [0]),
    ]);
    let pack = record(b"MISC", PACK, &[
        sub(*b"EDID", b"TestCargo\0"), sub(*b"DATA", [1i32.to_le_bytes(), 90f32.to_le_bytes()].concat()),
    ]);
    let line = |id: u32, choices: &[FormId], weight_comparison: Option<u8>, goodbye: bool| {
        let mut fields = vec![
            sub(*b"DATA", [0, 0, if goodbye { 1 } else { 0 }, 0]),
            sub(*b"NAM1", b"Test conversation.\0"),
        ];
        fields.extend(choices.iter().map(|id| sub(*b"TCLT", id.0.to_le_bytes())));
        if let Some(comparison) = weight_comparison {
            // Compare the player's InventoryWeight with the caravan's 76-pound limit.
            fields.push(sub(*b"CTDA", [
                [comparison, 0, 0, 0].as_slice(), &76f32.to_le_bytes(), &14u32.to_le_bytes(),
                &u32::from(fnv_game::actor_values::INVENTORY_WEIGHT).to_le_bytes(), &[0; 4],
                &1u32.to_le_bytes(), &[0; 4],
            ].concat()));
        }
        if FormId(id) == INTERCOM_GREETING {
            // IsActorTalkingThroughActivator == 1 on the speaker.
            fields.push(sub(*b"CTDA", [
                &[0; 4], 1f32.to_le_bytes().as_slice(), &0x1AEu32.to_le_bytes(), &[0; 16],
            ].concat()));
        }
        record(b"INFO", FormId(id), &fields)
    };
    let topic = |id: FormId, name: &[u8], lines: Vec<u8>| {
        [record(b"DIAL", id, &[sub(*b"EDID", name)]), group(id.0.to_le_bytes(), 7, &lines)].concat()
    };
    let first = if nested { TOP } else { PARENT };
    let topics = [
        topic(GREETING, b"GREETING\0", [
            line(INTERCOM_GREETING.0, &[first], None, false),
            line(0x820, &[first], None, false),
        ].concat()),
        topic(NAMED, b"NamedOpening\0", line(0x821, &[first], None, false)),
        topic(TOP, b"TopTopic\0", line(0x822, &[PARENT], None, false)),
        topic(PARENT, b"CaravanTerms\0", [
            line(0x823, &[GOODBYE], Some(0x60), false),
            line(0x824, &[DEPART, GOODBYE], None, false),
        ].concat()),
        topic(DEPART, b"Depart\0", line(0x825, &[], None, false)),
        topic(GOODBYE, b"GOODBYE\0", line(0x826, &[], None, true)),
    ].concat();
    let bytes = [
        record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]),
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE, b"Player\0"), npc(actor, b"Guide\0")].concat()),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"TACT", 0, &record(b"TACT", intercom, &[sub(*b"EDID", b"TestIntercom\0")])),
        group(*b"CONT", 0, &record(b"CONT", container, &[sub(*b"EDID", b"Stash\0")])),
        group(*b"MISC", 0, &pack),
        group(*b"QUST", 0, &quest),
        group(*b"DIAL", 0, &topics),
    ].concat();
    fnv_esm::Plugin::parse(&bytes, "PilotCaravan.esm".into()).unwrap()
}

fn finish_line(hands: &mut Hands<'_, '_>) {
    hands.game(|g| {
        if g.dialogue.as_ref().is_some_and(|conversation| conversation.line.is_some()) {
            assert!(g.skip_response());
        }
    });
}

fn verify_caravan_retry(named: bool, nested: bool, through: Option<FormId>) {
    let mut script = nvf_play::script::fixtures::over_plugins(&[caravan(nested)]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
    game.player_entered(Some(CELL));
    let target = through.unwrap_or(NPC);
    if let Some(intercom) = through {
        game.extra.entry(intercom).or_default().talking_actor = Some(NPC);
    }
    assert!(game.set_stage(QUEST, 30));
    game.world.add_item(FormId::PLAYER_REF, PACK, 1).unwrap();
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
        target: &Target(Some(nvf_play::activate::Targeted {
            form_id: target.0, name: "Test NPC".into(), action: nvf_play::activate::outcome::Action::Talk,
            distance: 0.0, source: nvf_play::activate::pick::Source::Collision, crime: false, empty: false, through: None,
        })),
        nav: None,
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
        dt: 0.0,
    };
    let choose = |topic| Action::Choose { topic: Some(topic), prompt: None, index: None, max_frames: 300, label: None };
    let mut pilot = Pilot::new(vec![], None, false);
    pilot.actions = vec![
        Action::Talk { actor: if through.is_some() { "IntercomRef" } else { "TalkRef" }.into(), topic: named.then(|| "NamedOpening".into()), label: None },
        Action::GetQuest { quest: "TestHappyTrails".into(), fields: vec!["stage".into()], label: Some("stage 30".into()) },
        choose("Depart".into()),
    ];
    pilot.phase = Phase::Aim(Aim { target, candidate: 0, since: 0.0, had: None });
    assert_eq!(step(&mut pilot, &mut hands), Some(None));
    finish_line(&mut hands);
    if nested {
        hands.game(|g| g.choose(0).unwrap());
        finish_line(&mut hands);
    }
    hands.game(|g| g.choose(0).unwrap());
    // Hear the weight-limit line before its player-blocked choice.
    hear(&mut pilot, &mut hands);
    finish_line(&mut hands);
    pilot.next(None);
    assert_eq!(step(&mut pilot, &mut hands), Some(None));
    pilot.next(None);
    let completed = pilot.steps.clone();
    let observations = pilot.observations.clone();

    assert_eq!(step(&mut pilot, &mut hands), None);
    let retry = pilot.retalk.as_ref().unwrap();
    assert_eq!(retry.opening, named.then_some(NAMED));
    assert_eq!(retry.through, through);
    assert_eq!(hands.game(|g| g.world.item_count(CHEST, PACK).unwrap()), Some(1));
    let mut done = false;
    let mut checked_intercom = false;
    for _ in 0..8 {
        finish_line(&mut hands);
        let result = step(&mut pilot, &mut hands);
        if through.is_some() && !pilot.retalk.as_ref().is_some_and(|retry| retry.reopening) && !checked_intercom {
            let reopened = hands.game(|g| g.dialogue.as_ref().map(|c| (c.through, c.line.as_ref().map(|l| l.info)))).flatten();
            assert_eq!(reopened, Some((through, Some(INTERCOM_GREETING))));
            checked_intercom = true;
        }
        assert_eq!(pilot.i, 2, "recovery must stay on the blocked step");
        if let Some(error) = result {
            assert!(error.is_none(), "{error:?}");
            done = true;
            break;
        }
    }
    assert!(done);
    assert_eq!(checked_intercom, through.is_some());
    assert_eq!(pilot.steps, completed);
    assert_eq!(pilot.observations, observations);
    hands.game(|g| {
        assert_eq!(runner::quest_field(g, "TestHappyTrails", "stage").unwrap(), json!(30));
        let opened: Vec<_> = g.events.iter().filter_map(|e| match e.kind {
            EventKind::DialogueStarted { actor: NPC, topic } => Some(topic),
            _ => None,
        }).collect();
        let opening = if named { NAMED } else { GREETING };
        assert_eq!(opened, [opening, opening]);
        let retried: Vec<_> = g.events.iter().rev().take_while(|e| !matches!(e.kind, EventKind::DialogueStarted { .. }))
            .filter_map(|e| match e.kind { EventKind::ChoiceMade { topic, .. } => Some(topic), _ => None }).collect();
        assert_eq!(retried, if nested { vec![DEPART, PARENT, TOP] } else { vec![DEPART, PARENT] });
    });
}

#[test]
fn happy_trails_stage_30_retries_from_the_ordinary_opening() {
    verify_caravan_retry(false, false, None);
}

#[test]
fn nested_retry_preserves_the_named_opening_and_completed_steps() {
    verify_caravan_retry(true, true, None);
}

#[test]
fn retry_preserves_a_named_opening() {
    verify_caravan_retry(true, false, None);
}

#[test]
fn retry_reopens_through_the_intercom_with_its_conditional_greeting() {
    verify_caravan_retry(false, false, Some(INTERCOM));
}
