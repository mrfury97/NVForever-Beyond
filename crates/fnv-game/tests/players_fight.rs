//! Who is in the player's fight, as the level-up menu and the reputation box count it
//! (`Game::in_players_fight`, `experience::hunters`, #9444), on a synthetic plugin: one
//! enemy's death leaves the others in it, and an enemy called to the fight about the
//! player's companion is in it too.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::{Cause, State, Timers};
use fnv_game::detection::{Band, Detection, Pair, Settings, Situation, SneakState};
use fnv_game::experience::hunters;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const RAIDERS: u32 = 0x910;
const PLAYER_FACTION: u32 = 0x911;
const RAIDER: u32 = 0x800;
const TOWNSMAN: u32 = 0x801;
const WRLD: u32 = 0x900;
const PCELL: u32 = 0x901;
const HOME: u32 = 0x902;
const FIRST: FormId = FormId(0x301);
const SECOND: FormId = FormId(0x302);
const THIRD: FormId = FormId(0x303);
/// Neutral to everyone.
const BYSTANDER: FormId = FormId(0x304);
const COMPANION: FormId = FormId(0x305);
/// Another co-op player's actor.
const GUEST: FormId = FormId(0x306);
/// A weapon of 60 damage a blow, and bare hands' own, of none.
const HAMMER: FormId = FormId(0x920);
const FISTS: FormId = FormId(0x921);
/// A weapon of 1 damage a blow.
const STICK: FormId = FormId(0x922);
const PLAYER: FormId = FormId::PLAYER_REF;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

/// An Aggressive NPC of `faction`, if any.
fn npc(fid: u32, edid: &str, faction: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), acbs()];
    subs.extend(faction.map(|f| sub(b"SNAM", [f.to_le_bytes(), [0; 4]].concat())));
    subs.push(sub(b"AIDT", [vec![1, 4, 50, 50], vec![0; 16]].concat()));
    subs.push(sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat()));
    record(b"NPC_", 0, fid, &subs)
}

fn data(x: f32) -> fnv_esm::raw::Subrecord {
    sub(b"DATA", [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect())
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), data(x)])
}

fn plugin_bytes() -> Vec<u8> {
    let enemy = [PLAYER_FACTION.to_le_bytes(), 0i32.to_le_bytes(), 1u32.to_le_bytes()].concat();
    let factions = [
        record(b"FACT", 0, RAIDERS, &[sub(b"EDID", z("Raiders")), sub(b"XNAM", enemy)]),
        record(b"FACT", 0, PLAYER_FACTION, &[sub(b"EDID", z("PlayerFaction"))]),
    ]
    .concat();
    let npcs = [npc(0x7, "Player", Some(PLAYER_FACTION)), npc(RAIDER, "Raider", Some(RAIDERS)), npc(TOWNSMAN, "Townsman", None)].concat();
    let player = record(b"ACHR", 0x400, PLAYER.0, &[sub(b"NAME", 0x7u32.to_le_bytes().to_vec()), data(100.0)]);
    let pcell = [record(b"CELL", 0, PCELL, &[sub(b"DATA", vec![0])]), group(PCELL.to_le_bytes(), 6, &group(PCELL.to_le_bytes(), 8, &player))].concat();
    let refs = [placed(FIRST, RAIDER, 300.0), placed(SECOND, RAIDER, 600.0), placed(THIRD, RAIDER, 900.0), placed(BYSTANDER, TOWNSMAN, 1200.0), placed(COMPANION, TOWNSMAN, 200.0), placed(GUEST, 0x7, 150.0)].concat();
    let weapon = |id: FormId, edid: &str, damage: i16| record(b"WEAP", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", [vec![0; 12], damage.to_le_bytes().to_vec(), vec![0]].concat())]);
    let weapons = [weapon(HAMMER, "TestHammer", 60), weapon(FISTS, "Fists", 0), weapon(STICK, "TestStick", 1)].concat();
    let home = record(b"CELL", 0, HOME, &[sub(b"DATA", vec![0]), sub(b"XCLC", vec![0; 8])]);
    let cells = [home, group(HOME.to_le_bytes(), 6, &group(HOME.to_le_bytes(), 9, &refs))].concat();
    let blocks = group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &cells));
    let wrld = [record(b"WRLD", 0, WRLD, &[sub(b"EDID", z("TestWorld"))]), group(WRLD.to_le_bytes(), 1, &[pcell, blocks].concat())].concat();
    [tes4(), top(b"FACT", &factions), top(b"WEAP", &weapons), top(b"NPC_", &npcs), top(b"WRLD", &wrld)].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "PlayersFight.esm".into()).unwrap()];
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
    g.player_entered(Some(FormId(HOME)));
    assert!(g.would_attack(FIRST, PLAYER) && !g.would_attack(BYSTANDER, PLAYER));
    g
}

fn seen(band: Band) -> Detection {
    let value = match band {
        Band::Detected => 50.0,
        Band::Noticed => -10.0,
        Band::Hidden => -100.0,
    };
    Detection { value, band, ..Detection::default() }
}

/// One engine round `dt` seconds on, as `nvforever` detection.rs runs it: the pairs
/// measured, the unmeasured ones lost, the states settled, the alarms raised.
fn round(g: &mut Game, dt: f64, pairs: &[(FormId, FormId, Band)]) {
    g.time += dt;
    g.detection.measures_player = true;
    for &(d, t, band) in pairs {
        g.detection.record(d, t, seen(band), g.time);
        g.observe_threat(d, t, &seen(band), [100.0, 0.0, 0.0]);
    }
    g.detection.forget_older_than(g.time - 1.0);
    let near: BTreeMap<FormId, [f32; 3]> =
        [(FIRST, 300.0), (SECOND, 600.0), (THIRD, 900.0), (BYSTANDER, 1200.0), (COMPANION, 200.0)].into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
    g.awareness.take_changes();
}

#[test]
fn a_dying_enemy_leaves_the_others_of_its_group_in_the_fight() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(hunters(&g), 0, "hostile and near, but no fight yet");
    // The third half-notices the player and searches; the first finds the player and calls
    // the others.
    round(&mut g, 0.25, &[(THIRD, PLAYER, Band::Noticed)]);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Detected)]);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    assert!(g.in_players_fight(THIRD));
    // The second finds the player too; the third still searches.
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Detected), (SECOND, PLAYER, Band::Detected)]);
    assert_eq!((g.awareness.state(SECOND), g.awareness.state(THIRD)), (State::Combat, State::Alert));
    assert_eq!(hunters(&g), 3);
    g.kill(FIRST, Some(PLAYER));
    assert_eq!(hunters(&g), 2, "on the frame of the death");
    for _ in 0..12 {
        round(&mut g, 0.25, &[(SECOND, PLAYER, Band::Detected)]);
        assert!(g.in_players_fight(SECOND) && g.in_players_fight(THIRD) && !g.in_players_fight(FIRST));
    }
    // The last fighter dies: the one still searching holds the fight, until its alarm runs
    // out and it is back in Normal.
    g.kill(SECOND, Some(PLAYER));
    let alarmed = g.time;
    while g.awareness.state(THIRD) != State::Normal {
        assert_eq!(hunters(&g), 1);
        round(&mut g, 0.25, &[]);
        assert!(g.time - alarmed <= Timers::default().alarm, "the alarm runs out");
    }
    assert_eq!(hunters(&g), 0, "out of the fight, though hostile and near");
}

/// The player's companion was the first of their side to fight, so the alarm names it and
/// not the player: the called raider is in the player's fight all the same, and no
/// `[CAUTION]` for it.
#[test]
fn an_enemy_called_about_the_players_companion_is_in_the_fight() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    assert!(g.with_player(COMPANION));
    // The first raider finds the companion, not the player, and calls the others.
    round(&mut g, 0.25, &[(FIRST, COMPANION, Band::Detected)]);
    assert_eq!(g.fighting_target_of(FIRST), Some(COMPANION));
    let called: Vec<_> = g.awareness.get(SECOND).unwrap().alarms.iter().map(|a| (a.owner, a.cause)).collect();
    assert_eq!(called, vec![(COMPANION, Cause::Ally)]);
    // Not settled yet, as one kept out of Alert by its package.
    assert_eq!(g.awareness.state(SECOND), State::Normal);
    assert!(g.in_players_fight(SECOND));
    g.kill(FIRST, Some(PLAYER));
    round(&mut g, 0.25, &[]);
    assert_eq!(g.awareness.state(SECOND), State::Alert);
    assert!(!g.hunts_player(SECOND) && g.in_players_fight(SECOND));
    assert_ne!(g.player_sneak_state(), (SneakState::Caution, Some(SECOND)));
    // Beyond the alarms' reach it holds nothing.
    let at = g.world.get(SECOND).unwrap().pos;
    g.world.get(SECOND).unwrap().pos = [100.0 + fnv_game::combat_group::ALARM_RADIUS + 1.0, 0.0, 0.0];
    assert!(!g.in_players_fight(SECOND));
    g.world.get(SECOND).unwrap().pos = at;
    assert!(g.in_players_fight(SECOND));
}

/// One fighting the companion counts when it would attack the player too; the companion's
/// own foe that has nothing against the player does not, nor does a fight between others.
#[test]
fn a_fight_with_the_companion_counts_for_the_players_enemies_only() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    g.start_combat(FIRST, COMPANION);
    g.start_combat(BYSTANDER, COMPANION);
    g.settle_awareness();
    assert_eq!((g.awareness.state(FIRST), g.awareness.state(BYSTANDER)), (State::Combat, State::Combat));
    assert!(!g.hunts_player(FIRST) && g.in_players_fight(FIRST));
    assert!(!g.in_players_fight(BYSTANDER), "it would not attack the player");
    // The raider's foe is no companion any more: not the player's fight.
    g.extra.entry(COMPANION).or_default().teammate = false;
    assert!(!g.in_players_fight(FIRST));
}

/// How a raider of Perception 5 measures the player in plain daylight `distance` units off.
fn measured(cloaked: bool, sit: Situation) -> Detection {
    let sit = Situation { exterior: true, line_of_sight: true, in_view: true, light: 100.0, ..sit };
    Settings::default().evaluate(&Pair { target_invisible: cloaked, target_sneak: 60.0, ..Pair::default() }, &sit)
}

/// The raider measures the player for `secs` seconds, a round every quarter of a second.
fn watches(g: &mut Game, det: &Detection, secs: f64) {
    let until = g.time + secs;
    while g.time < until {
        g.time += 0.25;
        g.detection.record(FIRST, PLAYER, *det, g.time);
        g.observe_threat(FIRST, PLAYER, det, [100.0, 0.0, 0.0]);
        g.settle_awareness();
        g.raise_alarms(&BTreeMap::from([(FIRST, [300.0, 0.0, 0.0]), (SECOND, [600.0, 0.0, 0.0])]));
        g.awareness.take_changes();
    }
}

/// #9149, the trials in the original with one hostile: without a Stealth Boy a fight at
/// once; with one on, standing still or sneaking is hidden from it, and running is detected
/// without a fight.
#[test]
fn a_hostile_takes_no_notice_of_a_cloaked_player() {
    let f = fixture();
    let sneaking = |distance| Situation { distance, sneaking: true, ..Default::default() };
    let still = |distance| Situation { distance, ..Default::default() };
    let running = |distance| Situation { distance, moving: true, running: true, ..Default::default() };
    for sit in [still(300.0), still(600.0), still(1200.0), sneaking(600.0)] {
        let mut g = game(&f);
        watches(&mut g, &measured(false, sit), 0.25);
        assert_eq!(g.awareness.state(FIRST), State::Combat, "no Stealth Boy, {sit:?}");
    }
    for sit in [still(1200.0), still(600.0), still(170.0), sneaking(600.0), sneaking(100.0)] {
        let mut g = game(&f);
        let det = measured(true, sit);
        assert_ne!(det.band, Band::Detected, "{sit:?}: {det:?}");
        watches(&mut g, &det, 7.0);
        assert_eq!(g.awareness.state(FIRST), State::Normal, "{sit:?}");
        assert_eq!(g.awareness.state(SECOND), State::Normal, "{sit:?}: nobody called");
        assert_eq!(g.player_sneak_state().0, SneakState::Hidden, "{sit:?}");
    }
    let mut g = game(&f);
    let det = measured(true, running(600.0));
    assert_eq!(det.band, Band::Detected, "{det:?}");
    watches(&mut g, &det, 4.0);
    assert_eq!(g.awareness.state(FIRST), State::Normal);
    assert_eq!(g.player_sneak_state(), (SneakState::Detected, Some(FIRST)));
}

/// #9881, the trial in the original: a cloaked player's shot past a hostile has it look and
/// detect the player, under `[DETECTED]`, and starts no fight, run as the player may; the
/// cloak gone, it fights.
#[test]
fn a_cloaked_players_shot_is_looked_into_and_starts_no_fight() {
    let f = fixture();
    let still = Situation { distance: 600.0, ..Default::default() };
    let mut g = game(&f);
    let shot = measured(true, Situation { action_sound: 100.0, ..still });
    assert!(shot.band == Band::Detected && shot.cloaked && shot.loud, "{shot:?}");
    watches(&mut g, &shot, 0.25);
    assert_eq!(g.awareness.state(FIRST), State::Alert, "it searches");
    assert_eq!(g.awareness.state(SECOND), State::Normal, "nobody is called");
    assert_eq!(g.player_sneak_state(), (SneakState::Detected, Some(FIRST)));
    let running = Situation { distance: 300.0, moving: true, running: true, ..Default::default() };
    for det in [measured(true, running), measured(true, still), measured(true, Situation { distance: 150.0, ..still })] {
        watches(&mut g, &det, 2.0);
        assert_eq!(g.awareness.state(FIRST), State::Alert, "{det:?}");
    }
    watches(&mut g, &measured(false, still), 0.25);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
}

/// #9149, #9881: the cloak keeps no fight from one it hurt, one that a script set on it or
/// one that is fighting already.
#[test]
fn a_cloaked_player_that_gave_itself_away_is_searched_for_and_fought() {
    let f = fixture();
    let running = Situation { distance: 300.0, moving: true, running: true, ..Default::default() };
    // Fighting before the cloak went on.
    let mut g = game(&f);
    watches(&mut g, &measured(false, running), 0.25);
    watches(&mut g, &measured(true, running), 1.0);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    // Set on the player by a script.
    let mut g = game(&f);
    g.start_combat(FIRST, PLAYER);
    watches(&mut g, &measured(true, running), 1.0);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    // Hurt: Alert, and in Combat once its steps are heard.
    let mut g = game(&f);
    assert!(g.hurt_by(FIRST, PLAYER, [100.0, 0.0, 0.0]));
    watches(&mut g, &measured(true, running), 0.25);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    // Searching already when the cloak goes on: it still half-notices the player near by.
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Noticed)]);
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    watches(&mut g, &measured(true, Situation { distance: 170.0, ..Default::default() }), 1.0);
    assert_eq!(g.player_sneak_state(), (SneakState::Caution, Some(FIRST)));
}

/// A measurement of the sneaking player with a clear line to it.
fn sneaker(band: Band) -> Detection {
    Detection { target_sneaking: true, clear: true, ..seen(band) }
}

/// A round of the three raiders each measuring the sneaking player in the open.
fn three(g: &mut Game, bands: [Band; 3]) {
    g.time += 0.25;
    g.detection.measures_player = true;
    let raiders = [(FIRST, 300.0), (SECOND, 600.0), (THIRD, 900.0)];
    for ((r, _), band) in raiders.into_iter().zip(bands) {
        if !g.is_dead(r) {
            g.detection.record(r, PLAYER, sneaker(band), g.time);
            g.observe_threat(r, PLAYER, &sneaker(band), [100.0, 0.0, 0.0]);
        }
    }
    g.detection.forget_older_than(g.time - 1.0);
    let near: BTreeMap<FormId, [f32; 3]> = raiders.into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
    g.awareness.take_changes();
}

fn states(g: &Game) -> [State; 2] {
    [g.awareness.state(SECOND), g.awareness.state(THIRD)]
}

use Band::{Detected, Hidden, Noticed};

/// #9443: three raiders find the sneaking player, the first is shot dead 0.4 s or 1.4 s
/// after its fight began: the others take up neither the fight nor a search, though they
/// detect the player; the sneak word is `[DETECTED]`, then `[HIDDEN]` once they lose it.
#[test]
fn a_kill_before_the_others_join_leaves_them_out() {
    let f = fixture();
    // Whether the others have the player from the first moment, a little later, or only half.
    for later in [Detected, Noticed, Hidden] {
        for rounds in [2, 6] {
            let mut g = game(&f);
            three(&mut g, [Detected, later, later]);
            assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(FIRST)));
            for _ in 1..rounds {
                three(&mut g, [Detected; 3]);
                assert_eq!(states(&g), [State::Normal; 2], "{later:?}: they wait");
            }
            g.kill(FIRST, Some(PLAYER));
            assert_eq!(g.player_sneak_state().0, SneakState::Detected, "on the frame of the death");
            for band in [Detected, Noticed].into_iter().flat_map(|b| [b; 20]) {
                three(&mut g, [Hidden, band, band]);
                assert_eq!(states(&g), [State::Normal; 2]);
                assert_eq!(g.player_sneak_state().0, if band == Detected { SneakState::Detected } else { SneakState::Hidden });
            }
            assert_eq!(hunters(&g), 0);
            // Lost, and found again: one attacks, and calls the other, who is left alive to join.
            three(&mut g, [Hidden; 3]);
            three(&mut g, [Hidden, Detected, Detected]);
            assert_eq!(states(&g), [State::Combat, State::Normal]);
            for _ in 0..7 {
                three(&mut g, [Hidden, Detected, Detected]);
            }
            assert_eq!(states(&g), [State::Combat; 2]);
        }
    }
}

/// #9443: left alive, the first is joined 1 to 2 s after its fight began, in Combat; killed
/// after that, the others fight on for 40 s under `[DANGER]`. With the player undetected for
/// a few seconds at a time they stay in Combat too, but the word goes by detection (#9215).
#[test]
fn a_kill_after_the_others_joined_leaves_them_fighting() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    let began = g.time;
    while states(&g) != [State::Combat; 2] {
        three(&mut g, [Detected; 3]);
        assert!(g.time - began < 2.0, "{:?}", states(&g));
    }
    assert!(g.time - began > 1.4, "{}", g.time - began);
    g.kill(FIRST, Some(PLAYER));
    for i in 0..160 {
        assert_eq!(states(&g), [State::Combat; 2], "{} s after the kill", f64::from(i) * 0.25);
        let band = if i >= 80 && i % 40 < 24 { Hidden } else { Detected };
        three(&mut g, [Hidden, band, band]);
        assert_eq!(g.player_sneak_state().0, if band == Detected { SneakState::Danger } else { SneakState::Hidden });
    }
}

/// One that waits when the first still fights but has lost the player by then joins too.
#[test]
fn the_call_reaches_those_that_do_not_detect_the_player() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    for _ in 0..6 {
        assert_eq!(states(&g), [State::Normal; 2]);
        three(&mut g, [Detected, Hidden, Hidden]);
    }
    assert_eq!(states(&g), [State::Combat; 2]);
}

/// A round of the first raider detecting the player and the others behind a wall.
fn wall(g: &mut Game, first: Band, sneaking: bool) {
    g.time += 0.25;
    g.detection.measures_player = true;
    let raiders = [(FIRST, 450.0), (SECOND, 1000.0), (THIRD, 1000.0)];
    for (r, _) in raiders {
        if !g.is_dead(r) {
            let band = if r == FIRST { first } else { Hidden };
            let det = Detection { target_sneaking: sneaking, clear: r == FIRST, ..seen(band) };
            g.detection.record(r, PLAYER, det, g.time);
            g.observe_threat(r, PLAYER, &det, [100.0, 0.0, 0.0]);
        }
    }
    let near: BTreeMap<FormId, [f32; 3]> = raiders.into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
}

/// The first raider begins to fight `foe`: whether it calls the others.
fn calls(g: &mut Game, foe: FormId) -> bool {
    use fnv_game::combat_group::GroupNote;
    g.awareness.tactics.notes.clear();
    round(g, 0.25, &[(FIRST, foe, Detected)]);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    let refused = g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::NoAlarm { sender: FIRST, .. }));
    let called = g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::Alarm { sender: FIRST, receiver: SECOND, .. }));
    assert_ne!(called, refused);
    called
}

/// #9893: whether the first to fight calls the others goes by both sides as they are then,
/// not as the player was in an earlier fight.
#[test]
fn the_alarm_is_judged_by_the_strengths_of_now() {
    use fnv_game::combat_group::Strength;
    let f = fixture();
    // An earlier fight left the player's strength as nothing, or as that of a giant.
    for earlier in [None, Some(Strength { health: 100.0, dps: 0.0 }), Some(Strength { health: 1e6, dps: 1e6 })] {
        for (weapon, called) in [(STICK, false), (HAMMER, true)] {
            let mut g = game(&f);
            g.awareness.tactics.strengths.extend(earlier.map(|s| (PLAYER, s)));
            arm(&mut g, FIRST, HAMMER);
            arm(&mut g, PLAYER, weapon);
            assert_eq!(calls(&mut g, PLAYER), called, "{earlier:?} {weapon:?}");
        }
    }
}

/// #9893, observed in the original: a well-armed enemy calls its comrades against a player
/// with no weapon too, also with a weakly armed companion beside the player.
#[test]
fn a_bare_handed_player_never_stops_the_call() {
    let f = fixture();
    for fists in [false, true] {
        let mut g = game(&f);
        arm(&mut g, FIRST, HAMMER);
        if fists {
            arm(&mut g, PLAYER, FISTS);
        }
        assert!(calls(&mut g, PLAYER), "the Fists weapon equipped: {fists}");
    }
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    arm(&mut g, FIRST, HAMMER);
    arm(&mut g, COMPANION, STICK);
    g.awareness.tactics.notes.clear();
    round(&mut g, 0.25, &[(FIRST, PLAYER, Detected), (FIRST, COMPANION, Detected)]);
    use fnv_game::combat_group::GroupNote;
    assert!(!g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::NoAlarm { .. })));
}

/// #9893: another co-op player counts by the weapon its game told, bare hands as the
/// player's do.
#[test]
fn the_alarm_counts_what_a_co_op_player_holds() {
    let f = fixture();
    for (weapon, called) in [(None, true), (Some(FISTS), true), (Some(STICK), false), (Some(HAMMER), true)] {
        let mut g = game(&f);
        g.coop_actors.insert(GUEST, "Guest".into());
        g.coop_weapons.extend(weapon.map(|w| (GUEST, w)));
        arm(&mut g, FIRST, HAMMER);
        assert_eq!(calls(&mut g, GUEST), called, "{weapon:?}");
    }
}

fn arm(g: &mut Game, who: FormId, weapon: FormId) {
    g.world.add_item(who, weapon, 1).unwrap();
    g.world.equip(who, weapon).unwrap();
}

/// #9882: comrades behind a wall never search. They join the fight about 2 s after it began,
/// with the player as their target, and fight on without detecting it while the first does.
#[test]
fn comrades_without_a_view_join_the_fight_itself() {
    let f = fixture();
    for sneaking in [true, false] {
        // The first one notices the player for a moment before it detects it, or not.
        for noticed in [0, 2] {
            let mut g = game(&f);
            for _ in 0..noticed {
                wall(&mut g, Noticed, sneaking);
                assert_eq!(states(&g), [State::Normal; 2]);
            }
            wall(&mut g, Detected, sneaking);
            let began = g.time;
            while g.time - began < 1.9 {
                assert_eq!(states(&g), [State::Normal; 2], "{} s", g.time - began);
                wall(&mut g, Detected, sneaking);
            }
            assert_eq!(states(&g), [State::Combat; 2]);
            for r in [SECOND, THIRD] {
                assert_eq!(g.combat_target_of(r), Some(PLAYER));
            }
            assert!(g.awareness.take_changes().iter().all(|c| c.to == State::Combat || c.actor == FIRST), "nobody searches");
            for _ in 0..80 {
                wall(&mut g, Detected, sneaking);
                assert_eq!(states(&g), [State::Combat; 2]);
            }
            assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(FIRST)));
        }
    }
}

/// #9882: the first one dead before they joined, they stay out and the word is `[HIDDEN]`.
#[test]
fn comrades_without_a_view_stay_out_once_the_first_is_dead() {
    let f = fixture();
    for sneaking in [true, false] {
        for rounds in [3, 6] {
            let mut g = game(&f);
            for _ in 0..=rounds {
                wall(&mut g, Detected, sneaking);
            }
            g.kill(FIRST, Some(PLAYER));
            for _ in 0..160 {
                wall(&mut g, Hidden, sneaking);
                assert_eq!(states(&g), [State::Normal; 2]);
                assert_eq!(g.player_sneak_state().0, SneakState::Hidden);
            }
        }
    }
}

/// #9882: a player standing in the open is fought by all at once, one that only half-notices
/// it joining after the delay.
#[test]
fn a_standing_player_in_the_open_is_fought_by_all_at_once() {
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Detected), (SECOND, PLAYER, Detected), (THIRD, PLAYER, Noticed)]);
    assert_eq!(states(&g), [State::Combat, State::Normal]);
}

/// The wait ends at once when the player gives itself away: it stands up, or hurts one.
#[test]
fn a_waiting_comrade_joins_at_once_when_the_player_stands_up_or_hurts_it() {
    let f = fixture();
    for stands in [true, false] {
        let mut g = game(&f);
        three(&mut g, [Detected; 3]);
        g.kill(FIRST, Some(PLAYER));
        three(&mut g, [Hidden, Detected, Detected]);
        assert_eq!(states(&g), [State::Normal; 2]);
        if stands {
            round(&mut g, 0.25, &[(SECOND, PLAYER, Detected)]);
        } else {
            g.hurt_by(SECOND, PLAYER, [100.0, 0.0, 0.0]);
            three(&mut g, [Hidden, Detected, Hidden]);
        }
        assert_eq!(g.awareness.state(SECOND), State::Combat, "stands: {stands}");
    }
}

/// After the first one's death nobody watches the player for good.
#[test]
fn a_comrade_left_out_attacks_a_player_it_never_loses_after_a_while() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    g.kill(FIRST, Some(PLAYER));
    let killed = g.time;
    while g.awareness.state(SECOND) != State::Combat {
        three(&mut g, [Hidden, Detected, Detected]);
        assert!(g.time - killed <= Timers::default().alarm + 0.5);
    }
    assert!(g.time - killed >= Timers::default().alarm - 0.5);
}
