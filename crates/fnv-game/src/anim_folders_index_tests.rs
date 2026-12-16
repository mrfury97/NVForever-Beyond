use super::{FolderEntry, FolderIndex};
use crate::data::GameData;
use crate::game::{Game, GameConfig};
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
