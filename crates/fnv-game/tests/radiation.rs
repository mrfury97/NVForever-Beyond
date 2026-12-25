//! Environment radiation on a synthetic plugin (no game data): a radiation marker's level
//! falling off within its radius, Rad Resistance, irradiated water by swimming and wading,
//! GetRadiationLevel, and the rads' stage. docs/spec-notes/radiation.md.

use crate::common;

#[path = "radiation/threshold_reeval.rs"]
mod threshold_reeval;
#[path = "radiation/open_water.rs"]
mod open_water;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::{actor_value, set_actor_value_current, Ctx};
use fnv_game::game::{Game, GameConfig};
use fnv_game::radiation::WaterContact;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const UNLOADED_CELL: u32 = 0x201;
const MARKER_BASE: u32 = 0x300;
const MARKER: u32 = 0x301;
const PLAIN_REF: u32 = 0x302;
const BYSTANDER: u32 = 0x310;
const BYSTANDER_REF: u32 = 0x311;
const BYSTANDER_LIST: u32 = 0x312;
const LEVELED_BYSTANDER_REF: u32 = 0x313;
const RELOCATED_BYSTANDER_REF: u32 = 0x314;
const DAMAGE_RADS: u32 = 0x400;
const DIRTY: u32 = 0x401;
const WATER: u32 = 0x402;
const SICK: u32 = 0x403;
const STAGE: u32 = 0x404;
/// A placeable water of WATER (a trough's), placed; one of a water with no actor effect.
const PWAT: u32 = 0x405;
const PWAT_REF: u32 = 0x315;
const PLAIN_WATER: u32 = 0x406;
const PLAIN_PWAT: u32 = 0x407;
const PLAIN_PWAT_REF: u32 = 0x316;

const P: FormId = FormId::PLAYER_REF;
const RAD_RESIST: u16 = 20;
const RAD_LEVEL: u16 = 54;
const GET_RADIATION_LEVEL: u16 = 0x11F7;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn plugin_bytes() -> Vec<u8> {
    // MGEF DATA (72 bytes): flags (4 Detrimental), archetype 0 Value Modifier, actor value 54.
    let data = [u32s(&[4]), f32b(0.0), u32s(&[0]), vec![0xFF; 8], vec![0; 4], vec![0; 4], f32b(1.0), vec![0; 24], vec![0; 8], u32s(&[0]), 54i32.to_le_bytes().to_vec()].concat();
    let mgef = record(b"MGEF", 0, DAMAGE_RADS, &[sub(b"EDID", z("DamageRadiationLevel")), sub(b"DATA", data)]);
    let effect = |m: u32| vec![sub(b"EFID", DAMAGE_RADS.to_le_bytes().to_vec()), sub(b"EFIT", [u32s(&[m, 0, 0, 0]), 54i32.to_le_bytes().to_vec()].concat())];
    let spel = |fid: u32, edid: &str, kind: u32, m: u32| {
        let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SPIT", [u32s(&[kind, 0, 0]), vec![0; 4]].concat())];
        subs.extend(effect(m));
        record(b"SPEL", 0, fid, &subs)
    };
    let spels = [spel(DIRTY, "WaterHeal5Terrible", 0, 20), spel(SICK, "Radiation200", 1, 0)].concat();
    let watr = record(b"WATR", 0, WATER, &[sub(b"EDID", z("RadioactiveWater")), sub(b"XNAM", DIRTY.to_le_bytes().to_vec()), sub(b"DATA", vec![0, 0])]);
    let stage = record(b"RADS", 0, STAGE, &[sub(b"EDID", z("Rad1")), sub(b"DATA", u32s(&[200, SICK]))]);
    let gmst = |fid: u32, name: &str, v: f32| record(b"GMST", 0, fid, &[sub(b"EDID", z(name)), sub(b"DATA", f32b(v))]);
    let settings = [gmst(0x8A0, "fRadiationAccumulationRate", 1.0), gmst(0x8A1, "fSwimRadiationDamageMult", 0.1), gmst(0x8A2, "fWadeRadiationDamageMult", 0.1)].concat();
    // A water with no actor effect and a leftover test name (#8372).
    let watr = [watr, record(b"WATR", 0, PLAIN_WATER, &[sub(b"EDID", z("PlainWater")), sub(b"FULL", z("TestGrantWater"))])].concat();
    // PWAT DNAM: flags, then the water type.
    let pwat = |fid: u32, edid: &str, water: u32| record(b"PWAT", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DNAM", u32s(&[0, water]))]);
    let pwats = [pwat(PWAT, "TroughWater", WATER), pwat(PLAIN_PWAT, "PlainPlacedWater", PLAIN_WATER)].concat();
    let stat = record(b"STAT", 0, MARKER_BASE, &[sub(b"EDID", z("RadiationMarker"))]);
    // The marker: 10 rads a second within 500 units of (1000, 0, 0).
    let pos_at = |x: f32| [f32b(x), f32b(0.0), f32b(0.0), vec![0; 12]].concat();
    let marker = record(
        b"REFR",
        0,
        MARKER,
        &[sub(b"EDID", z("RadMarkerRef")), sub(b"NAME", MARKER_BASE.to_le_bytes().to_vec()), sub(b"XRDS", f32b(500.0)), sub(b"XRAD", f32b(10.0)), sub(b"DATA", pos_at(1000.0))],
    );
    // A plain static reference at (2000, 0, 0) with no authored XRAD or XRDS.
    let plain = record(b"REFR", 0, PLAIN_REF, &[sub(b"EDID", z("PlainMarkerRef")), sub(b"NAME", MARKER_BASE.to_le_bytes().to_vec()), sub(b"DATA", pos_at(2000.0))]);
    // A bystander NPC at (1700, 0, 0) for GetRadiationLevelAlt and Character Radiation.
    let bystander_ref = record(b"ACHR", 0, BYSTANDER_REF, &[sub(b"EDID", z("BystanderRef")), sub(b"NAME", BYSTANDER.to_le_bytes().to_vec()), sub(b"DATA", pos_at(1700.0))]);
    let player = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let bystander = record(b"NPC_", 0, BYSTANDER, &[sub(b"EDID", z("Bystander")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let npcs = [player, bystander].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let lvlo = [1u32.to_le_bytes(), BYSTANDER.to_le_bytes(), 1u32.to_le_bytes()].concat();
    let bystander_list = record(b"LVLN", 0, BYSTANDER_LIST, &[sub(b"LVLO", lvlo)]);
    let leveled_bystander_ref = record(
        b"ACHR", 0, LEVELED_BYSTANDER_REF,
        &[sub(b"NAME", BYSTANDER_LIST.to_le_bytes().to_vec()), sub(b"DATA", pos_at(1800.0))],
    );
    let unloaded_cell = record(b"CELL", 0, UNLOADED_CELL, &[sub(b"EDID", z("UnloadedCell"))]);
    let relocated_bystander = record(
        b"ACHR", 0, RELOCATED_BYSTANDER_REF,
        &[sub(b"NAME", BYSTANDER.to_le_bytes().to_vec()), sub(b"DATA", pos_at(1700.0))],
    );
    let unloaded_children = group(UNLOADED_CELL.to_le_bytes(), 6, &group(UNLOADED_CELL.to_le_bytes(), 9, &relocated_bystander));
    let placed_water = |fid: u32, base: u32, x: f32| record(b"REFR", 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", pos_at(x))]);
    let waters = [placed_water(PWAT_REF, PWAT, 5000.0), placed_water(PLAIN_PWAT_REF, PLAIN_PWAT, 5200.0)].concat();
    let refs = [marker, plain, bystander_ref, leveled_bystander_ref, waters].concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"GMST", &settings),
        top(b"NPC_", &npcs),
        top(b"LVLN", &bystander_list),
        top(b"MGEF", &mgef),
        top(b"SPEL", &spels),
        top(b"RADS", &stage),
        top(b"WATR", &watr),
        top(b"PWAT", &pwats),
        top(b"STAT", &stat),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children, unloaded_cell, unloaded_children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Rad.esm".into()).unwrap()];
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

/// The player in the test cell at `x`, with Rad Resistance `resist` and no rads.
fn game(f: &Fixture, x: f32, resist: f64) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, frame_seconds: 1.0, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    let s = g.world.get(P).unwrap();
    s.cell = Some(FormId(CELL));
    s.pos = [x, 0.0, 0.0];
    set_actor_value_current(&mut g, P, RAD_LEVEL, 0.0).unwrap();
    set_actor_value_current(&mut g, P, RAD_RESIST, resist).unwrap();
    g
}

fn rads(g: &mut Game) -> f64 {
    actor_value(g, P, RAD_LEVEL).unwrap()
}

fn get_radiation_level(g: &mut Game, on: FormId) -> f64 {
    let ctx = Ctx { unit: "test".into(), opcode: GET_RADIATION_LEVEL, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: true };
    match g.call_function(&ctx, &[]) {
        Value::Num(x) => x,
        Value::Ref(f) => f as f64,
    }
}

#[test]
fn markers_and_waters_are_read() {
    let f = fixture();
    let list = &f.data.radiation_markers[&FormId(CELL)];
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].id, list[0].level, list[0].radius), (FormId(MARKER), 10.0, 500.0));
    assert_eq!(f.data.water_effects[&FormId(WATER)], FormId(DIRTY));
    assert_eq!(fnv_game::radiation::water_rads(&f.data, FormId(WATER)), 20.0);
}

#[test]
fn a_marker_gives_rads_within_its_radius_cut_by_rad_resistance() {
    let f = fixture();
    // At the marker: its whole 10.
    let mut g = game(&f, 1000.0, 0.0);
    g.tick();
    let e = g.radiation();
    assert_eq!((e.level, e.marker, e.rate), (10.0, Some(FormId(MARKER)), 10.0));
    assert_eq!(get_radiation_level(&mut g, P), 10.0);
    // 200 of its 500 units out: 10 × (1 − 200/500) = 6 (issue #894).
    let mut g = game(&f, 800.0, 0.0);
    g.tick();
    let e = g.radiation();
    assert!((e.level - 6.0).abs() < 1e-6 && (e.rate - 6.0).abs() < 1e-6 && e.marker == Some(FormId(MARKER)), "{e:?}");
    assert!((get_radiation_level(&mut g, P) - 6.0).abs() < 1e-6);
    assert!((rads(&mut g) - 6.0).abs() < 1e-6);
    // Rad-X's 50 % halves the rads taken and GetRadiationLevel; the level before
    // resistance stays.
    let mut g = game(&f, 800.0, 50.0);
    g.tick();
    assert!((rads(&mut g) - 3.0).abs() < 1e-6);
    assert!((g.radiation().level - 6.0).abs() < 1e-6);
    assert!((get_radiation_level(&mut g, P) - 3.0).abs() < 1e-6);
    // Out of the radius: nothing.
    let mut g = game(&f, 1600.0, 0.0);
    g.tick();
    assert_eq!((g.radiation().level, rads(&mut g)), (0.0, 0.0));
    assert_eq!(get_radiation_level(&mut g, P), 0.0);
}

#[test]
fn a_disabled_marker_gives_nothing() {
    let f = fixture();
    let mut g = game(&f, 1000.0, 0.0);
    g.world.set_enabled(FormId(MARKER), false).unwrap();
    g.tick();
    assert_eq!(g.radiation().level, 0.0);
}

#[test]
fn irradiated_water_gives_a_tenth_of_its_drink_by_the_second() {
    let f = fixture();
    let mut g = game(&f, 5000.0, 0.0);
    g.set_player_water(Some(WaterContact { water: FormId(WATER), swimming: true }));
    g.tick();
    assert!((g.radiation().from_water - 2.0).abs() < 1e-6);
    assert!((rads(&mut g) - 2.0).abs() < 1e-6);
    g.set_player_water(None);
    g.tick();
    assert_eq!(g.radiation().level, 0.0);
}

#[test]
fn enough_rads_bring_radiation_sickness() {
    let f = fixture();
    let mut g = game(&f, 1000.0, 0.0);
    for _ in 0..21 {
        g.tick();
    }
    assert!(rads(&mut g) >= 200.0);
    assert!(g.extra.get(&P).is_some_and(|x| x.spells.contains(&FormId(SICK))));
}

fn eval_num(g: &mut Game, expr: &str) -> f64 {
    let src = format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n");
    match g.run_query(&src, Default::default()) {
        Ok(fnv_script::vm::XVal::Num(n)) => n,
        other => panic!("expected Num for `{expr}`, got {other:?} (events: {:?})", g.events),
    }
}

fn run_stmt(g: &mut Game, stmt: &str) {
    let src = format!("Begin Function {{ }}\n{stmt}\nEnd\n");
    g.run_query(&src, Default::default()).unwrap_or_else(|e| panic!("stmt `{stmt}` failed: {e:?} (events: {:?})", g.events));
}

fn restore<'a>(f: &'a Fixture, snap: &fnv_game::game::GameSnapshot) -> Game<'a> {
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    fnv_extender::restore(&f.data, world, GameConfig { strict: true, frame_seconds: 1.0, ..GameConfig::default() }, snap).unwrap()
}

#[test]
fn set_radius_and_radiation_extra_data_drive_all_consumers_and_session_transfer() {
    let f = fixture();
    // Player at x = 1600 (600 units from MARKER at 1000, authored radius 500): outside.
    // Bystander at x = 1700 (700 units from MARKER): outside.
    let mut g = game(&f, 1600.0, 0.0);
    g.world.get(FormId(BYSTANDER_REF)).unwrap();
    set_actor_value_current(&mut g, FormId(BYSTANDER_REF), RAD_LEVEL, 0.0).unwrap();
    set_actor_value_current(&mut g, FormId(BYSTANDER_REF), RAD_RESIST, 0.0).unwrap();
    g.awareness.actors.insert(FormId(BYSTANDER_REF), Default::default());
    g.tweaks.character_radiation = true;

    g.tick();
    assert_eq!(eval_num(&mut g, "RadMarkerRef.GetRadius"), 500.0);
    assert_eq!(g.radiation().level, 0.0);
    assert_eq!(get_radiation_level(&mut g, P), 0.0);
    assert_eq!(eval_num(&mut g, "BystanderRef.GetRadiationLevelAlt"), 0.0);
    assert_eq!(actor_value(&mut g, FormId(BYSTANDER_REF), RAD_LEVEL).unwrap(), 0.0);

    // Expanding MARKER's XRDS radius to 1000 via SetRadius reaches player exposure,
    // GetRadiationLevel, GetRadiationLevelAlt, Character Radiation, and radiation_markers_in.
    run_stmt(&mut g, "RadMarkerRef.SetRadius 1000");
    assert_eq!(eval_num(&mut g, "RadMarkerRef.GetRadius"), 1000.0);
    assert_eq!(g.radiation_markers_in(FormId(CELL)).iter().map(|m| (m.id, m.level, m.radius)).collect::<Vec<_>>(), vec![(FormId(MARKER), 10.0, 1000.0)]);
    g.tick();
    assert!((g.radiation().level - 4.0).abs() < 1e-6, "{:?}", g.radiation());
    assert!((get_radiation_level(&mut g, P) - 4.0).abs() < 1e-6);
    assert!((eval_num(&mut g, "BystanderRef.GetRadiationLevelAlt") - 3.0).abs() < 1e-6);
    assert!((actor_value(&mut g, FormId(BYSTANDER_REF), RAD_LEVEL).unwrap() - 3.0).abs() < 1e-6);

    // Non-positive SetRadius disables the marker in all consumers while GetRadius keeps the signed value.
    run_stmt(&mut g, "RadMarkerRef.SetRadius -50");
    assert_eq!(eval_num(&mut g, "RadMarkerRef.GetRadius"), -50.0);
    assert!(g.radiation_markers_in(FormId(CELL)).is_empty());
    g.tick();
    assert_eq!(g.radiation().level, 0.0);
    assert_eq!(eval_num(&mut g, "BystanderRef.GetRadiationLevelAlt"), 0.0);

    // PlainMarkerRef at x = 2000 has neither authored XRAD nor XRDS: SetRadiationExtraData
    // alone yields 0 until SetRadius gives it a positive radius.
    run_stmt(&mut g, "PlainMarkerRef.SetRadiationExtraData 20");
    assert_eq!(eval_num(&mut g, "PlainMarkerRef.GetRadiationExtraData"), 20.0);
    assert_eq!(eval_num(&mut g, "BystanderRef.GetRadiationLevelAlt"), 0.0);
    assert!(g.radiation_markers_in(FormId(CELL)).is_empty());

    run_stmt(&mut g, "PlainMarkerRef.SetRadius 600");
    assert_eq!(eval_num(&mut g, "PlainMarkerRef.GetRadius"), 600.0);
    // Bystander at x = 1700 is 300 of 600 units from PlainMarkerRef -> 20 * (1 - 300/600) = 10.
    assert!((eval_num(&mut g, "BystanderRef.GetRadiationLevelAlt") - 10.0).abs() < 1e-6);
    // Player at x = 1600 is 400 of 600 units from PlainMarkerRef -> 20 * (1 - 400/600) = 20/3.
    g.tick();
    assert!((g.radiation().level - (20.0 / 3.0)).abs() < 1e-5, "{:?}", g.radiation());
    assert_eq!(g.radiation().marker, Some(FormId(PLAIN_REF)));
    assert!((actor_value(&mut g, FormId(BYSTANDER_REF), RAD_LEVEL).unwrap() - 13.0).abs() < 1e-6);

    // Fresh-run restore without put_session resets both SetRadius and SetRadiationExtraData to authored records.
    let snap = g.snapshot();
    let mut fresh = restore(&f, &snap);
    assert_eq!(eval_num(&mut fresh, "RadMarkerRef.GetRadius"), 500.0);
    assert_eq!(eval_num(&mut fresh, "PlainMarkerRef.GetRadius"), 0.0);
    assert_eq!(eval_num(&mut fresh, "PlainMarkerRef.GetRadiationExtraData"), 0.0);
    assert_eq!(eval_num(&mut fresh, "BystanderRef.GetRadiationLevelAlt"), 0.0);
    fresh.tick();
    assert_eq!(fresh.radiation().level, 0.0);

    // Same-run save load transfers both SetRadius and SetRadiationExtraData through Game::take_session / put_session.
    let session = g.take_session();
    let mut same_run = restore(&f, &snap);
    same_run.put_session(session);
    assert_eq!(eval_num(&mut same_run, "RadMarkerRef.GetRadius"), -50.0);
    assert_eq!(eval_num(&mut same_run, "PlainMarkerRef.GetRadius"), 600.0);
    assert_eq!(eval_num(&mut same_run, "PlainMarkerRef.GetRadiationExtraData"), 20.0);
    assert!((eval_num(&mut same_run, "BystanderRef.GetRadiationLevelAlt") - 10.0).abs() < 1e-6);
    same_run.tick();
    assert!((same_run.radiation().level - (20.0 / 3.0)).abs() < 1e-5);
    assert_eq!(same_run.radiation().marker, Some(FormId(PLAIN_REF)));

    // SetRadiationExtraData <= 0 removes the synthetic marker again.
    run_stmt(&mut same_run, "PlainMarkerRef.SetRadiationExtraData 0");
    assert!(same_run.radiation_markers_in(FormId(CELL)).is_empty());
    same_run.tick();
    assert_eq!(same_run.radiation().level, 0.0);
}

#[test]
fn character_radiation_builds_each_spaces_edited_markers_once_a_frame() {
    // #9318: with a script's edit present, the actors of one space share one marker list.
    let f = fixture();
    let mut g = game(&f, 5000.0, 0.0);
    let actors = [(BYSTANDER_REF, 1700.0f32, 3.0f64), (LEVELED_BYSTANDER_REF, 1800.0, 2.0), (RELOCATED_BYSTANDER_REF, 1200.0, 8.0)];
    for &(a, x, _) in &actors {
        let s = g.world.get(FormId(a)).unwrap();
        s.cell = Some(FormId(CELL));
        s.pos = [x, 0.0, 0.0];
        set_actor_value_current(&mut g, FormId(a), RAD_LEVEL, 0.0).unwrap();
        set_actor_value_current(&mut g, FormId(a), RAD_RESIST, 0.0).unwrap();
        g.awareness.actors.insert(FormId(a), Default::default());
    }
    g.tweaks.character_radiation = true;
    run_stmt(&mut g, "RadMarkerRef.SetRadius 1000");

    // What each actor would take from the list `radiation_markers_in` builds for it alone.
    let list = g.radiation_markers_in(FormId(CELL)).into_owned();
    for &(a, x, want) in &actors {
        let (level, _) = fnv_game::radiation::marker_level(&list, [x, 0.0, 0.0], |_| true);
        assert!((level - want).abs() < 1e-6, "{a:#x}: {level}");
    }

    let before = fnv_game::radiation::edited_marker_builds();
    g.tick();
    // One build for the player's exposure, one for the three actors' space.
    assert_eq!(fnv_game::radiation::edited_marker_builds() - before, 2);
    for &(a, _, want) in &actors {
        let rads = actor_value(&mut g, FormId(a), RAD_LEVEL).unwrap();
        assert!((rads - want).abs() < 1e-6, "{a:#x}: {rads}");
    }
}
