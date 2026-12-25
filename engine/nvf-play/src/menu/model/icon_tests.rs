//! Which icon the menus show of an item (#9643): the one a script set (SetTexturePath), a
//! female player's female icon (ICO2), and the one SetBipedIconPathAlt set for that sex, in
//! every menu made of item rows. Synthetic plugin [design]; no game data.
use super::*;
use crate::script::ScriptState;
use fnv_esm::raw::{write_subrecords, Subrecord};

const TIN: FormId = FormId(0x900);
const GUN: FormId = FormId(0x901);
/// Has a female icon.
const HAT: FormId = FormId(0x902);
/// Has none.
const CAP: FormId = FormId(0x903);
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

fn named(id: &str, icon: &str) -> Vec<Subrecord> {
    vec![sub(*b"EDID", zstring(id)), sub(*b"FULL", zstring(id)), sub(*b"ICON", zstring(icon))]
}

/// A male player carrying a misc item, a weapon and two armours, one with a female icon.
fn game() -> ScriptState {
    let armour = |id, name: &str, icon: &str, female: Option<&str>| {
        let mut subs = named(name, icon);
        subs.extend(female.map(|f| sub(*b"ICO2", zstring(f))));
        subs.push(sub(*b"BMDT", vec![0; 8]));
        subs.push(sub(*b"DATA", [10i32.to_le_bytes(), 100i32.to_le_bytes(), 1f32.to_le_bytes()].concat()));
        record(*b"ARMO", id, &subs)
    };
    let mut tin = named("IconTin", "tin.dds");
    tin.push(sub(*b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat()));
    let mut gun = named("IconGun", "gun.dds");
    gun.push(sub(*b"DATA", [&[0; 4], 100i32.to_le_bytes().as_slice(), &[0; 7]].concat()));
    gun.push(sub(*b"DNAM", vec![0; 204]));
    let bytes = [
        record(*b"TES4", FormId(0), &[sub(*b"HEDR", vec![0; 12])]),
        record(*b"NPC_", FormId::PLAYER_BASE, &[sub(*b"EDID", zstring("Player")), sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat())]),
        record(*b"MISC", TIN, &tin),
        record(*b"WEAP", GUN, &gun),
        armour(HAT, "IconHat", "hat_m.dds", Some("hat_f.dds")),
        armour(CAP, "IconCap", "cap_m.dds", None),
    ]
    .concat();
    let plugin = fnv_esm::Plugin::parse(&bytes, "IconFixture.esm".into()).unwrap();
    let mut script = ScriptState::over_plugins(&[plugin]);
    let world = &mut script.rt.as_mut().unwrap().game.world;
    for item in [TIN, GUN, HAT, CAP] {
        world.add_item(PLAYER, item, 1).unwrap();
    }
    script
}

/// Runs `body` as a script, then a frame of the game, which gives the world the icons.
fn run(script: &mut ScriptState, body: &str) {
    let g = &mut script.rt.as_mut().unwrap().game;
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), Default::default()).unwrap();
    g.tick();
}

fn become_female(script: &mut ScriptState, female: bool) {
    let g = &mut script.rt.as_mut().unwrap().game;
    g.sex_change(PLAYER, Some(female), false);
    g.tick();
}

/// The icon of `item`'s row in the player's inventory.
fn row(script: &mut ScriptState, item: FormId) -> Option<String> {
    let l = listing(&mut script.rt.as_mut().unwrap().game.world, PLAYER).unwrap();
    l.rows.into_iter().find(|r| r.item == item).expect("listed").icon
}

#[test]
fn a_script_s_icon_shows() {
    let mut s = game();
    s.rt.as_mut().unwrap().game.tick();
    assert_eq!(row(&mut s, TIN).as_deref(), Some("tin.dds"));
    run(&mut s, "SetTexturePath \"set.dds\" IconTin");
    assert_eq!(row(&mut s, TIN).as_deref(), Some("set.dds"));
    assert_eq!(row(&mut s, GUN).as_deref(), Some("gun.dds"), "another item keeps its own");
    run(&mut s, "SetTexturePath \"again.dds\" IconTin");
    assert_eq!(row(&mut s, TIN).as_deref(), Some("again.dds"), "a second path replaces the first");
    run(&mut s, "SetTexturePath \"\" IconTin");
    assert_eq!(row(&mut s, TIN), None, "an empty path leaves no icon");
}

#[test]
fn a_female_player_sees_the_female_icon() {
    let mut s = game();
    become_female(&mut s, false);
    assert_eq!(row(&mut s, HAT).as_deref(), Some("hat_m.dds"));
    become_female(&mut s, true);
    assert_eq!(row(&mut s, HAT).as_deref(), Some("hat_f.dds"));
    assert_eq!(row(&mut s, CAP).as_deref(), Some("cap_m.dds"), "no ICO2: the male icon");
    assert_eq!(row(&mut s, TIN).as_deref(), Some("tin.dds"));
    // SetTexturePath sets ICON: the item with a female icon of its own keeps it.
    run(&mut s, "SetTexturePath \"set.dds\" IconHat\nSetTexturePath \"set.dds\" IconCap");
    assert_eq!(row(&mut s, HAT).as_deref(), Some("hat_f.dds"));
    assert_eq!(row(&mut s, CAP).as_deref(), Some("set.dds"));
    become_female(&mut s, false);
    assert_eq!(row(&mut s, HAT).as_deref(), Some("set.dds"));
}

#[test]
fn the_biped_icon_set_for_the_player_s_sex_shows() {
    let mut s = game();
    run(&mut s, "SetBipedIconPathAlt \"set_f.dds\" 1 IconHat\nSetBipedIconPathAlt \"set_f.dds\" 1 IconCap");
    assert_eq!(row(&mut s, HAT).as_deref(), Some("hat_m.dds"), "the other sex's icon");
    become_female(&mut s, true);
    assert_eq!(row(&mut s, HAT).as_deref(), Some("set_f.dds"));
    assert_eq!(row(&mut s, CAP).as_deref(), Some("set_f.dds"), "an item without ICO2 gains one");
    run(&mut s, "SetBipedIconPathAlt \"set_m.dds\" 0 IconHat\nSetBipedIconPathAlt \"\" 1 IconCap");
    assert_eq!(row(&mut s, HAT).as_deref(), Some("set_f.dds"));
    assert_eq!(row(&mut s, CAP).as_deref(), Some("cap_m.dds"), "an empty female icon is none");
    become_female(&mut s, false);
    assert_eq!(row(&mut s, HAT).as_deref(), Some("set_m.dds"));
}

#[test]
fn every_menu_shows_the_same_icon() {
    let mut s = game();
    become_female(&mut s, true);
    run(&mut s, "SetTexturePath \"tin2.dds\" IconTin\nSetTexturePath \"gun2.dds\" IconGun");
    let world = &mut s.rt.as_mut().unwrap().game.world;
    let icon = |i: &Option<String>| i.clone().unwrap_or_default();

    // The Pip-Boy, a container and either side of a barter are the inventory's rows.
    let inv = MenuModel::open_inventory(world).unwrap();
    let hat = inv.list(Side::Player).rows.iter().find(|r| r.item == HAT);
    assert_eq!(hat.map(|r| icon(&r.icon)).as_deref(), Some("hat_f.dds"));
    // The co-op barter's.
    assert_eq!(icon(&crate::coop_social::barter::row_of(world, TIN.0, Default::default(), 1).icon), "tin2.dds");

    let groups: Vec<(FormId, fnv_sim::inventory::Extra, i32)> = world.inventory_mut(PLAYER).unwrap().groups().collect();
    let repair = |item| crate::pipboy::repair::offer(&groups, world, &[], item, Pick::ANY, false).unwrap();
    assert_eq!(icon(&repair(GUN).icon), "gun2.dds");
    assert_eq!(icon(&repair(HAT).icon), "hat_f.dds");
    let stats = fnv_combat::data::WeaponStats { mods: vec![fnv_combat::data::WeaponMod { slot: 1, item: Some(TIN), effect: Some("Increase Clip Capacity".into()), value_a: 4.0, value_b: 0.0 }], ..Default::default() };
    let mods = crate::pipboy::item_mod::offer(&groups, world, &stats, GUN, None, 0, false).unwrap();
    assert_eq!(icon(&mods.icon), "gun2.dds");
    assert_eq!(icon(&mods.choices[0].icon), "tin2.dds");
}
