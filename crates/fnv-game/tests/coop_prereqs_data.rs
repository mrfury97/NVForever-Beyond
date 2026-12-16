//! A guest's claimed quest stage reaches its own save only when the quest's prerequisites
//! hold there (`fnv_game::coop_prereqs`, docs/design/coop-shared-progress.md §3.3), over
//! the masters' own records: a quest another quest's stage starts asks that stage.
//!
//! Needs the game data, which is never in the repository: set `FNVLAB_DATA_DIR` to the
//! game's `Data` folder with the base game and the add-ons. Without it the test prints
//! why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_joint::{ClaimLedger, ClaimedStage};
use fnv_game::coop_prereqs::{compute, Need};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, RefTable};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MASTERS: [&str; 10] = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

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
    let table = FunctionTable::load(&fp).unwrap();
    let refs = RefTable::build(&lo, &schema);
    GameData::build(&lo, &schema, table, &j, &refs)
}

fn needs(p: &fnv_game::coop_prereqs::Prereqs) -> impl Iterator<Item = (FormId, &Need)> {
    p.ways.iter().flat_map(|(q, ways)| ways.iter().flatten().flatten().map(move |n| (*q, n)))
}

#[test]
fn a_quest_another_quests_stage_starts_asks_that_stage_of_the_own_game() {
    let Some(dir) = data_dir() else { return };
    let data = load(&dir);
    let p = compute(&data);
    assert_eq!(p, compute(&data), "the same data gives the same table");
    // Every need names a quest and a stage the data has.
    for (q, n) in needs(&p) {
        let (nq, stage) = match n {
            Need::StageDone { quest, stage } | Need::StageAtLeast { quest, stage } => (*quest, Some(*stage)),
            Need::Completed { quest } => (*quest, None),
        };
        let def = data.quests.get(&nq).unwrap_or_else(|| panic!("{} asks quest {nq} that is not in the data", data.name(q)));
        if let (Some(s), Need::StageDone { .. }) = (stage, n) {
            assert!(def.stages.contains_key(&s), "{} asks {} stage {s}, which it has no stage entry for", data.name(q), data.name(nq));
        }
    }
    // The ways that a stage's result script gives: the last group is the stage itself.
    let gated: Vec<(FormId, FormId, i32)> = p
        .ways
        .iter()
        .flat_map(|(q, ways)| {
            ways.iter().filter_map(move |w| match w.last().map(Vec::as_slice) {
                Some([Need::StageDone { quest, stage }]) => Some((*q, *quest, *stage)),
                _ => None,
            })
        })
        .collect();
    let by_stage: usize = gated.iter().filter(|(q, x, _)| data.quests.get(x).is_some_and(|d| d.stages.values().flatten().any(|e| e.unit.is_some())) && q != x).count();
    eprintln!("prereqs: {} quests ask something, {} are open, {} stages complete a quest, {} (quest, stage) ways end in a stage need", p.ways.len(), p.open.len(), p.completing.values().map(|s| s.len()).sum::<usize>(), by_stage);
    assert!(by_stage > 0, "the masters have quests that another quest's stage script starts");
    // A quest that no line opens to everyone and a stage starts is not met by an empty
    // game, and is met once that stage was claimed together.
    let mut checked = 0;
    for (q, x, stage) in gated {
        if p.open.contains(&q) {
            continue;
        }
        let mut ledger = ClaimLedger::default();
        let empty: BTreeMap<FormId, fnv_game::quest::QuestState> = BTreeMap::new();
        // Another way in may be met by an empty game (a way whose needs this table drops
        // asks nothing); only the quests whose every way asks something are checked.
        if p.ways[&q].iter().any(|w| w.is_empty()) {
            continue;
        }
        assert!(!p.met(q, &empty, &ledger), "{} is met by a game that did nothing", data.name(q));
        ledger.stages.entry(x).or_default().push(ClaimedStage { stage, line: None });
        assert!(p.met(q, &empty, &ledger), "{} is not met though {} stage {stage} was claimed", data.name(q), data.name(x));
        checked += 1;
    }
    assert!(checked > 0);
}
