//! Regression tests for SetRestrained 1 (and, following #7048, SetUnconscious 1) blocking
//! StartCombat (Wave 6D-8 probe `w6d8_09_set_restrained_lifestate_and_combat`).

use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC_BASE: u32 = 0x100;
const NPC_REF: u32 = 0x101;
const CELL: u32 = 0x400;

fn game_fixture() -> (GameData, FormStore, RefTable) {
    let npc = record(b"NPC_", 0, NPC_BASE, &[sub(b"EDID", z("GuardNpc"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![1])]);
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"EDID", z("GuardRef")), sub(b"NAME", u32s(&[NPC_BASE])), sub(b"DATA", vec![0; 24])]);
    let bytes = [
        tes4(),
        top(b"NPC_", &[record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), npc].concat()),
        top(b"CELL", &[cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &achr))].concat()),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "W6d8Restr.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    (data, forms, refs)
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}
{body}
End
"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

#[test]
fn restrained_actor_ignores_startcombat_until_unrestrained() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });

    q(&mut g, "GuardRef.SetRestrained 1");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetRestrained)"), XVal::Num(1.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetLifeState)"), XVal::Num(5.0));
    q(&mut g, "GuardRef.StartCombat Player");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(0.0));

    q(&mut g, "GuardRef.SetRestrained 0");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetLifeState)"), XVal::Num(0.0));
    q(&mut g, "GuardRef.StartCombat Player");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(1.0));
}

/// #7048: SetUnconscious 1 blocks StartCombat the way SetRestrained 1 does — an
/// unconscious actor takes no combat target (Game::begin_combat rejects e.unconscious)
/// — and SetUnconscious 0 lets it engage normally again. A knockout alone (out_cold but
/// not SetUnconscious) leaves the existing rules: a knocked-out actor keeps its fight.
#[test]
fn unconscious_actor_ignores_startcombat_until_awake() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });

    q(&mut g, "GuardRef.SetUnconscious 1");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetUnconscious)"), XVal::Num(1.0));
    q(&mut g, "GuardRef.StartCombat Player");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(0.0));

    q(&mut g, "GuardRef.SetUnconscious 0");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetUnconscious)"), XVal::Num(0.0));
    q(&mut g, "GuardRef.StartCombat Player");
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(1.0));
}

/// #7362 [observed: captures run15b_t1 and run15b_t2]: SetRestrained 1 on a combatant
/// ends its combat by the next settling, its StartCombat order with it, with no detection
/// round between; unrestrained, it does not fight again until told.
#[test]
fn restraining_a_fighter_ends_its_combat() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    q(&mut g, "GuardRef.StartCombat Player");
    g.settle_awareness();
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(1.0));
    q(&mut g, "GuardRef.SetRestrained 1");
    g.settle_awareness();
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(0.0));
    assert!(g.awareness.forced.is_empty(), "its StartCombat order went too");
    q(&mut g, "GuardRef.SetRestrained 0");
    g.settle_awareness();
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.IsInCombat)"), XVal::Num(0.0));
}
