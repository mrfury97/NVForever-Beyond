//! The repairs a load makes to a save an earlier build left stuck (`save_repairs`, #6059).

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    game::{Game, GameConfig, InstKey},
    save_repairs,
    trace::EventKind,
    GameData,
};
use fnv_script::{vm::Value, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const VISITED: FormId = FormId(0x800);
const SCRIPT: FormId = FormId(0x801);
const QUEST: FormId = FormId(0x802);
const DOOR_BASE: FormId = FormId(0x803);
const CELL: FormId = FormId(0x804);
const DOOR: FormId = FormId(0x805);
/// `L38EntranceOpen`'s index in the quest's script.
const OPEN_VAR: u32 = 1;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

/// The records the repair names, by the Editor IDs FalloutNV.esm gives them.
fn fixture() -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let glob = record(b"GLOB", 0, VISITED.0, &[sub(b"EDID", z("VStoryEventVisitsLucky38")), sub(b"FNAM", vec![b's']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]);
    let scpt = record(b"SCPT", 0, SCRIPT.0, &[vec![sub(b"EDID", z("VDialogueLucky38EntranceScript"))], unit(1, &[], &[(OPEN_VAR, "L38EntranceOpen", 1)], &[])].concat());
    let quest = record(
        b"QUST",
        0,
        QUEST.0,
        &[sub(b"EDID", z("VDialogueLucky38Entrance")), sub(b"SCRI", SCRIPT.0.to_le_bytes().to_vec()), sub(b"DATA", [vec![1, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat())],
    );
    let door_base = record(b"DOOR", 0, DOOR_BASE.0, &[sub(b"EDID", z("Lucky38EntranceDoor"))]);
    let door = record(b"REFR", 0, DOOR.0, &[sub(b"EDID", z("Lucky38EntranceDoorActor")), sub(b"NAME", DOOR_BASE.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL.0, &[sub(b"EDID", z("Lucky38Exterior"))]);
    let children = group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &door));
    let bytes = [
        tes4(),
        top(b"GLOB", &glob),
        top(b"NPC_", &player),
        top(b"SCPT", &scpt),
        top(b"QUST", &quest),
        top(b"DOOR", &door_base),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "SaveRepairsTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn door_open(g: &mut Game<'_>) -> bool {
    g.world.get(DOOR).unwrap().open
}

fn open_var(g: &Game<'_>) -> f64 {
    g.var(InstKey::Quest { quest: QUEST }, OPEN_VAR as u16).num()
}

#[test]
fn a_save_inside_the_lucky_38_without_its_door_opened_gets_it_opened_once() {
    let f = fixture();
    let mut g = game(&f);
    // Never been inside: nothing to repair.
    assert!(save_repairs::after_restore(&mut g).is_empty());
    assert!(!door_open(&mut g));

    // Been inside past Victor on a build whose door did not block (#1541): the door and
    // the variable are set as Victor's lines set them, and the door is to be drawn again.
    g.world.set_global(VISITED, 1.0).unwrap();
    assert_eq!(save_repairs::after_restore(&mut g), vec![DOOR]);
    assert!(door_open(&mut g));
    assert_eq!(open_var(&g), 1.0);
    // Made once: a second load changes nothing.
    assert!(save_repairs::after_restore(&mut g).is_empty());
}

#[test]
fn a_save_whose_door_was_opened_by_victor_is_left_alone() {
    let f = fixture();
    let mut g = game(&f);
    g.world.set_global(VISITED, 1.0).unwrap();
    g.store(InstKey::Quest { quest: QUEST }, Some(SCRIPT), OPEN_VAR as u16, Value::Num(1.0), "test", false);
    assert!(save_repairs::after_restore(&mut g).is_empty());
    assert!(!door_open(&mut g), "a door the player's own game left closed again stays closed");
}

const MCM_SCRIPT: FormId = FormId(0x900);
const MCM_QUEST: FormId = FormId(0x901);
const MCM_MODS_LIST: FormId = FormId(0x902);
const MCM_STATE_VAR: u32 = 1;

fn mcm_fixture(include_mcm: bool, include_mcm_mods: bool, start_enabled: bool) -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let mut blocks = vec![tes4(), top(b"NPC_", &player)];
    if include_mcm {
        let scpt = record(
            b"SCPT",
            0,
            MCM_SCRIPT.0,
            &[vec![sub(b"EDID", z("MCMScript"))], unit(1, &[], &[(MCM_STATE_VAR, "iModCount", 1)], &[])].concat(),
        );
        let flags: u8 = u8::from(start_enabled);
        let quest = record(
            b"QUST",
            0,
            MCM_QUEST.0,
            &[
                sub(b"EDID", z("MCM")),
                sub(b"SCRI", MCM_SCRIPT.0.to_le_bytes().to_vec()),
                sub(b"DATA", [vec![flags, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat()),
            ],
        );
        blocks.push(top(b"SCPT", &scpt));
        blocks.push(top(b"QUST", &quest));
    }
    if include_mcm_mods {
        let flst = record(b"FLST", 0, MCM_MODS_LIST.0, &[sub(b"EDID", z("MCMMods"))]);
        blocks.push(top(b"FLST", &flst));
    }
    let bytes = blocks.concat();
    let plugins = vec![Plugin::parse(&bytes, "SaveRepairsMcmTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn mcm_started_events(g: &Game<'_>) -> usize {
    g.events.iter().filter(|e| matches!(e.kind, EventKind::QuestStarted { quest } if quest == MCM_QUEST)).count()
}

#[test]
fn stopped_start_enabled_mcm_quest_is_restarted_preserving_vars_once() {
    let f = mcm_fixture(true, true, true);
    let mut g = game(&f);
    assert!(g.start_quest(MCM_QUEST));
    assert!(g.quest_state(MCM_QUEST).running);

    // Preserve an existing quest script variable and simulate a save with MCM stopped.
    let key = InstKey::Quest { quest: MCM_QUEST };
    g.store(key, Some(MCM_SCRIPT), MCM_STATE_VAR as u16, Value::Num(7.0), "test", false);
    assert!(g.stop_quest(MCM_QUEST));
    assert!(!g.quest_state(MCM_QUEST).running);
    g.events.clear();

    assert!(save_repairs::after_restore(&mut g).is_empty());
    assert!(g.quest_state(MCM_QUEST).running);
    assert_eq!(g.var(key, MCM_STATE_VAR as u16).num(), 7.0, "existing quest script variables must be preserved");
    assert_eq!(mcm_started_events(&g), 1);

    // Second restore pass is a no-op once MCM is running.
    g.events.clear();
    assert!(save_repairs::after_restore(&mut g).is_empty());
    assert!(g.quest_state(MCM_QUEST).running);
    assert_eq!(mcm_started_events(&g), 0);
}

#[test]
fn stopped_mcm_quest_repair_respects_all_negative_guards() {
    // (a) Vanilla / no MCM quest present.
    {
        let f = mcm_fixture(false, false, false);
        let mut g = game(&f);
        g.events.clear();
        assert!(save_repairs::after_restore(&mut g).is_empty());
        assert_eq!(mcm_started_events(&g), 0);
    }

    // (b) MCM present without MCMMods: do not touch unrelated plugins.
    {
        let f = mcm_fixture(true, false, true);
        let mut g = game(&f);
        assert!(!g.quest_state(MCM_QUEST).running);
        g.events.clear();
        assert!(save_repairs::after_restore(&mut g).is_empty());
        assert!(!g.quest_state(MCM_QUEST).running);
        assert_eq!(mcm_started_events(&g), 0);
    }

    // (c) MCM + MCMMods present, but MCM is not start-enabled.
    {
        let f = mcm_fixture(true, true, false);
        let mut g = game(&f);
        assert!(!g.quest_state(MCM_QUEST).running);
        g.events.clear();
        assert!(save_repairs::after_restore(&mut g).is_empty());
        assert!(!g.quest_state(MCM_QUEST).running);
        assert_eq!(mcm_started_events(&g), 0);
    }

    // (d) MCM + MCMMods start-enabled and already running: untouched.
    {
        let f = mcm_fixture(true, true, true);
        let mut g = game(&f);
        assert!(g.start_quest(MCM_QUEST));
        assert!(g.quest_state(MCM_QUEST).running);
        g.events.clear();
        assert!(save_repairs::after_restore(&mut g).is_empty());
        assert!(g.quest_state(MCM_QUEST).running);
        assert_eq!(mcm_started_events(&g), 0);
    }
}

const CARD_A: FormId = FormId(0xA00);
const CARD_B: FormId = FormId(0xA01);
const JUNK: FormId = FormId(0xA02);

/// Two cards (INTV: suit, value), and a misc item that is no card.
fn card_fixture() -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let card = |id: FormId, name: &str, suit: u32, rank: u32| {
        record(b"CCRD", 0, id.0, &[sub(b"EDID", z(name)), sub(b"FULL", z(name)), sub(b"INTV", suit.to_le_bytes().to_vec()), sub(b"INTV", rank.to_le_bytes().to_vec())])
    };
    let junk = record(b"MISC", 0, JUNK.0, &[sub(b"EDID", z("TestJunk")), sub(b"FULL", z("Junk")), sub(b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let bytes = [tes4(), top(b"NPC_", &player), top(b"CCRD", &[card(CARD_A, "TestCardA", 1, 8), card(CARD_B, "TestCardB", 4, 9)].concat()), top(b"MISC", &junk)].concat();
    let plugins = vec![Plugin::parse(&bytes, "SaveRepairsCards.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

/// A save an earlier build made after Ringo's gift: the cards are items. The load moves
/// them into the player's cards, one per card form, and leaves everything else.
#[test]
fn cards_a_save_carries_as_items_move_into_the_players_cards_once() {
    let f = card_fixture();
    let mut g = game(&f);
    g.world.add_item(FormId::PLAYER_REF, CARD_A, 2).unwrap();
    g.world.add_item(FormId::PLAYER_REF, CARD_B, 1).unwrap();
    g.world.add_item(FormId::PLAYER_REF, JUNK, 3).unwrap();
    assert!(save_repairs::after_restore(&mut g).is_empty());
    let mut cards = g.player.caravan.cards.clone();
    cards.sort();
    assert_eq!(cards, vec![CARD_A, CARD_B]);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, CARD_A).unwrap(), 0);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, CARD_B).unwrap(), 0);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, JUNK).unwrap(), 3, "other items stay");
    // Made once: a second load adds nothing.
    save_repairs::after_restore(&mut g);
    assert_eq!(g.player.caravan.cards.len(), 2);
}
