//! Names scripts give items at run time in the menus (#7305): SetName (and SetNameEx,
//! SetFullNameAlt, LNSetName, which keep their names in the same place) renames an item
//! for GetName, and Barter, the Pip-Boy's inventory, repair and item mods, Crafting and
//! Quick Loot show the new name too. Synthetic plugin [design]; no game data.
use super::*;
use crate::script::ScriptState;
use fnv_esm::raw::{write_subrecords, Subrecord};

const TIN: FormId = FormId(0x900);
const GUN: FormId = FormId(0x901);
const PLAYER: FormId = FormId::PLAYER_REF;

fn sub(sig: [u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig, data, extended: false }
}

fn record(sig: [u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.0.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}

fn zstring(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

/// A game over a plugin with the player, a misc item "Tin Can (GRA)" and a weapon
/// "Bozar (GRA)" (value 0, health 100), the player carrying two cans and the weapon.
fn game() -> ScriptState {
    let header = record(*b"TES4", FormId(0), &[sub(*b"HEDR", vec![0; 12])]);
    let player = record(*b"NPC_", FormId::PLAYER_BASE, &[sub(*b"EDID", zstring("Player")), sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat())]);
    let tin = record(*b"MISC", TIN, &[sub(*b"EDID", zstring("RenameTinCan")), sub(*b"FULL", zstring("Tin Can (GRA)")), sub(*b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let gun = record(
        *b"WEAP",
        GUN,
        &[
            sub(*b"EDID", zstring("RenameBozar")),
            sub(*b"FULL", zstring("Bozar (GRA)")),
            sub(*b"DATA", [&[0; 4], 100i32.to_le_bytes().as_slice(), &[0; 7]].concat()),
            sub(*b"DNAM", vec![0; 204]),
        ],
    );
    let plugin = fnv_esm::Plugin::parse(&[header, player, tin, gun].concat(), "RenameFixture.esm".into()).unwrap();
    let mut script = ScriptState::over_plugins(&[plugin]);
    let world = &mut script.rt.as_mut().unwrap().game.world;
    world.add_item(PLAYER, TIN, 2).unwrap();
    world.add_item(PLAYER, GUN, 1).unwrap();
    script
}

/// Runs `body` as a script, then the frame's copy of the names to the world.
fn run(script: &mut ScriptState, body: &str) {
    let g = &mut script.rt.as_mut().unwrap().game;
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), Default::default()).unwrap();
    g.sync_world_names();
}

fn names(l: &Listing) -> Vec<&str> {
    l.rows.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn set_name_renames_the_item_in_every_menu() {
    let mut script = game();
    {
        let world = &mut script.rt.as_mut().unwrap().game.world;
        assert_eq!(names(&listing(world, PLAYER).unwrap()), ["Bozar (GRA)", "Tin Can (GRA)"]);
    }
    run(&mut script, "SetName \"Tin Can\" RenameTinCan\nSetName \"Bozar\" RenameBozar");
    let rt = script.rt.as_mut().unwrap();
    assert_eq!(fnv_extender::nvse::call(&mut rt.game, &Default::default(), "getname", None, &[fnv_script::vm::XVal::Ref(TIN.0)]).unwrap().unwrap(), fnv_script::vm::XVal::Str("Tin Can".into()), "GetName reads the same name");
    let world = &mut rt.game.world;

    // The Pip-Boy's inventory, a container (Quick Loot lists one the same way) and
    // either side of a barter: the inventory's rows.
    assert_eq!(names(&listing(world, PLAYER).unwrap()), ["Bozar", "Tin Can"]);
    let inv = MenuModel::open_inventory(world).unwrap();
    assert!(inv.list(Side::Player).rows.iter().all(|r| !r.name.contains("(GRA)")), "{:?}", names(inv.list(Side::Player)));
    // The co-op barter's rows.
    assert_eq!(crate::coop_social::barter::row_of(world, TIN.0, Default::default(), 2).name, "Tin Can");
    // Crafting's and Quick Loot's names ("Tin Can added"), the vendor repair's rows.
    assert_eq!(display_name(world, TIN), "Tin Can");
    assert_eq!(plain_error(world, &SimError::NotEquippable(TIN)), "Cannot equip or use Tin Can");

    // The Pip-Boy's repair list and item mod menu.
    let groups: Vec<(FormId, fnv_sim::inventory::Extra, i32)> = world.inventory_mut(PLAYER).unwrap().groups().collect();
    let repair = crate::pipboy::repair::offer(&groups, world, &[], GUN, Pick::ANY, false).unwrap();
    assert_eq!(repair.name, "Bozar");
    let stats = fnv_combat::data::WeaponStats { mods: vec![fnv_combat::data::WeaponMod { slot: 1, item: Some(TIN), effect: Some("Increase Clip Capacity".into()), value_a: 4.0, value_b: 0.0 }], ..Default::default() };
    let mods = crate::pipboy::item_mod::offer(&groups, world, &stats, GUN, None, 0, false).unwrap();
    assert_eq!(mods.name, "Bozar");
    assert_eq!(mods.choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Tin Can"]);
}

#[test]
fn a_new_world_takes_the_names_on_the_next_frame() {
    let mut script = game();
    run(&mut script, "SetName \"Tin Can\" RenameTinCan");
    let g = &mut script.rt.as_mut().unwrap().game;
    // A world made since (a load, or the engine's own world swapped in) has none of them
    // until the frame copies them over.
    let fresh = World::new(g.world.forms, g.world.placed, fnv_sim::SimConfig::default());
    let old = std::mem::replace(&mut g.world, fresh);
    assert_eq!(old.renamed(TIN), Some("Tin Can"));
    assert_eq!(display_name(&g.world, TIN), "Tin Can (GRA)");
    g.sync_world_names();
    assert_eq!(display_name(&g.world, TIN), "Tin Can");
    // An empty name leaves the record's (a row is never nameless).
    run(&mut script, "SetName \"\" RenameTinCan");
    assert_eq!(display_name(&script.rt.as_ref().unwrap().game.world, TIN), "Tin Can (GRA)");
}
