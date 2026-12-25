use crate::traits::*;
use super::{folder_entry_names, FolderEntry, FolderIndex};
use fnv_game::data::GameData;
use fnv_game::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

fn empty_game() -> (GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    (data, forms, refs)
}

#[test]
fn has_keyword_fast_path_handles_empty_direct_and_case_insensitive() {
    let (data, forms, refs) = empty_game();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let form = FormId(0x0000_7001);
    assert!(!g.has_keyword(form, "MyTag"));
    assert!(!g.has_keyword(form, ""));

    g.jip2.keywords.entry(form).or_default().insert("mytag".into());
    assert!(g.has_keyword(form, "MyTag"));
    assert!(g.has_keyword(form, "MYTAG"));
    assert!(!g.has_keyword(FormId(0x0000_7002), "MyTag"));
}

#[test]
fn form_index_preserves_authored_order_and_deduplicates_matches() {
    let (actor, base, weapon, other) = (FormId(1), FormId(2), FormId(3), FormId(4));
    let entries = [
        FolderEntry { forms: vec![weapon], ..Default::default() },
        FolderEntry { forms: vec![other], ..Default::default() },
        FolderEntry { forms: vec![actor, base, weapon, actor], ..Default::default() },
        FolderEntry::default(),
        FolderEntry { forms: vec![base], ..Default::default() },
    ];
    let index = FolderIndex::new(&entries);
    assert_eq!(index.for_actor(&[actor, base, weapon]), [0, 2, 3, 4]);
    assert_eq!(index.for_actor(&[other]), [1, 3]);
}

/// An entry naming a plugin and no form (#8613) is a candidate, and holds, for an actor
/// one of whose forms (reference, base, race, weapon) comes from that plugin, and for no
/// other; it is not an entry for every actor.
#[test]
fn plugin_entries_match_the_plugins_forms_only() {
    // Plugin 0 (FalloutNV.esm): the player's reference and base; plugin 2: a mod's weapon.
    let (player, base, race, weapon) = (FormId::PLAYER_REF, FormId::PLAYER_BASE, FormId(0x0000_3B3E), FormId(0x0200_0800));
    let dlc_npc = FormId(0x0100_1234);
    let entries = [
        FolderEntry { plugins: vec![0], ..Default::default() },
        FolderEntry { plugins: vec![2], ..Default::default() },
        FolderEntry::default(),
        FolderEntry { forms: vec![weapon], ..Default::default() },
    ];
    let index = FolderIndex::new(&entries);
    assert_eq!(index.for_actor(&[player, base, race]), [0, 2]);
    assert_eq!(index.for_actor(&[player, base, race, weapon]), [0, 1, 2, 3]);
    assert_eq!(index.for_actor(&[dlc_npc]), [2], "a plugin-1 actor with no plugin-0 form");
    assert_eq!(index.for_actor(&[dlc_npc, weapon]), [1, 2, 3]);

    assert!(folder_entry_names(&entries[0], &[player]));
    assert!(folder_entry_names(&entries[0], &[dlc_npc, race]), "a race from the plugin counts");
    assert!(!folder_entry_names(&entries[0], &[dlc_npc]));
    assert!(!folder_entry_names(&entries[0], &[]), "no forms at all: not every actor");
    assert!(folder_entry_names(&entries[1], &[dlc_npc, weapon]));
    assert!(folder_entry_names(&entries[2], &[]), "neither forms nor plugins: every actor");
}
