//! The extender's sections of a save (#7912): a round trip with every one filled keeps each,
//! and a load tells "none was saved" from "saved, but missing or unreadable".

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{GameConfig, GameSnapshot, SavedLambda, EXTENDER_SECTIONS, LAMBDA_BASE};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let npcs = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"NPC_", &npcs)].concat();
    let plugins = vec![Plugin::parse(&bytes, "SaveExtenderSectionsTest.esm".into()).unwrap()];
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

/// A snapshot of a fresh game with every extender section filled, its list marked as a
/// save marks it.
fn filled(f: &Fixture) -> GameSnapshot {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    let mut s = g.snapshot();
    assert_eq!(s.extender_saved, Some(Vec::new()), "a fresh game saves no extender state, and says so");
    let p = FormId::PLAYER_REF;
    s.ext.new_string("kept with the save".into());
    s.lambdas.push(SavedLambda { handle: Some(LAMBDA_BASE), unit: "test".into(), lambda: fnv_script::ir::XExpr::Num { value: 7.0, text: "7".into() }, inst: None });
    s.nx.0.entry(p).or_default().fl.insert("mymod:count".into(), fnv_extender::nvse_nx::NxVar { key: "MyMod:Count".into(), value: 3.0 });
    s.aux_timers.push(fnv_extender::nvse_jip2::SavedAuxTimer { owner: p, name: "cooldown".into(), remaining: 4.0, countdown: 10.0, flags: 7, paused: false, plugin: "mymod.esp".into() });
    s.jip10.added_vars.insert(p, vec!["fAdded".into()]);
    s.mark_extender_saved();
    s
}

#[test]
fn every_extender_section_survives_a_round_trip() {
    let f = fixture();
    let s = filled(&f);
    assert_eq!(s.extender_held(), EXTENDER_SECTIONS.to_vec(), "the test fills every section");
    let back: GameSnapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    // Field by field, so a failure names the section.
    assert_eq!(back.ext, s.ext, "ext");
    assert_eq!(back.lambdas, s.lambdas, "lambdas");
    assert_eq!(back.nx, s.nx, "nx");
    assert_eq!(back.aux_timers, s.aux_timers, "aux_timers");
    assert_eq!(back.jip10, s.jip10, "jip10");
    assert_eq!(back.extender_saved, s.extender_saved);
    assert!(back.extender_gaps().is_empty(), "{:?}", back.extender_gaps());
    assert!(GameSnapshot::extender_gaps_in(&serde_json::to_value(&s).unwrap()).is_empty());
}

#[test]
fn a_saved_section_that_does_not_load_is_named() {
    let f = fixture();
    let json = serde_json::to_value(filled(&f)).unwrap();
    let read = |edit: &dyn Fn(&mut serde_json::Map<String, Json>)| -> GameSnapshot {
        let mut v = json.clone();
        edit(v.as_object_mut().unwrap());
        let s: GameSnapshot = serde_json::from_value(v.clone()).unwrap();
        // The check on the JSON (a save made with another load order) says the same.
        assert_eq!(GameSnapshot::extender_gaps_in(&v), s.extender_gaps());
        s
    };

    // A section renamed (as a newer build might) or lost: listed, but nothing read.
    let renamed = read(&|o| {
        let nx = o.remove("nx").unwrap();
        o.insert("nx_vars".into(), nx);
        o.remove("aux_timers");
    });
    assert!(renamed.nx.is_empty());
    assert_eq!(renamed.extender_gaps(), vec!["nx (missing or unreadable)".to_string(), "aux_timers (missing or unreadable)".to_string()]);

    // Written in a shape this build does not read: it comes back empty.
    let reshaped = read(&|o| {
        o.insert("jip10".into(), serde_json::json!({ "vars_added": { "20": ["fAdded"] } }));
    });
    assert!(reshaped.jip10.is_empty());
    assert_eq!(reshaped.extender_gaps(), vec!["jip10 (missing or unreadable)".to_string()]);

    // A section a newer build saved that this one does not know.
    let newer = read(&|o| {
        o["extender_saved"].as_array_mut().unwrap().push("kNVSE_hooks".into());
    });
    assert_eq!(newer.extender_gaps(), vec!["kNVSE_hooks (not known to this build)".to_string()]);

    // No extender state saved: nothing to say.
    let none = read(&|o| {
        for k in EXTENDER_SECTIONS {
            o.remove(k);
        }
        o.insert("extender_saved".into(), Json::Array(Vec::new()));
    });
    assert!(none.extender_held().is_empty());
    assert!(none.extender_gaps().is_empty());

    // A save from before the list: it cannot tell, so it says nothing either.
    let old = read(&|o| {
        o.remove("extender_saved");
        o.remove("nx");
    });
    assert_eq!(old.extender_saved, None);
    assert!(old.extender_gaps().is_empty());

    // Unreadable on its own (a save with another load order reads each section apart; the
    // whole snapshot would not read at all, and the load is refused).
    let mut bad = json.clone();
    bad["ext"] = Json::String("not a store".into());
    let gaps = GameSnapshot::extender_gaps_in(&bad);
    assert_eq!(gaps.len(), 1);
    assert!(gaps[0].starts_with("ext (unreadable: "), "{gaps:?}");
}
