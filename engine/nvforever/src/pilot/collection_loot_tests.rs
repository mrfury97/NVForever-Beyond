use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::trace::EventKind;

const ITEM: FormId = FormId(0x800);
const SCRIPT: FormId = FormId(0x801);
const BODY: FormId = FormId(0x802);
const CONTAINER: FormId = FormId(0x803);
const QUEST: FormId = FormId(0x804);
const QUEST_SCRIPT: FormId = FormId(0x808);
const COLLECTIBLE: &str = "ModCollectionToken";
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
    // Synthetic OnAdd script that increments the made-up quest counter by one.
    let statement = |opcode: u16, body: &[u8]| {
        [opcode.to_le_bytes().as_slice(), &(body.len() as u16).to_le_bytes(), body].concat()
    };
    let counter = [b'r', 1, 0, b's', 1, 0];
    let expr = [b" ".as_slice(), &counter, b" 1 +"].concat();
    let set = statement(0x15, &[counter.as_slice(), &(expr.len() as u16).to_le_bytes(), &expr].concat());
    let end = statement(0x11, &[]);
    let begin = statement(0x10, &[3u16.to_le_bytes().as_slice(), &((set.len() + end.len()) as u32).to_le_bytes()].concat());
    let code = [statement(0x1d, &[]), begin, set, end].concat();
    let mut script_header = [0; 20];
    script_header[4..8].copy_from_slice(&1u32.to_le_bytes());
    script_header[8..12].copy_from_slice(&(code.len() as u32).to_le_bytes());
    script_header[18] = 1;
    let script = record(
        b"SCPT",
        SCRIPT,
        &[
            sub(*b"EDID", b"LootScript\0"),
            sub(*b"SCHR", script_header),
            sub(*b"SCDA", code),
            sub(*b"SCRO", QUEST.0.to_le_bytes()),
        ],
    );
    let mut quest_header = [0; 20];
    quest_header[12..16].copy_from_slice(&1u32.to_le_bytes());
    quest_header[16] = 1;
    quest_header[18] = 1;
    let mut var = [0; 24];
    var[0] = 1;
    var[16] = 1;
    let quest_script = record(
        b"SCPT",
        QUEST_SCRIPT,
        &[sub(*b"EDID", b"CounterScript\0"), sub(*b"SCHR", quest_header), sub(*b"SLSD", var), sub(*b"SCVR", b"Collected\0")],
    );
    let quest = record(
        b"QUST",
        QUEST,
        &[sub(*b"EDID", b"CollectQuest\0"), sub(*b"SCRI", QUEST_SCRIPT.0.to_le_bytes()), sub(*b"DATA", [1, 0, 0, 0, 0, 0, 0, 0])],
    );
    let mut item = record(
        b"MISC",
        ITEM,
        &[
            sub(*b"EDID", [COLLECTIBLE.as_bytes(), &[0]].concat()),
            sub(*b"SCRI", SCRIPT.0.to_le_bytes()),
            sub(*b"DATA", [0; 8]),
        ],
    );
    item[8..12].copy_from_slice(&0x400u32.to_le_bytes()); // Quest Item flag.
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
        group(*b"SCPT", 0, &[script, quest_script].concat()),
        group(*b"QUST", 0, &quest),
        group(*b"MISC", 0, &item),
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

fn with_loot_hands(test: impl FnOnce(&mut Hands<'_, '_>)) {
    let mut script = nvf_play::script::fixtures::over_plugins(&[loot_plugin()]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(PLAYER).unwrap().cell = Some(CELL);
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
    test(&mut hands);
}

#[test]
fn ten_distinct_dogtag_acquisitions_advance_the_quest_counter_through_both_loot_paths() {
    with_loot_hands(|hands| {
        let mut pilot = Pilot::new(vec![], None, true);
        let place = Place { space: Space::Interior(CELL.0), pos: [0.0; 3] };
        for n in 1..=10 {
            let (source, errand) = if n % 2 == 0 {
                (BODY, Errand::Search(BODY))
            } else {
                (CONTAINER, Errand::Take { from: CONTAINER, item: ITEM, collection: false, lying: false })
            };
            hands.game(|g| g.world.add_item(source, ITEM, 1).unwrap());
            pilot.errand = Some((errand, walk_to(place, None, NEAR_TARGET, 0.0, place.pos), 0.0, 1));
            assert!(run_errand(&mut pilot, hands));
            // Inspect after player_action snapshots inventory and then after another observation.
            let check = |g: &mut Game| {
                assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), n);
                assert_eq!(g.world.item_count(source, ITEM).unwrap(), 0);
                assert_eq!(runner::quest_field(g, "CollectQuest", "var.Collected").unwrap(), json!(f64::from(n)));
                let runs = g.events.iter().filter(|e| {
                    matches!(&e.kind, EventKind::BlockRun { block, on: Some(PLAYER), .. } if block == "OnAdd")
                }).count();
                assert_eq!(runs, n as usize);
            };
            with_world(hands.script.rt.as_mut().unwrap(), hands.sim, |rt| check(&mut rt.game));
            hands.game(check).unwrap();
        }
    });
}

#[test]
fn generic_collection_errand_fires_on_add_once_per_unit_in_stack() {
    with_loot_hands(|hands| {
        hands.game(|g| g.world.add_item(CONTAINER, ITEM, 3).unwrap());
        let mut pilot = Pilot::new(vec![], None, false);
        pilot.collection_left = 3;
        let place = Place { space: Space::Interior(CELL.0), pos: [0.0; 3] };
        pilot.errand = Some((
            Errand::Take { from: CONTAINER, item: ITEM, collection: true, lying: false },
            walk_to(place, None, NEAR_TARGET, 0.0, place.pos),
            0.0,
            1,
        ));
        assert!(run_errand(&mut pilot, hands));
        hands.game(|g| {
            assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), 3);
            assert_eq!(g.world.item_count(CONTAINER, ITEM).unwrap(), 0);
            assert_eq!(runner::quest_field(g, "CollectQuest", "var.Collected").unwrap(), json!(3.0));
            let runs = g.events.iter().filter(|e| {
                matches!(&e.kind, EventKind::BlockRun { block, on: Some(PLAYER), .. } if block == "OnAdd")
            }).count();
            assert_eq!(runs, 3, "collection errand must fire OnAdd once per transferred unit");
        }).unwrap();
    });
}

#[test]
fn single_chain_initializes_and_reconciles_collection_stock_against_given_inventory() {
    with_loot_hands(|hands| {
        // Simulate given-state inventory containing 2 units at chain start in a single-chain run (campaign = false).
        hands.game(|g| g.world.add_item(PLAYER, ITEM, 2).unwrap());
        let mut single = Pilot::new(vec![], None, false);
        single.init_collection_stock(&mut hands.sim.world);
        single.collection_left = 1;
        // Given-state items must NOT be claimed as newly collected in single-chain runs.
        assert_eq!(single.claim_collection(ITEM, 2), 1);
        // Acquiring 1 new unit satisfies the step.
        hands.game(|g| g.world.add_item(PLAYER, ITEM, 1).unwrap());
        assert_eq!(single.claim_collection(ITEM, 3), 0);

        // After handing over 2 units (leaving 1), reconcile lowers credited stock to 1 so a
        // subsequent newly acquired unit satisfies the next collection step.
        hands.game(|g| g.world.remove_item(PLAYER, ITEM, 2).unwrap());
        single.reconcile_collection_stock(&hands.sim.world);
        single.collection_left = 1;
        assert_eq!(single.claim_collection(ITEM, 1), 1);
        hands.game(|g| g.world.add_item(PLAYER, ITEM, 1).unwrap());
        assert_eq!(single.claim_collection(ITEM, 2), 0);
    });

    // Also verify end-to-end step() + errand with given-state inventory in a collection run.
    with_loot_hands(|hands| {
        hands.game(|g| g.world.add_item(PLAYER, ITEM, 2).unwrap());
        hands.game(|g| g.world.add_item(CONTAINER, ITEM, 2).unwrap());
        let mut pilot = Pilot::new(vec![], None, true);
        pilot.init_collection_stock(&mut hands.sim.world);
        pilot.actions.push(Action::AddItem { to: "player".into(), item: COLLECTIBLE.into(), count: 1 });

        assert_eq!(step(&mut pilot, hands), None);
        assert!(matches!(pilot.errand, Some((Errand::Take { from: CONTAINER, collection: true, .. }, ..))));

        pilot.errand.as_mut().unwrap().3 = 1;
        assert!(run_errand(&mut pilot, hands));
        assert_eq!(step(&mut pilot, hands), Some(None));
        hands.game(|g| {
            assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), 3);
            assert_eq!(g.world.item_count(CONTAINER, ITEM).unwrap(), 1);
        }).unwrap();
    });
}

#[test]
fn mid_walk_pickup_reduces_the_transfer_and_any_fallback_grant() {
    for (available, expected_transfer) in [(5, 2), (1, 1)] {
        with_loot_hands(|hands| {
            hands.game(|g| g.world.add_item(CONTAINER, ITEM, available).unwrap());
            let mut pilot = Pilot::new(vec![], None, true);
            pilot.actions.push(Action::AddItem { to: "player".into(), item: COLLECTIBLE.into(), count: 3 });
            assert_eq!(step(&mut pilot, hands), None);
            assert!(matches!(pilot.errand, Some((Errand::Take { from: CONTAINER, .. }, ..))));

            hands.game(|g| g.world.add_item(PLAYER, ITEM, 1).unwrap());
            pilot.errand.as_mut().unwrap().3 = 1;
            assert!(run_errand(&mut pilot, hands));
            hands.game(|g| {
                assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), 1 + expected_transfer);
                assert_eq!(g.world.item_count(CONTAINER, ITEM).unwrap(), available - expected_transfer);
            });
            assert_eq!(step(&mut pilot, hands), Some(None));
            hands.game(|g| assert_eq!(g.world.item_count(PLAYER, ITEM).unwrap(), 3));
            assert_eq!(pilot.headless.values().sum::<u32>(), u32::from(available == 1));
        });
    }
}
