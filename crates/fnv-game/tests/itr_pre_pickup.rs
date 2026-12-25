use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{game::ActMode, Game, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const ITEM: FormId = FormId(0x810);
const PICKUP: FormId = FormId(0x811);
const PLAYER: FormId = FormId::PLAYER_REF;

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let item = record(b"MISC", 0, ITEM.0, &[sub(b"EDID", z("TestItem")), sub(b"DATA", vec![0; 8])]);
    let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]);
    let reference = record(b"REFR", 0, PICKUP.0, &[
        sub(b"EDID", z("TestPickup")), sub(b"NAME", ITEM.0.to_le_bytes().to_vec()),
        sub(b"DATA", vec![0; 24]),
    ]);
    let cell_id = 0x812u32.to_le_bytes();
    let children = group(cell_id, 6, &group(cell_id, 9, &reference));
    let cell = record(b"CELL", 0, 0x812, &[sub(b"DATA", vec![1])]);
    let cells = top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat())));
    let plugins = [Plugin::parse(&[tes4(), top(b"NPC_", &player), top(b"MISC", &item), cells].concat(), "Pickup.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), Default::default());
    game.world.get(PLAYER).unwrap();
    test(&mut game);
}

#[test]
fn itr_pre_pickup_veto_is_sticky_for_scripted_pickups() {
    for return_line in [None, Some(""), Some("SetFunctionValue 0"), Some("SetFunctionValue 1")] {
        with_game(|game| {
            if let Some(line) = return_line {
                game.run_source(&format!(r#"SetEventHandler "ITR:OnPrePickUp" (Begin Function {{ref rBase, ref rItem}}
ref rActor
let rActor := GetSelf
PrintC "%i|%i|%i" rBase rItem rActor
{line}
End)
SetEventHandler "ITR:OnPrePickUp" (Begin Function {{}}
SetFunctionValue 1
End)"#), Default::default()).unwrap();
            }
            let veto = return_line == Some("SetFunctionValue 0");
            let result = game.activate(PLAYER, PICKUP, ActMode::Default).unwrap();
            assert_eq!(result["result"], if veto { "prevented" } else { "picked_up" });
            assert_eq!(game.world.item_count(PLAYER, ITEM).unwrap(), i32::from(!veto));
            assert_eq!(game.world.get(PICKUP).unwrap().deleted(), !veto);
            if return_line.is_some() { assert_eq!(game.console_out, ["00000810|00000811|00000014"]); }
        });
    }
}

#[test]
fn itr_pre_pickup_refuses_nested_scripted_activation_of_the_item() {
    with_game(|game| {
        game.run_source(r#"SetEventHandler "ITR:OnPrePickUp" (Begin Function {ref rBase, ref rItem}
ref rActor
let rActor := GetSelf
rItem.Activate rActor
SetFunctionValue 1
End)"#, Default::default()).unwrap();
        assert_eq!(game.activate(PLAYER, PICKUP, ActMode::Default).unwrap()["result"], "picked_up");
        assert_eq!(game.world.item_count(PLAYER, ITEM).unwrap(), 1);
    });
}
