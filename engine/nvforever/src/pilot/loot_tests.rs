use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::trace::EventKind;

const ITEM: FormId = FormId(0x800);
const SCRIPT: FormId = FormId(0x801);
const BODY: FormId = FormId(0x802);
const CONTAINER: FormId = FormId(0x803);
const PICKUP: FormId = FormId(0x804);
const CELL: FormId = FormId(0x805);
const PLAYER: FormId = FormId::PLAYER_REF;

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

fn loot_plugin() -> fnv_esm::Plugin {
    let actor = FormId(0x806);
    let container = FormId(0x807);
    let header = record(
        b"TES4",
        FormId(0),
        &[sub(
            *b"HEDR",
            [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat(),
        )],
    );
    // Begin OnAdd, End. The runtime records the execution of the empty block.
    let code = [
        0x1d, 0, 0, 0, 0x10, 0, 6, 0, 3, 0, 4, 0, 0, 0, 0x11, 0, 0, 0,
    ];
    let mut script_header = [0; 20];
    script_header[8..12].copy_from_slice(&(code.len() as u32).to_le_bytes());
    script_header[18] = 1;
    let script = record(
        b"SCPT",
        SCRIPT,
        &[
            sub(*b"EDID", b"LootScript\0"),
            sub(*b"SCHR", script_header),
            sub(*b"SCDA", code),
        ],
    );
    let item = record(
        b"KEYM",
        ITEM,
        &[
            sub(*b"EDID", b"TestKey\0"),
            sub(*b"SCRI", SCRIPT.0.to_le_bytes()),
            sub(*b"DATA", [0; 8]),
        ],
    );
    let npc = |id, name: &[u8]| {
        record(
            b"NPC_",
            id,
            &[
                sub(*b"EDID", name),
                sub(
                    *b"DATA",
                    [100i32.to_le_bytes().as_slice(), &[5; 7]].concat(),
                ),
            ],
        )
    };
    let container_base = record(b"CONT", container, &[sub(*b"EDID", b"TestContainer\0")]);
    let placed = |sig, id, base: FormId| {
        record(
            sig,
            id,
            &[sub(*b"NAME", base.0.to_le_bytes()), sub(*b"DATA", [0; 24])],
        )
    };
    let refs = [
        placed(b"ACHR", BODY, actor),
        placed(b"REFR", CONTAINER, container),
        placed(b"REFR", PICKUP, ITEM),
    ]
    .concat();
    let cell = record(
        b"CELL",
        CELL,
        &[sub(*b"EDID", b"TestCell\0"), sub(*b"DATA", [1])],
    );
    let cell = [
        cell,
        group(
            CELL.0.to_le_bytes(),
            6,
            &group(CELL.0.to_le_bytes(), 9, &refs),
        ),
    ]
    .concat();
    let bytes = [
        header,
        group(*b"SCPT", 0, &script),
        group(*b"KEYM", 0, &item),
        group(
            *b"NPC_",
            0,
            &[
                npc(FormId::PLAYER_BASE, b"Player\0"),
                npc(actor, b"TestActor\0"),
            ]
            .concat(),
        ),
        group(*b"CONT", 0, &container_base),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ]
    .concat();
    fnv_esm::Plugin::parse(&bytes, "PilotLoot.esm".into()).unwrap()
}

fn assert_loot_runs_on_add(errand: Errand, source: Option<FormId>, remaining: i32, expected: i32) {
    let mut script = ScriptState::over_plugins(&[loot_plugin()]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.player_entered(Some(CELL));
    if let Some(source) = source {
        game.world.add_item(source, ITEM, 2).unwrap();
    }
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
    let check = |g: &mut Game| {
        assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), expected);
        if let Some(from) = source {
            assert_eq!(g.world.item_count(from, ITEM).unwrap(), remaining);
        }
        let key = g.data.script(SCRIPT).unwrap().key();
        let runs = g.events.iter().filter(|e| {
            matches!(&e.kind, EventKind::BlockRun { unit, block, on: Some(PLAYER) } if *unit == key && block == "OnAdd")
        }).count();
        assert_eq!(runs, 1, "the player's item script must run exactly once");
    };
    let mut pilot = Pilot::new(vec![], None, false);
    let place = Place {
        space: Space::Interior(CELL.0),
        pos: [0.0; 3],
    };
    pilot.errand = Some((
        errand,
        walk_to(place, None, NEAR_TARGET, 0.0, [0.0; 3]),
        0.0,
        1,
    ));
    assert!(run_errand(&mut pilot, &mut hands));
    // Use the raw world swap to check that the event ran before any later inventory observation.
    with_world(hands.script.rt.as_mut().unwrap(), hands.sim, |rt| {
        check(&mut rt.game)
    });
    hands.game(check).unwrap();
}

#[test]
fn search_errand_runs_on_add_for_the_keys_it_loots() {
    assert_loot_runs_on_add(Errand::Search(BODY), Some(BODY), 0, 2);
}

#[test]
fn take_errand_runs_on_add_for_a_partial_stack() {
    assert_loot_runs_on_add(
        Errand::Take {
            from: CONTAINER,
            item: ITEM,
            collection: false,
            lying: false,
        },
        Some(CONTAINER),
        1,
        1,
    );
}

#[test]
fn take_errand_ordinary_pickup_still_runs_on_add_only_once() {
    assert_loot_runs_on_add(
        Errand::Take {
            from: PICKUP,
            item: ITEM,
            collection: false,
            lying: true,
        },
        None,
        0,
        1,
    );
}
