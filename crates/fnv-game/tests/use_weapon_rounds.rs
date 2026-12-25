//! #5449: a list Use Weapon package whose volleys are spent fires again when the actor
//! chooses it again (`Game::use_weapon_fires_again`). The Citadel initiates of TTW, on
//! `CitInitiatePracticeRifleBASE` (Number of Bursts 3), fired their 3 volleys at the
//! courtyard's targets in the first seconds and the package then stayed done for the
//! rest of its hours (the owner saw them not shoot). Not for
//! a package aimed at an actor (staged shots, scripted kills), a Once Per Day one, a
//! script package, or a target that is gone.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::package::flags;
use fnv_game::use_weapon::{After, Source};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL_ID: FormId = FormId(0x200);
const STAT_BASE: u32 = 0x810;
/// The practice target (a placed STAT) and the one actor a package aims at.
const TARGET_OBJ: FormId = FormId(0x320);
const TARGET_NPC: FormId = FormId(0x321);
/// Use Weapon packages: at the target, Number of Bursts 1; the same, Once Per Day; at
/// the actor.
const P_RANGE: u32 = 0x900;
const P_DAILY: u32 = 0x901;
const P_AT_ACTOR: u32 = 0x902;
/// One shooter per package, each of its own base.
const SHOOTER_RANGE: FormId = FormId(0x300);
const SHOOTER_DAILY: FormId = FormId(0x301);
const SHOOTER_AT_ACTOR: FormId = FormId(0x302);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

/// A Use Weapon package (PKDT type 16): target 1 the object type 23 ("Weapons: None",
/// as the Citadel's practice packages), target 2 `target`, PKW3 Volley Fire with
/// Number of Bursts 1 of 2 shots, Do No Damage (xEdit PACK PKW3 field order).
fn use_weapon_pack(id: u32, general: u32, target: FormId) -> Vec<u8> {
    let pkw3 = [&0x0000_0100u32.to_le_bytes()[..], &[1, 0], &1u16.to_le_bytes(), &2u16.to_le_bytes(), &2u16.to_le_bytes(), &0.5f32.to_le_bytes(), &0.5f32.to_le_bytes(), &[0; 4]].concat();
    record(
        b"PACK",
        0,
        id,
        &[
            sub(b"EDID", z(&format!("TestPractice{id:X}"))),
            sub(b"PKDT", [&general.to_le_bytes()[..], &[16, 0], &[0; 6]].concat()),
            sub(b"PSDT", [&[0xFF, 0xFF, 0, 0xFF][..], &0u32.to_le_bytes()].concat()),
            sub(b"PTDT", [2i32.to_le_bytes(), 23u32.to_le_bytes(), 0i32.to_le_bytes()].concat()),
            sub(b"PKW3", pkw3),
            sub(b"PTD2", [0i32.to_le_bytes(), target.0.to_le_bytes(), 0i32.to_le_bytes()].concat()),
        ],
    )
}

fn fixture() -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let npc = |id: u32, edid: &str, package: Option<u32>| {
        let mut subs = vec![sub(b"EDID", z(edid))];
        subs.extend(package.map(|p| sub(b"PKID", p.to_le_bytes().to_vec())));
        record(b"NPC_", 0, id, &subs)
    };
    let placed = |sig: &[u8; 4], id: FormId, base: u32| record(sig, 0, id.0, &[sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL_ID.0, &[sub(b"EDID", z("RangeCell"))]);
    let children = [
        placed(b"ACHR", SHOOTER_RANGE, 0x800),
        placed(b"ACHR", SHOOTER_DAILY, 0x801),
        placed(b"ACHR", SHOOTER_AT_ACTOR, 0x802),
        placed(b"ACHR", TARGET_NPC, 0x803),
        placed(b"REFR", TARGET_OBJ, STAT_BASE),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"STAT", &record(b"STAT", 0, STAT_BASE, &[sub(b"EDID", z("TestPracticeTarget"))])),
        top(
            b"NPC_",
            &[player, npc(0x800, "TestInitiateRange", Some(P_RANGE)), npc(0x801, "TestInitiateDaily", Some(P_DAILY)), npc(0x802, "TestInitiateAtActor", Some(P_AT_ACTOR)), npc(0x803, "TestPartner", None)].concat(),
        ),
        top(b"PACK", &[use_weapon_pack(P_RANGE, 0, TARGET_OBJ), use_weapon_pack(P_DAILY, flags::ONCE_PER_DAY, TARGET_OBJ), use_weapon_pack(P_AT_ACTOR, 0, TARGET_NPC)].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, group(CELL_ID.0.to_le_bytes(), 6, &group(CELL_ID.0.to_le_bytes(), 9, &children))].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "UseWeaponRounds.esm".into()).unwrap()];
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

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { package_interval: Some(10.0), ..GameConfig::default() });
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_ID);
    g.player_entered(Some(CELL_ID));
    g
}

/// The actor takes up its package and is given its use, as `fnv_ai` does as the
/// package begins; then it fires its one volley of 2 and the use is spent.
fn spend_a_round(g: &mut Game, actor: FormId, package: u32) {
    assert_eq!(g.current_package(actor), Some(FormId(package)));
    let _ = g.take_ai_reset(actor);
    let w = g.package_weapon_use(actor, FormId(package)).expect("a target to shoot");
    g.give_weapon_use(actor, w);
    g.weapon_use_in_place(actor);
    for _ in 0..2 {
        // The engine's shooter counts each shot on the game's use (`WeaponUse::shot`).
        if g.weapon_uses.get_mut(&actor).unwrap().shot(0.0) == After::Done {
            g.end_weapon_use(actor);
        }
    }
    assert!(g.weapon_use(actor).unwrap().done);
    assert!(g.extra[&actor].package_goal_met, "the spent use meets its goal");
}

#[test]
fn a_spent_practice_package_chosen_again_fires_again() {
    let f = fixture();
    assert!(f.data.issues.is_empty(), "{:?}", f.data.issues.to_json());
    let mut g = game(&f);
    spend_a_round(&mut g, SHOOTER_RANGE, P_RANGE);
    // The next choice picks the same package: it begins afresh, the AI takes it up anew
    // (a new use, `fnv_ai::carry` begin) and its goal is to be met again.
    assert_eq!(g.update_package(SHOOTER_RANGE), Some(FormId(P_RANGE)));
    assert!(!g.extra[&SHOOTER_RANGE].package_goal_met);
    assert!(g.take_ai_reset(SHOOTER_RANGE), "taken up anew");
    let again = g.package_weapon_use(SHOOTER_RANGE, FormId(P_RANGE)).unwrap();
    assert_eq!((again.source, again.target, again.done, again.no_damage), (Source::Package(FormId(P_RANGE)), TARGET_OBJ, false, true));
    // Chosen again while it still fires, nothing changes.
    let w = g.package_weapon_use(SHOOTER_RANGE, FormId(P_RANGE)).unwrap();
    g.give_weapon_use(SHOOTER_RANGE, w);
    assert_eq!(g.update_package(SHOOTER_RANGE), Some(FormId(P_RANGE)));
    assert!(!g.take_ai_reset(SHOOTER_RANGE), "no restart while its round runs");
    // A second round, spent, is taken up again too: rounds go on while it is chosen.
    spend_a_round(&mut g, SHOOTER_RANGE, P_RANGE);
    assert_eq!(g.update_package(SHOOTER_RANGE), Some(FormId(P_RANGE)));
    assert!(g.take_ai_reset(SHOOTER_RANGE));
}

#[test]
fn a_spent_package_at_an_actor_once_per_day_or_at_a_target_gone_stays_done() {
    let f = fixture();
    let mut g = game(&f);
    // Aimed at an actor (a staged shot): its end script must not run at each choice.
    spend_a_round(&mut g, SHOOTER_AT_ACTOR, P_AT_ACTOR);
    assert_eq!(g.update_package(SHOOTER_AT_ACTOR), Some(FormId(P_AT_ACTOR)));
    assert!(g.extra[&SHOOTER_AT_ACTOR].package_goal_met);
    assert!(!g.take_ai_reset(SHOOTER_AT_ACTOR));
    // Once Per Day: done for the day.
    spend_a_round(&mut g, SHOOTER_DAILY, P_DAILY);
    let _ = g.update_package(SHOOTER_DAILY);
    assert!(g.extra[&SHOOTER_DAILY].package_goal_met);
    assert!(!g.take_ai_reset(SHOOTER_DAILY));
    // The practice target disabled: the range stays silent.
    spend_a_round(&mut g, SHOOTER_RANGE, P_RANGE);
    g.world.set_enabled(TARGET_OBJ, false).unwrap();
    assert_eq!(g.update_package(SHOOTER_RANGE), Some(FormId(P_RANGE)));
    assert!(g.extra[&SHOOTER_RANGE].package_goal_met);
    assert!(!g.take_ai_reset(SHOOTER_RANGE));
}

#[test]
fn a_spent_script_package_is_not_taken_up_again_by_this_rule() {
    let f = fixture();
    let mut g = game(&f);
    // The same package given by AddScriptPackage: its own rule lets it go once done.
    g.extra.entry(SHOOTER_RANGE).or_default().script_package = Some(FormId(P_RANGE));
    spend_a_round(&mut g, SHOOTER_RANGE, P_RANGE);
    assert!(!g.use_weapon_fires_again(SHOOTER_RANGE, FormId(P_RANGE)));
}
