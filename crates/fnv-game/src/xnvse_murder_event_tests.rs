//! xNVSE's OnMurder reaches `SetEventHandler` handlers once, with the murdered actor and
//! the murderer, when the player murders a Neutral NPC, and not for an Evil one (#9153).

use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x902;
const NEUTRAL: FormId = FormId(0x910);
const EVIL: FormId = FormId(0x911);

/// An NPC_ base whose ACBS holds `karma` (the f32 after the six u16 fields).
fn npc(id: u32, edid: &str, karma: f32) -> Vec<u8> {
    let mut acbs = 0u32.to_le_bytes().to_vec();
    for v in [50u16, 0, 1, 0, 0, 100] {
        acbs.extend(v.to_le_bytes());
    }
    acbs.extend(karma.to_le_bytes());
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    record(b"NPC_", 0, id, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs)])
}

fn make_data() -> (GameData, FormStore, RefTable) {
    let placed = |id: FormId, base: u32, edid: &str| record(b"ACHR", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let refs = [placed(NEUTRAL, 0x801, "MurderNeutralRef"), placed(EVIL, 0x802, "MurderEvilRef")].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("MurderCell")), sub(b"DATA", vec![1])]);
    let cell_grp = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &refs))].concat();
    let npcs = [record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]), npc(0x801, "MurderNeutral", 0.0), npc(0x802, "MurderEvil", -500.0)].concat();
    let bytes = [tes4(), top(b"NPC_", &npcs), top(b"CELL", &cell_grp)].concat();
    let plugins = vec![Plugin::parse(&bytes, "MurderEvent.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let placed = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &placed);
    (data, forms, placed)
}

fn run(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap()
}

fn num(g: &mut Game, key: &str) -> f64 {
    match run(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")")) {
        XVal::Num(n) => n,
        other => panic!("expected a number for {key}, got {other:?}"),
    }
}

fn form(g: &mut Game, key: &str) -> FormId {
    match run(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")")) {
        XVal::Ref(id) => FormId(id),
        other => panic!("expected a reference for {key}, got {other:?}"),
    }
}

#[test]
fn on_murder_fires_once_for_a_neutral_npc_the_player_kills_and_not_for_an_evil_one() {
    let (data, forms, placed) = make_data();
    let mut g = Game::new(&data, World::new(&forms, &placed, SimConfig::default()), GameConfig::default());
    g.loaded_cells.insert(FormId(CELL));
    run(
        &mut g,
        "SetEventHandler \"OnMurder\" (Begin Function {ref rVictim, ref rMurderer}\nSetModLocalData \"n\" ((GetModLocalData \"n\") + 1)\nSetModLocalData \"victim\" rVictim\nSetModLocalData \"murderer\" rMurderer\nEnd)",
    );

    assert!(g.kill(EVIL, Some(FormId::PLAYER_REF)));
    assert_eq!(num(&mut g, "n"), 0.0, "killing an Evil NPC is no murder");

    assert!(g.kill(NEUTRAL, Some(FormId::PLAYER_REF)));
    assert_eq!(num(&mut g, "n"), 1.0, "one OnMurder for the Neutral NPC");
    assert_eq!(form(&mut g, "victim"), NEUTRAL);
    assert_eq!(form(&mut g, "murderer"), FormId::PLAYER_REF);
    assert!(g.player.murderer);

    // A second kill of the dead NPC fires nothing more.
    assert!(!g.kill(NEUTRAL, Some(FormId::PLAYER_REF)));
    assert_eq!(num(&mut g, "n"), 1.0);
}
