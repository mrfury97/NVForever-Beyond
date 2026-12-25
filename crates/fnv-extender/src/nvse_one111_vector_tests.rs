//! The engine's readings of One111's weapon stat vectors (`Game::one111_weapon_stat`,
//! `Game::one111_vectors`, `vector_scale`; ext-one111.md §3.1), on an empty load order.

use super::*;
use fnv_game::data::GameData;
use fnv_game::game::GameConfig;
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};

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

const GUN: FormId = FormId(0x0000_5001);

#[test]
fn vector_scale_holds_the_ends_and_interpolates_between() {
    // The page's example pairs [documented: GetWeapAdditionalVectorValueScale].
    let v = [(0.5, 0.2), (0.9, 1.0)];
    assert_eq!(vector_scale(&v, 0.0), Some(0.2));
    assert_eq!(vector_scale(&v, 1.0), Some(1.0));
    assert!((vector_scale(&v, 0.7).unwrap() - 0.6).abs() < 1e-9);
    assert_eq!(vector_scale(&[], 0.5), None);
    assert_eq!(vector_scale(&[(0.3, 4.0)], 0.9), Some(4.0));
}

#[test]
fn weapon_stat_reads_each_type_at_the_condition_and_none_without_a_vector() {
    let (data, forms, refs) = empty_game();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    for kind in 0..=vector::PROJECTILE_SPEED {
        assert_eq!(g.one111_weapon_stat(GUN, kind, 0.5), None, "type {kind}: no vector, the record stands");
    }
    for kind in 0..=vector::PROJECTILE_SPEED {
        let k = f64::from(kind);
        g.one111.vectors.insert((GUN, kind), vec![(0.0, k), (1.0, k + 1.0)]);
    }
    for kind in 0..=vector::PROJECTILE_SPEED {
        let k = f32::from(kind);
        assert!((g.one111_weapon_stat(GUN, kind, 0.25).unwrap() - (k + 0.25)).abs() < 1e-6, "type {kind}");
        // A condition outside 0–1 reads the nearest end.
        assert_eq!(g.one111_weapon_stat(GUN, kind, 7.0), Some(k + 1.0), "type {kind}");
    }
    // Another weapon has none.
    assert_eq!(g.one111_weapon_stat(FormId(0x0000_5002), vector::DAMAGE, 0.5), None);
    // An emptied vector reads none.
    g.one111.vectors.insert((GUN, vector::VALUE), Vec::new());
    assert_eq!(g.one111_weapon_stat(GUN, vector::VALUE, 0.5), None);
    let values = g.one111_vectors(vector::VALUE);
    assert!(values.is_empty(), "{values:?}");
    let damage = g.one111_vectors(vector::DAMAGE);
    assert_eq!(damage.get(&GUN), Some(&vec![(0.0, 0.0), (1.0, 1.0)]));
    assert_eq!(damage.len(), 1);
}
