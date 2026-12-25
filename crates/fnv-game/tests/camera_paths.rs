//! Kill cameras' choice of camera path on a synthetic plugin (no game data): the tree's
//! order, GetVATSValue answering about the landed shot, the VATS area functions and the
//! fallbacks. docs/design/vats-mode.md §19, `fnv_game::camera_paths`.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::camera_paths::{action_shots, hit_shots, ShotAction};
use fnv_game::game::{Game, GameConfig};
use fnv_game::vats::{CameraRoom, VatsOutcome, VatsShot, VATS_ACTION_ATTACK, VATS_ACTION_KILL_CAM};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const NPC: u32 = 0x400;
const NPC_REF: u32 = 0x500;
const GUN: u32 = 0x600;
// Paths: MISS (Is Success == 0) > MISS_CAM; FATAL (Is Fatal == 1) > RIGHT (right room
// ≥ 60), PLAIN; HITS (no conditions, no shots) > EMPTY (never), then FALLBACK.
const MISS: u32 = 0x700;
const MISS_CAM: u32 = 0x701;
const FATAL: u32 = 0x702;
const RIGHT: u32 = 0x703;
const PLAIN: u32 = 0x704;
const HITS: u32 = 0x705;
const EMPTY: u32 = 0x706;
const FALLBACK: u32 = 0x707;
const SHOOT: u32 = 0x800;
const HIT: u32 = 0x801;
const HIT2: u32 = 0x802;

const GET_DISTANCE: u16 = 1;
const IS_IN_INTERIOR: u16 = 300;
const GET_VATS_VALUE: u16 = 0x198;
const GET_RANDOM_PERCENT: u16 = 77;
const RIGHT_AREA_FREE: u16 = 518;
const EQ: u8 = 0x00;
const NE: u8 = 0x20;
const GE: u8 = 0x60;
const LT: u8 = 0x80;
const LE: u8 = 0xA0;

fn ctda(op: u8, value: f32, function: u16, p1: u32, p2: u32) -> Subrecord {
    let mut d = vec![op, 0, 0, 0];
    d.extend(value.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0, 0]);
    d.extend(p1.to_le_bytes());
    d.extend(p2.to_le_bytes());
    d.extend([0; 8]);
    sub(b"CTDA", d)
}

fn path(id: u32, edid: &str, parent: u32, previous: u32, shots: &[u32], conds: Vec<Subrecord>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid))];
    subs.extend(conds);
    subs.push(sub(b"ANAM", u32s(&[parent, previous])));
    subs.push(sub(b"DATA", vec![1]));
    subs.extend(shots.iter().map(|s| sub(b"SNAM", s.to_le_bytes().to_vec())));
    record(b"CPTH", 0, id, &subs)
}

fn shot(id: u32, edid: &str, action: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for v in [action, 2, 2, 7] {
        data.extend(v.to_le_bytes());
    }
    for v in [4.0f32, 3.0, 0.25, 3.0, 1.0, 0.0] {
        data.extend(v.to_le_bytes());
    }
    record(b"CAMS", 0, id, &[sub(b"EDID", z(edid)), sub(b"MODL", z("vatscameras\\test.nif")), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    // Stored out of order: the tree comes from the links, not the file.
    let paths = [
        path(FALLBACK, "Fallback", 0, HITS, &[SHOOT], vec![]),
        path(MISS, "Miss", 0, 0, &[], vec![ctda(EQ, 0.0, GET_VATS_VALUE, 7, 0)]),
        path(MISS_CAM, "MissCam", MISS, 0, &[SHOOT], vec![]),
        path(PLAIN, "Plain", FATAL, RIGHT, &[SHOOT, HIT, HIT2], vec![]),
        path(RIGHT, "Right", FATAL, 0, &[HIT], vec![ctda(GE, 60.0, RIGHT_AREA_FREE, 0, 0)]),
        path(FATAL, "Fatal", 0, MISS, &[], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 11, 0)]),
        path(HITS, "Hits", 0, FATAL, &[], vec![]),
        path(EMPTY, "Empty", HITS, 0, &[HIT], vec![ctda(LT, 0.0, GET_RANDOM_PERCENT, 0, 0)]),
    ]
    .concat();
    let shots = [shot(SHOOT, "Shoot", 0), shot(HIT, "Hit", 2), shot(HIT2, "Hit2", 2)].concat();
    let npcs = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, NPC, &[sub(b"EDID", z("Target"))])].concat();
    let weapons = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("Gun"))]);
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &achr));
    [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"WEAP", &weapons),
        top(b"CAMS", &shots),
        top(b"CPTH", &paths),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture_from(bytes: &[u8]) -> Fixture {
    let plugins = vec![Plugin::parse(bytes, "CameraPaths.esm".into()).unwrap()];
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

fn fixture() -> Fixture {
    fixture_from(&plugin_bytes())
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g
}

fn shot_of(success: bool) -> VatsShot {
    VatsShot { weapon: FormId(GUN), target: FormId(NPC_REF), distance: 400.0, condition: None, success, height: 0.0, action: VATS_ACTION_ATTACK }
}

fn room(right: f32) -> CameraRoom {
    CameraRoom { area_free: [right, 0.0, 0.0, 0.0], target_visible: [0.0; 4] }
}

#[test]
fn the_records_load_with_their_links_and_shots() {
    let f = fixture();
    assert_eq!(f.data.camera_paths.len(), 8);
    assert_eq!(f.data.camera_shots.len(), 3);
    let plain = &f.data.camera_paths[&FormId(PLAIN)];
    assert_eq!((plain.parent, plain.previous), (Some(FormId(FATAL)), Some(FormId(RIGHT))));
    assert_eq!(plain.shots, vec![FormId(SHOOT), FormId(HIT), FormId(HIT2)]);
    assert_eq!(f.data.camera_paths[&FormId(RIGHT)].conditions.len(), 1);
    assert_eq!(f.data.camera_shots[&FormId(HIT)].action, ShotAction::Hit);
    // From the hit, a kill camera plays the hit shots.
    assert_eq!(hit_shots(plain, &f.data.camera_shots), vec![FormId(HIT), FormId(HIT2)]);
}

#[test]
fn the_tree_chooses_by_the_landed_shot_and_the_room() {
    let f = fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..Default::default() };
    // A miss: the miss path's child.
    assert_eq!(g.pick_camera_path(shot_of(false), fatal, room(500.0)), Some(FormId(MISS_CAM)));
    // A kill with room on the right, then without: the first passing child.
    assert_eq!(g.pick_camera_path(shot_of(true), fatal, room(500.0)), Some(FormId(RIGHT)));
    assert_eq!(g.pick_camera_path(shot_of(true), fatal, room(10.0)), Some(FormId(PLAIN)));
    // Not a kill: Hits passes but gives nothing (no shots, its child never passes), so
    // the next root.
    assert_eq!(g.pick_camera_path(shot_of(true), VatsOutcome::default(), room(500.0)), Some(FormId(FALLBACK)));
    // The VATS state is left as it was.
    assert_eq!(g.vats.shot, None);
    assert_eq!(g.vats.outcome, None);
}

/// The masters' own tree (needs `FNVLAB_DATA_DIR`; skipped and passing without it): a
/// landed killing shot of the 10mm pistol picks a path under `DefaultHits`, a miss one
/// under `DefaultMissCams` [observed: FalloutNV.esm's CPTH tree].
#[test]
fn the_masters_tree_picks_hit_and_miss_cameras() {
    let Some(dir) = nvf_test_data::data_dir() else { return };
    let plugins = vec![Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    // 276 shots and 418 paths [observed: docs/spec-notes/default-objects.md §3].
    assert_eq!((data.camera_shots.len(), data.camera_paths.len()), (276, 418));
    let read: usize = data.camera_paths.values().map(|p| p.conditions.len()).sum();
    assert!(read > 500, "{read} conditions read");
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();
    let under = |g: &Game, mut p: FormId, root: u32| loop {
        if p == FormId(root) {
            return true;
        }
        match g.data.camera_paths.get(&p).and_then(|d| d.parent) {
            Some(q) => p = q,
            None => return false,
        }
    };
    let under_kc = |g: &Game, mut p: FormId| loop {
        if g.data.name(p).ends_with("KC") {
            return true;
        }
        match g.data.camera_paths.get(&p).and_then(|d| d.parent) {
            Some(q) => p = q,
            None => return false,
        }
    };
    // The player stands in for the target: who it is matters only to Target Is.
    let shot = |success, action| VatsShot { weapon: FormId(0x0000_434F), target: FormId::PLAYER_REF, distance: 600.0, condition: Some(26), success, height: 0.0, action };
    let open = CameraRoom { area_free: [500.0; 4], target_visible: [500.0; 4] };
    let fatal = VatsOutcome { fatal: true, ..Default::default() };
    let fatal_crit = VatsOutcome { fatal: true, critical: true, ..VatsOutcome::default() };
    for _ in 0..20 {
        let hit = g.pick_camera_path(shot(true, VATS_ACTION_ATTACK), fatal, open).expect("a path for a kill");
        assert!(under(&g, hit, 0x0004_0C22), "{hit} {}", g.data.name(hit));
        assert!(!hit_shots(&g.data.camera_paths[&hit], &g.data.camera_shots).is_empty());
        let shoot = g.pick_camera_path_for_action(shot(true, VATS_ACTION_ATTACK), fatal_crit, open, Some(ShotAction::Shoot)).expect("a Shoot path for a fatal critical VATS attack");
        assert!(!action_shots(&g.data.camera_paths[&shoot], &g.data.camera_shots, ShotAction::Shoot).is_empty(), "{shoot} {}", g.data.name(shoot));
        let miss = g.pick_camera_path(shot(false, VATS_ACTION_ATTACK), VatsOutcome::default(), open).expect("a path for a miss");
        assert!(under(&g, miss, 0x0001_864C), "{miss} {}", g.data.name(miss));
        let kc = g.pick_camera_path(shot(true, VATS_ACTION_KILL_CAM), fatal, open).expect("a path for a real-time kill camera");
        assert!(under_kc(&g, kc), "expected *KC branch for action 18, got {kc} {}", g.data.name(kc));
        assert!(!under(&g, kc, 0x0004_0C22), "action 18 must not pick VATS DefaultHits: {kc} {}", g.data.name(kc));
        assert!(!hit_shots(&g.data.camera_paths[&kc], &g.data.camera_shots).is_empty());
    }
}

#[test]
fn pick_camera_path_for_action_skips_hit_only_leaves_for_shoot() {
    let f = fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..VatsOutcome::default() };
    let open = CameraRoom { area_free: [100.0; 4], target_visible: [100.0; 4] };
    // Without an action requirement (kill camera), RIGHT ([HIT]) wins first under FATAL.
    assert_eq!(g.pick_camera_path(shot_of(true), fatal, open), Some(FormId(RIGHT)));
    // Requiring ShotAction::Shoot skips Hit-only RIGHT and selects sibling PLAIN ([SHOOT, HIT, HIT2]).
    assert_eq!(g.pick_camera_path_for_action(shot_of(true), fatal, open, Some(ShotAction::Shoot)), Some(FormId(PLAIN)));
}

#[test]
fn pick_camera_path_for_action_reads_scripts_camera_shot_changes() {
    let f = fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..VatsOutcome::default() };
    let open = CameraRoom { area_free: [100.0; 4], target_visible: [100.0; 4] };
    // A script (JohnnyGuitar SetCameraShotValue) makes RIGHT's only shot a Shoot shot for
    // the session: the Shoot requirement now passes on RIGHT, as the kill camera plays it.
    let mut changed = f.data.camera_shots[&FormId(HIT)].clone();
    changed.action = ShotAction::Shoot;
    g.other.jg5.camera_shots.insert(FormId(HIT), changed);
    assert_eq!(g.pick_camera_path_for_action(shot_of(true), fatal, open, Some(ShotAction::Shoot)), Some(FormId(RIGHT)));
}

const WRLD: u32 = 0x100;
const EXT_CELL: u32 = 0x101;
const NPC_DYNAMIC: u32 = 0x401;
const WORLD_ROOT: u32 = 0x710;
const DYNAMIC_CLOSE: u32 = 0x711;
const LONG_SHOTS: u32 = 0x712;
const SKY_CAM: u32 = 0x713;
const CLOSE_DEFAULT: u32 = 0x714;

fn world_cond_plugin_bytes() -> Vec<u8> {
    // Tree under WORLD_ROOT (Is Fatal == 1):
    //   1. DYNAMIC_CLOSE: TargetIs(NPC_DYNAMIC) == 1 && GetDistance(null) <= 500
    //   2. LONG_SHOTS:    GetDistance(null) >= 2048
    //   3. SKY_CAM:       IsInInterior != 1
    //   4. CLOSE_DEFAULT: unconditional fallback
    let paths = [
        path(CLOSE_DEFAULT, "CloseDefault", WORLD_ROOT, SKY_CAM, &[HIT], vec![]),
        path(LONG_SHOTS, "LongShots", WORLD_ROOT, DYNAMIC_CLOSE, &[HIT], vec![ctda(GE, 2048.0, GET_DISTANCE, 0, 0)]),
        path(WORLD_ROOT, "FatalRoot", 0, 0, &[], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 11, 0)]),
        path(SKY_CAM, "SkyCamKill01", WORLD_ROOT, LONG_SHOTS, &[HIT], vec![ctda(NE, 1.0, IS_IN_INTERIOR, 0, 0)]),
        path(
            DYNAMIC_CLOSE,
            "DynamicClose",
            WORLD_ROOT,
            0,
            &[HIT],
            vec![ctda(EQ, 1.0, GET_VATS_VALUE, 2, NPC_DYNAMIC), ctda(LE, 500.0, GET_DISTANCE, 0, 0)],
        ),
    ]
    .concat();
    let shots = shot(HIT, "Hit", 2);
    let npcs = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, NPC, &[sub(b"EDID", z("Target"))]),
        record(b"NPC_", 0, NPC_DYNAMIC, &[sub(b"EDID", z("DynamicTarget"))]),
    ]
    .concat();
    let weapons = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("Gun"))]);
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("InteriorCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &achr));
    let wrld = record(b"WRLD", 0, WRLD, &[sub(b"EDID", z("TestWorld"))]);
    let ext = record(b"CELL", 0, EXT_CELL, &[sub(b"EDID", z("ExteriorCell")), sub(b"XCLC", [0i32.to_le_bytes(), 0i32.to_le_bytes()].concat())]);
    let world_children = group(WRLD.to_le_bytes(), 1, &group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &ext)));
    [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"WEAP", &weapons),
        top(b"CAMS", &shots),
        top(b"CPTH", &paths),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
        top(b"WRLD", &[wrld, world_children].concat()),
    ]
    .concat()
}

fn world_fixture() -> Fixture {
    fixture_from(&world_cond_plugin_bytes())
}

fn place_actor(g: &mut Game<'_>, r: FormId, cell: FormId, pos: [f32; 3]) {
    let s = g.world.get(r).unwrap();
    s.cell = Some(cell);
    s.pos = pos;
}

fn shot_for(target: FormId, distance: f64) -> VatsShot {
    VatsShot { weapon: FormId(GUN), target, distance, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK }
}

#[test]
fn get_distance_evaluates_against_live_world_positions() {
    let f = world_fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..Default::default() };

    place_actor(&mut g, FormId::PLAYER_REF, FormId(CELL), [0.0, 0.0, 0.0]);
    place_actor(&mut g, FormId(NPC_REF), FormId(CELL), [300.0, 0.0, 0.0]);
    // At 300 units, LongShots (>= 2048) does not match even when shot.distance is large;
    // proves GetDistance reads live world positions rather than shot.distance.
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 9999.0), fatal, CameraRoom::default()), Some(FormId(CLOSE_DEFAULT)));

    // At 2500 units, LongShots (>= 2048) matches even when shot.distance is 0.
    place_actor(&mut g, FormId(NPC_REF), FormId(CELL), [2500.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 0.0), fatal, CameraRoom::default()), Some(FormId(LONG_SHOTS)));

    // Same distance split outdoors: close picks SkyCamKill01, far picks LongShots.
    place_actor(&mut g, FormId::PLAYER_REF, FormId(EXT_CELL), [0.0, 0.0, 0.0]);
    place_actor(&mut g, FormId(NPC_REF), FormId(EXT_CELL), [300.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 9999.0), fatal, CameraRoom::default()), Some(FormId(SKY_CAM)));
    place_actor(&mut g, FormId(NPC_REF), FormId(EXT_CELL), [2500.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 0.0), fatal, CameraRoom::default()), Some(FormId(LONG_SHOTS)));
}

#[test]
fn dynamic_spawned_target_evaluates_distance_and_target_is() {
    let f = world_fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..Default::default() };

    place_actor(&mut g, FormId::PLAYER_REF, FormId(CELL), [0.0, 0.0, 0.0]);
    let spawned = g.world.place(FormId(NPC_DYNAMIC), Some(FormId(CELL)), [300.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    assert!(spawned.is_dynamic(), "expected dynamic 0xFF... ref, got {spawned}");

    // Within 500 units: both GetVATSValue(2, NPC_DYNAMIC) and GetDistance(<= 500) match.
    assert_eq!(g.pick_camera_path(shot_for(spawned, 300.0), fatal, CameraRoom::default()), Some(FormId(DYNAMIC_CLOSE)));

    // At 1000 units: GetDistance fails <= 500 and < 2048, falling through to CloseDefault.
    place_actor(&mut g, spawned, FormId(CELL), [1000.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(spawned, 1000.0), fatal, CameraRoom::default()), Some(FormId(CLOSE_DEFAULT)));

    // At 2500 units: LongShots (>= 2048) matches the dynamic ref.
    place_actor(&mut g, spawned, FormId(CELL), [2500.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(spawned, 2500.0), fatal, CameraRoom::default()), Some(FormId(LONG_SHOTS)));

    // A dynamically spawned actor of another base does not match TargetIs(NPC_DYNAMIC).
    let other = g.world.place(FormId(NPC), Some(FormId(CELL)), [300.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    assert!(other.is_dynamic(), "expected dynamic 0xFF... ref, got {other}");
    assert_eq!(g.pick_camera_path(shot_for(other, 300.0), fatal, CameraRoom::default()), Some(FormId(CLOSE_DEFAULT)));
}

#[test]
fn is_in_interior_gates_exterior_only_camera_paths() {
    let f = world_fixture();
    assert!(f.refs.world_of(FormId(CELL)).is_none());
    assert_eq!(f.refs.world_of(FormId(EXT_CELL)), Some(FormId(WRLD)));
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..Default::default() };

    // Interior cell blocks IsInInterior != 1 (SkyCamKill01).
    place_actor(&mut g, FormId::PLAYER_REF, FormId(CELL), [0.0, 0.0, 0.0]);
    place_actor(&mut g, FormId(NPC_REF), FormId(CELL), [300.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 300.0), fatal, CameraRoom::default()), Some(FormId(CLOSE_DEFAULT)));

    // Exterior cell allows IsInInterior != 1 (SkyCamKill01).
    place_actor(&mut g, FormId::PLAYER_REF, FormId(EXT_CELL), [0.0, 0.0, 0.0]);
    place_actor(&mut g, FormId(NPC_REF), FormId(EXT_CELL), [300.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 300.0), fatal, CameraRoom::default()), Some(FormId(SKY_CAM)));
}

#[test]
fn repeated_pick_camera_path_reuses_cached_tree() {
    let f = world_fixture();
    let mut g = game(&f);
    let fatal = VatsOutcome { fatal: true, ..Default::default() };

    place_actor(&mut g, FormId::PLAYER_REF, FormId(CELL), [0.0, 0.0, 0.0]);
    place_actor(&mut g, FormId(NPC_REF), FormId(CELL), [300.0, 0.0, 0.0]);
    assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), 300.0), fatal, CameraRoom::default()), Some(FormId(CLOSE_DEFAULT)));
    let cached: *const fnv_game::camera_paths::CameraPathTree = f.data.camera_path_tree();

    for (cell, dist, expected) in [
        (CELL, 2500.0, LONG_SHOTS),
        (EXT_CELL, 300.0, SKY_CAM),
        (CELL, 300.0, CLOSE_DEFAULT),
        (EXT_CELL, 2500.0, LONG_SHOTS),
    ] {
        place_actor(&mut g, FormId::PLAYER_REF, FormId(cell), [0.0, 0.0, 0.0]);
        place_actor(&mut g, FormId(NPC_REF), FormId(cell), [dist as f32, 0.0, 0.0]);
        assert_eq!(g.pick_camera_path(shot_for(FormId(NPC_REF), dist), fatal, CameraRoom::default()), Some(FormId(expected)));
        assert!(std::ptr::eq(cached, f.data.camera_path_tree()));
    }
    assert_eq!(g.vats.shot, None);
    assert_eq!(g.vats.outcome, None);
}

#[test]
fn get_vats_value_crit_effect_and_stranger_queries_route_camera_paths() {
    const LASER: u32 = 0x610;
    const PLASMA: u32 = 0x611;
    const PLAIN_GUN: u32 = 0x612;
    const LASER_CRIT: u32 = 0x620;
    const PLASMA_CRIT: u32 = 0x621;
    const CRIT_LIST: u32 = 0x630;
    const STRANGER_PATH: u32 = 0x720;
    const CRIT_IS_PATH: u32 = 0x721;
    const CRIT_LIST_PATH: u32 = 0x722;
    const DEFAULT_PATH: u32 = 0x723;

    let crdt = |effect: u32| {
        let mut d = Vec::with_capacity(16);
        d.extend(20u16.to_le_bytes()); // critical_damage
        d.extend([0u8; 2]); // unused
        d.extend(1.0f32.to_le_bytes()); // crit_percent_mult
        d.push(0); // flags
        d.extend([0u8; 3]); // unused2
        d.extend(effect.to_le_bytes()); // effect
        sub(b"CRDT", d)
    };

    // Priority order via sibling links:
    //   1. STRANGER_PATH:  GetVATSValue(16) == 1
    //   2. CRIT_IS_PATH:   GetVATSValue(9, LASER_CRIT) == 1
    //   3. CRIT_LIST_PATH: GetVATSValue(10, CRIT_LIST) == 1
    //   4. DEFAULT_PATH:   fallback
    let paths = [
        path(STRANGER_PATH, "StrangerCam", 0, 0, &[HIT], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 16, 0)]),
        path(CRIT_IS_PATH, "CritIsCam", 0, STRANGER_PATH, &[HIT], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 9, LASER_CRIT)]),
        path(CRIT_LIST_PATH, "CritListCam", 0, CRIT_IS_PATH, &[HIT], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 10, CRIT_LIST)]),
        path(DEFAULT_PATH, "DefaultCam", 0, CRIT_LIST_PATH, &[HIT], vec![]),
    ]
    .concat();
    let shots = shot(HIT, "Hit", 2);
    let npcs = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, NPC, &[sub(b"EDID", z("Target"))])].concat();
    let spells = [
        record(b"SPEL", 0, LASER_CRIT, &[sub(b"EDID", z("LaserCritEffect"))]),
        record(b"SPEL", 0, PLASMA_CRIT, &[sub(b"EDID", z("PlasmaCritEffect"))]),
    ]
    .concat();
    let flst = record(b"FLST", 0, CRIT_LIST, &[sub(b"EDID", z("CritEffects")), sub(b"LNAM", PLASMA_CRIT.to_le_bytes().to_vec())]);
    let weapons = [
        record(b"WEAP", 0, LASER, &[sub(b"EDID", z("Laser")), crdt(LASER_CRIT)]),
        record(b"WEAP", 0, PLASMA, &[sub(b"EDID", z("Plasma")), crdt(PLASMA_CRIT)]),
        record(b"WEAP", 0, PLAIN_GUN, &[sub(b"EDID", z("PlainGun")), crdt(0)]),
    ]
    .concat();
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &achr));
    let bytes = [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"SPEL", &spells),
        top(b"FLST", &flst),
        top(b"WEAP", &weapons),
        top(b"CAMS", &shots),
        top(b"CPTH", &paths),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();

    let f = fixture_from(&bytes);
    assert_eq!(f.data.weapon_crit_effects.get(&FormId(LASER)), Some(&FormId(LASER_CRIT)));
    assert_eq!(f.data.weapon_crit_effects.get(&FormId(PLASMA)), Some(&FormId(PLASMA_CRIT)));
    assert_eq!(f.data.weapon_crit_effects.get(&FormId(PLAIN_GUN)), None, "zero CRDT.effect must not be inserted");

    let mut g = game(&f);
    let shot_with = |weapon: u32| VatsShot { weapon: FormId(weapon), target: FormId(NPC_REF), distance: 300.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };
    let crit = VatsOutcome { critical: true, ..Default::default() };
    let non_crit = VatsOutcome::default();
    let stranger = VatsOutcome { stranger: true, ..Default::default() };

    // Query 9 (Crit Effect Is): matches only on critical hits with matching weapon CRDT.effect.
    assert_eq!(g.pick_camera_path(shot_with(LASER), crit, CameraRoom::default()), Some(FormId(CRIT_IS_PATH)));
    assert_eq!(g.pick_camera_path(shot_with(LASER), non_crit, CameraRoom::default()), Some(FormId(DEFAULT_PATH)));
    assert_eq!(g.pick_camera_path(shot_with(PLAIN_GUN), crit, CameraRoom::default()), Some(FormId(DEFAULT_PATH)));

    // Query 10 (Crit Effect In List): matches only on critical hits whose weapon CRDT.effect is in the FLST.
    assert_eq!(g.pick_camera_path(shot_with(PLASMA), crit, CameraRoom::default()), Some(FormId(CRIT_LIST_PATH)));
    assert_eq!(g.pick_camera_path(shot_with(PLASMA), non_crit, CameraRoom::default()), Some(FormId(DEFAULT_PATH)));

    // Query 16 (Is Stranger): matches when outcome.stranger is true, regardless of weapon crit effect.
    assert_eq!(g.pick_camera_path(shot_with(PLAIN_GUN), stranger, CameraRoom::default()), Some(FormId(STRANGER_PATH)));
    assert_eq!(g.pick_camera_path(shot_with(PLAIN_GUN), non_crit, CameraRoom::default()), Some(FormId(DEFAULT_PATH)));
}

#[test]
fn get_vats_value_action_18_routes_realtime_kc_paths() {
    const DEATH_PATH: u32 = 0x730;
    const VATS_CRIT_PATH: u32 = 0x731;
    const KC_ROOT: u32 = 0x732;
    const KC_CAM: u32 = 0x733;
    const VATS_ROOT: u32 = 0x734;
    const VATS_CAM: u32 = 0x735;
    const FALLBACK_CAM: u32 = 0x736;

    // Sibling order tests both directions of exclusion:
    //   1. DEATH_PATH:     GetVATSValue(6, 15) == 1 (neither 0 nor 18 may match)
    //   2. VATS_CRIT_PATH: GetVATSValue(6, 0) == 1 && Is Critical == 1 (precedes KC_ROOT,
    //                      so action 18 + critical proves 18 does NOT match GetVATSValue(6, 0))
    //   3. KC_ROOT:        GetVATSValue(6, 18) == 1 -> KC_CAM (precedes VATS_ROOT, so action 0
    //                      non-crit proves 0 does NOT match GetVATSValue(6, 18))
    //   4. VATS_ROOT:      GetVATSValue(6, 0) == 1 -> VATS_CAM
    //   5. FALLBACK_CAM:   unconditional fallback
    let paths = [
        path(DEATH_PATH, "PlayerDeath", 0, 0, &[HIT], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 6, 15)]),
        path(
            VATS_CRIT_PATH,
            "VatsCritCam",
            0,
            DEATH_PATH,
            &[HIT],
            vec![ctda(EQ, 1.0, GET_VATS_VALUE, 6, 0), ctda(EQ, 1.0, GET_VATS_VALUE, 8, 0)],
        ),
        path(KC_ROOT, "DefaultHitsKC", 0, VATS_CRIT_PATH, &[], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 6, 18)]),
        path(KC_CAM, "DefaultHitsKC01", KC_ROOT, 0, &[HIT], vec![]),
        path(VATS_ROOT, "DefaultHits", 0, KC_ROOT, &[], vec![ctda(EQ, 1.0, GET_VATS_VALUE, 6, 0)]),
        path(VATS_CAM, "DefaultHits01", VATS_ROOT, 0, &[HIT], vec![]),
        path(FALLBACK_CAM, "FallbackCam", 0, VATS_ROOT, &[HIT], vec![]),
    ]
    .concat();
    let shots = shot(HIT, "Hit", 2);
    let npcs = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, NPC, &[sub(b"EDID", z("Target"))])].concat();
    let weapons = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("Gun"))]);
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &achr));
    let bytes = [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"WEAP", &weapons),
        top(b"CAMS", &shots),
        top(b"CPTH", &paths),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();

    let f = fixture_from(&bytes);
    let mut g = game(&f);
    let shot_with_action = |action: u32| VatsShot {
        weapon: FormId(GUN),
        target: FormId(NPC_REF),
        distance: 300.0,
        condition: None,
        success: true,
        height: 0.0,
        action,
    };
    let fatal = VatsOutcome { fatal: true, ..Default::default() };
    let fatal_crit = VatsOutcome { fatal: true, critical: true, ..Default::default() };

    // Action 18 (real-time kill camera): skips VATS_CRIT_PATH (action 0) even on critical hit,
    // and routes into DefaultHitsKC (action 18).
    assert_eq!(g.pick_camera_path(shot_with_action(VATS_ACTION_KILL_CAM), fatal_crit, CameraRoom::default()), Some(FormId(KC_CAM)));
    assert_eq!(g.pick_camera_path(shot_with_action(VATS_ACTION_KILL_CAM), fatal, CameraRoom::default()), Some(FormId(KC_CAM)));

    // Action 0 (VATS attack): skips DefaultHitsKC (action 18) and routes into VATS branches.
    assert_eq!(g.pick_camera_path(shot_with_action(VATS_ACTION_ATTACK), fatal, CameraRoom::default()), Some(FormId(VATS_CAM)));
    assert_eq!(g.pick_camera_path(shot_with_action(VATS_ACTION_ATTACK), fatal_crit, CameraRoom::default()), Some(FormId(VATS_CRIT_PATH)));

    // Unknown action matches neither 0, 15, nor 18.
    assert_eq!(g.pick_camera_path(shot_with_action(99), fatal_crit, CameraRoom::default()), Some(FormId(FALLBACK_CAM)));
}
