//! What the run's scripts asked for and did not get (#7896): the calls of functions that
//! are not built, by name, and the units that kept their extender bytes because their
//! source did not compile.
//!
//! A call of a function NVForever has no code for does nothing and yields 0, and a unit
//! whose source does not compile keeps the bytes it came with, whose extender calls do not
//! run either (`source_compile`). Neither stops a run, so from the player's seat "the mod
//! stopped working" and "the function was never built" look the same. This module gathers
//! both into one summary that the engine prints at exit (`nvf-play`), the player report
//! carries (`script_misses`, docs/design/player-reports.md §3.1) and the smoke runner
//! compares with a checked-in ceiling (`tools/smoke/expected/script-misses.toml`) [design].
//!
//! Counted as not built [design]:
//! - a call of a function the dispatcher has no entry for (`Game::unhandled`, by opcode;
//!   named from the function table);
//! - a call the script VM skipped with "not built yet" (`Game::not_built`, by the name
//!   [`fnv_script::vm::VmError::not_built_name`] reads from the error).
//!
//! Stubs (functions that exist and do nothing on purpose, `Game::stubbed`) are not misses:
//! `script_stubs` in the report counts them.

use std::collections::BTreeMap;

/// How many unit keys [`ScriptMisses::fell_back`] keeps (the count is always whole).
pub const FELL_BACK_KEPT: usize = 50;
/// How many functions the JSON form names (the totals are always whole).
pub const NAMES_KEPT: usize = 100;
/// The JSON form's schema name, which the smoke runner reads the summary by.
pub const SCHEMA: &str = "nvf.script-misses/1";

/// The summary of a run so far.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScriptMisses {
    /// Calls of functions not built, by name (merged without regard to case, spelled as
    /// first met), in name order without case.
    pub not_built: Vec<(String, u64)>,
    /// How many units fell back to their bytes after a compile error.
    pub fell_back_units: usize,
    /// Their keys (`<plugin>|<owner label>`), the first [`FELL_BACK_KEPT`] in build order.
    pub fell_back: Vec<String>,
}

impl ScriptMisses {
    /// Build from the counts. `unhandled`: calls per function name of the dispatcher's
    /// unhandled opcodes; `not_built`: calls per name the VM skipped; `fell_back`: the keys
    /// of the units that kept their bytes.
    pub fn new<'a>(unhandled: impl IntoIterator<Item = (String, u64)>, not_built: impl IntoIterator<Item = (&'a str, u64)>, fell_back: impl IntoIterator<Item = &'a str>) -> ScriptMisses {
        let mut by: BTreeMap<String, (String, u64)> = BTreeMap::new();
        let mut add = |name: &str, n: u64| {
            by.entry(name.to_ascii_lowercase()).or_insert_with(|| (name.to_string(), 0)).1 += n;
        };
        for (name, n) in unhandled {
            add(&name, n);
        }
        for (name, n) in not_built {
            add(name, n);
        }
        let mut fell_back_units = 0;
        let mut kept = Vec::new();
        for key in fell_back {
            fell_back_units += 1;
            if kept.len() < FELL_BACK_KEPT {
                kept.push(key.to_string());
            }
        }
        ScriptMisses { not_built: by.into_values().filter(|(_, n)| *n > 0).collect(), fell_back_units, fell_back: kept }
    }

    /// The run's summary from its game.
    pub fn of(game: &crate::game::Game<'_>) -> ScriptMisses {
        let data = game.data;
        let unhandled = game.unhandled.iter().map(|(op, n)| (data.table.get(*op).map(|f| f.name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("0x{op:04X}")), *n));
        let fell_back = data.source_units.iter().filter(|u| u.error.is_some()).map(|u| u.key.as_str());
        ScriptMisses::new(unhandled, game.not_built.iter().map(|(k, n)| (k.as_str(), *n)), fell_back)
    }

    /// All calls of functions not built.
    pub fn not_built_calls(&self) -> u64 {
        self.not_built.iter().map(|(_, n)| n).sum()
    }

    /// The JSON form (the log's line at exit, the player report's field): totals whole,
    /// the names cut to [`NAMES_KEPT`] (most called first, then by name).
    pub fn to_json(&self) -> serde_json::Value {
        let mut names = self.not_built.clone();
        names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase())));
        names.truncate(NAMES_KEPT);
        let by_name: serde_json::Map<String, serde_json::Value> = names.into_iter().map(|(n, c)| (n, serde_json::json!(c))).collect();
        serde_json::json!({
            "schema": SCHEMA,
            "not_built_calls": self.not_built_calls(),
            "not_built_functions": self.not_built.len(),
            "not_built": by_name,
            "fell_back_units": self.fell_back_units,
            "fell_back": self.fell_back,
        })
    }

    /// The log's line at exit: words first, then the JSON form the smoke runner reads.
    pub fn line(&self) -> String {
        format!(
            "scripts: at exit: {} calls of {} functions not built, {} units fell back to their bytes after a compile error: {}",
            self.not_built_calls(),
            self.not_built.len(),
            self.fell_back_units,
            self.to_json()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_call_merge_by_name_without_case() {
        let m = ScriptMisses::new([("FooBar".to_string(), 2), ("Other".to_string(), 0)], [("foobar", 3), ("arrays", 1)], ["A.esp|script 1", "B.esp|script 2"]);
        assert_eq!(m.not_built, [("arrays".to_string(), 1), ("FooBar".to_string(), 5)]);
        assert_eq!(m.not_built_calls(), 6);
        assert_eq!(m.fell_back_units, 2);
        let j = m.to_json();
        assert_eq!(j["schema"], SCHEMA);
        assert_eq!(j["not_built_calls"], 6);
        assert_eq!(j["not_built_functions"], 2);
        assert_eq!(j["not_built"]["FooBar"], 5);
        assert_eq!(j["fell_back_units"], 2);
        assert_eq!(j["fell_back"][1], "B.esp|script 2");
    }

    #[test]
    fn an_empty_run_says_none_in_its_line() {
        let m = ScriptMisses::default();
        let line = m.line();
        assert!(line.starts_with("scripts: at exit: 0 calls of 0 functions not built, 0 units fell back"), "{line}");
        let json: serde_json::Value = serde_json::from_str(&line[line.find('{').unwrap()..]).unwrap();
        assert_eq!(json["not_built"], serde_json::json!({}));
    }

    #[test]
    fn the_lists_are_cut_and_the_totals_are_not() {
        let names: Vec<(String, u64)> = (0..NAMES_KEPT + 5).map(|i| (format!("F{i:03}"), 1 + i as u64)).collect();
        let keys: Vec<String> = (0..FELL_BACK_KEPT + 3).map(|i| format!("A.esp|script {i}")).collect();
        let m = ScriptMisses::new(names, std::iter::empty(), keys.iter().map(String::as_str));
        assert_eq!(m.fell_back_units, FELL_BACK_KEPT + 3);
        assert_eq!(m.fell_back.len(), FELL_BACK_KEPT);
        let j = m.to_json();
        assert_eq!(j["not_built_functions"], NAMES_KEPT + 5);
        assert_eq!(j["not_built"].as_object().unwrap().len(), NAMES_KEPT);
        // The most called stay.
        assert!(j["not_built"].get(format!("F{:03}", NAMES_KEPT + 4)).is_some());
        assert!(j["not_built"].get("F000").is_none());
    }

    /// A made-up load order with one quest, for a game the queries below run in.
    fn game_data() -> (crate::GameData, fnv_sim::FormStore, fnv_sim::RefTable) {
        use crate::common::*;
        let q = record(b"QUST", 0, 0x901, &[sub(b"EDID", z("MissesTestQ")), sub(b"DATA", vec![0u8; 8])]);
        let bytes = [tes4(), top(b"QUST", &q)].concat();
        let plugins = vec![fnv_esm::Plugin::parse(&bytes, "MissesTest.esm".into()).unwrap()];
        let lo = fnv_esm::LoadOrder::new(&plugins).unwrap();
        let schema = fnv_esm::Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let table = fnv_script::FunctionTable::load(&p).unwrap();
        let forms = fnv_sim::FormStore::build(&lo, &schema);
        let placed = fnv_sim::RefTable::build(&lo, &schema);
        let data = crate::GameData::build(&lo, &schema, table, &j, &placed);
        (data, forms, placed)
    }

    #[test]
    fn a_call_the_vm_skips_as_not_built_is_counted_by_name() {
        use crate::game::{Game, GameConfig, RunCtx};
        let (data, forms, placed) = game_data();
        let world = fnv_sim::World::new(&forms, &placed, fnv_sim::SimConfig::default());
        let mut g = Game::new(&data, world, GameConfig::default());
        // An extender function of the catalogue that is not built, called with placeholder
        // arguments as `extender_census` (tests/synthetic.rs) calls them [design: whichever
        // is unbuilt today; the test needs one, not a particular one].
        let catalogue: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json")).unwrap()).unwrap();
        let mut found = None;
        for row in catalogue["functions"].as_array().unwrap() {
            let Some(name) = row["name"].as_str().filter(|_| row["family"].as_str() == Some("extender")) else { continue };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let args: Vec<&str> = row["params"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| match p["kind"].as_str() {
                    Some("form" | "reference") => "PlayerREF",
                    Some("string") => "\"a\"",
                    _ => "0",
                })
                .collect();
            let before: u64 = g.not_built.values().sum();
            let _ = g.run_query(&format!("Begin Function {{ }}\n{name} {}\nEnd\n", args.join(" ")), RunCtx::default());
            if g.not_built.values().sum::<u64>() == before + 1 {
                found = Some(name.to_string());
                break;
            }
            g.not_built.clear();
            g.unhandled.clear();
        }
        let name = found.expect("an extender function of the catalogue is skipped as not built");
        let m = ScriptMisses::of(&g);
        // One call, under the name the VM's error gives: the function's own, or what it was
        // asked to run (EvaluateString "a" names `a`).
        assert_eq!(m.not_built_calls(), 1, "{m:?} {name}");
        assert_eq!(m.not_built.len(), 1, "{m:?} {name}");
        assert!(!m.not_built[0].0.is_empty(), "{m:?} {name}");
        assert_eq!(m.fell_back_units, 0);
    }
}
