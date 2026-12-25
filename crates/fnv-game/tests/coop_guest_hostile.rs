//! A co-op guest's view of who would attack the player (`Game::would_attack_player_in_view`,
//! #8264): for an actor the host has sent its verdict for, the host's verdict, whatever this
//! game's own faction table says (the host's scripts made a faction neutral, or hostile,
//! and none of them runs on the guest); for one the host has said nothing of, this game's
//! own rule. Outside co-op nothing changes. A synthetic plugin, no game data.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const FIGHTER: u32 = 0x800;
const CALM: u32 = 0x801;
/// A Very Aggressive actor (this game's table has it attack the player) and an
/// Unaggressive one (it does not).
const PALADIN: FormId = FormId(0x300);
const SETTLER: FormId = FormId(0x301);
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
    let refs = [placed(PALADIN, FIGHTER, 300.0), placed(SETTLER, CALM, 600.0)].concat();
    let cells = [c, group(HERE.to_le_bytes(), 6, &group(HERE.to_le_bytes(), 9, &refs))].concat();
    [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopGuestHostile.esm".into()).unwrap()];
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
    g.player_entered(Some(FormId(HERE)));
    g
}

#[test]
fn a_guest_sees_the_hosts_verdict_for_an_actor_the_host_spoke_of() {
    let f = fixture();
    let mut g = game(&f);
    // This game's own table: the paladin attacks the player, the settler does not.
    assert!(g.would_attack(PALADIN, FormId::PLAYER_REF) && !g.would_attack(SETTLER, FormId::PLAYER_REF));
    // Outside co-op the view is the game's own rule.
    assert!(g.would_attack_player_in_view(PALADIN) && !g.would_attack_player_in_view(SETTLER));

    g.coop_game = true;
    g.coop_guest = true;
    // Nothing heard from the host yet: still this game's own rule.
    assert!(g.would_attack_player_in_view(PALADIN) && !g.would_attack_player_in_view(SETTLER));
    // The host says the paladin is not hostile (its script made the faction neutral):
    // the guest's view follows, its own stale table notwithstanding (the report).
    g.coop_verdicts.insert(PALADIN);
    g.coop_hostile.remove(&PALADIN);
    assert!(!g.would_attack_player_in_view(PALADIN));
    // The host says the settler is hostile (its quest stage turned it): hostile here too.
    g.coop_verdicts.insert(SETTLER);
    g.coop_hostile.insert(SETTLER);
    assert!(g.would_attack_player_in_view(SETTLER));
    // The host turns them back: the view follows again.
    g.coop_hostile.insert(PALADIN);
    g.coop_hostile.remove(&SETTLER);
    assert!(g.would_attack_player_in_view(PALADIN) && !g.would_attack_player_in_view(SETTLER));

    // The host's own game keeps its rule, whatever a verdict set holds.
    g.coop_guest = false;
    g.coop_hostile.clear();
    assert!(g.would_attack_player_in_view(PALADIN) && !g.would_attack_player_in_view(SETTLER));
}
