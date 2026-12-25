//! Unaggressive creatures in a co-op game (issue #6205): a flock of perched birds (Aggression
//! Unaggressive, Helps Nobody, a faction of their own that is Friend to the wild creatures)
//! beside a guest's actor. A synthetic plugin, no game data.
//!
//! - they start no fight with a guest, nor with the host, on their own, with any of the
//!   fights near them (an ally's alarm, an assist, a danger) and with the guest's own hit on
//!   one of them: that one fights back, as the original's neutrals do, and the rest of the
//!   flock stays out;
//! - their script, which sends them off when the player comes near, takes a guest for the
//!   player: the nearest player's distance, as the random encounters' scripts do;
//! - the log says why a fight starts, also one no rule explains.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::State;
use fnv_game::detection::{Band, Detection};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

// Factions.
const VOID_BIRDS: u32 = 0x900;
const WILD: u32 = 0x901;
const PLAYER_FACTION: u32 = 0x902;
const GANG: u32 = 0x903;
// Bases.
const BIRD: u32 = 0xA00;
const BEAST: u32 = 0xA01;
const GANGSTER: u32 = 0xA02;
const GUEST_BASE: u32 = 0xA03;
const LOUNGER_BASE: u32 = 0xA04;
// Scripts.
const S_BIRD: u32 = 0x800;
const S_LOUNGER: u32 = 0x801;
// References.
const BIRD_A: u32 = 0xB00;
const BIRD_B: u32 = 0xB01;
const BIRD_C: u32 = 0xB02;
const BEAST_REF: u32 = 0xB03;
const GANGSTER_REF: u32 = 0xB04;
const GUEST: FormId = FormId(0xB05);
const LOUNGER_REF: u32 = 0xB06;
const CELL: u32 = 0x200;
const PLAYER: FormId = FormId::PLAYER_REF;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    for v in [50u16, 0, 1, 0, 0, 100] {
        d.extend(v.to_le_bytes());
    }
    d.extend(0f32.to_le_bytes());
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn snam(faction: u32) -> fnv_esm::raw::Subrecord {
    sub(b"SNAM", [faction.to_le_bytes().to_vec(), vec![0, 0, 0, 0]].concat())
}

/// AIDT: Aggression, Confidence (byte 1), Assistance (byte 14).
fn aidt(aggression: u8, confidence: u8, assistance: u8) -> fnv_esm::raw::Subrecord {
    let mut d = vec![aggression, confidence, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, assistance, 0];
    d.extend(0i32.to_le_bytes());
    sub(b"AIDT", d)
}

/// FACT XNAM: faction, disposition modifier, group combat reaction (3 Friend).
fn xnam(faction: u32, reaction: u32) -> fnv_esm::raw::Subrecord {
    sub(b"XNAM", [faction.to_le_bytes(), 0i32.to_le_bytes(), reaction.to_le_bytes()].concat())
}

fn placed(sig: &[u8; 4], fid: u32, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let factions = [
        record(b"FACT", 0, VOID_BIRDS, &[sub(b"EDID", z("VoidBirds")), xnam(WILD, 3)]),
        record(b"FACT", 0, WILD, &[sub(b"EDID", z("Wild"))]),
        record(b"FACT", 0, PLAYER_FACTION, &[sub(b"EDID", z("PlayerFaction"))]),
        record(b"FACT", 0, GANG, &[sub(b"EDID", z("Gang"))]),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), acbs(), snam(PLAYER_FACTION)]),
        record(b"NPC_", 0, GUEST_BASE, &[sub(b"EDID", z("GuestBase")), acbs(), snam(PLAYER_FACTION)]),
        record(b"NPC_", 0, GANGSTER, &[sub(b"EDID", z("Gangster")), acbs(), snam(GANG), aidt(1, 3, 0)]),
        record(b"NPC_", 0, LOUNGER_BASE, &[sub(b"EDID", z("Lounger")), acbs(), snam(GANG), sub(b"SCRI", S_LOUNGER.to_le_bytes().to_vec())]),
    ]
    .concat();
    // The birds: Unaggressive, Confidence 2, Helps Nobody; a script that sends them off when
    // the player is near (written for this test).
    let creatures = [
        record(b"CREA", 0, BIRD, &[sub(b"EDID", z("TestBird")), acbs(), snam(VOID_BIRDS), aidt(0, 2, 0), sub(b"SCRI", S_BIRD.to_le_bytes().to_vec())]),
        record(b"CREA", 0, BEAST, &[sub(b"EDID", z("TestBeast")), acbs(), snam(WILD), aidt(1, 3, 0)]),
    ]
    .concat();
    let scripts = [
        source_script(S_BIRD, "TestBirdScript", "short bGone\nbegin GameMode\nif bGone == 1\nreturn\nendif\nif GetDistance player < 512\nset bGone to 1\nendif\nend\n"),
        source_script(S_LOUNGER, "TestLoungerScript", "short bGone\nbegin GameMode\nif GetDistance player < 512\nset bGone to 1\nendif\nend\n"),
    ]
    .concat();
    let refs = [
        placed(b"ACRE", BIRD_A, BIRD, 0.0),
        placed(b"ACRE", BIRD_B, BIRD, 60.0),
        placed(b"ACRE", BIRD_C, BIRD, 120.0),
        placed(b"ACRE", BEAST_REF, BEAST, 300.0),
        placed(b"ACHR", GANGSTER_REF, GANGSTER, 400.0),
        placed(b"ACHR", GUEST.0, GUEST_BASE, 200.0),
        // A person with the same script: not an ambient creature.
        placed(b"ACHR", LOUNGER_REF, LOUNGER_BASE, 90_000.0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"FACT", &factions),
        top(b"NPC_", &npcs),
        top(b"CREA", &creatures),
        top(b"SCPT", &scripts),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

/// A script compiled from its source at load (it declares a string variable, which makes the
/// build compile it).
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Unaggressive.esm".into()).unwrap()];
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

/// A co-op host with one guest standing among the birds; the host's own player far off.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g.coop_actors.insert(GUEST, "Guest".into());
    for r in [BIRD_A, BIRD_B, BIRD_C, BEAST_REF, GANGSTER_REF, GUEST.0, LOUNGER_REF] {
        g.world.get(FormId(r)).unwrap();
    }
    g.world.get(PLAYER).unwrap().pos = [50_000.0, 0.0, 0.0];
    g
}

fn seen() -> Detection {
    Detection { value: 50.0, band: Band::Detected, ..Default::default() }
}

const BIRDS: [FormId; 3] = [FormId(BIRD_A), FormId(BIRD_B), FormId(BIRD_C)];

/// One detection round: every bird measures the guest and the host, and what is noticed
/// settles.
fn measure(g: &mut Game, about: &[FormId]) {
    for &b in &BIRDS {
        for &t in about {
            let at = g.world.peek(t).map_or([0.0; 3], |s| s.pos);
            g.detection.pairs.insert((b, t), (seen(), g.time));
            g.observe_threat(b, t, &seen(), at);
        }
    }
    g.settle_awareness();
}

#[test]
fn unaggressive_birds_start_no_fight_with_a_guest_or_the_host() {
    let f = fixture();
    let mut g = game(&f);
    for _ in 0..5 {
        measure(&mut g, &[GUEST, PLAYER]);
        g.time += 1.0;
    }
    for b in BIRDS {
        assert!(!g.would_attack(b, GUEST), "{b} does not attack the guest");
        assert!(!g.would_attack(b, PLAYER), "{b} does not attack the host");
        assert_eq!(g.awareness.state(b), State::Normal, "{b} stays calm");
    }
    // Not even as a far fight of the host's (`nvforever` `coop::far_combat`) would start it.
    for b in BIRDS {
        assert_eq!(g.far_fight_starts(b, GUEST, 100.0), None, "{b} starts no fight out here");
    }
}

#[test]
fn a_birds_own_fight_with_the_guest_that_hit_it_does_not_call_the_rest_of_the_flock() {
    let f = fixture();
    let mut g = game(&f);
    let (a, b, c) = (BIRDS[0], BIRDS[1], BIRDS[2]);
    // The guest hits one: it fights back, as a neutral hit by the player does.
    assert!(g.attacked_by(a, GUEST), "a grudge");
    assert!(g.would_attack(a, GUEST));
    assert!(g.far_fight_starts(a, GUEST, 100.0).is_some_and(|why| why.contains("it was attacked")), "a far fight starts for the guest's own grudge");
    g.hurt_by(a, GUEST, [200.0, 0.0, 0.0]);
    for _ in 0..5 {
        measure(&mut g, &[GUEST, PLAYER]);
        g.time += 1.0;
        // The others watch it fight: nothing calls them in (Helps Nobody, Unaggressive).
        for other in [b, c] {
            g.detection.pairs.insert((other, a), (seen(), g.time));
        }
        let near: BTreeMap<FormId, [f32; 3]> = [(a, [0.0; 3]), (b, [60.0, 0.0, 0.0]), (c, [120.0, 0.0, 0.0]), (GUEST, [200.0, 0.0, 0.0])].into_iter().collect();
        g.call_allies();
        g.raise_alarms(&near);
        g.settle_awareness();
    }
    assert_eq!(g.awareness.state(a), State::Combat, "the one that was hit fights the guest");
    for other in [b, c] {
        assert!(!g.would_attack(other, GUEST), "{other} stays out of it");
        assert_ne!(g.awareness.state(other), State::Combat, "{other} stays calm");
    }
    assert!(!g.would_attack(a, PLAYER), "the guest's hit is not the host's");
}

#[test]
fn a_fight_among_the_wild_creatures_near_the_flock_does_not_draw_it_in() {
    let f = fixture();
    let mut g = game(&f);
    let (beast, gangster) = (FormId(BEAST_REF), FormId(GANGSTER_REF));
    // A beast fights the guest, a gangster fights the host and the guest, both in Combat.
    for (who, whom) in [(beast, GUEST), (gangster, GUEST), (gangster, PLAYER)] {
        let (now, t) = (g.time, fnv_game::awareness::Timers::default());
        let a = g.awareness.actors.entry(who).or_default();
        a.observe(whom, &seen(), [200.0, 0.0, 0.0], now, &t);
        a.state = State::Combat;
        for bird in BIRDS {
            g.detection.pairs.insert((bird, who), (seen(), g.time));
        }
    }
    let near: BTreeMap<FormId, [f32; 3]> = [(beast, [300.0, 0.0, 0.0]), (gangster, [400.0, 0.0, 0.0]), (GUEST, [200.0, 0.0, 0.0])]
        .into_iter()
        .chain(BIRDS.iter().enumerate().map(|(i, b)| (*b, [60.0 * i as f32, 0.0, 0.0])))
        .collect();
    for _ in 0..5 {
        g.call_allies();
        g.raise_alarms(&near);
        g.settle_awareness();
        g.time += 1.0;
    }
    for b in BIRDS {
        assert!(!g.would_attack(b, GUEST), "{b} does not take up the beast's fight against the guest");
        assert!(!g.would_attack(b, PLAYER), "{b} does not take up the gangster's fight against the host");
        assert_ne!(g.awareness.state(b), State::Combat);
    }
}

#[test]
fn an_ambient_creatures_script_takes_the_nearest_player_for_the_player() {
    let f = fixture();
    let g = game(&f);
    // The flock's script reacts to the player's distance and names no story; a person's
    // script of the same shape is not an ambient creature's.
    assert!(g.coop_encounters().contains(&FormId(S_BIRD)), "the birds' script");
    assert!(!g.coop_encounters().contains(&FormId(S_LOUNGER)), "a person's script is not ambient");
    assert!(g.coop_encounter(FormId(BIRD_A)));
    assert!(!g.coop_encounter(FormId(LOUNGER_REF)));
    // The host is far off, the guest 200 units away: the script's player is the guest.
    assert_eq!(g.nearest_player_distance(FormId(BIRD_A)), Some(200.0));
}

#[test]
fn a_creature_scripts_player_is_the_host_alone_in_a_game_without_guests() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.clear();
    assert!(!g.coop_encounter(FormId(BIRD_A)), "single player: nothing changes");
}

#[test]
fn the_log_says_why_a_fight_starts_also_when_no_rule_does() {
    let f = fixture();
    let mut g = game(&f);
    let bird = BIRDS[0];
    // A grudge: the rule that explains it.
    assert!(g.attacked_by(bird, GUEST));
    assert!(g.combat_reason(bird, GUEST).contains("it was attacked"));
    // No rule at all (a bird in a fight nobody can explain): the line says so, with the
    // Aggression it read.
    let other = BIRDS[1];
    let why = g.combat_reason(other, GUEST);
    assert!(why.contains("no rule makes it hostile") && why.contains("Aggression 0"), "{why}");
}
