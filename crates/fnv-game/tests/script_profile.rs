//! The script profiler (`fnv_game::script_profile`) over real script runs: a run is
//! counted on its unit with its statements, a classic function it calls on the function's
//! name, and the step budget's error as a problem of the script. On a synthetic plugin
//! with two globals.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::script_profile::{lock, ScriptProfile, Shared};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn glob(fid: u32, name: &str) -> Vec<u8> {
    record(b"GLOB", 0, fid, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'l']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())])
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let bytes = [tes4(), top(b"GLOB", &[glob(0x900, "TestCount"), glob(0x901, "TestLoop")].concat())].concat();
    let plugins = vec![Plugin::parse(&bytes, "Profile.esm".into()).unwrap()];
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

fn query(g: &mut Game, body: &str) -> Result<fnv_script::vm::XVal, String> {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default())
}

#[test]
fn a_profiled_run_counts_its_statements_its_functions_and_its_budget_error() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: false, max_steps: 1000, ..GameConfig::default() });
    let p: Shared = Arc::new(Mutex::new(ScriptProfile::new(None, Duration::from_secs(3600))));
    g.set_script_profile(Some(p.clone()));
    assert!(g.script_profile_on());
    g.script_profile_frame();
    query(&mut g, "int i\nwhile i < 50\nlet i := i + 1\nset TestCount to GetRandomPercent\nloop").unwrap();
    assert!(query(&mut g, "int i\nwhile i < 1000\nlet i := i + 1\nloop").is_err(), "over the budget");
    let j = lock(&p).json();
    let scripts = j["scripts"].as_array().unwrap();
    let total = |k: &str| scripts.iter().map(|x| x["window"][k].as_u64().unwrap()).sum::<u64>();
    assert_eq!(total("calls"), 2, "two runs: {scripts:?}");
    assert!(total("steps") >= 1000, "{scripts:?}");
    let functions = j["functions"].as_array().unwrap();
    let rand = functions.iter().find(|x| x["name"] == "GetRandomPercent").unwrap_or_else(|| panic!("{functions:?}"));
    assert_eq!(rand["window"]["calls"], 50);
    assert!(j["pairs"].as_array().unwrap().iter().any(|x| x["function"] == "GetRandomPercent"));
    // Every script error the game traced is a problem of the profile too.
    let traced = g.events.iter().filter(|e| matches!(e.kind, fnv_game::trace::EventKind::ScriptError { .. })).count() as u64;
    let issues = j["issues"].as_array().unwrap();
    let counted: u64 = issues.iter().filter(|x| x["kind"] == "script_error").map(|x| x["count"].as_u64().unwrap()).sum();
    assert_eq!(counted, traced, "{issues:?}");
    // Nothing is left open between runs; the frame mark closes the frame and a report
    // names the parts.
    assert_eq!(j["unbalanced"], 0);
    g.script_profile_frame();
    let lines = g.script_profile_report().unwrap();
    assert!(lines.iter().any(|l| l.contains("GetRandomPercent")), "{lines:?}");
    g.set_script_profile(None);
    assert!(g.script_profile_report().is_none());
}
