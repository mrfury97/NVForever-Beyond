//! A creature's maximum health by its level (#8386): one whose level follows the
//! player's (ACBS "PC Level Mult") holds its DATA Health per level, so ED-E's 18 is 180 at
//! level 10; a fixed-level creature keeps its DATA Health. Its level is the player's ×
//! the multiplier with the fraction cut off, within the calculated bounds [observed:
//! capture jobs o47a_*_8386, 2026-12-20, ED-E, Rex and Lily; docs/spec-notes/combat-rules.md
//! §9; docs/handoff/observer-checks/8386-creature-level-health.md; #9255].

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const SCALED: u32 = 0x800;
const FIXED: u32 = 0x801;
const DEAD: u32 = 0x802;
const SCALED_REF: FormId = FormId(0x300);
const FIXED_REF: FormId = FormId(0x301);
const DEAD_REF: FormId = FormId(0x302);

/// ACBS "PC Level Mult" (bit 7).
const PC_LEVEL_MULT: u32 = 1 << 7;

fn acbs(flags: u32, level_raw: u16, calc_min: u16, calc_max: u16) -> fnv_esm::raw::Subrecord {
    let mut d = Vec::with_capacity(24);
    d.extend(flags.to_le_bytes());
    d.extend(50u16.to_le_bytes()); // fatigue
    d.extend(0u16.to_le_bytes()); // barter gold
    d.extend(level_raw.to_le_bytes()); // level, or the level mult × 1000
    d.extend(calc_min.to_le_bytes());
    d.extend(calc_max.to_le_bytes());
    d.extend(100u16.to_le_bytes()); // speed mult
    d.extend(0f32.to_le_bytes()); // karma
    d.extend(0i16.to_le_bytes()); // disposition base
    d.extend(0u16.to_le_bytes()); // template flags
    sub(b"ACBS", d)
}

/// A creature (type Robot, 6) with DATA Health `health`.
fn crea(fid: u32, edid: &str, acbs: fnv_esm::raw::Subrecord, health: i16) -> Vec<u8> {
    let mut data = vec![6, 50, 0, 0];
    data.extend(health.to_le_bytes());
    data.extend([0, 0]); // unused
    data.extend(5i16.to_le_bytes()); // damage
    data.extend([5u8; 7]); // attributes
    record(b"CREA", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), acbs, sub(b"DATA", data)])
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACRE", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let creas = [
        // As ED-E: Health 18, level the player's × 0.75 within 10 to 40.
        crea(SCALED, "TestScaledRobot", acbs(PC_LEVEL_MULT, 750, 10, 40), 18),
        // A fixed level 12 with Health 360 (as CrSuperMutant3Nightkin).
        crea(FIXED, "TestFixedRobot", acbs(0, 12, 1, 0), 360),
        // Health 0 scaled: still a corpse on spawn, not health × level.
        crea(DEAD, "TestDeadScaled", acbs(PC_LEVEL_MULT, 1000, 1, 0), 0),
    ]
    .concat();
    let refs = [placed(SCALED_REF, SCALED, 100.0), placed(FIXED_REF, FIXED, 200.0), placed(DEAD_REF, DEAD, 300.0)].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestLevelHealthCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [tes4(), top(b"CREA", &creas), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CreatureLevelHealth.esm".into()).unwrap()];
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
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g
}

fn q_on(g: &mut Game, on: FormId, body: &str) -> f64 {
    match g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx { self_ref: Some(on), ..RunCtx::default() }).unwrap() {
        XVal::Num(n) => n,
        v => panic!("{body}: {v:?}"),
    }
}

#[test]
fn pc_level_mult_creature_health_is_per_level() {
    let f = fixture();
    let mut g = game(&f);
    // (player level, the creature's level, its maximum health): the minimum (0.75 is
    // under 10), between (15), and the maximum (45 is over 40). ED-E's figures in the
    // original: 22.5 is cut to 22 (396), 10.5 to 10 (180), 37.5 to 37 (666), not rounded.
    for (player, level, health) in [(1, 10.0, 180.0), (20, 15.0, 270.0), (60, 40.0, 720.0), (30, 22.0, 396.0), (14, 10.0, 180.0), (50, 37.0, 666.0)] {
        g.player.level = Some(player);
        assert_eq!(g.actor_level(SCALED_REF), level, "player level {player}");
        assert_eq!(g.max_health(SCALED_REF), health, "player level {player}");
        assert_eq!(q_on(&mut g, SCALED_REF, "SetFunctionValue (GetBaseAV Health)"), health);
        assert_eq!(q_on(&mut g, SCALED_REF, "SetFunctionValue (GetAV Health)"), health);
        // The fixed-level creature keeps its DATA Health at every player level.
        assert_eq!(g.max_health(FIXED_REF), 360.0, "player level {player}");
    }
}

#[test]
fn damage_and_limbs_follow_the_new_maximum() {
    let f = fixture();
    let mut g = game(&f);
    g.player.level = Some(1);
    // Health's damage is kept apart from the maximum, so a creature that had lost 8 of 18
    // under the old rule has lost 8 of 180 now, and one at full health is at the new full.
    q_on(&mut g, SCALED_REF, "DamageAV Health 8\nSetFunctionValue 0");
    assert_eq!(q_on(&mut g, SCALED_REF, "SetFunctionValue (GetAV Health)"), 172.0);
    // A limb's pool is its share of the maximum: the same hit costs half as much of a limb
    // at twice the level.
    let hit = fnv_game::combat::LimbHit { condition: fnv_game::combat::HEAD, health_percent: 50.0, damage: 9.0, points: false };
    let (at_10, _) = g.damage_limb(SCALED_REF, hit, g.max_health(SCALED_REF));
    g.player.level = Some(27); // 20.25, level 20
    assert_eq!(g.max_health(SCALED_REF), 360.0);
    let (after, _) = g.damage_limb(SCALED_REF, hit, g.max_health(SCALED_REF));
    assert!((100.0 - at_10 - 2.0 * (at_10 - after)).abs() < 1e-9, "level 10 lost {}, level 20 {}", 100.0 - at_10, at_10 - after);
}

#[test]
fn zero_health_pc_level_mult_creature_stays_a_corpse() {
    let f = fixture();
    let mut g = game(&f);
    g.player.level = Some(30);
    assert!(g.starts_dead(DEAD_REF));
    assert_eq!(g.max_health(DEAD_REF), 1.0);
}
