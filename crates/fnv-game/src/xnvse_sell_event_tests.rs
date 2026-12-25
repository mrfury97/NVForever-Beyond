//! `OnSell` reaches `SetEventHandler` handlers once per sold line with (item, seller), and
//! GetSoldItemInvRef answers the item's inventory reference inside the handler and 0
//! outside it (#9154).

use super::Sale;
use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const ITEM: FormId = FormId(0x921);
const OTHER: FormId = FormId(0x922);
const VENDOR: FormId = FormId(0x930);
const STOCK: FormId = FormId(0x931);

fn make_data() -> (GameData, FormStore, RefTable) {
    let misc = |id: FormId, edid: &str| record(b"MISC", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let bytes = [tes4(), top(b"MISC", &[misc(ITEM, "SoldThing"), misc(OTHER, "BoughtThing")].concat())].concat();
    let plugins = vec![Plugin::parse(&bytes, "SellTest.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let placed = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &placed);
    (data, forms, placed)
}

fn run(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap()
}

fn get(g: &mut Game, key: &str) -> XVal {
    run(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")"))
}

fn sold_ref(g: &mut Game) -> XVal {
    run(g, "SetFunctionValue (GetSoldItemInvRef)")
}

#[test]
fn on_sell_passes_item_and_seller_and_get_sold_item_inv_ref_is_set_only_inside() {
    let (data, forms, placed) = make_data();
    let mut g = Game::new(&data, World::new(&forms, &placed, SimConfig::default()), GameConfig::default());
    assert_eq!(sold_ref(&mut g), XVal::Ref(0), "no sale: 0");
    run(
        &mut g,
        "SetEventHandler \"OnSell\" (Begin Function {ref rItem, ref rSeller}\nSetModLocalData \"n\" ((GetModLocalData \"n\") + 1)\nSetModLocalData \"item\" rItem\nSetModLocalData \"seller\" rSeller\nSetModLocalData \"inv\" (GetSoldItemInvRef)\nEnd)",
    );

    // The player sells ITEM to the vendor; the vendor sells OTHER to the player.
    g.sold(&[
        Sale { item: ITEM, seller: FormId::PLAYER_REF, buyer: STOCK, count: 2 },
        Sale { item: OTHER, seller: VENDOR, buyer: FormId::PLAYER_REF, count: 1 },
    ]);
    assert_eq!(get(&mut g, "n"), XVal::Num(2.0), "once per line");
    // The last line's arguments.
    assert_eq!(get(&mut g, "item"), XVal::Ref(OTHER.0));
    assert_eq!(get(&mut g, "seller"), XVal::Ref(VENDOR.0));
    let inv = g.temp_ref(FormId::PLAYER_REF, OTHER);
    assert_ne!(inv, FormId(0));
    assert_eq!(get(&mut g, "inv"), XVal::Ref(inv.0), "the item's inventory reference where it went");
    assert_eq!(sold_ref(&mut g), XVal::Ref(0), "0 again after the handlers");

    g.sold(&[Sale { item: ITEM, seller: FormId::PLAYER_REF, buyer: STOCK, count: 1 }]);
    assert_eq!(get(&mut g, "n"), XVal::Num(3.0));
    assert_eq!(get(&mut g, "item"), XVal::Ref(ITEM.0));
    assert_eq!(get(&mut g, "seller"), XVal::Ref(FormId::PLAYER_REF.0));
    let inv = g.temp_ref(STOCK, ITEM);
    assert_eq!(get(&mut g, "inv"), XVal::Ref(inv.0));
    assert_eq!(sold_ref(&mut g), XVal::Ref(0));

    // An empty line fires nothing.
    g.sold(&[Sale { item: ITEM, seller: FormId::PLAYER_REF, buyer: STOCK, count: 0 }]);
    assert_eq!(get(&mut g, "n"), XVal::Num(3.0));
}

#[test]
fn a_sale_without_handlers_costs_nothing() {
    let (data, forms, placed) = make_data();
    let mut g = Game::new(&data, World::new(&forms, &placed, SimConfig::default()), GameConfig::default());
    g.sold(&[Sale { item: ITEM, seller: FormId::PLAYER_REF, buyer: STOCK, count: 1 }]);
    assert_eq!(sold_ref(&mut g), XVal::Ref(0));
}
