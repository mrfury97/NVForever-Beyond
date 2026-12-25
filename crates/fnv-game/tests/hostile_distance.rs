//! How near a hostile refuses Wait, Sleep and fast travel and makes IsHostilesNearby true
//! (`fnv_game::rest::hostile_distance`, #8957): the built-in defaults, 3000 outdoors and
//! 2000 indoors, unless a plugin's GMST record or a script's value sets them.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::rest::hostile_distance;
use fnv_sim::{settings::Setting, FormStore, RefTable, World};

fn stores(settings: &[(&str, f32)]) -> (FormStore, RefTable) {
    let records: Vec<u8> = settings
        .iter()
        .enumerate()
        .flat_map(|(k, (edid, v))| record(b"GMST", 0, 0x900 + k as u32, &[sub(b"EDID", z(edid)), sub(b"DATA", v.to_le_bytes().to_vec())]))
        .collect();
    let mut bytes = tes4();
    if !records.is_empty() {
        bytes.extend(top(b"GMST", &records));
    }
    let plugins = [Plugin::parse(&bytes, "Hostiles.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema))
}

#[test]
fn defaults_are_3000_outdoors_and_2000_indoors() {
    let (forms, refs) = stores(&[]);
    let w = World::new(&forms, &refs, Default::default());
    assert_eq!(hostile_distance(&w, false), 3000.0);
    assert_eq!(hostile_distance(&w, true), 2000.0);
}

#[test]
fn a_plugins_record_and_then_a_scripts_value_win() {
    let (forms, refs) = stores(&[("fHostileActorExteriorDistance", 2048.0), ("fHostileActorInteriorDistance", 1024.0)]);
    let mut w = World::new(&forms, &refs, Default::default());
    assert_eq!(hostile_distance(&w, false), 2048.0);
    assert_eq!(hostile_distance(&w, true), 1024.0);
    // SetNumericGameSetting / SetGameSetting change it for the run.
    w.change_setting("fhostileactorinteriordistance", Setting::Float(500.0)).unwrap();
    assert_eq!(hostile_distance(&w, true), 500.0);
    assert_eq!(hostile_distance(&w, false), 2048.0);
}

#[test]
fn one_setting_set_leaves_the_other_at_its_default() {
    let (forms, refs) = stores(&[("fHostileActorExteriorDistance", 4500.0)]);
    let w = World::new(&forms, &refs, Default::default());
    assert_eq!(hostile_distance(&w, false), 4500.0);
    assert_eq!(hostile_distance(&w, true), 2000.0);
}
