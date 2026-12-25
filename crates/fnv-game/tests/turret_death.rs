//! A creature's destruction stage on death (docs/spec-notes/turret-death.md, #8149, #9129):
//! a creature whose record carries a destruction stage (a turret: one 0 % stage, Disable,
//! an explosion and debris) and is killed by a hit asks the engine to set it off
//! (`CombatRequest::BlowUp`), and `Game::blow_up` then reaches the stage: its explosion and
//! debris come back and its Disable removes it. Killed by a script (`Kill`), it stays
//! standing, dead and enabled [observed: batch o46]. A turret whose `DEST` has no stage and
//! a creature with no destruction data die as bodies.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::combat::{CombatRequest, HitInfo};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const GUN: u32 = 0x600;
const TURRET: u32 = 0x801;
const STAGELESS: u32 = 0x802;
const GUTSY: u32 = 0x803;
const SPORE: u32 = 0x804;
const SHOT: u32 = 0x805;

const TURRET_REF: FormId = FormId(0x301);
const STAGELESS_REF: FormId = FormId(0x302);
const GUTSY_REF: FormId = FormId(0x303);
const SPORE_REF: FormId = FormId(0x304);
const SHOT_REF: FormId = FormId(0x305);

/// The stage's explosion and debris (a turret's `EyebotExplosion`, `RobotGoreBits01`).
const EXPLOSION: FormId = FormId(0x700);
const DEBRIS: FormId = FormId(0x701);
/// DSTD flag Disable [documented: xEdit wbDEST].
const DISABLE: u8 = 2;

/// ACBS "Immobile" (bit 23) [documented: schema `gameplay.json`].
const IMMOBILE: u32 = 1 << 23;
/// CREA DATA types Abomination (3) and Robot (6) [documented: xEdit wbCreatureTypeEnum].
const ABOMINATION: u8 = 3;
const ROBOT: u8 = 6;

fn acbs(flags: u32) -> fnv_esm::raw::Subrecord {
    let mut d = Vec::with_capacity(24);
    d.extend(flags.to_le_bytes());
    d.extend(50u16.to_le_bytes()); // fatigue
    d.extend(0u16.to_le_bytes()); // barter gold
    d.extend(5u16.to_le_bytes()); // level
    d.extend(1u16.to_le_bytes()); // calc min
    d.extend(20u16.to_le_bytes()); // calc max
    d.extend(100u16.to_le_bytes()); // speed multiplier
    d.extend(0f32.to_le_bytes()); // karma
    d.extend(0i16.to_le_bytes()); // disposition base
    d.extend(0u16.to_le_bytes()); // template flags
    sub(b"ACBS", d)
}

/// DEST (health, stage count, flags) and, per stage, DSTD (health %, index, damage stage,
/// flags, self-damage, explosion, debris, debris count) then DSTF [documented: xEdit
/// wbDEST, schema `common.json`].
fn dest(health: i32, stages: &[(u8, u8, u32, u32, i32)]) -> Vec<fnv_esm::raw::Subrecord> {
    let mut out = vec![sub(b"DEST", [health.to_le_bytes().to_vec(), vec![stages.len() as u8, 0, 0, 0]].concat())];
    for (i, &(pct, flags, explosion, debris, count)) in stages.iter().enumerate() {
        let mut d = vec![pct, i as u8, 0, flags];
        d.extend(0i32.to_le_bytes());
        d.extend(explosion.to_le_bytes());
        d.extend(debris.to_le_bytes());
        d.extend(count.to_le_bytes());
        out.push(sub(b"DSTD", d));
        out.push(sub(b"DSTF", Vec::new()));
    }
    out
}

fn crea(fid: u32, edid: &str, kind: u8, flags: u32, armed: bool, destruction: Vec<fnv_esm::raw::Subrecord>) -> Vec<u8> {
    let mut data = vec![kind, 50, 0, 0];
    data.extend(10i16.to_le_bytes()); // health
    data.extend([0, 0]);
    data.extend(5i16.to_le_bytes()); // damage
    data.extend([5u8; 7]); // attributes
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), acbs(flags), sub(b"DATA", data)];
    if armed {
        subs.push(sub(b"CNTO", [GUN.to_le_bytes(), 1i32.to_le_bytes()].concat()));
    }
    subs.extend(destruction);
    record(b"CREA", 0, fid, &subs)
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACRE", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let weap = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("TestTurretGun")), sub(b"DATA", vec![0; 15])]);
    let turret = || dest(10, &[(0, DISABLE, EXPLOSION.0, DEBRIS.0, 3)]);
    let creas = [
        crea(TURRET, "TestTurret", ROBOT, IMMOBILE, true, turret()),
        crea(STAGELESS, "TestTurretSteel", ROBOT, IMMOBILE, true, dest(10, &[])),
        crea(GUTSY, "TestGutsy", ROBOT, 0, true, Vec::new()),
        crea(SPORE, "TestSporePlant", ABOMINATION, IMMOBILE, false, dest(10, &[(0, 0, EXPLOSION.0, DEBRIS.0, 5)])),
        crea(SHOT, "TestTurretShot", ROBOT, IMMOBILE, true, turret()),
    ]
    .concat();
    let refs = [
        placed(TURRET_REF, TURRET, 100.0),
        placed(STAGELESS_REF, STAGELESS, 200.0),
        placed(GUTSY_REF, GUTSY, 300.0),
        placed(SPORE_REF, SPORE, 400.0),
        placed(SHOT_REF, SHOT, 500.0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestTurretCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [tes4(), top(b"WEAP", &weap), top(b"CREA", &creas), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "TurretDeath.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g
}

fn blow_ups(g: &Game) -> Vec<FormId> {
    g.combat_requests.iter().filter_map(|r| match r {
        CombatRequest::BlowUp { actor, .. } => Some(*actor),
        _ => None,
    }).collect()
}

fn shoot_dead(g: &mut Game, r: FormId) {
    let hit = g.hit(r, 500.0, HitInfo { attacker: Some(FormId::PLAYER_REF), weapon: Some(FormId(GUN)), location: 0, ..HitInfo::default() });
    assert!(hit.died, "{r} shot dead");
}

#[test]
fn a_creature_with_a_destruction_stage_blows_up_on_death() {
    let f = fixture();
    let g = game(&f);
    assert!(g.blows_up_on_death(TURRET_REF), "the turret: a stage");
    assert!(g.blows_up_on_death(SPORE_REF), "any creature with a stage, an unarmed one that is no robot too");
    assert!(!g.blows_up_on_death(STAGELESS_REF), "a DEST with no stage (CrTurret02Steel)");
    assert!(!g.blows_up_on_death(GUTSY_REF), "no destruction data");
    assert!(!g.blows_up_on_death(FormId::PLAYER_REF));
}

/// [observed: batch o46, capture o46d] `Kill` and `DamageAV Health` leave the turret
/// standing, dead and enabled, with no explosion or debris.
#[test]
fn a_turret_killed_by_a_script_stays_standing() {
    let f = fixture();
    let mut g = game(&f);
    g.combat_requests.clear();
    assert!(g.kill(TURRET_REF, Some(FormId::PLAYER_REF)));
    assert!(blow_ups(&g).is_empty(), "no hit, no blast: {:?}", g.combat_requests);
    assert!(g.is_dead(TURRET_REF));
    assert!(!g.blew_up(TURRET_REF));
    assert!(!g.blast_replaces_dismemberment(TURRET_REF));
    assert!(g.world.is_enabled(TURRET_REF).unwrap(), "still there");
}

/// A hit that kills sets the stage off [hypothesis: observer check 8149 steps 1-4]: the
/// engine is asked, `blow_up` gives the stage's explosion and debris, and its Disable
/// removes the turret, which stays dead and keeps its time of death.
#[test]
fn a_turret_shot_dead_sets_off_its_stage_and_is_removed() {
    let f = fixture();
    let mut g = game(&f);
    g.combat_requests.clear();
    assert_eq!(g.blow_up(SHOT_REF), None, "a living turret does not blow up");
    shoot_dead(&mut g, SHOT_REF);
    shoot_dead(&mut g, GUTSY_REF);
    assert_eq!(blow_ups(&g), vec![SHOT_REF], "only the turret: {:?}", g.combat_requests);
    assert!(g.combat_requests.contains(&CombatRequest::BlowUp { actor: SHOT_REF, by: Some(FormId::PLAYER_REF) }));
    assert!(g.blew_up(SHOT_REF));
    assert!(g.blast_replaces_dismemberment(SHOT_REF), "its stage explodes");

    let died = g.extra.get(&SHOT_REF).and_then(|e| e.died_day);
    let c = g.blow_up(SHOT_REF).expect("its stage goes off");
    assert_eq!(c.explosions, vec![EXPLOSION]);
    assert_eq!(c.debris, vec![(DEBRIS, 3)]);
    assert!(c.disabled);
    assert!(!g.world.is_enabled(SHOT_REF).unwrap(), "removed");
    assert!(g.is_dead(SHOT_REF), "still dead");
    assert_eq!(g.extra.get(&SHOT_REF).and_then(|e| e.died_day), died, "keeps its time of death");
    assert_eq!(g.blow_up(SHOT_REF), None, "its stage has gone off");
}

/// A stage without Disable (the Vault 22 spore plant's) explodes and leaves the body.
#[test]
fn a_stage_without_disable_leaves_the_body() {
    let f = fixture();
    let mut g = game(&f);
    shoot_dead(&mut g, SPORE_REF);
    let c = g.blow_up(SPORE_REF).expect("its stage goes off");
    assert_eq!((c.explosions, c.debris, c.disabled), (vec![EXPLOSION], vec![(DEBRIS, 5)], false));
    assert!(g.world.is_enabled(SPORE_REF).unwrap(), "the body stays");
}
