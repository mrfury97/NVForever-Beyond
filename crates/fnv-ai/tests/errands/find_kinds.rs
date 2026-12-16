//! Find packages: an activator is activated, and "Weapons: Ranged" and "Weapons: Melee"
//! are told apart (#7376, gap 2).

use super::*;
use fnv_ai::errand::Act;
use fnv_game::trace::EventKind;

const LEVER: u32 = 0x900;
const PISTOL: u32 = 0x901;
const KNIFE: u32 = 0x902;
const P_FIND_LEVER: u32 = 0x910;
const P_FIND_RANGED: u32 = 0x911;
const P_FIND_MELEE: u32 = 0x912;
const N_LEVER: u32 = 0x920;
const N_RANGED: u32 = 0x921;
const N_MELEE: u32 = 0x922;
const R_LEVER: u32 = 0x930;
const R_PISTOL: u32 = 0x931;
const R_KNIFE: u32 = 0x932;
const R_LEVER_FINDER: u32 = 0x940;
const R_RANGED_FINDER: u32 = 0x941;
const R_MELEE_FINDER: u32 = 0x942;

/// A cell with a lever, a pistol and a knife, and three finders: one for activators
/// (object type 1), one for ranged weapons (21), one for melee weapons (22). The pistol
/// lies nearer each weapon finder than the knife.
fn kinds_plugin() -> Vec<u8> {
    let packs = [
        pack(P_FIND_LEVER, "FindALever", 0, FIND, 0, Some((2, 0, 1500)), None, Some((2, 1, 1)), None),
        pack(P_FIND_RANGED, "FindAGun", 0, FIND, 0, Some((2, 0, 1500)), None, Some((2, 21, 1)), None),
        pack(P_FIND_MELEE, "FindABlade", 0, FIND, 0, Some((2, 0, 1500)), None, Some((2, 22, 1)), None),
    ]
    .concat();
    let npcs = [npc(N_LEVER, "LeverFinder", &[P_FIND_LEVER]), npc(N_RANGED, "GunFinder", &[P_FIND_RANGED]), npc(N_MELEE, "BladeFinder", &[P_FIND_MELEE])].concat();
    let acti = record(b"ACTI", LEVER, &[sub(b"EDID", z("Lever"))]);
    let weap = [record(b"WEAP", PISTOL, &[sub(b"EDID", z("Pistol"))]), record(b"WEAP", KNIFE, &[sub(b"EDID", z("Knife"))])].concat();
    let refs = [
        placed(b"REFR", R_LEVER, "LeverRef", LEVER, [600.0, 600.0, 0.0], None),
        placed(b"REFR", R_PISTOL, "PistolRef", PISTOL, [1000.0, 1100.0, 0.0], None),
        placed(b"REFR", R_KNIFE, "KnifeRef", KNIFE, [1000.0, 1500.0, 0.0], None),
        placed(b"ACHR", R_LEVER_FINDER, "LeverFinderRef", N_LEVER, [300.0, 300.0, 0.0], None),
        placed(b"ACHR", R_RANGED_FINDER, "GunFinderRef", N_RANGED, [1000.0, 1000.0, 0.0], None),
        placed(b"ACHR", R_MELEE_FINDER, "BladeFinderRef", N_MELEE, [1050.0, 1000.0, 0.0], None),
    ]
    .concat();
    let cell = [record(b"CELL", CELL, &[sub(b"EDID", z("Hall"))]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    let top = |sig: &[u8; 4], body: &[u8]| group(*sig, 0, body);
    [
        tes4(),
        top(b"ACTI", &acti),
        top(b"WEAP", &weap),
        top(b"NPC_", &npcs),
        top(b"PACK", &packs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat()
}

fn kinds_fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&kinds_plugin(), "FindKinds.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    // WEAP DNAM animation types: 3 a one-hand pistol (ranged), 1 one-hand melee.
    data.weapon_anim_types.insert(FormId(PISTOL), 3);
    data.weapon_anim_types.insert(FormId(KNIFE), 1);
    Fixture { data, forms, refs }
}

fn found(s: &Sim, actor: u32) -> Vec<(FormId, Act)> {
    s.events(actor).iter().filter_map(|e| if let AiEvent::Found { object, act, .. } = e { Some((*object, *act)) } else { None }).collect()
}

/// "Find: Idles play when 'activating' the target of the find" [documented: GECK wiki
/// Category:Packages]: the finder activates the activator it reaches.
#[test]
fn a_find_package_activates_the_activator_it_reaches() {
    let f = kinds_fixture();
    let mut s = sim(&f, &[R_LEVER_FINDER]);
    s.run(15.0);
    assert_eq!(found(&s, R_LEVER_FINDER), vec![(FormId(R_LEVER), Act::Activates)], "{:?}", s.events(R_LEVER_FINDER));
    assert!(s.game.events.iter().any(|e| matches!(e.kind, EventKind::Activated { reference, by, .. } if reference.0 == R_LEVER && by.0 == R_LEVER_FINDER)));
    assert_eq!(s.game.extra[&FormId(R_LEVER_FINDER)].used_item, Some(FormId(LEVER)));
    assert!(s.goal_met(R_LEVER_FINDER));
}

/// "Weapons: Ranged" (21) takes the pistol and "Weapons: Melee" (22) the knife, though
/// the pistol lies nearer both finders.
#[test]
fn ranged_and_melee_weapon_types_are_told_apart() {
    let f = kinds_fixture();
    let mut s = sim(&f, &[R_RANGED_FINDER, R_MELEE_FINDER]);
    s.run(15.0);
    assert_eq!(found(&s, R_RANGED_FINDER), vec![(FormId(R_PISTOL), Act::Takes)], "{:?}", s.events(R_RANGED_FINDER));
    assert_eq!(found(&s, R_MELEE_FINDER), vec![(FormId(R_KNIFE), Act::Takes)], "{:?}", s.events(R_MELEE_FINDER));
}
