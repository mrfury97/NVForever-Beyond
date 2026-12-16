//! `Game::active_refs` keeps the data's scripted references of the loaded cells between
//! calls: after each kind of change it gives what `Game::scripted_refs_in` builds afresh,
//! in FormID order.

use crate::data::GameData;
use crate::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::BTreeSet;

const CELL_A: FormId = FormId(0x9001);
const CELL_B: FormId = FormId(0x9002);
const CELL_C: FormId = FormId(0x9003);
const BASE: FormId = FormId(0x9010);
const A1: FormId = FormId(0xFF00_1001);
const A2: FormId = FormId(0xFF00_1002);
const B1: FormId = FormId(0xFF00_1003);
const C1: FormId = FormId(0xFF00_1004);
const NEW: FormId = FormId(0xFF00_1005);
const OTHER: FormId = FormId(0xFF00_1006);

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

/// The kept list, checked against a fresh build.
fn active(g: &mut Game) -> Vec<FormId> {
    let kept = g.active_refs();
    let cells = g.loaded_cells.clone();
    assert_eq!(kept, g.scripted_refs_in(&cells));
    kept
}

#[test]
fn active_refs_follow_every_change_to_their_inputs_in_form_id_order() {
    let (mut data, mut forms, refs) = empty_game();
    let (mut other_data, _, _) = empty_game();
    forms.sigs.insert(BASE, *b"MISC");
    // Listed out of FormID order on purpose.
    data.scripted_by_cell.insert(CELL_A, vec![A2, A1]);
    data.scripted_by_cell.insert(CELL_B, vec![B1]);
    data.scripted_by_cell.insert(CELL_C, vec![C1]);
    other_data.scripted_by_cell.insert(CELL_B, vec![OTHER, B1]);
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    for (r, cell) in [(A1, CELL_A), (A2, CELL_A), (B1, CELL_B), (C1, CELL_C), (OTHER, CELL_B)] {
        g.world.place_as(r, BASE, Some(cell), [0.0; 3], [0.0; 3]).unwrap();
    }

    assert!(active(&mut g).is_empty());
    // A cell loads, and the same list again while nothing changes.
    g.loaded_cells.insert(CELL_A);
    assert_eq!(active(&mut g), [A1, A2]);
    assert_eq!(active(&mut g), [A1, A2]);
    g.loaded_cells.insert(CELL_B);
    assert_eq!(active(&mut g), [A1, A2, B1]);
    // A reference leaves for an unloaded cell, another comes in from one (a MoveTo).
    g.world.get(B1).unwrap().cell = Some(CELL_C);
    assert_eq!(active(&mut g), [A1, A2]);
    g.world.get(C1).unwrap().cell = Some(CELL_A);
    g.moved.insert(C1);
    assert_eq!(active(&mut g), [A1, A2, C1]);
    // Deleted leaves, disabled stays.
    g.world.set_deleted(A2, true).unwrap();
    g.world.set_enabled(A1, false).unwrap();
    assert_eq!(active(&mut g), [A1, C1]);
    // A reference made at run time.
    g.world.place_as(NEW, BASE, Some(CELL_B), [0.0; 3], [0.0; 3]).unwrap();
    g.moved.insert(NEW);
    assert_eq!(active(&mut g), [A1, C1, NEW]);
    // A cell unloads; the cells are replaced at once (`Game::set_loaded`).
    g.loaded_cells.remove(&CELL_A);
    assert_eq!(active(&mut g), [NEW]);
    g.world.get(B1).unwrap().cell = Some(CELL_B);
    g.loaded_cells = BTreeSet::from([CELL_A, CELL_B]);
    assert_eq!(active(&mut g), [A1, B1, C1, NEW]);
    // Other data with the same cells.
    g.data = &other_data;
    assert_eq!(active(&mut g), [B1, C1, NEW, OTHER]);
}
