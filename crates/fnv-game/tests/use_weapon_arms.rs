//! #3668 follow-up: a Use Weapon package asking for a weapon type the held weapon is not
//! of has the actor take up what the engine picked (`Game::arm_for_weapon_use`), and the
//! weapon it put away is held again when the use ends. The Citadel initiates of TTW,
//! given a frag grenade by their script, stood holding it in their boxing ring once the
//! grenade was no longer thrown (player report on the issue).

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::use_weapon::{Source, WeaponType, WeaponUse};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL_ID: FormId = FormId(0x200);
const NPC_BASE: FormId = FormId(0x800);
const GRENADE: FormId = FormId(0x801);
const MACHETE: FormId = FormId(0x802);
const PISTOL: FormId = FormId(0x803);
const NPC_REF: FormId = FormId(0x300);
const TARGET: FormId = FormId(0x301);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let npc_base = record(b"NPC_", 0, NPC_BASE.0, &[sub(b"EDID", z("TestInitiate"))]);
    let weap = |id: FormId, edid: &str| {
        let data = [&0i32.to_le_bytes()[..], &100i32.to_le_bytes(), &2.0f32.to_le_bytes(), &15i16.to_le_bytes(), &[1u8]].concat();
        record(b"WEAP", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", data), sub(b"DNAM", vec![0; 204])])
    };
    let achr = |id: FormId, edid: &str| record(b"ACHR", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", NPC_BASE.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL_ID.0, &[sub(b"EDID", z("RingCell"))]);
    let children = group(CELL_ID.0.to_le_bytes(), 6, &group(CELL_ID.0.to_le_bytes(), 9, &[achr(NPC_REF, "TestInitiateRef"), achr(TARGET, "TestPartnerRef")].concat()));
    let bytes = [
        tes4(),
        top(b"NPC_", &[player, npc_base].concat()),
        top(b"WEAP", &[weap(GRENADE, "TestGrenade"), weap(MACHETE, "TestMachete"), weap(PISTOL, "TestPistol")].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "UseWeaponArms.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn package_use(weapon_type: WeaponType) -> WeaponUse {
    let mut u = WeaponUse::of_script(None, None, TARGET, 2, false, false, false, true, None);
    (u.source, u.weapon_type, u.volleys) = (Source::Package(FormId(0x900)), Some(weapon_type), None);
    u
}

fn holding(g: &mut Game<'_>, weapon: FormId) {
    g.world.add_item(NPC_REF, weapon, 1).unwrap();
    g.world.equip(NPC_REF, weapon).unwrap();
    assert_eq!(g.weapon_equipped(NPC_REF), Some(weapon));
}

#[test]
fn an_unarmed_use_puts_a_held_grenade_away_and_gives_it_back_when_the_package_ends() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    holding(&mut g, GRENADE);
    // No use: nothing to arm for.
    assert!(!g.arm_for_weapon_use(NPC_REF, None));
    g.give_weapon_use(NPC_REF, package_use(WeaponType::Unarmed));
    // Its fists: the grenade is put away, still carried.
    assert!(g.arm_for_weapon_use(NPC_REF, None));
    assert_eq!(g.weapon_equipped(NPC_REF), None);
    assert_eq!(g.world.get(NPC_REF).unwrap().inventory.as_ref().unwrap().count(GRENADE), 1);
    assert_eq!(g.weapon_use(NPC_REF).unwrap().set_aside, Some((GRENADE, None)));
    // Already in hand: no change.
    assert!(!g.arm_for_weapon_use(NPC_REF, None));
    // The package changes: the grenade is held again.
    g.drop_weapon_use(NPC_REF);
    assert_eq!(g.weapon_equipped(NPC_REF), Some(GRENADE));
}

#[test]
fn a_melee_use_takes_up_the_carried_weapon_and_a_new_use_gives_the_old_one_back() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.world.add_item(NPC_REF, MACHETE, 1).unwrap();
    holding(&mut g, PISTOL);
    g.give_weapon_use(NPC_REF, package_use(WeaponType::Melee));
    assert!(g.arm_for_weapon_use(NPC_REF, Some(MACHETE)));
    assert_eq!(g.weapon_equipped(NPC_REF), Some(MACHETE));
    assert_eq!(g.weapon_use(NPC_REF).unwrap().set_aside, Some((PISTOL, Some(MACHETE))));
    // A second change keeps the weapon it first held.
    assert!(g.arm_for_weapon_use(NPC_REF, None));
    assert_eq!(g.weapon_use(NPC_REF).unwrap().set_aside, Some((PISTOL, None)));
    // Its next use (another package) gives the pistol back, and starts with nothing set aside.
    g.give_weapon_use(NPC_REF, package_use(WeaponType::Unarmed));
    assert_eq!(g.weapon_equipped(NPC_REF), Some(PISTOL));
    assert_eq!(g.weapon_use(NPC_REF).unwrap().set_aside, None);
}

#[test]
fn the_weapon_set_aside_is_not_forced_back_over_one_taken_up_since() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.world.add_item(NPC_REF, PISTOL, 1).unwrap();
    holding(&mut g, GRENADE);
    g.give_weapon_use(NPC_REF, package_use(WeaponType::Unarmed));
    assert!(g.arm_for_weapon_use(NPC_REF, None));
    // Something else (a fight's rearm, a script) has it hold the pistol meanwhile.
    g.world.equip(NPC_REF, PISTOL).unwrap();
    g.drop_weapon_use(NPC_REF);
    assert_eq!(g.weapon_equipped(NPC_REF), Some(PISTOL));
}
