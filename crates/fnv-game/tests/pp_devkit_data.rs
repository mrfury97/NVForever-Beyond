//! Standalone integration test for `nvse_pp_devkit::load_devkit_from_data` via `Game::new`.
//! Kept out of `tests/main.rs` so mutating process-wide `mod_files::Roots` cannot race
//! sibling integration tests.

mod common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::mod_files::{self, Roots};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::PathBuf;

const WEAP: u32 = 0x810;
const IMOD: u32 = 0x811;

struct RootsGuard {
    previous: Roots,
    dir: PathBuf,
}

impl Drop for RootsGuard {
    fn drop(&mut self) {
        mod_files::set_roots(self.previous.clone());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn val(g: &mut Game, expr: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n"), Default::default())
        .expect("the query runs")
}

#[test]
fn load_devkit_from_data_runs_on_game_new() {
    let tmp = std::env::temp_dir().join(format!("nvf_pp_devkit_data_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mods = tmp.join("Devkit").join("Mods").join("SyntheticKitMod");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(
        mods.join("TestItem.kit"),
        "Link: Gun {\n    Slot: \"SlotB\" {\n        Add: ModBeta\n    }\n    TestPair: 4\n}\n",
    )
    .unwrap();

    let mut previous = Roots::default();
    mod_files::update_roots(|r| {
        previous = std::mem::replace(
            r,
            Roots {
                read: vec![tmp.clone()],
                ..Default::default()
            },
        );
    });
    let _guard = RootsGuard { previous, dir: tmp };

    let functions_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let json: Json = serde_json::from_str(&std::fs::read_to_string(&functions_path).unwrap()).unwrap();
    let table = FunctionTable::load(&functions_path).unwrap();
    let weap = record(b"WEAP", 0, WEAP, &[sub(b"EDID", z("Gun")), sub(b"DATA", vec![0; 15])]);
    let imod = record(b"IMOD", 0, IMOD, &[sub(b"EDID", z("ModBeta"))]);
    let plugin = [
        tes4(),
        top(b"IMOD", &imod),
        top(b"WEAP", &weap),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&plugin, "PPDevkitDataTest.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);

    // Game::new calls load_devkit_from_data directly.
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    assert!(g.pp.slots.contains("slotb"));
    assert_eq!(val(&mut g, "GetFormTrait 0 Gun \"TestPair\""), XVal::Num(4.0));
    // Slot defined on base form but nothing attached yet -> HasExtendedMods returns 0.
    assert_eq!(val(&mut g, "HasExtendedMods Gun"), XVal::Num(0.0));
    assert_eq!(val(&mut g, "AttachMod Gun \"SlotB\" ModBeta"), XVal::Num(1.0));
    assert_eq!(val(&mut g, "HasExtendedMods Gun"), XVal::Num(1.0));
}
