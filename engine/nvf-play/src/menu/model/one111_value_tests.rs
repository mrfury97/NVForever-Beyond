//! One111's value vector (type 1) where an item's value is worked out for the barter menu
//! (`worth_with_vectors`, `Trade::worth`) and the Pip-Boy's VAL
//! (`crate::pipboy::items::vector_value_mult`): ext-one111.md §3.1.
use super::*;
use crate::script::ScriptState;
use fnv_extender::nvse_one111::vector;

const GUN: FormId = FormId(0x0000_7001);

fn row(kind: ItemKind, condition: Option<f32>) -> Row {
    Row { item: GUN, at: condition, name: "Gun".into(), count: 1, weight: None, value: Some(200), kind: Some(kind), equipped: false, quest: false, condition, icon: None, price: None, bartered: false, loaded: false, dim: false, mods: 0, mods_value: 0, folder: None, reference: None, live: false, source: None, ysi: None }
}

#[test]
fn barter_worth_reads_the_value_vector_at_the_condition() {
    let prices = Prices::default();
    let none = BTreeMap::new();
    let r = row(ItemKind::Weapon, Some(0.5));
    // No vector: the condition formula, as `Row::worth`.
    assert_eq!(worth_with_vectors(&none, &prices, &r), r.worth(&prices));
    let mut vectors = BTreeMap::new();
    vectors.insert(GUN, vec![(0.0, 0.5), (1.0, 2.0)]);
    // 200 × 1.25 at half condition.
    assert_eq!(worth_with_vectors(&vectors, &prices, &r), Some(250.0));
    // The mods add their full values on top.
    let modded = Row { mods_value: 30, ..r.clone() };
    assert_eq!(worth_with_vectors(&vectors, &prices, &modded), Some(280.0));
    // Out of 0–1 the nearest end.
    assert_eq!(worth_with_vectors(&vectors, &prices, &row(ItemKind::Weapon, Some(1.0))), Some(400.0));
    // Armour and items without a condition keep the formula.
    let armour = row(ItemKind::Armor, Some(0.5));
    assert_eq!(worth_with_vectors(&vectors, &prices, &armour), armour.worth(&prices));
    let bare = row(ItemKind::Weapon, None);
    assert_eq!(worth_with_vectors(&vectors, &prices, &bare), Some(200.0));
}

#[test]
fn a_trade_prices_with_its_vectors() {
    let mut m = MenuModel::test_empty(Mode::Barter(FormId::PLAYER_REF));
    m.trade = Some(Trade {
        merchant: FormId::PLAYER_REF,
        stock: FormId::PLAYER_REF,
        caps: CAPS,
        discount: 0,
        skill: 50.0,
        prices: Prices::default(),
        offered: [BTreeMap::new(), BTreeMap::new()],
        purse: [0, 0],
        balance: 0,
        sells: None,
        withheld: Vec::new(),
        mult_set: [None; 2],
        hidden: BTreeMap::new(),
        also_from: Vec::new(),
        value_vectors: BTreeMap::new(),
    });
    let r = row(ItemKind::Weapon, Some(0.5));
    assert_eq!(m.trade.as_ref().unwrap().worth(&r), r.worth(&Prices::default()));
    let mut vectors = BTreeMap::new();
    vectors.insert(GUN, vec![(0.5, 3.0)]);
    m.trade.as_mut().unwrap().value_vectors = vectors;
    assert_eq!(m.trade.as_ref().unwrap().worth(&r), Some(600.0));
}

#[test]
fn the_pipboy_value_reads_the_vector_of_a_weapon_only() {
    let mut script = ScriptState::over_plugins(&[]);
    let rt = script.rt.as_mut().unwrap();
    let weapon = row(ItemKind::Weapon, Some(0.25));
    assert_eq!(crate::pipboy::items::vector_value_mult(&weapon, Some(&rt.game)), None);
    assert_eq!(crate::pipboy::items::vector_value_mult(&weapon, None), None);
    rt.game.one111.vectors.insert((GUN, vector::VALUE), vec![(0.0, 1.0), (1.0, 3.0)]);
    // Another type does not count.
    rt.game.one111.vectors.insert((GUN, vector::DAMAGE), vec![(0.0, 9.0)]);
    assert_eq!(crate::pipboy::items::vector_value_mult(&weapon, Some(&rt.game)), Some(1.5));
    assert_eq!(crate::pipboy::items::vector_value_mult(&row(ItemKind::Armor, Some(0.25)), Some(&rt.game)), None);
    assert_eq!(crate::pipboy::items::vector_value_mult(&row(ItemKind::Weapon, None), Some(&rt.game)), None);
}
