//! Where a co-op guest is, for a companion's offers (`Game::coop_reach`): the pose the host
//! heard of the guest counts before its stand-in actor, whose place is stale while the guest
//! is away from the host's world. A synthetic plugin built in memory; no game data.

use crate::common::{group, record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_companions::Reach;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const BOONE: u32 = 0x920;
const BOONE_REF: u32 = 0x320;
/// His room, and the cell his guest's stand-in was left in.
const ROOM: u32 = 0x200;
const OUTSIDE: u32 = 0x201;
const GUEST: u64 = 2;

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn plugin_bytes() -> Vec<u8> {
    let npc = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, BOONE, &[sub(b"EDID", z("Boone"))])].concat();
    let placed = record(b"ACHR", 0, BOONE_REF, &[sub(b"EDID", z("BooneREF")), sub(b"NAME", u32b(BOONE)), sub(b"DATA", vec![0; 24])]);
    let room = record(b"CELL", 0, ROOM, &[sub(b"EDID", z("BoonesRoom"))]);
    let outside = record(b"CELL", 0, OUTSIDE, &[sub(b"EDID", z("Elsewhere"))]);
    let children = group(ROOM.to_le_bytes(), 6, &group(ROOM.to_le_bytes(), 9, &placed));
    [tes4(), top(b"NPC_", &npc), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[room, children, outside].concat())))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Reach.esm".into()).unwrap()];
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

/// A host with Boone in his room and the guest's stand-in left in the other cell.
fn host(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.world.get(FormId(BOONE_REF)).unwrap().cell = Some(FormId(ROOM));
    let stand = g.world.place(FormId::PLAYER_BASE, Some(FormId(OUTSIDE)), [50_000.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_party.stand_ins.insert(GUEST, stand);
    g
}

fn boone_at(g: &Game) -> [f32; 3] {
    g.world.peek(FormId(BOONE_REF)).unwrap().pos
}

fn heard(g: &mut Game, space: u32, feet: [f32; 3]) {
    g.coop_party.set_spots(BTreeMap::from([(GUEST, (FormId(space), feet))]));
}

#[test]
fn a_guest_heard_in_the_companions_room_is_in_reach_though_its_stand_in_is_elsewhere() {
    let f = fixture();
    let mut g = host(&f);
    let at = boone_at(&g);
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Far, "by the stand-in alone: another cell");
    heard(&mut g, ROOM, [at[0] + 100.0, at[1], at[2]]);
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Near);
    assert!(g.coop_in_reach(GUEST, FormId(BOONE_REF)), "the offers are sent");
    assert_eq!(g.coop_place_source(GUEST), "pose");
}

#[test]
fn a_guest_far_away_or_in_another_space_gets_no_offers() {
    let f = fixture();
    let mut g = host(&f);
    let at = boone_at(&g);
    heard(&mut g, ROOM, [at[0] + 9000.0, at[1], at[2]]);
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Far, "the same room, too far");
    heard(&mut g, OUTSIDE, at);
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Far, "the same spot in another space");
    assert!(!g.coop_in_reach(GUEST, FormId(BOONE_REF)));
}

#[test]
fn the_stand_in_counts_when_no_pose_is_heard() {
    let f = fixture();
    let mut g = host(&f);
    let at = boone_at(&g);
    let stand = g.coop_party.stand_ins[&GUEST];
    g.world.get(stand).unwrap().cell = Some(FormId(ROOM));
    g.world.get(stand).unwrap().pos = [at[0] + 50.0, at[1], at[2]];
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Near);
    assert_eq!(g.coop_place_source(GUEST), "stand-in");
}

#[test]
fn a_guest_with_no_place_known_is_told_so_and_not_that_it_is_far() {
    let f = fixture();
    let mut g = host(&f);
    g.coop_party.stand_ins.clear();
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::NoPlace);
    assert_eq!(g.coop_place_source(GUEST), "none");
    assert!(!g.coop_in_reach(GUEST, FormId(BOONE_REF)));
    // A stand-in that is in no cell has no place either.
    let ghost = g.world.place(FormId::PLAYER_BASE, None, [0.0; 3], [0.0; 3], 1).unwrap();
    g.coop_party.stand_ins.insert(GUEST, ghost);
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::NoPlace);
}

#[test]
fn a_companion_nothing_has_moved_is_where_the_plugin_placed_it() {
    // A seated NPC on its furniture, or one at its package's spot, has no state of its own:
    // its reach is judged by its placement (the pair run's "is at None: out of reach").
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    assert!(g.world.peek(FormId(BOONE_REF)).is_none(), "nothing has changed Boone's reference");
    g.coop_party.set_spots(BTreeMap::from([(GUEST, (FormId(ROOM), [100.0, 0.0, 0.0]))]));
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Near, "his placement is in the room");
    g.coop_party.set_spots(BTreeMap::from([(GUEST, (FormId(ROOM), [9000.0, 0.0, 0.0]))]));
    assert_eq!(g.coop_reach(GUEST, FormId(BOONE_REF)), Reach::Far);
}
