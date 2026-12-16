//! `actor.StopCombatAlarmOnActor` ends the calling actor's own combat as well as its
//! hunters' (#7390) [observed: 2026-12-11, FNV 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30:
//! an `LvlFiendGun` fighting the player and a `GSSettlerAAM` called it; it dropped to
//! IsInCombat 0 with no combat target, and the settler left combat too].

use crate::common::*;
use crate::functions::{Args, Ctx};
use crate::game::GameConfig;
use crate::{Game, GameData};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL: u32 = 0x200;
const FIEND_BASE: u32 = 0x800;
const SETTLER_BASE: u32 = 0x801;
const FIEND: FormId = FormId(0x900);
const SETTLER: FormId = FormId(0x901);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn achr(id: FormId, base: u32) -> Vec<u8> {
    let data = [0f32; 6].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", 0, id.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn fixture() -> Fixture {
    let refs = [achr(FIEND, FIEND_BASE), achr(SETTLER, SETTLER_BASE)].concat();
    let cell = [
        record(b"CELL", 0, CELL, &[sub(b"DATA", vec![1])]),
        group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &refs)),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, FIEND_BASE, &[sub(b"EDID", z("TestFiend"))]),
        record(b"NPC_", 0, SETTLER_BASE, &[sub(b"EDID", z("TestSettler"))]),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "StopCombatAlarm.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn call(g: &mut Game, on: FormId) {
    let ctx = Ctx { unit: "test".into(), opcode: 0x1101, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    crate::awareness::stop_combat_alarm_on_actor(g, &ctx, &Args(&[])).unwrap();
}

#[test]
fn the_caller_fighting_the_player_leaves_combat() {
    let f = fixture();
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.start_combat(FIEND, FormId::PLAYER_REF);
    assert!(g.awareness.state(FIEND).in_combat());
    assert_eq!(g.combat_target_of(FIEND), Some(FormId::PLAYER_REF));
    call(&mut g, FIEND);
    assert!(!g.awareness.state(FIEND).in_combat(), "the caller leaves combat (IsInCombat 0)");
    assert_eq!(g.combat_target_of(FIEND), None, "and has no combat target (GetCombatTarget 0)");
}

#[test]
fn the_caller_and_its_hunter_both_leave_combat() {
    let f = fixture();
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.start_combat(FIEND, FormId::PLAYER_REF);
    g.start_combat(FIEND, SETTLER);
    g.start_combat(SETTLER, FIEND);
    assert!(g.awareness.state(FIEND).in_combat() && g.awareness.state(SETTLER).in_combat());
    call(&mut g, FIEND);
    assert!(!g.awareness.state(FIEND).in_combat(), "the caller leaves combat");
    assert_eq!(g.combat_target_of(FIEND), None);
    assert!(!g.awareness.state(SETTLER).in_combat(), "its hunter leaves combat");
    assert_eq!(g.combat_target_of(SETTLER), None);
}

#[test]
fn the_player_calling_it_stops_its_hunters() {
    let f = fixture();
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.start_combat(FIEND, FormId::PLAYER_REF);
    g.start_combat(SETTLER, FIEND);
    call(&mut g, FormId::PLAYER_REF);
    assert!(!g.awareness.state(FIEND).in_combat(), "the player's hunter stops");
    assert!(g.awareness.state(SETTLER).in_combat(), "a fight not about the player goes on");
}
