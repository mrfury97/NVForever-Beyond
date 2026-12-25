//! `RemoveScriptPackage` ends a flight a function started (`ForceFlee`), and only that one
//! (`docs/design/script-function-audit-2026-10-19.md`; `schemas/script/notes.json`,
//! RemoveScriptPackage: "it cancels one a function started").

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const NPC: u32 = 0x830;
const PACK_STILL: u32 = 0x863;
const BARE_REF: u32 = 0x320;
const PACKED_REF: u32 = 0x321;
const MORALE_REF: u32 = 0x322;
const IDLE_REF: u32 = 0x323;
const SCARED_REF: u32 = 0x324;
const PACK_FLEE: u32 = 0x864;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    for v in [50u16, 0, 1, 0, 0, 100] {
        d.extend(v.to_le_bytes());
    }
    d.extend(0f32.to_le_bytes());
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn placed(fid: u32, edid: &str) -> Vec<u8> {
    record(b"ACHR", 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), acbs()]),
        record(b"NPC_", 0, NPC, &[sub(b"EDID", z("Fleer")), acbs()]),
    ]
    .concat();
    let refs = [placed(BARE_REF, "BareRef"), placed(PACKED_REF, "PackedRef"), placed(MORALE_REF, "MoraleRef"), placed(IDLE_REF, "IdleRef"), placed(SCARED_REF, "ScaredRef")].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    // A Travel package with every behaviour bit clear, as `factions.rs` builds one.
    let pack = record(
        b"PACK",
        0,
        PACK_STILL,
        &[
            sub(b"EDID", z("Still")),
            sub(b"PKDT", [&0x1000u32.to_le_bytes()[..], &[6, 0], &[0; 6]].concat()),
            sub(b"PLDT", [0i32.to_le_bytes(), 0u32.to_le_bytes(), 0i32.to_le_bytes()].concat()),
            sub(b"PSDT", [&[0xFF, 0xFF, 0, 0xFF][..], &0u32.to_le_bytes()].concat()),
        ],
    );
    // A Flee Not Combat package (type 10), its other fields as the Travel's.
    let flee = record(
        b"PACK",
        0,
        PACK_FLEE,
        &[
            sub(b"EDID", z("FleeIt")),
            sub(b"PKDT", [&0x1000u32.to_le_bytes()[..], &[10, 0], &[0; 6]].concat()),
            sub(b"PSDT", [&[0xFF, 0xFF, 0, 0xFF][..], &0u32.to_le_bytes()].concat()),
        ],
    );
    [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"PACK", &[pack, flee].concat()),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "RemoveScriptPackageFlee.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

fn n(g: &mut Game, expr: &str) -> f64 {
    let body = format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n");
    match g.run_query(&body, RunCtx::default()).unwrap_or_else(|e| panic!("{expr}: {e}")) {
        XVal::Num(x) => x,
        v => panic!("{expr}: {v:?}"),
    }
}

fn run(g: &mut Game, line: &str) {
    g.run_query(&format!("Begin Function {{ }}\n{line}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{line}: {e}"));
}

const FLEE: f64 = 16.0;

#[test]
fn remove_script_package_ends_a_force_flee_with_no_package_ever_added() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.extra.get(&FormId(BARE_REF)).is_none(), "no extra entry before any package call");

    run(&mut g, "BareRef.ForceFlee");
    assert_eq!(n(&mut g, "BareRef.IsFleeing"), 1.0);
    assert_eq!(n(&mut g, "BareRef.GetCurrentAIProcedure"), FLEE);

    run(&mut g, "BareRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "BareRef.IsFleeing"), 0.0);
    assert_ne!(n(&mut g, "BareRef.GetCurrentAIProcedure"), FLEE);
    assert!(!g.awareness.tactics.flights.contains_key(&FormId(BARE_REF)));
}

#[test]
fn remove_script_package_clears_both_the_package_and_the_forced_flight() {
    let f = fixture();
    let mut g = game(&f);

    run(&mut g, "PackedRef.AddScriptPackage Still");
    assert_eq!(n(&mut g, "PackedRef.GetIsCurrentPackage Still"), 1.0);
    run(&mut g, "PackedRef.ForceFlee");
    assert_eq!(n(&mut g, "PackedRef.IsFleeing"), 1.0);
    assert_eq!(n(&mut g, "PackedRef.GetCurrentAIProcedure"), FLEE);

    run(&mut g, "PackedRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "PackedRef.IsFleeing"), 0.0);
    assert_ne!(n(&mut g, "PackedRef.GetCurrentAIProcedure"), FLEE);
    assert_eq!(n(&mut g, "PackedRef.GetIsCurrentPackage Still"), 0.0);
    assert!(g.extra.get(&FormId(PACKED_REF)).is_some_and(|e| e.script_package.is_none()));
}

#[test]
fn a_morale_flight_survives_remove_script_package() {
    let f = fixture();
    let mut g = game(&f);

    // The combat AI's own flight (not a function's) is not cancelled [design].
    g.start_flight(FormId(MORALE_REF), FormId::PLAYER_REF, [0.0; 3]);
    assert!(g.awareness.tactics.flights.get(&FormId(MORALE_REF)).is_some_and(|f| !f.forced));
    assert_eq!(n(&mut g, "MoraleRef.IsFleeing"), 1.0);

    run(&mut g, "MoraleRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "MoraleRef.IsFleeing"), 1.0);
    assert_eq!(n(&mut g, "MoraleRef.GetCurrentAIProcedure"), FLEE);

    // A later morale flight replaces a forced one, so it is no longer cancellable.
    run(&mut g, "MoraleRef.ForceFlee");
    assert!(g.awareness.tactics.flights.get(&FormId(MORALE_REF)).is_some_and(|f| f.forced));
    g.start_flight(FormId(MORALE_REF), FormId::PLAYER_REF, [0.0; 3]);
    run(&mut g, "MoraleRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "MoraleRef.IsFleeing"), 1.0);
}

#[test]
fn remove_script_package_on_an_idle_actor_is_a_no_op() {
    let f = fixture();
    let mut g = game(&f);

    run(&mut g, "IdleRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "IdleRef.IsFleeing"), 0.0);
    assert_ne!(n(&mut g, "IdleRef.GetCurrentAIProcedure"), FLEE);
    assert!(g.awareness.tactics.flights.is_empty());
    // Twice, too.
    run(&mut g, "IdleRef.RemoveScriptPackage");
    assert_eq!(n(&mut g, "IdleRef.IsFleeing"), 0.0);
}

/// A Flee Not Combat package running from a threat reads as the original's run-time flee
/// package: IsFleeing 1, GetCurrentAIPackage 10 FLEE, GetCurrentAIProcedure 16 FLEE
/// [observed: #7392's capture]; with no threat its own 18 FLEE_NON_COMBAT, and IsFleeing 0.
#[test]
fn a_flee_not_combat_package_with_a_threat_reads_flee_and_is_fleeing() {
    use fnv_game::ai::AiPhase;
    let f = fixture();
    let mut g = game(&f);
    let a = FormId(SCARED_REF);
    run(&mut g, "ScaredRef.AddScriptPackage FleeIt");
    assert_eq!(n(&mut g, "ScaredRef.GetIsCurrentPackage FleeIt"), 1.0);
    // Not run by the AI layer, or with nothing to flee: its own package.
    assert_eq!((n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.IsFleeing")), (18.0, 0.0));
    g.set_ai_phase(a, Some(AiPhase::There));
    assert_eq!(n(&mut g, "ScaredRef.GetCurrentAIProcedure"), 34.0);
    // A threat: running from it, or standing at its location facing it.
    g.set_ai_phase(a, Some(AiPhase::Fleeing));
    assert_eq!([n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.GetCurrentAIProcedure"), n(&mut g, "ScaredRef.IsFleeing")], [10.0, 16.0, 1.0]);
    assert!(g.flees_by_package(a));
    g.package_goal_met(a);
    assert_eq!([n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.GetCurrentAIProcedure"), n(&mut g, "ScaredRef.IsFleeing")], [10.0, 16.0, 1.0]);
    // Safe again: its own package, done.
    g.set_ai_phase(a, Some(AiPhase::There));
    assert_eq!([n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.GetCurrentAIProcedure"), n(&mut g, "ScaredRef.IsFleeing")], [18.0, 17.0, 0.0]);
    // In combat the fight reads first, and its own flight stays COMBAT / FLEE.
    g.set_ai_phase(a, Some(AiPhase::Fleeing));
    g.start_combat(a, FormId::PLAYER_REF);
    assert_eq!((n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.GetCurrentAIProcedure")), (5.0, 13.0));
    g.start_flight(a, FormId::PLAYER_REF, [0.0; 3]);
    assert_eq!((n(&mut g, "ScaredRef.GetCurrentAIPackage"), n(&mut g, "ScaredRef.GetCurrentAIProcedure")), (5.0, 16.0));
}
