//! Co-op: which fight breaks off the player's conversation (`Game::talk_fight`, #6143).
//! The speaker in combat, or an actor in Combat with the player in the player's own cells;
//! not an actor left in Combat in a cell that is not loaded, nor one in a cell loaded only
//! around a guest.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::{State, Target};
use fnv_game::detection::Band;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC: u32 = 0x800;
/// The NPC the player talks to and a fighter, both in the player's cell; a fighter in
/// another cell.
const SPEAKER: FormId = FormId(0x300);
const NEAR: FormId = FormId(0x301);
const FAR: FormId = FormId(0x302);
const HERE: u32 = 0x200;
const AWAY: u32 = 0x210;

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

fn placed(fid: FormId, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn cell(fid: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let c = record(b"CELL", 0, fid, &[sub(b"EDID", z(edid))]);
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [npc(0x7, "Player"), npc(NPC, "TestNpc")].concat();
    let here = cell(HERE, "TestHere", &[placed(SPEAKER, 0.0), placed(NEAR, 300.0)].concat());
    let away = cell(AWAY, "TestAway", &placed(FAR, 0.0));
    let cells = [here, away].concat();
    [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopTalkFight.esm".into()).unwrap()];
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

/// A co-op game with the player in HERE.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.coop_game = true;
    g.player_entered(Some(FormId(HERE)));
    g
}

/// `r` is in Combat with the player.
fn fights_player(g: &mut Game, r: FormId) {
    let a = g.awareness.actors.entry(r).or_default();
    a.state = State::Combat;
    a.fighting = Some(FormId::PLAYER_REF);
    a.targets.insert(FormId::PLAYER_REF, Target { band: Band::Detected, value: 100.0, at: [0.0; 3], detected: Some(0.0), hidden_since: None });
    assert_eq!(g.combat_target_of(r), Some(FormId::PLAYER_REF));
}

#[test]
fn a_fight_in_a_cell_not_loaded_does_not_break_off_a_talk() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.loaded_cells.contains(&FormId(HERE)) && !g.loaded_cells.contains(&FormId(AWAY)));
    assert_eq!(g.talk_fight(SPEAKER), None, "no fight");
    // The report: a creature hours into a fight, far off in a cell that is not loaded.
    fights_player(&mut g, FAR);
    assert_eq!(g.talk_fight(SPEAKER), None, "a far, unloaded fight cannot reach the talk");
    // Its cell loaded only around a guest (the host's coop cells) does not count either.
    g.set_coop_cells([FormId(AWAY)].into_iter().collect());
    assert!(g.loaded_cells.contains(&FormId(AWAY)));
    assert_eq!(g.talk_fight(SPEAKER), None, "a fight in a guest's area is not this player's");
    // One in the player's own cells does, and is named.
    fights_player(&mut g, NEAR);
    assert_eq!(g.talk_fight(SPEAKER), Some(NEAR));
}

#[test]
fn the_speaker_in_combat_breaks_off_its_talk() {
    let f = fixture();
    let mut g = game(&f);
    g.awareness.actors.entry(SPEAKER).or_default().state = State::Combat;
    assert_eq!(g.talk_fight(SPEAKER), Some(SPEAKER));
}
