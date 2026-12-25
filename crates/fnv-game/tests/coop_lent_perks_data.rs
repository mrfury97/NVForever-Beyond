//! The perks the original's companions lend, read from the masters' scripts (#9675,
//! `fnv_game::coop_perks::lent_by_scripts`).
//!
//! Needs the game data, which is never in the repository: set `FNVLAB_DATA_DIR` to the
//! game's `Data` folder with the base game and the story add-ons. Without it the test
//! prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_perks::{lent_by_scripts, lent_perks, COMPANION_PERKS};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, RefTable};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const MASTERS: [&str; 5] = ["FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm", "LonesomeRoad.esm"];

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir_with(&MASTERS)
}

fn load(dir: &Path) -> GameData {
    let plugins: Vec<Plugin> = MASTERS.iter().map(|m| Plugin::open(dir.join(m)).unwrap()).collect();
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let refs = RefTable::build(&lo, &schema);
    GameData::build(&lo, &schema, FunctionTable::load(&fp).unwrap(), &j, &refs)
}

/// The add-on companions' perks that only the rule names [observed: this test's run on the
/// game data, 2026-12-24 (#9809); the scripts are cited at [`COMPANION_PERKS`]].
const BY_SCRIPTS_ALONE: [&str; 6] = [
    "NVDLC01SignalInterference",
    "NVDLC01UncleanLiving",
    "NVDLC01InMyFootsteps",
    "NVDLC02WayOfTheCanaanite",
    "NVDLC02WellStackedCairns",
    "NVDLC02QuietAsTheWaters",
];

#[test]
fn the_masters_scripts_name_the_companions_perks_and_no_others() {
    let Some(dir) = data_dir() else { return };
    let data = load(&dir);
    let perk = |e: &&str| data.by_edid(e).unwrap_or_else(|| panic!("no perk {e}"));
    let named: Vec<FormId> = COMPANION_PERKS.iter().map(perk).collect();
    let alone: BTreeSet<FormId> = BY_SCRIPTS_ALONE.iter().map(perk).collect();
    let found = lent_by_scripts(&data);
    let edid = |p: &FormId| data.edid_of.get(p).cloned().unwrap_or_else(|| p.to_string());
    let extra: Vec<String> = found.iter().filter(|p| !named.contains(p) && !alone.contains(p)).map(edid).collect();
    assert!(extra.is_empty(), "the rule takes these for lent perks as well: {extra:?}");
    let missed: Vec<String> = named.iter().chain(&alone).filter(|p| !found.contains(p)).map(edid).collect();
    assert_eq!(missed, ["NVDLC04EDENoMines"], "the perks the rule misses, which only the list names");
    assert_eq!(lent_perks(&data), named.iter().chain(&alone).copied().collect::<Vec<_>>());
}
