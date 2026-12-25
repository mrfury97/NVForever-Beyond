//! [design] A companion defends surviving players while its leader is down (#8009).
use crate::common;

use common::*;
use fnv_game::awareness::{Cause, State, Timers};
use fnv_game::detection::{Band, Detection};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const FIGHTER: u32 = 0x800;
const CALM: u32 = 0x801;
const HOST: FormId = FormId::PLAYER_REF;
const GUEST: FormId = FormId(0x302);
const FOE: FormId = FormId(0x300);
const MATE: FormId = FormId(0x301);
const HERE: u32 = 0x200;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

/// AIDT: Aggression, Confidence (byte 1).
fn aidt(aggression: u8) -> fnv_esm::raw::Subrecord {
    let mut d = vec![aggression, 2, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    d.extend(0i32.to_le_bytes());
    sub(b"AIDT", d)
}

fn npc(fid: u32, edid: &str, aggression: u8) -> Vec<u8> {
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), acbs(), aidt(aggression), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [npc(0x7, "Player", 0), npc(FIGHTER, "TestFighter", 2), npc(CALM, "TestSettler", 0)].concat();
    let c = record(b"CELL", 0, HERE, &[sub(b"EDID", z("TestHere"))]);
    let refs = [placed(FOE, FIGHTER, 300.0), placed(MATE, CALM, 600.0), placed(GUEST, CALM, 100.0)].concat();
    let cells = [c, group(HERE.to_le_bytes(), 6, &group(HERE.to_le_bytes(), 9, &refs))].concat();
    [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopDowned.esm".into()).unwrap()];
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
    let mut g = Game::new(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(HERE)));
    g.coop_game = true;
    g.coop_actors.insert(GUEST, "Guest".into());
    g.coop_party.stand_ins.insert(1, GUEST);
    g.extra.entry(MATE).or_default().teammate = true;
    g
}

#[test]
fn downed_host_leaves_guest_and_companion_in_the_fight() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(HOST).or_default().dead = true;
    assert!(!g.would_attack(FOE, HOST));
    assert!(g.would_attack(FOE, GUEST));
    assert!(g.would_attack(MATE, FOE));
    assert!(g.would_attack(FOE, MATE));
}

#[test]
fn downed_guest_leader_leaves_companion_defending_host() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_party.claim(MATE, 1).unwrap();
    g.extra.entry(GUEST).or_default().dead = true;
    assert_eq!(g.follow_target(MATE), GUEST);
    assert!(!g.would_attack(FOE, GUEST));
    assert!(g.would_attack(FOE, HOST));
    assert!(g.would_attack(MATE, FOE));
}

#[test]
fn a_downed_guest_leaders_companion_defends_a_third_player() {
    let f = fixture();
    let mut g = game(&f);
    let at = |g: &mut Game, x: f32| g.world.place(FormId(CALM), Some(FormId(HERE)), [x, 0.0, 0.0], [0.0; 3], 1).unwrap();
    let (survivor, foe) = (at(&mut g, 150.0), at(&mut g, 200.0));
    g.coop_actors.insert(survivor, "Survivor".into());
    g.coop_party.claim(MATE, 1).unwrap();
    // A calm actor a script set on the third player alone; the host is up.
    g.awareness.forced.insert((foe, survivor));
    g.extra.entry(GUEST).or_default().dead = true;
    assert!(!g.would_attack(foe, HOST));
    assert!(g.would_attack(foe, survivor));
    assert!(g.would_attack(MATE, foe));
    assert!(g.would_attack(foe, MATE));
}

#[test]
fn a_guest_who_is_not_here_does_not_count_as_fought() {
    let f = fixture();
    let mut g = game(&f);
    fighting(&mut g, GUEST);
    detect(&mut g, HOST);
    assert!(g.fights_the_players_side(FOE));
    // Loading: its stand-in is disabled, before awareness forgets it.
    g.world.set_enabled(GUEST, false).unwrap();
    assert!(!g.fights_the_players_side(FOE));
    assert_eq!(g.teammates_assist(), 0);
}

#[test]
fn wipe_ends_party_defense() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(HOST).or_default().dead = true;
    g.extra.entry(GUEST).or_default().dead = true;
    assert!(!g.would_attack(FOE, HOST));
    assert!(!g.would_attack(FOE, GUEST));
    assert!(!g.would_attack(MATE, FOE));
}

#[test]
fn revived_leader_is_again_the_player_the_companion_assists() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_party.claim(MATE, 1).unwrap();
    g.extra.entry(GUEST).or_default().dead = true;
    assert!(!g.would_attack(FOE, GUEST));
    g.extra.entry(GUEST).or_default().dead = false;
    assert_eq!(g.follow_target(MATE), GUEST);
    assert!(g.would_attack(FOE, GUEST));
    assert!(g.would_attack(MATE, FOE));
    fighting(&mut g, HOST);
    detect(&mut g, HOST);
    assert_eq!(g.teammates_assist(), 0);
    detect(&mut g, GUEST);
    assert_eq!(g.teammates_assist(), 1);
}

fn detected() -> Detection {
    Detection { value: 5.0, band: Band::Detected, ..Default::default() }
}

fn detect(g: &mut Game, player: FormId) {
    g.detection.pairs.insert((MATE, player), (detected(), g.time));
}

fn fighting(g: &mut Game, target: FormId) {
    let a = g.awareness.actors.entry(FOE).or_default();
    a.observe(target, &detected(), [0.0; 3], g.time, &Timers::default());
    a.state = State::Combat;
}

#[test]
fn companion_assists_a_detected_survivor_when_guest_leader_is_down() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_party.claim(MATE, 1).unwrap();
    g.extra.entry(GUEST).or_default().dead = true;
    fighting(&mut g, HOST);
    assert_eq!(g.teammates_assist(), 0);
    detect(&mut g, HOST);
    assert_eq!(g.teammates_assist(), 1);
    assert!(g.awareness.get(MATE).unwrap().alarms.iter().any(|x| x.owner == FOE && x.cause == Cause::Ally));
}

#[test]
fn settling_forgets_downed_host_but_keeps_the_guest_fight() {
    let f = fixture();
    let mut g = game(&f);
    fighting(&mut g, HOST);
    fighting(&mut g, GUEST);
    g.extra.entry(HOST).or_default().dead = true;
    g.settle_awareness();
    let targets = &g.awareness.get(FOE).unwrap().targets;
    assert!(!targets.contains_key(&HOST));
    assert!(targets.contains_key(&GUEST));
    assert!(g.fights_the_players_side(FOE));
    detect(&mut g, GUEST);
    assert_eq!(g.teammates_assist(), 1);
}
