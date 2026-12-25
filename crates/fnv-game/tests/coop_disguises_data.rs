//! The original's faction disguises, read from the masters' outfit scripts (#9674,
//! `fnv_game::coop_disguises::by_scripts`), against the known ones.
//!
//! Needs the game data, which is never in the repository: set `FNVLAB_DATA_DIR` to the
//! game's `Data` folder with the base game and the story add-ons. Without it the test
//! prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_disguises::{by_scripts, known, Disguise, FACTION_OUTFITS, WHITE_GLOVE_FACTION, WHITE_GLOVE_MASK, WHITE_GLOVE_SUITS};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, RefTable};
use serde_json::Value as Json;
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

fn wears(data: &GameData, d: &Disguise, items: &[FormId]) -> bool {
    let on = |f: FormId| items.iter().any(|i| *i == f || data.form_lists.get(&f).is_some_and(|l| l.contains(i)));
    d.gear.iter().any(|g| g.worn(&on))
}

#[test]
fn the_masters_outfit_scripts_give_the_known_disguises() {
    let Some(dir) = data_dir() else { return };
    let data = load(&dir);
    let (found, known) = (by_scripts(&data), known(&data));
    let name = |f: FormId| data.edid_of.get(&f).cloned().unwrap_or_else(|| f.to_string());
    for d in &found {
        eprintln!("disguise: {} ({:?}), on {:?}, off {:?}, gear {:?}", name(d.armor), d.enemy.map(name), d.on, d.off, d.gear);
    }
    let extra: Vec<String> = found.iter().filter(|d| !known.iter().any(|k| k.armor == d.armor)).map(|d| name(d.armor)).collect();
    assert!(extra.is_empty(), "the rule takes these for disguises as well: {extra:?}");
    assert_eq!(known.len(), 6, "the White Glove Society's pieces are in the data");
    for k in &known {
        let d = found.iter().find(|d| d.armor == k.armor).unwrap_or_else(|| panic!("the rule misses {}", name(k.armor)));
        assert_eq!((d.enemy, d.on, d.off), (k.enemy, k.on, k.off), "{}", name(k.armor));
        assert!(!wears(&data, d, &[]), "{}: nothing worn", name(k.armor));
    }
    // Each piece of a faction's gear list is that faction's disguise and no other's.
    for (list, armor, _) in FACTION_OUTFITS {
        for piece in &data.form_lists[&list] {
            for d in &found {
                let own = d.armor == armor || FACTION_OUTFITS.iter().any(|(l, a, _)| *a == d.armor && data.form_lists[l].contains(piece));
                assert_eq!(wears(&data, d, &[*piece]), own, "{} for {}", name(*piece), name(d.armor));
            }
        }
    }
    // The society's: the mask with either suit, neither alone.
    let society = found.iter().find(|d| d.armor == WHITE_GLOVE_FACTION).unwrap();
    let mask = data.by_edid(WHITE_GLOVE_MASK).unwrap();
    assert!(!wears(&data, society, &[mask]));
    for suit in WHITE_GLOVE_SUITS.map(|e| data.by_edid(e).unwrap()) {
        assert!(wears(&data, society, &[mask, suit]) && !wears(&data, society, &[suit]), "{}", name(suit));
    }
}
