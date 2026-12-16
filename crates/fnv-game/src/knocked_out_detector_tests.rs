//! A knocked-out NPC detects no one from the moment it goes down, not once its last
//! readings expire a second later (#7361); up and measured again, it detects again.

use crate::common::*;
use crate::detection::{Band, Detection, Settings, Situation};
use crate::game::{Game, GameConfig, RunCtx};
use crate::unconscious::Cause;
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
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
    let plugins = vec![Plugin::parse(&bytes, "KoDet.esm".into()).unwrap()];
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
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn detected(value: f64) -> (Detection, f64) {
    (Detection { value, band: Band::Detected, clear: true, ..Default::default() }, 0.0)
}

/// The player close by in full light, in plain view: detected by any measure.
fn in_plain_view() -> Situation {
    Situation { distance: 64.0, exterior: true, line_of_sight: true, in_view: true, light: 100.0, ..Default::default() }
}

#[test]
fn a_knocked_out_detector_stops_detecting_at_once_and_again_once_up() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    let (npc, me) = (FormId(NPC_REF), FormId::PLAYER_REF);

    g.detection.pairs.insert((npc, me), detected(80.0));
    g.detection.pairs.insert((me, npc), detected(70.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetDetected Player)"), XVal::Num(1.0));
    assert_eq!(g.player_detectors_for_sneak(), vec![npc]);
    assert!(g.player_detected_for_sneak());

    // Knocked out: on the same tick, with no time passing.
    assert!(g.knock_out(npc, Cause::Fatigue, Some(me)));
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetDetected Player)"), XVal::Num(0.0));
    assert!(g.player_detectors_for_sneak().is_empty());
    assert!(!g.player_detected_for_sneak());
    assert!(g.detecting_actors(me).is_empty());
    // No one detected: the empty list is ar_Null (`nvse_jip11::refs`).
    assert_eq!(q(&mut g, "SetFunctionValue (ar_Size (GuardRef.GetDetectedActors))"), XVal::Num(-1.0));
    // Hidden in place: the pair is still there, its sight kept (GetLineOfSight).
    assert!(g.detection.get(npc, me).is_some_and(|d| d.band == Band::Hidden && d.clear));
    // The player still detects the body.
    assert!(g.detection.get(me, npc).is_some_and(|d| d.band == Band::Detected));

    // Measured while it still lies: it stays hidden.
    let s = Settings::read(&g);
    let (d, _) = g.detect(&s, npc, me, &in_plain_view());
    assert_eq!(d.band, Band::Hidden);
    assert!(g.player_detectors_for_sneak().is_empty());

    // Up and measured again: it detects the player again.
    g.end_knockout(npc);
    let (d, _) = g.detect(&s, npc, me, &in_plain_view());
    assert_eq!(d.band, Band::Detected);
    assert_eq!(q(&mut g, "SetFunctionValue (GuardRef.GetDetected Player)"), XVal::Num(1.0));
    assert_eq!(g.player_detectors_for_sneak(), vec![npc]);
}

#[test]
fn a_knocked_down_player_keeps_its_own_detections() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    let (npc, me) = (FormId(NPC_REF), FormId::PLAYER_REF);

    g.detection.pairs.insert((me, npc), detected(70.0));
    assert!(g.knock_out(me, Cause::Paralyzed, None));
    assert_eq!(q(&mut g, "SetFunctionValue (Player.GetDetected GuardRef)"), XVal::Num(1.0));
    let s = Settings::read(&g);
    let (d, _) = g.detect(&s, me, npc, &in_plain_view());
    assert_eq!(d.band, Band::Detected);
}
