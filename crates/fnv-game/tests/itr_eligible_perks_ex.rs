//! GetEligiblePerksEx through compiled scripts with synthetic perk requirements.
use crate::common;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::data::PerkDef;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use std::collections::BTreeMap;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const AVAILABLE: FormId = FormId(0x800);
const MIN_LEVEL: FormId = FormId(0x801);
const MAX_RANK: FormId = FormId(0x802);
const REQUIREMENT: FormId = FormId(0x803);

const CELL: u32 = 0x200;
const NPC_REF: FormId = FormId(0x300);
const CREATURE_REF: FormId = FormId(0x301);

fn actor_placements() -> Vec<u8> {
    use common::*;
    let list = |sig: &[u8; 4], id, base| {
        let entry = [1i16.to_le_bytes().to_vec(), vec![0; 2], u32s(&[base]), 1i16.to_le_bytes().to_vec(), vec![0; 2]].concat();
        top(sig, &record(sig, 0, id, &[sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", entry)]))
    };
    let placed = |sig: &[u8; 4], id, name, base| {
        record(sig, 0, id, &[sub(b"EDID", z(name)), sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])])
    };
    let refs = [
        placed(b"ACHR", NPC_REF.0, "LeveledNpcRef", 0x902),
        placed(b"ACRE", CREATURE_REF.0, "LeveledCreatureRef", 0x903),
        placed(b"REFR", 0x302, "NonActorRef", 0x904),
    ].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"DATA", vec![1])]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 0x900, &[sub(b"EDID", z("TestNpc"))])),
        top(b"CREA", &record(b"CREA", 0, 0x901, &[sub(b"EDID", z("TestCreature"))])),
        list(b"LVLN", 0x902, 0x900),
        list(b"LVLC", 0x903, 0x901),
        top(b"MISC", &record(b"MISC", 0, 0x904, &[sub(b"EDID", z("NonActor"))])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()))),
    ].concat()
}

fn read_map(g: &Game, value: &XVal) -> BTreeMap<String, XVal> {
    let XVal::Array(id) = value else { panic!("expected an array: {value:?}") };
    let array = &g.ext.arrays[id];
    assert_eq!(array.kind, ArrayKind::StringMap);
    array.entries.iter().map(|(k, v)| {
        let XKey::Str(key) = k else { panic!("expected a string key") };
        (key.clone(), v.clone())
    }).collect()
}

fn eligible(g: &mut Game, call: &str) -> Vec<BTreeMap<String, XVal>> {
    g.clear_console_locals();
    g.run_console_line("array_var result", Default::default()).unwrap();
    g.run_console_line(&format!("let result := {call}"), Default::default()).unwrap();
    let array = g.ext.arrays.values().find(|a| a.kind == ArrayKind::List
        && a.entries.first().is_some_and(|(_, v)| matches!(v, XVal::Array(id) if g.ext.arrays[id].kind == ArrayKind::StringMap
            && g.ext.arrays[id].entries.iter().any(|(key, _)| *key == XKey::Str("perk".into())))));
    array.into_iter().flat_map(|a| &a.entries).map(|(_, value)| read_map(g, value)).collect()
}

fn perks(rows: &[BTreeMap<String, XVal>]) -> Vec<XVal> {
    rows.iter().map(|row| row["perk"].clone()).collect()
}

fn with_game(test: impl FnOnce(&mut Game)) {
    let plugins = [Plugin::parse(&actor_placements(), "PerkQuery.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &json, &refs);
    let perk = PerkDef { name: "Available".into(), min_level: 1, playable: true, ranks: 1, ..PerkDef::default() };
    data.perks.insert(AVAILABLE, perk.clone());
    data.perks.insert(MIN_LEVEL, PerkDef { min_level: 3, ..perk.clone() });
    data.perks.insert(MAX_RANK, perk.clone());
    let condition = Condition {
        cmp: Cmp::Ge,
        or: false,
        run_on: RunOn::Subject,
        function: 80, // GetLevel.
        params: Vec::new(),
        rhs: Operand::Value(3.0),
    };
    data.perks.insert(REQUIREMENT, PerkDef { conditions: Some(vec![condition]), ..perk.clone() });
    data.perks.insert(FormId(0x804), PerkDef { playable: false, ..perk.clone() });
    data.perks.insert(FormId(0x805), PerkDef { is_trait: true, ..perk.clone() });
    data.perks.insert(FormId(0x806), PerkDef { hidden: true, ..perk.clone() });
    data.perks.insert(FormId(0x807), PerkDef { min_level: 0, ..perk });
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.level = Some(2);
    g.player.perks.insert(MAX_RANK, 1);

    g.player_entered(Some(FormId(CELL)));
    test(&mut g);
}

#[test]
fn flags_and_level_override_use_player_eligibility() {
    with_game(|g| {
        for call in ["GetEligiblePerksEx 0", "PlayerREF.GetEligiblePerksEx 0", "LeveledNpcRef.GetEligiblePerksEx 0"] {
            assert_eq!(perks(&eligible(g, call)), [XVal::Ref(AVAILABLE.0)]);
        }
        for (call, expected) in [
            ("GetEligiblePerksEx 4", vec![AVAILABLE, FormId(0x805)]),
            ("GetEligiblePerksEx 8", vec![AVAILABLE, MAX_RANK]),
            ("GetEligiblePerksEx 16", vec![FormId(0x807), AVAILABLE, FormId(0x806)]),
            ("GetEligiblePerksEx 256", vec![AVAILABLE, REQUIREMENT, MIN_LEVEL]),
            ("GetEligiblePerksEx 0 3", vec![AVAILABLE, MIN_LEVEL]),
        ] {
            assert_eq!(perks(&eligible(g, call)), expected.iter().map(|f| XVal::Ref(f.0)).collect::<Vec<_>>());
        }
    });
}

#[test]
fn entries_and_blockers_have_the_observed_fields() {
    with_game(|g| {
        let rows = eligible(g, "GetEligiblePerksEx 264");
        let takeable = &rows[0];
        assert_eq!(takeable.len(), 9);
        for (key, value) in [
            ("perk", XVal::Ref(AVAILABLE.0)), ("name", XVal::Str("Available".into())),
            ("status", XVal::Str("takeable".into())), ("eligible", XVal::Num(1.0)),
            ("ownedRank", XVal::Num(0.0)), ("nextRank", XVal::Num(1.0)), ("maxRank", XVal::Num(1.0)),
        ] {
            assert_eq!(takeable[key], value);
        }
        for key in ["blockers", "indeterminate"] {
            let XVal::Array(id) = takeable[key] else { panic!("expected {key} list") };
            assert_eq!(g.ext.arrays[&id].kind, ArrayKind::List);
            assert!(g.ext.arrays[&id].entries.is_empty());
        }
        assert_eq!(rows[1]["status"], XVal::Str("maxed".into()));
        let blocked = rows.iter().find(|r| r["perk"] == XVal::Ref(MIN_LEVEL.0)).unwrap();
        assert_eq!(blocked["status"], XVal::Str("blocked".into()));
        assert_eq!(blocked["eligible"], XVal::Num(0.0));
        let XVal::Array(id) = blocked["blockers"] else { panic!("expected blockers list") };
        let blocker = read_map(g, &g.ext.arrays[&id].entries[0].1);
        assert_eq!(blocker, BTreeMap::from([
            ("argForm".into(), XVal::Ref(0)), ("argValue".into(), XVal::Num(0.0)),
            ("comparison".into(), XVal::Str(">=".into())), ("currentValue".into(), XVal::Num(2.0)),
            ("function".into(), XVal::Str("GetLevel".into())), ("kind".into(), XVal::Str("Level".into())),
            ("missingValue".into(), XVal::Num(1.0)), ("requiredValue".into(), XVal::Num(3.0)),
            ("text".into(), XVal::Str("Level 2/3, missing 1".into())),
        ]));
    });
}

#[test]
fn runtime_compilation_rejects_missing_flags_and_an_actor_argument() {
    with_game(|g| {
        for call in ["GetEligiblePerksEx", "GetEligiblePerksEx PlayerREF"] {
            assert!(g.run_query(&format!("Begin Function {{}}\nSetFunctionValue ({call})\nEnd"), Default::default()).is_err());
        }
    });
}
