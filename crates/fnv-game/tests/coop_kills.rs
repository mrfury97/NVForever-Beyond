//! Co-op kill credit (`fnv_game::coop_kills`, coop-shared-progress.md §4.2): the killer
//! 100 %, each other player in combat with the target half (at least 1), nobody else;
//! karma and the kill count the killer's only, a guest's queued for its own character;
//! the 40 % damage threshold counts every player's damage together.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::combat::HitInfo;
use fnv_game::coop_kills::{share_of, SHARE_WINDOW};
use fnv_game::crime::Note;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const TARGET: u32 = 0x800;
const MATE: u32 = 0x801;
const TARGET_REF: FormId = FormId(0x300);
/// The guests' stand-in actors and a stranger (no player).
const GUEST_A: FormId = FormId(0x301);
const GUEST_B: FormId = FormId(0x302);
const STRANGER: FormId = FormId(0x303);
const CELL: u32 = 0x200;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn npc(fid: u32, edid: &str, health: i32) -> Vec<u8> {
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), acbs(), sub(b"DATA", [health.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [npc(0x7, "Player", 100), npc(TARGET, "TestTarget", 100), npc(MATE, "TestMate", 100)].concat();
    let refs = [placed(TARGET_REF, TARGET, 0.0), placed(GUEST_A, MATE, 300.0), placed(GUEST_B, MATE, 600.0), placed(STRANGER, MATE, 900.0)].concat();
    let c = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [c, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopKills.esm".into()).unwrap()];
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

/// A co-op host with two guests.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g.coop_actors.insert(GUEST_A, "A".into());
    g.coop_actors.insert(GUEST_B, "B".into());
    g
}

fn by(attacker: FormId) -> HitInfo {
    HitInfo { attacker: Some(attacker), location: -1, ..HitInfo::default() }
}

/// The host's XP and karma change for killing the target alone.
fn host_alone(f: &Fixture) -> (f64, f64) {
    let mut g = game(f);
    let out = g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF));
    assert!(out.died);
    (out.xp, karma(&g))
}

fn karma(g: &Game) -> f64 {
    g.crimes.notes.iter().map(|n| if let Note::Karma { change, .. } = n { *change } else { 0.0 }).sum()
}

fn max_health(f: &Fixture) -> f64 {
    game(f).hit(TARGET_REF, 0.0, by(STRANGER)).max_health
}

#[test]
fn the_killer_gets_all_an_in_combat_player_half_the_others_none() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    assert!(full > 0.0);
    let mut g = game(&f);
    // B hit it long ago (out of combat); the host hit it just now; A kills.
    g.hit(TARGET_REF, 1.0, by(GUEST_B));
    g.time += SHARE_WINDOW + 1.0;
    g.hit(TARGET_REF, 1.0, by(FormId::PLAYER_REF));
    let out = g.hit(TARGET_REF, 10_000.0, by(GUEST_A));
    assert!(out.died);
    assert_eq!(out.xp, share_of(full), "the host earns half");
    let credits = g.take_coop_kill_credits();
    assert_eq!(credits.len(), 1, "B was not in combat: {credits:?}");
    let c = &credits[0];
    assert!(c.player == GUEST_A && c.killer && c.target == TARGET_REF);
    assert_eq!(c.xp, full);
    assert!(g.take_coop_kill_credits().is_empty(), "drained");
}

#[test]
fn the_host_kill_shares_with_a_guest_in_combat() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let mut g = game(&f);
    g.hit(TARGET_REF, 1.0, by(GUEST_B));
    let out = g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF));
    assert_eq!(out.xp, full);
    let credits = g.take_coop_kill_credits();
    assert_eq!(credits.len(), 1);
    assert!(credits[0].player == GUEST_B && !credits[0].killer && credits[0].karma == 0.0);
    assert_eq!(credits[0].xp, share_of(full));
    // At least 1 of a little XP, nothing of none.
    assert_eq!(share_of(1.0), 1.0);
    assert_eq!(share_of(0.0), 0.0);
}

#[test]
fn a_guest_kill_karma_is_the_guests_not_the_hosts() {
    let f = fixture();
    let (_, host_karma) = host_alone(&f);
    assert!(host_karma != 0.0, "the fixture's kill is a murder");
    let mut g = game(&f);
    g.hit(TARGET_REF, 10_000.0, by(GUEST_A));
    assert_eq!(karma(&g), 0.0, "the host's karma stays");
    let credits = g.take_coop_kill_credits();
    assert_eq!(credits.len(), 1);
    assert_eq!(credits[0].karma, host_karma);
    // The guest's game takes the XP and the karma.
    let mut guest = game(&f);
    let gained = guest.take_coop_kill_credit(&credits[0]);
    assert_eq!(gained, credits[0].xp);
    assert_eq!(karma(&guest), host_karma);
}

#[test]
fn the_threshold_counts_every_players_damage() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let max = max_health(&f);
    // A stranger 55 %, the guest 30 %, the host the last 15 %: 45 % by the players.
    let mut g = game(&f);
    g.hit(TARGET_REF, max * 0.55, by(STRANGER));
    g.hit(TARGET_REF, max * 0.30, by(GUEST_A));
    let out = g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF));
    assert!(out.died);
    assert_eq!(out.xp, full);
    // Without the guest's part the host's 15 % is too little.
    let mut g = game(&f);
    g.hit(TARGET_REF, max * 0.85, by(STRANGER));
    assert_eq!(g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF)).xp, 0.0);
}

#[test]
fn a_host_kill_after_a_guests_damage_still_earns() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let max = max_health(&f);
    let mut g = game(&f);
    g.hit(TARGET_REF, max * 0.9, by(GUEST_A));
    let out = g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF));
    assert_eq!(out.xp, full);
    assert_eq!(g.take_coop_kill_credits()[0].xp, share_of(full));
}

/// The reported miss: a guest fights a target with the host, the fight outlasts the share
/// window (the guest keeps its distance, the target is kited), and the kill comes after.
/// The guest hit the target when the fight began, so it is in the fight until it ends.
#[test]
fn a_kill_after_the_window_shares_with_a_player_who_began_the_fight() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let mut g = game(&f);
    g.hit(TARGET_REF, 1.0, by(GUEST_B));
    g.time += 0.5;
    g.start_combat(TARGET_REF, FormId::PLAYER_REF);
    assert!(g.awareness.get(TARGET_REF).is_some_and(|a| a.state.in_combat()), "the fixture's target fights the host");
    g.time += SHARE_WINDOW * 6.0;
    assert!(g.in_combat_with(GUEST_B, TARGET_REF), "still the same fight");
    assert!(!g.in_combat_with(GUEST_A, TARGET_REF), "A never joined it");
    let out = g.hit(TARGET_REF, 10_000.0, by(FormId::PLAYER_REF));
    assert_eq!(out.xp, full);
    let credits = g.take_coop_kill_credits();
    assert_eq!(credits.len(), 1, "{credits:?}");
    assert!(credits[0].player == GUEST_B && !credits[0].killer);
    assert_eq!(credits[0].xp, share_of(full));
}

/// The same fight, the guest killing it: the host's share and the guest's whole XP both
/// come, however long the fight lasted.
#[test]
fn a_guest_kill_after_a_long_fight_pays_the_guest_all_and_the_host_half() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let mut g = game(&f);
    g.hit(TARGET_REF, 1.0, by(FormId::PLAYER_REF));
    g.time += 0.5;
    g.start_combat(TARGET_REF, FormId::PLAYER_REF);
    g.time += SHARE_WINDOW * 6.0;
    let out = g.hit(TARGET_REF, 10_000.0, by(GUEST_A));
    assert!(out.died);
    assert_eq!(out.xp, share_of(full));
    let credits = g.take_coop_kill_credits();
    assert_eq!(credits.len(), 1);
    assert!(credits[0].player == GUEST_A && credits[0].killer);
    assert_eq!(credits[0].xp, full);
}

/// Many kills over a long session, across cell changes and a save and load: as host and
/// as guest, every kill gives its killer all of its XP and each other player in combat
/// its share (the player report: kill XP stopped after a while, discovery XP still came).
#[test]
fn every_kill_over_a_long_session_pays_its_killer_and_the_others() {
    let f = fixture();
    let (full, _) = host_alone(&f);
    let share = share_of(full);
    assert!(full > 0.0 && share > 0.0);
    let mut host = game(&f);
    let mut guest_a = game(&f);
    let mut guest_b = game(&f);
    let (mut host_xp, mut a_xp, mut b_xp) = (0.0, 0.0, 0.0);
    let (h0, a0, b0) = (host.player.xp, guest_a.player.xp, guest_b.player.xp);
    for round in 0..120u32 {
        if round % 7 == 3 {
            // A cell change.
            host.player_entered(None);
            host.player_entered(Some(FormId(CELL)));
        }
        if round == 60 {
            // A save and a load: the stand-ins are made again by the engine.
            let snap = host.snapshot();
            let world = World::new(&f.forms, &f.refs, SimConfig::default());
            host = fnv_extender::restore(&f.data, world, GameConfig::default(), &snap).unwrap();
            host.coop_actors.insert(GUEST_A, "A".into());
            host.coop_actors.insert(GUEST_B, "B".into());
        }
        host.time += 90.0;
        host.resurrect(TARGET_REF, false);
        let killer = [FormId::PLAYER_REF, GUEST_A, GUEST_B][(round % 3) as usize];
        // The two others hit it first, so all three are in combat with it.
        for p in [FormId::PLAYER_REF, GUEST_A, GUEST_B].into_iter().filter(|p| *p != killer) {
            host.hit(TARGET_REF, 1.0, by(p));
        }
        let out = host.hit(TARGET_REF, 10_000.0, by(killer));
        assert!(out.died, "round {round}");
        let credits = host.take_coop_kill_credits();
        let want = |p: FormId| if p == killer { full } else { share };
        assert_eq!(out.xp, if killer == FormId::PLAYER_REF { want(FormId::PLAYER_REF) } else { share }, "round {round}: the host");
        host_xp += out.xp;
        assert_eq!(credits.len(), 2, "round {round}: a credit for each guest: {credits:?}");
        for c in &credits {
            assert_eq!(c.xp, want(c.player), "round {round}");
            assert_eq!(c.killer, c.player == killer, "round {round}");
            let (g, total) = if c.player == GUEST_A { (&mut guest_a, &mut a_xp) } else { (&mut guest_b, &mut b_xp) };
            let gained = g.take_coop_kill_credit(c);
            assert_eq!(gained, c.xp, "round {round}: the guest takes it");
            *total += gained;
        }
        assert!(host.coop_kills.hits.is_empty(), "round {round}: the target's hits are dropped with the kill");
    }
    assert_eq!(host.player.xp - h0, host_xp);
    assert_eq!(guest_a.player.xp - a0, a_xp);
    assert_eq!(guest_b.player.xp - b0, b_xp);
    assert!(host_xp > 0.0 && a_xp > 0.0 && b_xp > 0.0);
}
