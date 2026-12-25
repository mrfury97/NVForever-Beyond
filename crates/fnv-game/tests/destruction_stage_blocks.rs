//! `Begin OnDestructionStageChange <stage>` (#3112): a block with a parameter runs for
//! the stage reached counted from 1, one without for every change. The fixture is TTW's
//! MQ11vertibirdPartyBus as plain numbers: 750 health, three stages (80 %; 50 % Cap
//! Damage and Destroy, burning 4 a second; 0 % Disable), and a script that waits for its
//! stage 3, as SCPT 0x0A096CC8 does before Liberty Prime's march goes on.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::data::{DestructionDef, DestructionStage as Stage};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const SCRIPT: u32 = 0x900;
const ACTI: u32 = 0x901;
const WRECK: u32 = 0x902;
const PARENT: u32 = 0x903;
const CHILD: u32 = 0x904;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// A script compiled from its source at load (it declares a string variable, which
/// makes the build compile it).
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn plugin_bytes() -> Vec<u8> {
    let source = "string_var sSource
short iAny\nshort iThird\nshort iSecond\nbegin OnDestructionStageChange\nset iAny to iAny + 1\nend\nbegin OnDestructionStageChange 3\nset iThird to iThird + 1\nend\nbegin OnDestructionStageChange 2\nset iSecond to iSecond + 1\nend\n";
    let scpt = source_script(SCRIPT, "TestWreckScript", source);
    let acti = record(b"ACTI", 0, ACTI, &[sub(b"EDID", z("TestWreck")), sub(b"SCRI", SCRIPT.to_le_bytes().to_vec())]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let data = [f32b(0.0), f32b(0.0), f32b(0.0), vec![0; 12]].concat();
    let wreck = record(b"REFR", 0, WRECK, &[sub(b"EDID", z("TestWreckRef")), sub(b"NAME", ACTI.to_le_bytes().to_vec()), sub(b"DATA", data.clone())]);
    // A second wreck with an enable parent, as Calvert Mansion's gas (#5329).
    let parent = record(b"REFR", 0, PARENT, &[sub(b"EDID", z("TestParentRef")), sub(b"NAME", ACTI.to_le_bytes().to_vec()), sub(b"DATA", data.clone())]);
    let xesp = [PARENT.to_le_bytes().to_vec(), vec![0; 4]].concat();
    let child = record(b"REFR", 0, CHILD, &[sub(b"EDID", z("TestChildRef")), sub(b"NAME", ACTI.to_le_bytes().to_vec()), sub(b"XESP", xesp), sub(b"DATA", data.clone())]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[wreck, parent, child].concat()));
    [
        tes4(),
        top(b"SCPT", &scpt),
        top(b"ACTI", &acti),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Wreck.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &j, &refs);
    let stage = |index: u8, health_percent: u8, flags: u8, self_damage_per_second: i32| Stage { health_percent, index, damage_stage: index + 1, flags, self_damage_per_second, ..Stage::default() };
    let stages = vec![stage(0, 80, 0, 0), stage(1, 50, Stage::CAP_DAMAGE | Stage::DESTROY, 4), stage(2, 0, Stage::DISABLE, 0)];
    data.destructibles.insert(FormId(ACTI), DestructionDef { health: 750, stages, ..DestructionDef::default() });
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

fn counts(g: &Game) -> (f64, f64, f64) {
    let v = |name| g.ref_var_named(FormId(WRECK), name).unwrap();
    (v("iAny"), v("iSecond"), v("iThird"))
}

/// Liberty Prime's 1000-damage shot on the wreck: capped at the Destroy stage (index 1,
/// its stage 2), then it burns to 0 % (index 2, its stage 3), which disables it. The
/// `3` block runs then, and once.
#[test]
fn a_stage_block_runs_for_its_stage_only() {
    let f = fixture();
    let mut g = game(&f);
    let wreck = FormId(WRECK);
    let c = g.damage_object(wreck, 1000.0).unwrap();
    assert_eq!((c.before, c.after, c.destroyed), (-1, 1, true));
    assert_eq!(counts(&g), (1.0, 1.0, 0.0));
    // 375 left at 4 a second: not there after 90 s, there after 94.
    let mut changes = Vec::new();
    for _ in 0..90 {
        changes.extend(g.destruction_tick(1.0));
    }
    assert!(changes.is_empty());
    assert_eq!(counts(&g), (1.0, 1.0, 0.0));
    for _ in 0..5 {
        changes.extend(g.destruction_tick(1.0));
    }
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].1.before, changes[0].1.after, changes[0].1.disabled), (1, 2, true));
    assert_eq!(counts(&g), (2.0, 1.0, 1.0));
    // Nothing more: it no longer burns.
    for _ in 0..10 {
        assert!(g.destruction_tick(1.0).is_empty());
    }
    assert_eq!(counts(&g), (2.0, 1.0, 1.0));
}

/// DamageObject, as Prime's trigger script calls it (`0x0A07FC39.damageobject 1000`),
/// goes the same way: the stage-2 block, not the stage-3 one, on the first hit.
#[test]
fn damage_object_runs_the_stage_block() {
    let f = fixture();
    let mut g = game(&f);
    g.run_query("Begin Function { }\nTestWreckRef.DamageObject 1000\nEnd\n", Default::default()).unwrap();
    assert_eq!(counts(&g), (1.0, 1.0, 0.0));
}

/// A destroyed object that still has post-destruction `self_damage_per_second` (like
/// vanilla cars at stage 4 `CAP_DAMAGE | DESTROY` with `self_dps = 1`, or this wreck at
/// stage 1 with `self_dps = 4`) rejects hits and blasts (`Game::damage_object`) while still
/// letting `destruction_tick` burn it down to its final stage [observed: original game,
/// 2026-12-24, #9850].
#[test]
fn destroyed_burning_object_rejects_hits_but_burns_to_final_stage() {
    let f = fixture();
    let mut g = game(&f);
    let wreck = FormId(WRECK);
    let c = g.damage_object(wreck, 1000.0).unwrap();
    assert_eq!((c.before, c.after, c.destroyed), (-1, 1, true));
    assert_eq!(g.extra[&wreck].burning, Some(4.0));
    // Hits and blasts cannot push a destroyed burning object to its final stage.
    assert!(g.damage_object(wreck, 1000.0).is_none());
    assert_eq!(counts(&g), (1.0, 1.0, 0.0));
    // Its own self-damage still advances stage 1 -> stage 2.
    let mut changes = Vec::new();
    for _ in 0..95 {
        changes.extend(g.destruction_tick(1.0));
    }
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].1.before, changes[0].1.after, changes[0].1.disabled), (1, 2, true));
    assert_eq!(counts(&g), (2.0, 1.0, 1.0));
}

/// A script's DamageObject still counts on a destroyed object, in full, on top of its fire
/// [observed: original game, 2026-12-24, #9850]: it brings the wreck's last stage at once,
/// with that stage's block and its Disable, queued for the engine; then nothing is left to
/// damage.
#[test]
fn damage_object_from_a_script_counts_on_a_destroyed_object() {
    let f = fixture();
    let mut g = game(&f);
    let wreck = FormId(WRECK);
    let damage = |g: &mut Game, n: u32| {
        g.run_query(&format!("Begin Function {{ }}\nTestWreckRef.DamageObject {n}\nEnd\n"), Default::default()).unwrap();
        std::mem::take(&mut g.destruction_changes)
    };
    // A hit destroys it: 375 of its 750 left.
    assert!(g.damage_object(wreck, 1000.0).unwrap().destroyed);
    // Short of the last stage: counted, no stage reached; the fire goes on from there.
    assert!(damage(&mut g, 300).is_empty());
    assert_eq!(g.extra[&wreck].damage, Some(675.0));
    assert!(g.destruction_tick(1.0).is_empty());
    assert_eq!(g.extra[&wreck].damage, Some(679.0));
    // A hit is still refused.
    assert!(g.damage_object(wreck, 1000.0).is_none());
    assert_eq!(g.extra[&wreck].damage, Some(679.0));
    let q = damage(&mut g, 1000);
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].0, q[0].1.before, q[0].1.after, q[0].1.disabled), (wreck, 1, 2, true));
    assert_eq!(counts(&g), (2.0, 1.0, 1.0));
    assert!(!g.world.is_enabled(wreck).unwrap());
    // At its last stage: no more changes and no fire.
    assert!(damage(&mut g, 1000).is_empty());
    assert!(g.destruction_tick(100.0).is_empty());
    assert_eq!(counts(&g), (2.0, 1.0, 1.0));
}

/// A stage's Disable flag disables a reference with an enable parent too (#5329: Calvert
/// Mansion's gas, whose script waits for GetDisabled), where the script function does
/// nothing; the parent stays enabled and GetDisabled answers 1 for the child alone.
#[test]
fn a_disable_stage_disables_a_reference_with_an_enable_parent() {
    let f = fixture();
    let mut g = game(&f);
    let (parent, child) = (FormId(PARENT), FormId(CHILD));
    assert!(g.world.is_enabled(child).unwrap());
    // The script function: no effect on it.
    g.run_query("Begin Function { }\nTestChildRef.Disable\nEnd\n", Default::default()).unwrap();
    assert!(g.world.is_enabled(child).unwrap());
    g.damage_object(child, 1000.0).unwrap();
    let mut changes = Vec::new();
    for _ in 0..100 {
        changes.extend(g.destruction_tick(1.0));
    }
    assert!(changes.iter().any(|(r, c)| *r == child && c.disabled));
    assert!(!g.world.is_enabled(child).unwrap());
    assert!(g.world.is_enabled(parent).unwrap());
    let disabled = g.run_query("Begin Function { }\nSetFunctionValue (TestChildRef.GetDisabled)\nEnd\n", Default::default()).unwrap();
    assert_eq!(disabled, fnv_script::vm::XVal::Num(1.0));
}
