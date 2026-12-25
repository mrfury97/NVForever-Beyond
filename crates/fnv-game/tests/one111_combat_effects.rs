//! #9205: which ammunition effects and weapon mod slots a script changed, as combat asks
//! (`Game::ammo_effect_change`, `Game::weapon_mod_changes`; docs/spec-notes/ext-one111.md
//! §4). Synthetic records only.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::one111_combat_effects::{weapon_mod_effect_name, WeaponModChange};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const WEAP: u32 = 0x950;
const AMEF: u32 = 0x951;
const OTHER_AMEF: u32 = 0x952;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let amef = |id: u32, name: &str| record(b"AMEF", 0, id, &[sub(b"EDID", z(name)), sub(b"DATA", [u32s(&[0, 1]), 1.5f32.to_le_bytes().to_vec()].concat())]);
    let weap = record(b"WEAP", 0, WEAP, &[sub(b"EDID", z("ModGun")), sub(b"DATA", vec![0; 15]), sub(b"DNAM", vec![0; 204])]);
    let bytes = [
        tes4(),
        top(b"WEAP", &weap),
        top(b"AMEF", &[amef(AMEF, "ChangedEffect"), amef(OTHER_AMEF, "LeftEffect")].concat()),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "One111Combat.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default())
}

fn run(g: &mut Game, body: &str) {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).expect("the query runs");
}

#[test]
fn ammo_effect_change_only_for_an_effect_a_script_changed() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(g.ammo_effect_change(FormId(AMEF)), None, "no change: combat keeps the record");
    run(&mut g, "SetAmmoEffectTraitNumericAlt ChangedEffect 2 3");
    let t = g.ammo_effect_change(FormId(AMEF)).expect("changed");
    // The value changed; type and operation from the record (Damage Mod, Multiply).
    assert_eq!((t.effect_type, t.operation, t.value), (0, 1, 3.0));
    assert_eq!(g.ammo_effect_change(FormId(OTHER_AMEF)), None, "another effect is untouched");
    // A refused value (operation 5) changes nothing.
    run(&mut g, "SetAmmoEffectTraitNumericAlt LeftEffect 1 5");
    assert_eq!(g.ammo_effect_change(FormId(OTHER_AMEF)), None);
}

#[test]
fn weapon_mod_changes_name_the_slot_and_only_the_changed_fields() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.weapon_mod_changes(FormId(WEAP)).is_empty());
    run(&mut g, "SetWeaponItemModEffectAlt ModGun 2 8\nSetWeaponItemModValue2 ModGun 3 0.25");
    assert_eq!(
        g.weapon_mod_changes(FormId(WEAP)),
        vec![
            WeaponModChange { slot: 2, effect: Some("Increase Rate of Fire".into()), value_a: None, value_b: None },
            WeaponModChange { slot: 3, effect: None, value_a: None, value_b: Some(0.25) },
        ]
    );
    // Not a weapon: nothing.
    assert!(g.weapon_mod_changes(FormId(AMEF)).is_empty());
    assert_eq!(weapon_mod_effect_name(16), "Suppressor");
    assert_eq!(weapon_mod_effect_name(20), "20", "One111's further codes by number");
}
