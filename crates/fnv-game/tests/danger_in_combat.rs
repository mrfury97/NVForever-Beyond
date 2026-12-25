//! The sneak word's `[DANGER]` while a foe fights the player (#9137): `Game::fights_player`
//! (the HUD's `sneak_why`) agrees with `Game::fighting_target_of` (the player reports'
//! snapshot) and with GetPCDetectionState for an actor whose target comes from ITR's
//! ForceCombatTarget, and for one outdoors whose game-side cell lags behind where it
//! stands (the report's Lobotomite, 385 units from the player in a cell not loaded).

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::{State, Target};
use fnv_game::detection::{Band, Detection, SneakState};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC: u32 = 0x800;
const WRLD: u32 = 0x900;
const PCELL: u32 = 0x901;
/// Exterior cells at grid (0, 0) and (1, 0) (around the player), and (10, 0), out of the
/// loaded 5×5.
const HOME: u32 = 0x902;
const NEXT: u32 = 0x903;
const FAR_CELL: u32 = 0x904;
/// The report's Lobotomite: placed in the far cell.
const LOBO: FormId = FormId(0x301);
/// Two fighters beside the player.
const FORCED: FormId = FormId(0x302);
const OTHER: FormId = FormId(0x303);
const CELL: f32 = 4096.0;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn npc(fid: u32, edid: &str) -> Vec<u8> {
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), acbs(), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn data(x: f32) -> fnv_esm::raw::Subrecord {
    sub(b"DATA", [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect())
}

fn placed(fid: FormId, x: f32) -> Vec<u8> {
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), data(x)])
}

/// An exterior cell at grid (`gx`, 0) with its temporary references.
fn exterior(fid: u32, gx: i32, refs: &[u8]) -> Vec<u8> {
    let c = record(b"CELL", 0, fid, &[sub(b"DATA", vec![0]), sub(b"XCLC", [gx.to_le_bytes(), 0i32.to_le_bytes()].concat())]);
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [npc(0x7, "Player"), npc(NPC, "TestNpc")].concat();
    let wrld = record(b"WRLD", 0, WRLD, &[sub(b"EDID", z("TestWorld"))]);
    let pcell = record(b"CELL", 0, PCELL, &[sub(b"DATA", vec![0])]);
    let player = record(b"ACHR", 0x400, FormId::PLAYER_REF.0, &[sub(b"NAME", 0x7u32.to_le_bytes().to_vec()), data(100.0)]);
    let pcell_children = group(PCELL.to_le_bytes(), 6, &group(PCELL.to_le_bytes(), 8, &player));
    let cells = [
        exterior(HOME, 0, &[placed(FORCED, 300.0), placed(OTHER, 600.0)].concat()),
        exterior(NEXT, 1, &[]),
        exterior(FAR_CELL, 10, &placed(LOBO, 10.0 * CELL + 100.0)),
    ]
    .concat();
    let blocks = group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &cells));
    let world_children = group(WRLD.to_le_bytes(), 1, &[pcell, pcell_children, blocks].concat());
    [tes4(), top(b"NPC_", &npcs), top(b"WRLD", &[wrld, world_children].concat())].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "DangerInCombat.esm".into()).unwrap()];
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

/// A game with the player outdoors in HOME (its persistent reference put in the grid cell
/// its position falls in) and the 5×5 around it loaded.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    assert_eq!(g.cell_of(FormId::PLAYER_REF), Some(FormId(HOME)));
    g.player_entered(Some(FormId(HOME)));
    assert!(g.loaded_cells.contains(&FormId(HOME)) && g.loaded_cells.contains(&FormId(NEXT)));
    assert!(!g.loaded_cells.contains(&FormId(FAR_CELL)));
    g
}

/// `r` in Combat with `target` detected, as a measured fight leaves it.
fn fights(g: &mut Game, r: FormId, target: FormId) {
    let a = g.awareness.actors.entry(r).or_default();
    a.state = State::Combat;
    a.fighting = Some(target);
    a.targets.insert(target, Target { band: Band::Detected, value: 100.0, at: [0.0; 3], detected: Some(0.0), hidden_since: None });
}

/// `r` has the player detected, for GetPCDetectionState.
fn detects_player(g: &mut Game, r: FormId) {
    let t = g.time;
    g.detection.record(r, FormId::PLAYER_REF, Detection { value: 50.0, band: Band::Detected, ..Detection::default() }, t);
}

/// GetPCDetectionState, as a script reads it.
fn pc_detection_state(g: &mut Game) -> f64 {
    match g.run_query("Begin Function { }\nSetFunctionValue (GetPCDetectionState)\nEnd\n", Default::default()).unwrap() {
        fnv_script::vm::XVal::Num(x) => x,
        other => panic!("GetPCDetectionState: {other:?}"),
    }
}

/// The report's case: the Lobotomite fights the player 385 units off, its position where
/// it stands and its cell the far one it was placed in. It is the player's danger, as the
/// snapshot and GetPCDetectionState already read it.
#[test]
fn a_foe_whose_cell_lags_behind_it_is_danger() {
    let f = fixture();
    let mut g = game(&f);
    fights(&mut g, LOBO, FormId::PLAYER_REF);
    detects_player(&mut g, LOBO);
    // Where it was placed, ten cells off: no danger (#8268 kept).
    assert!(!g.fights_player(LOBO) && !g.hunts_player(LOBO));
    // It charged the player: its position beside the player, its cell left behind.
    g.world.get(LOBO).unwrap().pos = [485.0, 0.0, 0.0];
    assert_eq!(g.cell_of(LOBO), Some(FormId(FAR_CELL)), "the stale cell, as the report's HUD log named it");
    assert_eq!(g.fighting_target_of(LOBO), Some(FormId::PLAYER_REF), "the snapshot's combat_target");
    assert!(g.fights_player(LOBO), "the sneak word's [DANGER]");
    assert!(g.hunts_player(LOBO), "the level-up gate counts it too");
    assert_eq!(pc_detection_state(&mut g), 3.0, "GetPCDetectionState's danger");
    // Left in the worldspace's persistent cell: where it stands still decides.
    g.world.get(LOBO).unwrap().cell = Some(FormId(PCELL));
    assert!(g.fights_player(LOBO));
    g.world.get(LOBO).unwrap().pos = [10.0 * CELL + 100.0, 0.0, 0.0];
    assert!(!g.fights_player(LOBO), "far off again");
}

/// ITR's ForceCombatTarget names the target the snapshot reads; `fights_player` reads the
/// same: forced onto the player is danger whatever the actor's own choice, and forced onto
/// another actor is not, though its own choice is the player.
#[test]
fn a_forced_target_decides_the_danger_as_the_snapshot_reads_it() {
    let f = fixture();
    let mut g = game(&f);
    // Its own choice is OTHER; ForceCombatTarget puts the player first.
    fights(&mut g, FORCED, OTHER);
    detects_player(&mut g, FORCED);
    assert!(!g.fights_player(FORCED));
    g.other.itr2.forced_targets.insert(FORCED, FormId::PLAYER_REF);
    assert_eq!(g.fighting_target_of(FORCED), Some(FormId::PLAYER_REF));
    assert!(g.fights_player(FORCED), "forced onto the player: [DANGER]");
    assert_eq!(pc_detection_state(&mut g), 3.0);
    // Its own choice the player, forced onto another: it fights that one.
    g.other.itr2.forced_targets.clear();
    g.awareness.actors.remove(&FORCED);
    g.detection = Default::default();
    fights(&mut g, OTHER, FormId::PLAYER_REF);
    detects_player(&mut g, OTHER);
    assert!(g.fights_player(OTHER));
    g.other.itr2.forced_targets.insert(OTHER, FORCED);
    assert_eq!(g.fighting_target_of(OTHER), Some(FORCED));
    assert!(!g.fights_player(OTHER), "forced onto another actor: not the player's fight");
    assert_eq!(pc_detection_state(&mut g), 2.0, "GetPCDetectionState agrees: detected, no danger");
}

/// #9519: a neutral that half-hears the player (band Noticed) and searches for nobody is
/// neither the sneak word's caution nor GetPCDetectionState's: both read hidden.
#[test]
fn a_neutral_that_only_notices_the_player_is_no_caution() {
    let f = fixture();
    let mut g = game(&f);
    let t = g.time;
    g.detection.record(OTHER, FormId::PLAYER_REF, Detection { value: -18.8, band: Band::Noticed, ..Detection::default() }, t);
    assert_eq!(g.awareness.state(OTHER), State::Normal);
    assert_eq!(g.player_sneak_state(), (SneakState::Hidden, None));
    assert_eq!(pc_detection_state(&mut g), 0.0);
}

/// GetPCDetectionState reads the sneak word's state in each of the four, the worst first,
/// and caution is a search, whatever the band now (observed in the original: it stays 1
/// with the player hidden again until the Alert ends, npc-behaviour-compare.md §17.2).
#[test]
fn get_pc_detection_state_reads_the_sneak_words_state() {
    let f = fixture();
    let mut g = game(&f);
    let both = |g: &mut Game, state: SneakState, who: Option<FormId>, code: f64| {
        assert_eq!(g.player_sneak_state(), (state, who));
        assert_eq!(pc_detection_state(g), code, "{state:?}");
    };
    both(&mut g, SneakState::Hidden, None, 0.0);
    detects_player(&mut g, OTHER);
    both(&mut g, SneakState::Detected, Some(OTHER), 2.0);
    let t = g.time;
    let a = g.awareness.actors.entry(FORCED).or_default();
    a.state = State::Alert;
    a.targets.insert(FormId::PLAYER_REF, Target { band: Band::Hidden, value: -100.0, at: [0.0; 3], detected: None, hidden_since: Some(t) });
    both(&mut g, SneakState::Caution, Some(FORCED), 1.0);
    fights(&mut g, OTHER, FormId::PLAYER_REF);
    both(&mut g, SneakState::Danger, Some(OTHER), 3.0);
}

/// A fighter that has turned its back still knows of the player (#9215), but the sneak word
/// goes by detection: no danger until it detects the player again.
#[test]
fn a_foe_that_only_still_knows_of_the_player_is_no_danger() {
    let f = fixture();
    let mut g = game(&f);
    fights(&mut g, OTHER, FormId::PLAYER_REF);
    detects_player(&mut g, OTHER);
    assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(OTHER)));
    let turned = Detection { value: -7.7, band: Band::Noticed, ..Detection::default() };
    let t = g.time;
    g.detection.record(OTHER, FormId::PLAYER_REF, turned, t);
    let a = g.awareness.actors.get_mut(&OTHER).unwrap();
    a.held.insert(FormId::PLAYER_REF);
    a.targets.get_mut(&FormId::PLAYER_REF).unwrap().band = Band::Noticed;
    assert_eq!(a.combat_target().map(|(id, _)| id), Some(FormId::PLAYER_REF), "it still knows of the player");
    assert_eq!(g.fighting_target_of(OTHER), None);
    assert_eq!(g.player_sneak_state(), (SneakState::Hidden, None));
}
