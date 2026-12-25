//! The Detection-tab transition lines a fighter says when its fight ends, and the Combat
//! tab's knockout lines, on a synthetic plugin (no game data): a fighter whose target died
//! says CombatToNormal, never CombatToLost; one whose target got away says CombatToLost,
//! then LostToNormal (docs/spec-notes/combat-dialogue.md §5, docs/design/alert.md).

use crate::common;

#[path = "combat_transitions/under_fire.rs"]
mod under_fire;

#[path = "combat_transitions/start_combat.rs"]
mod start_combat;

#[path = "combat_transitions/unloaded_search.rs"]
mod unloaded_search;

#[path = "combat_transitions/waited_hour.rs"]
mod waited_hour;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::State;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::data::topic_type;
use fnv_game::detection::{Band, Detection};
use fnv_game::functions::Ctx;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::{ArgValue, Value};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const RAIDERS: u32 = 0x900;
const PLAYER_FACTION: u32 = 0x901;
const QUEST: u32 = 0x910;
const RAIDER: u32 = 0x830;
const WATCHMAN: u32 = 0x831;
const CELL: u32 = 0x200;
const SAFE_CELL: u32 = 0x201;
const RAIDER_REF: u32 = 0x320;
const WATCHMAN_REF: u32 = 0x321;

/// The topics, with one line each (line id = topic id + 0x100).
const TOPICS: [(u32, &str, u8); 9] = [
    (0xA00, "CombatToNormal", topic_type::DETECTION),
    (0xA01, "CombatToLost", topic_type::DETECTION),
    (0xA02, "LostToNormal", topic_type::DETECTION),
    (0xA03, "LostToCombat", topic_type::DETECTION),
    (0xA04, "AlertToNormal", topic_type::DETECTION),
    (0xA05, "KOed", topic_type::COMBAT),
    (0xA06, "Wake", topic_type::COMBAT),
    (0xA07, "Death", topic_type::COMBAT),
    (0xA08, "DeathResponse", topic_type::COMBAT),
];

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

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
    sub(b"SNAM", [u32b(faction), vec![0, 0, 0, 0]].concat())
}

/// AIDT: Aggressive (attacks enemies on sight).
fn aidt() -> fnv_esm::raw::Subrecord {
    sub(b"AIDT", vec![1, 4, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
}

fn topic(id: u32, edid: &str, ty: u8) -> Vec<u8> {
    let dial = record(b"DIAL", 0, id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![ty, 0])]);
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let info = record(
        b"INFO",
        0,
        id + 0x100,
        &[
            sub(b"DATA", vec![ty, 0, 0, 0]),
            sub(b"QSTI", u32b(QUEST)),
            sub(b"TRDT", trdt),
            sub(b"NAM1", z(edid)),
            sub(b"NAM2", z("")),
            sub(b"NAM3", z("")),
            sub(b"NEXT", vec![]),
        ],
    );
    [dial, group(id.to_le_bytes(), 7, &info)].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let factions = [
        record(b"FACT", 0, RAIDERS, &[sub(b"EDID", z("Raiders")), sub(b"XNAM", [u32b(PLAYER_FACTION), 0i32.to_le_bytes().to_vec(), u32b(1)].concat())]),
        record(b"FACT", 0, PLAYER_FACTION, &[sub(b"EDID", z("PlayerFaction"))]),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), acbs(), snam(PLAYER_FACTION)]),
        record(b"NPC_", 0, RAIDER, &[sub(b"EDID", z("Raider")), acbs(), snam(RAIDERS), aidt()]),
        record(b"NPC_", 0, WATCHMAN, &[sub(b"EDID", z("Watchman")), acbs(), snam(PLAYER_FACTION), aidt()]),
    ]
    .concat();
    let quest = record(b"QUST", 0, QUEST, &[sub(b"EDID", z("GenericCombat")), sub(b"DATA", [vec![1, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat())]);
    let dial: Vec<u8> = TOPICS.iter().flat_map(|&(id, edid, ty)| topic(id, edid, ty)).collect();
    let placed = |id: u32, base: u32, x: f32| {
        let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        record(b"ACHR", 0, id, &[sub(b"NAME", u32b(base)), sub(b"DATA", data)])
    };
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("FightCell"))]);
    let safe = record(b"CELL", 0, SAFE_CELL, &[sub(b"EDID", z("SafeCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[placed(RAIDER_REF, RAIDER, 0.0), placed(WATCHMAN_REF, WATCHMAN, 500.0)].concat()));
    [
        tes4(),
        top(b"FACT", &factions),
        top(b"NPC_", &npcs),
        top(b"QUST", &quest),
        top(b"DIAL", &dial),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children, safe].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    fixture_with_gmsts(&[])
}

fn fixture_with_gmsts(settings: &[(&str, Vec<u8>)]) -> Fixture {
    let mut bytes = plugin_bytes();
    let gmsts: Vec<u8> = settings.iter().enumerate().flat_map(|(i, (name, value))| {
        record(b"GMST", 0, 0xD00 + i as u32, &[sub(b"EDID", z(name)), sub(b"DATA", value.clone())])
    }).collect();
    bytes.extend(top(b"GMST", &gmsts));
    let plugins = vec![Plugin::parse(&bytes, "Fight.esm".into()).unwrap()];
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
    g.player_entered(Some(FormId(CELL)));
    g
}

fn seen(band: Band) -> Detection {
    Detection { value: if band == Band::Detected { 5.0 } else { -50.0 }, band, ..Detection::default() }
}

/// `actor` detects `target` and settles into Combat; the lines and changes so far are
/// cleared.
fn fight(g: &mut Game, actor: FormId, target: FormId) {
    g.observe_threat(actor, target, &seen(Band::Detected), [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Combat, "{actor:?} fights {target:?}");
    g.awareness.barks.clear();
    g.awareness.changes.clear();
    g.speech.clear();
}

/// The Detection topics `actor` said a line of since the last call.
fn said(g: &mut Game, actor: FormId) -> Vec<&'static str> {
    let barks = std::mem::take(&mut g.awareness.barks);
    barks.into_iter().filter(|b| b.1 == actor && b.2.is_some()).map(|b| b.0).collect()
}

fn line_of(f: &Fixture, edid: &str) -> FormId {
    let t = TOPICS.iter().find(|t| t.1 == edid).expect("a test topic");
    let line = FormId(t.0 + 0x100);
    assert!(f.data.infos.contains_key(&line), "the {edid} line is loaded");
    line
}

#[test]
fn a_fighter_whose_target_the_player_died_says_combat_to_normal() {
    // Combat → Normal "whenever I have no targets in my combat list (i.e. they're all
    // dead …)" [documented: GECK wiki Category:Detection]: the owner's report of todo 6
    // item 1 (Violet after the player died).
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    fight(&mut g, raider, FormId::PLAYER_REF);
    assert!(g.kill(FormId::PLAYER_REF, Some(raider)));
    // The engine measures nobody this time (the death camera, or tdetect): the dead
    // player is forgotten all the same.
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Normal);
    assert_eq!(said(&mut g, raider), vec!["CombatToNormal"]);
    let c = g.awareness.take_changes();
    assert!(c.iter().any(|c| c.actor == raider && c.from == State::Combat && c.to == State::Normal), "{c:?}");
    assert!(g.speech.iter().any(|s| s.speaker == raider && s.info == line_of(&f, "CombatToNormal")));
    // Nothing more: no Lost line however long it waits.
    g.speech.clear();
    for _ in 0..40 {
        g.time += 1.0;
        g.settle_awareness();
    }
    assert!(said(&mut g, raider).is_empty());
    assert!(g.awareness.take_changes().iter().all(|c| c.actor != raider), "no change after Normal");
}

#[test]
fn a_dead_player_still_measured_ends_the_fight_the_same_way() {
    // The engine measures the dead player again: no longer a threat (would_attack), the
    // same CombatToNormal.
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    fight(&mut g, raider, FormId::PLAYER_REF);
    assert!(g.kill(FormId::PLAYER_REF, Some(raider)));
    g.observe_threat(raider, FormId::PLAYER_REF, &seen(Band::Detected), [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(said(&mut g, raider), vec!["CombatToNormal"]);
}

#[test]
fn a_fighter_whose_npc_target_died_says_combat_to_normal() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    fight(&mut g, raider, watchman);
    assert!(g.kill(watchman, Some(raider)));
    g.speech.clear();
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Normal);
    assert_eq!(said(&mut g, raider), vec!["CombatToNormal"]);
}

#[test]
fn a_fighter_whose_living_target_got_away_says_combat_to_lost_then_lost_to_normal() {
    // [design, #2010; documented: GECK wiki Combat Search] Lost ends after completed
    // searches, and says the transition lines (docs/design/alert.md §2).
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    two_searches(&mut g);
    fight(&mut g, raider, FormId::PLAYER_REF);
    let mut topics = Vec::new();
    for _ in 0..60 {
        g.time += 1.0;
        g.observe_threat(raider, FormId::PLAYER_REF, &seen(Band::Hidden), [3000.0, 0.0, 0.0]);
        g.settle_awareness();
        topics.extend(said(&mut g, raider));
        g.speech.clear();
        if g.awareness.state(raider) == State::Lost && [35.0, 50.0].contains(&g.time) {
            g.searched_once(raider, FormId::PLAYER_REF);
        }
    }
    assert_eq!(topics, vec!["CombatToLost", "LostToNormal"]);
    assert_eq!(g.awareness.state(raider), State::Normal);
}

#[test]
fn a_lost_fighter_that_sees_its_target_again_says_lost_to_combat() {
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    fight(&mut g, raider, FormId::PLAYER_REF);
    for _ in 0..fnv_game::awareness::Timers::default().lost as usize {
        g.time += 1.0;
        g.observe_threat(raider, FormId::PLAYER_REF, &seen(Band::Hidden), [3000.0, 0.0, 0.0]);
        g.settle_awareness();
    }
    assert_eq!(g.awareness.state(raider), State::Lost);
    assert_eq!(said(&mut g, raider), vec!["CombatToLost"]);
    g.speech.clear();
    g.time += 1.0;
    g.observe_threat(raider, FormId::PLAYER_REF, &seen(Band::Detected), [200.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(said(&mut g, raider), vec!["LostToCombat"]);
}

#[test]
fn a_knocked_out_actor_says_koed_and_wake_when_it_gets_up() {
    // KOed: "loses all their fatigue points and becomes unconscious"; Wake: "wakes from
    // unconsciousness" [documented: GECK wiki Combat Tab].
    use fnv_game::unconscious::{Cause, FATIGUE_DOWN};
    let f = fixture();
    let mut g = game(&f);
    let watchman = FormId(WATCHMAN_REF);
    assert!(g.knock_out(watchman, Cause::Fatigue, Some(FormId(RAIDER_REF))));
    assert!(g.combat_lines.said.iter().any(|s| s.0 == "KOed" && s.1 == watchman && s.2 == Some(line_of(&f, "KOed"))));
    g.combat_lines.said.clear();
    g.speech.clear();
    g.time += FATIGUE_DOWN + 1.0;
    assert_eq!(g.tick_knockouts(0.0), vec![watchman]);
    assert_eq!(g.combat_lines.said, vec![("Wake", watchman, Some(line_of(&f, "Wake")))]);
}

#[test]
fn a_death_line_cut_after_one_cry_ends_early_and_brings_its_answer_forward() {
    // #1539: the engine plays one cry of a long generic death file and tells the game the
    // line ends with it (`Game::cut_line_after`).
    use fnv_game::combat_lines::Due;
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    assert!(g.kill(raider, Some(FormId::PLAYER_REF)));
    let death = line_of(&f, "Death");
    let remaining = |g: &Game| g.speech.iter().find(|s| s.speaker == raider).map(|s| (s.info, s.remaining));
    let (info, before) = remaining(&g).expect("the raider says its Death line");
    assert_eq!(info, death);
    let cut = before / 4.0;
    g.combat_lines.responses.push(Due { at: g.time + before, who: watchman, about: raider, topic: "DeathResponse" });
    g.combat_lines.responses.push(Due { at: g.time + 3.0, who: raider, about: watchman, topic: "DeathResponse" });
    // Another line, or a longer length: nothing changes.
    g.cut_line_after(raider, line_of(&f, "Wake"), cut);
    g.cut_line_after(raider, death, before + 1.0);
    assert_eq!(remaining(&g), Some((death, before)));
    g.cut_line_after(raider, death, cut);
    assert_eq!(remaining(&g), Some((death, cut)));
    assert!((g.combat_lines.responses[0].at - (g.time + cut)).abs() < 1e-9, "the answer comes when the cry ends");
    assert_eq!(g.combat_lines.responses[1].at, g.time + 3.0, "an answer about someone else stays");
}

#[test]
fn a_dead_actors_scripted_say_is_refused_but_for_the_death_topic() {
    // #7075: an actor is dead when its OnDeath runs, so a Say there on itself goes through
    // `Game::say_by_script` with the actor dead. A Death line goes on after its speaker
    // died, and is said; any other topic's line would be cut the next frame, and is
    // refused up front.
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    assert!(g.kill(raider, Some(FormId::PLAYER_REF)));
    g.speech.clear();
    let topic = |edid: &str| FormId(TOPICS.iter().find(|t| t.1 == edid).expect("a test topic").0);
    let from = g.events.len();
    assert_eq!(g.say_by_script(raider, None, topic("Wake"), false), None);
    assert!(!g.events[from..].iter().any(|e| matches!(e.kind, fnv_game::trace::EventKind::LineStarted { .. })), "no line starts");
    let death = line_of(&f, "Death");
    assert_eq!(g.say_by_script(raider, None, topic("Death"), false), Some(death));
    g.tick();
    assert!(g.speech.iter().any(|s| s.speaker == raider && s.info == death), "the Death line goes on");
}

#[test]
fn death_responses_wait_for_each_other() {
    // #2156 (owner's playtest 2026-11-11): a DeathResponse was said after every death.
    // One is said, then none for DEATH_RESPONSE_SECONDS, whoever would say it.
    use fnv_game::combat_lines::{Due, DEATH_RESPONSE_SECONDS};
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    let answer = line_of(&f, "DeathResponse");
    let said = |g: &Game| g.combat_lines.said.iter().filter(|s| *s == &("DeathResponse", watchman, Some(answer))).count();
    let due = |g: &mut Game| {
        g.speech.clear();
        let at = g.time;
        g.combat_lines.responses.push(Due { at, who: watchman, about: raider, topic: "DeathResponse" });
        g.tick();
    };
    due(&mut g);
    assert_eq!(said(&g), 1, "the first death is answered");
    due(&mut g);
    assert_eq!(said(&g), 1, "a death soon after is answered by nobody");
    assert!(g.combat_lines.responses.is_empty(), "and its answer does not wait: it is dropped");
    g.time += DEATH_RESPONSE_SECONDS;
    due(&mut g);
    assert_eq!(said(&g), 2, "once the wait is over a death is answered again");
}

#[test]
fn a_fight_survives_a_save_and_load() {
    // #971: whoever fought before a save still fights after the load, at the same target,
    // and IsInCombat on the player reads 1 before any detection round has measured again
    // (headless runs never measure; the engine's first script frame comes before it).
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    fight(&mut g, raider, FormId::PLAYER_REF);
    g.start_combat(watchman, raider);
    assert!(g.awareness.hunted(FormId::PLAYER_REF));
    let snap = g.snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let back: fnv_game::game::GameSnapshot = serde_json::from_str(&json).unwrap();
    let world = World::restore(&f.forms, &f.refs, &back.sim).unwrap();
    let mut h = fnv_extender::restore(&f.data, world, g.cfg, &back).unwrap();
    assert_eq!(h.awareness.actors, g.awareness.actors, "states, lists and targets fought");
    assert_eq!(h.awareness.forced, g.awareness.forced, "StartCombat's pair");
    assert_eq!(h.awareness.state(raider), State::Combat);
    assert_eq!(h.awareness.state(watchman), State::Combat);
    assert!(h.awareness.hunted(FormId::PLAYER_REF), "the player is still a target");
    assert_eq!(h.combat_target_of(raider), Some(FormId::PLAYER_REF));
    assert_eq!(h.combat_target_of(watchman), Some(raider));
    // A settle with nobody measured goes on as it would have without the load.
    g.settle_awareness();
    h.settle_awareness();
    assert_eq!(h.awareness.state(raider), g.awareness.state(raider));
    // A save with nobody fighting writes no awareness, and an older save without the
    // fields still loads with nobody fighting.
    let calm = game(&f).snapshot();
    let calm_json = serde_json::to_value(&calm).unwrap();
    assert!(calm_json.get("awareness").is_none() && calm_json.get("forced_combat").is_none());
    let mut old = serde_json::to_value(&snap).unwrap();
    old.as_object_mut().unwrap().remove("awareness");
    old.as_object_mut().unwrap().remove("forced_combat");
    let old: fnv_game::game::GameSnapshot = serde_json::from_value(old).unwrap();
    let world = World::restore(&f.forms, &f.refs, &old.sim).unwrap();
    let o = fnv_extender::restore(&f.data, world, GameConfig::default(), &old).unwrap();
    assert!(!o.awareness.hunted(FormId::PLAYER_REF));
}

// ---- what scripts read of a fight (#2121) ----------------------------------------------

const IS_IN_COMBAT: u16 = 0x1121;
const SET_ALERT: u16 = 0x105A;
const GET_IS_ALERTED: u16 = 0x105B;
const GET_COMBAT_TARGET: u16 = 0x10E8;
const GET_CURRENT_AI_PACKAGE: u16 = 0x106E;
const GET_CURRENT_AI_PROCEDURE: u16 = 0x108F;
const STOP_COMBAT: u16 = 0x1017;
const GET_IS_REFERENCE: u16 = 0x1088;

/// A script function on `on`, its value as a number (a reference: its FormID).
fn call(g: &mut Game, op: u16, on: FormId, args: &[ArgValue]) -> f64 {
    let ctx = Ctx { unit: "test".into(), opcode: op, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    match g.call_function(&ctx, args) {
        Value::Num(x) => x,
        Value::Ref(f) => f as f64,
    }
}

fn num(x: f64) -> [ArgValue; 1] {
    [ArgValue::Value(Value::Num(x))]
}

fn target(g: &mut Game, on: FormId) -> f64 {
    call(g, GET_COMBAT_TARGET, on, &[])
}

fn cond(function: u16, run_on: RunOn, params: Vec<ArgValue>, rhs: f64, or: bool) -> Condition {
    Condition { cmp: Cmp::Eq, or, run_on, function: function - 0x1000, params, rhs: Operand::Value(rhs) }
}

/// Idle gates written for the test in the shape of the creatures' combat idles (fnv-game
/// `idles.rs`, `creature_combat_idles_are_gated_by_get_is_alerted_alone_or_or_joined`):
/// GetIsAlerted == 1 alone, and GetIsAlerted == 1 OR procedure 13 OR procedure 16.
fn idle_gates(g: &mut Game, on: FormId) -> (bool, bool) {
    let alone = [cond(GET_IS_ALERTED, RunOn::Subject, vec![], 1.0, false)];
    let or_fight = [cond(GET_IS_ALERTED, RunOn::Subject, vec![], 1.0, true), cond(GET_CURRENT_AI_PROCEDURE, RunOn::Subject, vec![], 13.0, true), cond(GET_CURRENT_AI_PROCEDURE, RunOn::Subject, vec![], 16.0, false)];
    (g.conditions_pass(&alone, Some(on), None, "test"), g.conditions_pass(&or_fight, Some(on), None, "test"))
}

/// A condition run on the subject's combat target: it is the player.
fn target_is_player(g: &mut Game, on: FormId) -> bool {
    let c = [cond(GET_IS_REFERENCE, RunOn::CombatTarget, vec![ArgValue::Value(Value::Ref(FormId::PLAYER_REF.0))], 1.0, false)];
    g.conditions_pass(&c, Some(on), None, "test")
}

/// One second on, `actor` measuring `who` hidden 3,000 units off.
fn hidden_round(g: &mut Game, actor: FormId, who: FormId) {
    g.time += 1.0;
    g.observe_threat(actor, who, &seen(Band::Hidden), [3000.0, 0.0, 0.0]);
    g.settle_awareness();
}

/// Hidden rounds until `actor` is Lost (at most 20).
fn until_lost(g: &mut Game, actor: FormId, who: FormId) {
    for _ in 0..20 {
        if g.awareness.state(actor) == State::Lost {
            break;
        }
        hidden_round(g, actor, who);
    }
    assert_eq!(g.awareness.state(actor), State::Lost);
}

// [design, #2010] Synthetic fixture chooses the captured load order's two shares.
fn two_searches(g: &mut Game) {
    g.awareness.tactics.settings = Some(fnv_game::combat_group::GroupSettings { remove_search_count: 2, ..Default::default() });
}

#[test]
fn lost_search_retains_hidden_target_at_twenty_and_thirty_seconds_until_two_shares_finish() {
    let f = fixture();
    let mut g = game(&f);
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    two_searches(&mut g);
    fight(&mut g, actor, player);
    until_lost(&mut g, actor, player);
    let lost_at = g.time;
    for elapsed in 1..=30 {
        hidden_round(&mut g, actor, player);
        assert_eq!(g.awareness.state(actor), State::Lost, "{elapsed} s of searching");
        assert!(g.awareness.get(actor).unwrap().targets.contains_key(&player));
        assert_eq!(target(&mut g, actor), player.0 as f64);
    }
    assert_eq!(g.time, lost_at + 30.0);
    assert!(!g.searched_once(actor, player));
    hidden_round(&mut g, actor, player);
    assert_eq!(g.awareness.state(actor), State::Lost);
    assert!(g.searched_once(actor, player));
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Normal);
    assert_eq!(target(&mut g, actor), 0.0);
}

#[test]
fn lost_party_waits_for_every_members_two_complete_shares() {
    let f = fixture();
    let mut g = game(&f);
    let (actor, mate, player) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF), FormId::PLAYER_REF);
    two_searches(&mut g);
    // [design: synthetic fixture] Put the second actor in the raiders' faction.
    let factions = &mut g.extra.entry(mate).or_default().factions;
    factions.insert(FormId(PLAYER_FACTION), -1);
    factions.insert(FormId(RAIDERS), 0);
    fight(&mut g, actor, player);
    fight(&mut g, mate, player);
    for id in [actor, mate] {
        let a = g.awareness.actors.get_mut(&id).unwrap();
        a.targets.get_mut(&player).unwrap().band = Band::Hidden;
    }
    g.time += fnv_game::awareness::Timers::default().lost;
    g.settle_awareness();
    assert_eq!(g.search_party(actor, player).1, 2);
    assert!(!g.searched_once(actor, player));
    assert!(!g.searched_once(actor, player));
    assert!(!g.searched_once(mate, player));
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Lost);
    assert_eq!(g.awareness.state(mate), State::Lost);
    assert!(g.searched_once(mate, player));
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Normal);
    assert_eq!(g.awareness.state(mate), State::Normal);
}

#[test]
fn redetection_cancels_lost_search_and_next_loss_starts_with_zero_shares() {
    let f = fixture();
    let mut g = game(&f);
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    two_searches(&mut g);
    fight(&mut g, actor, player);
    until_lost(&mut g, actor, player);
    assert!(!g.searched_once(actor, player));
    g.observe_threat(actor, player, &seen(Band::Detected), [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Combat);
    assert_eq!(g.searches_done(actor, player), 0);
    assert!(!g.awareness.get(actor).unwrap().alarms.iter().any(|a| a.cause == fnv_game::awareness::Cause::LostTarget));
    until_lost(&mut g, actor, player);
    assert!(!g.searched_once(actor, player));
    hidden_round(&mut g, actor, player);
    assert_eq!(g.awareness.state(actor), State::Lost);
    assert!(g.searched_once(actor, player));
}

#[test]
fn completed_lost_shares_wait_until_the_target_is_hidden_without_counting_more() {
    let f = fixture();
    let mut g = game(&f);
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    two_searches(&mut g);
    fight(&mut g, actor, player);
    until_lost(&mut g, actor, player);
    g.observe_threat(actor, player, &Detection { value: -10.0, band: Band::Noticed, ..Default::default() }, [100.0, 0.0, 0.0]);
    assert!(!g.searched_once(actor, player));
    assert!(!g.searched_once(actor, player));
    assert!(!g.searched_once(actor, player));
    assert_eq!(g.searches_done(actor, player), 2);
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Lost);
    hidden_round(&mut g, actor, player);
    assert!(g.searched_once(actor, player));
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Normal);
}

#[test]
fn a_stalled_lost_search_expires_but_a_completed_share_renews_the_bound() {
    use fnv_game::awareness::LOST_SEARCH_STALL_SECONDS;
    let f = fixture();
    for progress in [false, true] {
        let mut g = game(&f);
        let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
        two_searches(&mut g);
        fight(&mut g, actor, player);
        until_lost(&mut g, actor, player);
        let lost_at = g.time;
        g.time = lost_at + LOST_SEARCH_STALL_SECONDS - 1.0;
        if progress {
            assert!(!g.searched_once(actor, player));
        }
        g.time = lost_at + LOST_SEARCH_STALL_SECONDS;
        g.settle_awareness();
        assert_eq!(g.awareness.state(actor), if progress { State::Lost } else { State::Normal });
        if progress {
            g.time += LOST_SEARCH_STALL_SECONDS - 1.0;
            g.settle_awareness();
            assert_eq!(g.awareness.state(actor), State::Normal);
        }
    }
}

#[test]
fn detection_timers_and_search_count_read_the_load_orders_gmsts() {
    use fnv_game::awareness::{Cause, EventType, Timers};
    let f = fixture_with_gmsts(&[
        ("fCombatDetectionLostTime", 40f32.to_le_bytes().to_vec()),
        ("fCombatTargetLostRemoveTime", 3f32.to_le_bytes().to_vec()),
        ("fDetectionEventExpireTime", 7f32.to_le_bytes().to_vec()),
        ("iCombatTargetLostRemoveSearchCount", 2i32.to_le_bytes().to_vec()),
    ]);
    let mut g = game(&f);
    let t = Timers::read(&g);
    assert_eq!((t.lost, t.forget_target), (40.0, 3.0));
    assert_eq!(g.group_settings().remove_search_count, 2);
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    fight(&mut g, actor, player);
    for _ in 0..39 {
        hidden_round(&mut g, actor, player);
        assert_eq!(g.awareness.state(actor), State::Combat);
        assert!(g.awareness.get(actor).unwrap().targets.contains_key(&player), "short forget timer must not preempt Lost");
    }
    hidden_round(&mut g, actor, player);
    assert_eq!(g.awareness.state(actor), State::Lost);
    let a = g.awareness.actors.get_mut(&actor).unwrap();
    a.alarm(player, [0.0; 3], 1.0, Cause::Event(EventType::Bullet), g.time, &t);
    assert_eq!(a.alarms.iter().find(|a| a.cause == Cause::Event(EventType::Bullet)).unwrap().expires, g.time + t.alarm, "fDetectionEventExpireTime is not the alarm's length");
}

#[test]
fn an_alarmer_that_heard_an_event_stays_in_its_partys_search_past_the_event_setting() {
    // Smoke `group-search` (#2010 regression): Cook-Cook heard the player's shot, alarmed
    // the camp and searched with it; with heard-event alarms cut to the load order's
    // fDetectionEventExpireTime (10 in the #2010 capture) he went Normal at 12 s, before the
    // camp's first shares, and the party shrank. A heard event's alarm lasts the alarm
    // timer like every other non-Lost alarm [design: `Awareness::alarm`].
    use fnv_game::awareness::{DetectionEvent, EventType, Timers};
    let f = fixture_with_gmsts(&[("fDetectionEventExpireTime", 10f32.to_le_bytes().to_vec())]);
    let mut g = game(&f);
    let (alarmer, mate, player) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF), FormId::PLAYER_REF);
    // [design: synthetic fixture] Put the second actor in the raiders' faction.
    let factions = &mut g.extra.entry(mate).or_default().factions;
    factions.insert(FormId(PLAYER_FACTION), -1);
    factions.insert(FormId(RAIDERS), 0);
    let shot = DetectionEvent { owner: player, at: [2000.0, 0.0, 0.0], level: 50.0, kind: EventType::Bullet };
    let heard = Detection { value: -10.0, band: Band::Noticed, ..Detection::default() };
    assert!(g.hear_event(alarmer, &shot, &heard));
    // The mate is called about the player (a noticed alarm of its own).
    g.observe_threat(mate, player, &heard, [1500.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!((g.awareness.state(alarmer), g.awareness.state(mate)), (State::Alert, State::Alert));
    let t = Timers::read(&g);
    let start = g.time;
    // Past the event setting, before the alarm timer: both still search, as one party.
    g.time = start + 12.0;
    g.settle_awareness();
    assert_eq!(g.awareness.state(alarmer), State::Alert, "the alarmer still searches 12 s after the shot");
    assert_eq!(g.search_party(mate, player).1, 2, "the party still counts the alarmer");
    // The alarm timer ends it.
    g.time = start + t.alarm;
    g.settle_awareness();
    assert_eq!(g.awareness.state(alarmer), State::Normal);
}

#[test]
fn an_actor_with_its_ai_off_hears_no_event() {
    // #7363: SetActorsAI 0, "will not process packages, detection, Havok or animation"
    // [documented: GECK wiki SetActorsAI]: a shot it would hear leaves it Normal.
    use fnv_game::awareness::{DetectionEvent, EventType};
    let f = fixture_with_gmsts(&[]);
    let mut g = game(&f);
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    let shot = DetectionEvent { owner: player, at: [2000.0, 0.0, 0.0], level: 50.0, kind: EventType::Bullet };
    let heard = Detection { value: -10.0, band: Band::Noticed, ..Detection::default() };
    g.extra.entry(actor).or_default().ai_off = true;
    assert!(!g.hear_event(actor, &shot, &heard));
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Normal);
    // AI back on: it hears it.
    g.extra.entry(actor).or_default().ai_off = false;
    assert!(g.hear_event(actor, &shot, &heard));
    // ToggleActorsAI (`tai`) turns everyone's off.
    g.toggles.actors_ai_off = true;
    assert!(!g.hear_event(actor, &shot, &heard));
}

#[test]
fn an_events_owner_sneaks_by_its_own_state() {
    // #7363 [design]: a sneaking NPC's event is measured as sneaking, as the player's is;
    // the player by its own sneak state (`Game::sneaks` does not answer for it).
    let f = fixture_with_gmsts(&[]);
    let mut g = game(&f);
    let npc = FormId(RAIDER_REF);
    assert!(g.event_owner_sneaks(FormId::PLAYER_REF, true));
    assert!(!g.event_owner_sneaks(FormId::PLAYER_REF, false));
    assert!(!g.event_owner_sneaks(npc, true), "the player's sneaking is not the NPC's");
    g.extra.entry(npc).or_default().force_sneak = true;
    assert!(g.event_owner_sneaks(npc, false));
}

#[test]
fn alert_quick_drop_reads_gmsts_and_leaves_lost_searches_alone() {
    use fnv_game::awareness::Timers;
    let (actor, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);

    // 1. Default built-in values (10 s remove within 20 s max).
    let f_default = fixture();
    let mut g_def = game(&f_default);
    let t_def = Timers::read(&g_def);
    assert_eq!((t_def.search_hidden_remove, t_def.search_hidden_max), (10.0, 20.0));
    g_def.observe_threat(actor, player, &seen(Band::Noticed), [400.0, 0.0, 0.0]);
    g_def.settle_awareness();
    assert_eq!(g_def.awareness.state(actor), State::Alert);
    g_def.time += 4.0;
    g_def.observe_threat(actor, player, &seen(Band::Hidden), [400.0, 0.0, 0.0]);
    g_def.settle_awareness();
    g_def.time += 9.5;
    g_def.settle_awareness();
    assert_eq!(g_def.awareness.state(actor), State::Alert, "still Alert before 10 s");
    g_def.time += 0.5;
    g_def.settle_awareness();
    assert_eq!(g_def.awareness.state(actor), State::Normal, "drops Alert at 10 s");

    // 2. Overridden fCombatSearchTargetHiddenRemoveTime = 3.0 s (as alert_quick_drop_3).
    let f_short = fixture_with_gmsts(&[
        ("fCombatSearchTargetHiddenRemoveTime", 3f32.to_le_bytes().to_vec()),
        ("fCombatSearchTargetHiddenMaxTime", 20f32.to_le_bytes().to_vec()),
    ]);
    let mut g = game(&f_short);
    let t = Timers::read(&g);
    assert_eq!((t.search_hidden_remove, t.search_hidden_max), (3.0, 20.0));
    g.observe_threat(actor, player, &seen(Band::Noticed), [400.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Alert);
    g.time += 4.0;
    g.observe_threat(actor, player, &seen(Band::Hidden), [400.0, 0.0, 0.0]);
    g.settle_awareness();
    g.time += 2.5;
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Alert, "still Alert before 3 s");
    g.time += 0.5;
    g.settle_awareness();
    assert_eq!(g.awareness.state(actor), State::Normal, "drops Alert at 3 s");

    // 3. Previously detected target (Combat -> Lost) ignores search_hidden_remove = 3.0 s.
    let mut g_lost = game(&f_short);
    fight(&mut g_lost, actor, player);
    for _ in 0..14 {
        hidden_round(&mut g_lost, actor, player);
        assert_eq!(g_lost.awareness.state(actor), State::Combat);
    }
    hidden_round(&mut g_lost, actor, player);
    assert_eq!(g_lost.awareness.state(actor), State::Lost);
    for _ in 0..5 {
        hidden_round(&mut g_lost, actor, player);
        assert_eq!(g_lost.awareness.state(actor), State::Lost, "Lost search does not quick-drop at 3 s");
    }
}

#[test]
fn scripts_read_a_plain_fight_through_hidden_and_lost_until_it_ends() {
    // #2121: in the original an actor fighting the player kept IsInCombat 1, the player
    // as its combat target and procedure COMBAT while GetDetected player read 0, and
    // GetIsAlerted read 0 throughout [observed: npc-behaviour-compare.md §11].
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    let player = FormId::PLAYER_REF.0 as f64;
    two_searches(&mut g);
    fight(&mut g, raider, FormId::PLAYER_REF);
    let reads = |g: &mut Game| (call(g, IS_IN_COMBAT, raider, &[]), call(g, GET_IS_ALERTED, raider, &[]), target(g, raider), call(g, GET_CURRENT_AI_PROCEDURE, raider, &[]), call(g, GET_CURRENT_AI_PACKAGE, raider, &[]));
    // Detected, in Combat.
    assert_eq!(reads(&mut g), (1.0, 0.0, player, 13.0, 5.0), "fighting");
    assert!(target_is_player(&mut g, raider), "Run On Combat Target: the player");
    assert_eq!(idle_gates(&mut g, raider), (false, true), "GetIsAlerted alone fails, the procedure-joined gate passes");
    assert!(g.draws_weapon(raider) && g.alert_stance(raider) && !g.is_alerted(raider), "it still draws and stands alerted");
    // Hidden, still in Combat: the target is kept.
    hidden_round(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(g.awareness.state(raider), State::Combat);
    assert_eq!(reads(&mut g), (1.0, 0.0, player, 13.0, 5.0), "hidden, still fighting");
    assert!(target_is_player(&mut g, raider));
    // Lost: our search underneath, a fight to scripts.
    until_lost(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(reads(&mut g), (1.0, 0.0, player, 13.0, 5.0), "Lost reads COMBAT 13 / 5 and keeps the target");
    assert!(target_is_player(&mut g, raider));
    assert_eq!(idle_gates(&mut g, raider), (false, true));
    assert!(g.draws_weapon(raider) && g.alert_stance(raider));
    // [design, #2010] Every second of the two searches keeps the script target.
    let mut ended = false;
    for elapsed in 0..60 {
        if [30, 45].contains(&elapsed) {
            g.searched_once(raider, FormId::PLAYER_REF);
        }
        hidden_round(&mut g, raider, FormId::PLAYER_REF);
        if g.awareness.state(raider) == State::Normal {
            ended = true;
            break;
        }
        assert_eq!(target(&mut g, raider), player, "kept through Lost at {}", g.time);
    }
    assert!(ended, "the fight ends");
    assert_eq!(reads(&mut g), (0.0, 0.0, 0.0, 0.0, 0.0), "back to Normal: nothing (no package in the fixture)");
    assert!(!target_is_player(&mut g, raider));
    assert!(!g.draws_weapon(raider) && !g.alert_stance(raider));
}

#[test]
fn get_is_alerted_follows_set_alert_and_itr_alone() {
    // GetIsAlerted is SetAlert's "purely an animation state" [documented: GECK wiki
    // SetAlert], or ITR's SetAlertNS; a fight neither sets nor clears it (#2121).
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    // Calm, SetAlert 1: alerted, stands and draws so, and the GetIsAlerted gate passes.
    assert_eq!(call(&mut g, GET_IS_ALERTED, watchman, &[]), 0.0);
    call(&mut g, SET_ALERT, watchman, &num(1.0));
    assert_eq!(call(&mut g, GET_IS_ALERTED, watchman, &[]), 1.0);
    assert!(g.alert_stance(watchman) && g.draws_weapon(watchman));
    assert_eq!(idle_gates(&mut g, watchman), (true, true));
    call(&mut g, SET_ALERT, watchman, &num(0.0));
    assert_eq!(call(&mut g, GET_IS_ALERTED, watchman, &[]), 0.0);
    assert!(!g.alert_stance(watchman));
    // ITR's SetAlertNS (no timer).
    g.other.itr.alerts.insert(watchman, None);
    assert_eq!(call(&mut g, GET_IS_ALERTED, watchman, &[]), 1.0);
    g.other.itr.alerts.remove(&watchman);
    // Fighting with SetAlert 1: 1; SetAlert 0 mid-fight: 0, and the fight goes on.
    call(&mut g, SET_ALERT, raider, &num(1.0));
    fight(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(call(&mut g, GET_IS_ALERTED, raider, &[]), 1.0);
    call(&mut g, SET_ALERT, raider, &num(0.0));
    assert_eq!(call(&mut g, GET_IS_ALERTED, raider, &[]), 0.0);
    assert_eq!(g.awareness.state(raider), State::Combat);
    assert!(g.draws_weapon(raider));
}

#[test]
fn a_kept_combat_target_gives_way_to_a_new_one_death_and_stop_combat_and_itr_comes_first() {
    let f = fixture();
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    let player = FormId::PLAYER_REF.0 as f64;
    // Another target detected while the player is hidden: it turns to it.
    let mut g = game(&f);
    fight(&mut g, raider, FormId::PLAYER_REF);
    hidden_round(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(target(&mut g, raider), player);
    g.time += 1.0;
    g.observe_threat(raider, FormId::PLAYER_REF, &seen(Band::Hidden), [3000.0, 0.0, 0.0]);
    g.observe_threat(raider, watchman, &seen(Band::Detected), [500.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(target(&mut g, raider), watchman.0 as f64, "a new detected target replaces the kept one");
    // The kept target dies: let go at once, before the next round forgets it.
    hidden_round(&mut g, raider, watchman);
    assert_eq!(target(&mut g, raider), watchman.0 as f64, "kept while hidden");
    assert!(g.kill(watchman, None));
    assert_eq!(target(&mut g, raider), 0.0, "a dead target is not read");
    g.settle_awareness();
    assert_eq!(target(&mut g, raider), 0.0);

    // StopCombat ends it.
    let mut g = game(&f);
    fight(&mut g, raider, FormId::PLAYER_REF);
    hidden_round(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(target(&mut g, raider), player);
    call(&mut g, STOP_COMBAT, raider, &[]);
    assert_eq!(target(&mut g, raider), 0.0);
    assert_eq!(call(&mut g, GET_CURRENT_AI_PROCEDURE, raider, &[]), 0.0);

    // ITR's ForceCombatTarget comes first, in Combat and in Lost.
    let mut g = game(&f);
    fight(&mut g, raider, FormId::PLAYER_REF);
    g.other.itr2.forced_targets.insert(raider, watchman);
    assert_eq!(target(&mut g, raider), watchman.0 as f64);
    until_lost(&mut g, raider, FormId::PLAYER_REF);
    assert_eq!(target(&mut g, raider), watchman.0 as f64);
    // The combat AI's own target (the reports' snapshot) is as before: none once Lost.
    assert_eq!(g.fighting_target_of(raider), None);
}

#[test]
fn an_alert_actor_that_never_fought_reads_combat_and_no_target() {
    // A never-detected Alert reads COMBAT 5 / 13, as Combat and Lost do, never SEARCH 36 /
    // SEARCH_FOR_ATTACKER 29 [observed: #7391's capture, a LvlFiendGun in Caution].
    let f = fixture();
    let mut g = game(&f);
    let raider = FormId(RAIDER_REF);
    g.observe_threat(raider, FormId::PLAYER_REF, &Detection { value: -10.0, band: Band::Noticed, ..Detection::default() }, [800.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Alert);
    assert_eq!(call(&mut g, GET_CURRENT_AI_PROCEDURE, raider, &[]), 13.0);
    assert_eq!(call(&mut g, GET_CURRENT_AI_PACKAGE, raider, &[]), 5.0);
    assert_eq!(target(&mut g, raider), 0.0);
    assert_eq!(call(&mut g, IS_IN_COMBAT, raider, &[]), 1.0);
    assert!(g.draws_weapon(raider) && g.alert_stance(raider), "it still draws its weapon");
}

/// GetPCDetectionState, as a script reads it.
fn pc_detection_state(g: &mut Game) -> f64 {
    match g.run_query("Begin Function { }\nSetFunctionValue (GetPCDetectionState)\nEnd\n", Default::default()).unwrap() {
        fnv_script::vm::XVal::Num(x) => x,
        other => panic!("GetPCDetectionState: {other:?}"),
    }
}

#[test]
fn get_pc_detection_state_reads_danger_when_a_friend_detects_the_player_more_surely_than_the_enemy() {
    // #7052: the watchman (the player's faction, not fighting) is surer of the player than
    // the raider fighting it; any detector fighting the player makes DANGER (3), not only
    // the highest one.
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman, player) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF), FormId::PLAYER_REF);
    let sure = Detection { value: 50.0, band: Band::Detected, ..Detection::default() };
    g.detection.record(watchman, player, sure, g.time);
    assert_eq!(pc_detection_state(&mut g), 2.0, "detected by a friend alone");
    measured_fight(&mut g, raider, player);
    g.detection.record(watchman, player, sure, g.time);
    assert_eq!(g.combat_target_of(raider), Some(player));
    assert_ne!(g.combat_target_of(watchman), Some(player));
    assert_eq!(g.detection.highest(player).map(|(who, _)| who), Some(watchman), "the friend scores highest");
    assert_eq!(pc_detection_state(&mut g), 3.0, "the raider fighting the player is danger");
}

// ---- targets the engine no longer measures (#3390) ---------------------------------------

/// One engine round `dt` seconds on: `pairs` measured (detector, target, band), the other
/// pairs dropped from the table in time, as `nvforever` detection.rs does; `drawn` are the
/// actors of the loaded area.
fn round(g: &mut Game, dt: f64, drawn: &[FormId], pairs: &[(FormId, FormId, Band)]) {
    g.time += dt;
    g.detection.measures_player = true;
    for &(d, t, band) in pairs {
        g.detection.record(d, t, seen(band), g.time);
        g.observe_threat(d, t, &seen(band), [100.0, 0.0, 0.0]);
    }
    g.detection.forget_older_than(g.time - 1.0);
    g.lose_unmeasured(&drawn.iter().copied().collect());
    g.settle_awareness();
}

/// `actor` fights `target`, the pair measured in an engine round.
fn measured_fight(g: &mut Game, actor: FormId, target: FormId) {
    round(g, 0.0, &[actor], &[(actor, target, Band::Detected)]);
    assert_eq!(g.awareness.state(actor), State::Combat, "{actor:?} fights {target:?}");
    g.awareness.barks.clear();
    g.awareness.changes.clear();
    g.speech.clear();
}

/// Whether `actor` fights the player as the sneak word's [DANGER] reads it
/// (`nvf_play::hud::sneak_now`).
fn danger(g: &Game, actor: FormId) -> bool {
    g.awareness.get(actor).is_some_and(|a| a.state == State::Combat && a.combat_target().is_some_and(|(t, _)| t == FormId::PLAYER_REF))
}

#[test]
fn an_enemy_left_in_an_unloaded_cell_loses_the_player_and_goes_back_to_normal() {
    // #3390: the raider's cell unloads (it is drawn no more, no pair of it is measured).
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    measured_fight(&mut g, raider, player);
    assert!(danger(&g, raider));
    let mut topics = Vec::new();
    let mut states = vec![State::Combat];
    for s in 1..=40 {
        round(&mut g, 1.0, &[], &[]);
        assert!(s < 2 || !danger(&g, raider), "{s} s: no [DANGER]");
        topics.extend(said(&mut g, raider));
        g.speech.clear();
        let state = g.awareness.state(raider);
        if states.last() != Some(&state) {
            states.push(state);
        }
        // fCombatDetectionLostTime (15) without detecting it, then given up once hidden for
        // fCombatTargetLostRemoveTime (30): nobody carries its search out there.
        let t = fnv_game::awareness::Timers::default();
        assert_eq!(state == State::Combat, f64::from(s) < t.lost, "{s} s: {state:?}");
        assert_eq!(state == State::Normal, f64::from(s) >= 2.0 + t.forget_target, "{s} s: {state:?}");
    }
    assert_eq!(states, vec![State::Combat, State::Lost, State::Normal]);
    assert_eq!(topics, vec!["CombatToLost", "LostToNormal"]);
    assert!(!g.awareness.hunted(player));
    assert_eq!(target(&mut g, raider), 0.0);
    // Met again, it fights again.
    round(&mut g, 1.0, &[raider], &[(raider, player, Band::Detected)]);
    assert!(danger(&g, raider));
}

#[test]
fn an_enemy_out_of_reach_searches_as_for_any_lost_target() {
    // #3390, the same cell: still drawn, only the pair is out of reach. Its Lost search is
    // the AI's to carry out: it ends with the shares, not with the forget timer.
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    two_searches(&mut g);
    measured_fight(&mut g, raider, player);
    for s in 1..=60 {
        round(&mut g, 1.0, &[raider], &[]);
        assert!(s < 2 || !danger(&g, raider), "{s} s: no [DANGER]");
        assert_eq!(g.awareness.state(raider), if f64::from(s) < 15.0 { State::Combat } else { State::Lost }, "{s} s");
    }
    assert!(!g.searched_once(raider, player));
    assert!(g.searched_once(raider, player));
    round(&mut g, 1.0, &[raider], &[]);
    assert_eq!(g.awareness.state(raider), State::Normal);
}

#[test]
fn a_noticed_target_no_longer_measured_does_not_hold_the_search_open() {
    // Last measured noticed, not detected: not hidden either, so it kept Lost from ending.
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    measured_fight(&mut g, raider, player);
    round(&mut g, 1.0, &[raider], &[(raider, player, Band::Noticed)]);
    for _ in 0..40 {
        round(&mut g, 1.0, &[], &[]);
    }
    assert_eq!(g.awareness.state(raider), State::Normal);
}

#[test]
fn measured_fights_do_not_flicker() {
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    measured_fight(&mut g, raider, player);
    // Rounds come at 0.25 s; a slow one, or one that misses the pair, changes nothing.
    for dt in [0.25, 0.25, 0.9, 0.25, 5.0] {
        round(&mut g, dt, &[raider], &[(raider, player, Band::Detected)]);
        assert!(danger(&g, raider), "{dt}");
        round(&mut g, 0.25, &[raider], &[]);
        assert!(danger(&g, raider), "a round without the pair after {dt}");
    }
    // A menu: the clock stands, however many rounds run.
    for _ in 0..100 {
        round(&mut g, 0.0, &[], &[]);
    }
    assert!(danger(&g, raider));
    // A few seconds out of the rounds (a body not drawn yet): hidden, and at once detected
    // again with no change of state.
    for _ in 0..5 {
        round(&mut g, 1.0, &[], &[]);
    }
    round(&mut g, 1.0, &[raider], &[(raider, player, Band::Detected)]);
    assert!(danger(&g, raider));
    assert!(g.awareness.changes.is_empty(), "{:?}", g.awareness.changes);
}

#[test]
fn a_scripts_target_is_held_until_it_is_measured() {
    // StartCombat on actors that are not loaded, or beyond reach of each other: the fight
    // waits for them to be measured; once it has been, it can be lost like any other.
    let f = fixture();
    let mut g = game(&f);
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    g.start_combat(watchman, raider);
    for _ in 0..400 {
        round(&mut g, 1.0, &[], &[]);
    }
    assert_eq!(g.awareness.state(watchman), State::Combat);
    assert_eq!(g.fighting_target_of(watchman), Some(raider));
    // Through a save too.
    let json = serde_json::to_string(&g.snapshot()).unwrap();
    let back: fnv_game::game::GameSnapshot = serde_json::from_str(&json).unwrap();
    let mut h = fnv_extender::restore(&f.data, World::restore(&f.forms, &f.refs, &back.sim).unwrap(), g.cfg, &back).unwrap();
    for _ in 0..40 {
        round(&mut h, 1.0, &[], &[]);
    }
    assert_eq!(h.fighting_target_of(watchman), Some(raider));
    // Measured once, then left behind: NPC against NPC, both out of the loaded area.
    round(&mut g, 1.0, &[raider, watchman], &[(watchman, raider, Band::Detected)]);
    for _ in 0..40 {
        round(&mut g, 1.0, &[], &[]);
    }
    assert_eq!(g.awareness.state(watchman), State::Normal);
    // StartCombat again holds it again.
    g.start_combat(watchman, raider);
    for _ in 0..40 {
        round(&mut g, 1.0, &[], &[]);
    }
    assert_eq!(g.fighting_target_of(watchman), Some(raider));
}

#[test]
fn a_save_made_with_an_enemy_left_behind_recovers() {
    let f = fixture();
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    // By its records, and set on the player by a script: measured, then left behind.
    for scripted in [false, true] {
        let mut g = game(&f);
        if scripted {
            g.start_combat(raider, player);
        }
        fight(&mut g, raider, player);
        g.time += 1000.0;
        let mut h = reloaded(&f, &g, true);
        assert!(danger(&h, raider));
        for _ in 0..40 {
            round(&mut h, 1.0, &[], &[]);
        }
        assert_eq!(h.awareness.state(raider), State::Normal, "scripted: {scripted}");
    }
}

/// `g` saved and loaded, the save as a build before #3390 wrote it when `old`.
fn reloaded<'a>(f: &'a Fixture, g: &Game, old: bool) -> Game<'a> {
    let mut json = serde_json::to_value(g.snapshot()).unwrap();
    let field = json.as_object_mut().unwrap();
    assert_eq!(field.contains_key("scripted_combat"), field.contains_key("forced_combat"));
    if old {
        field.remove("scripted_combat");
    }
    let back: fnv_game::game::GameSnapshot = serde_json::from_value(json).unwrap();
    fnv_extender::restore(&f.data, World::restore(&f.forms, &f.refs, &back.sim).unwrap(), g.cfg, &back).unwrap()
}

#[test]
fn an_old_save_keeps_a_scripts_fight_not_measured_yet() {
    // Saved between StartCombat on two unloaded actors and their first measurement, by a
    // build that did not write which targets were not measured yet.
    let f = fixture();
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    let mut g = game(&f);
    g.start_combat(watchman, raider);
    g.start_combat(raider, watchman);
    for _ in 0..40 {
        round(&mut g, 1.0, &[], &[]);
    }
    let mut h = reloaded(&f, &g, true);
    for _ in 0..40 {
        round(&mut h, 1.0, &[], &[]);
    }
    assert_eq!(h.fighting_target_of(watchman), Some(raider));
    assert_eq!(h.fighting_target_of(raider), Some(watchman));
    // Once measured they can be lost, as in a game that was not loaded.
    round(&mut h, 1.0, &[raider, watchman], &[(watchman, raider, Band::Detected)]);
    for _ in 0..40 {
        round(&mut h, 1.0, &[], &[]);
    }
    assert_eq!(h.awareness.state(watchman), State::Normal);
    assert_eq!(h.awareness.state(raider), State::Combat, "its own target was not measured");
}

#[test]
fn a_new_save_says_which_targets_were_not_measured() {
    // A measured value that happens to be StartCombat's own: a new save's empty list says
    // it was measured, so nothing is guessed from the value.
    let f = fixture();
    let (raider, watchman) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF));
    let mut g = game(&f);
    g.start_combat(watchman, raider);
    assert!(reloaded(&f, &g, false).awareness.get(watchman).unwrap().scripted.contains(&raider));
    // The snapshot is its own JSON round trip, and restored without JSON says the same.
    let snap = g.snapshot();
    let back: fnv_game::game::GameSnapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
    assert_eq!(back, snap);
    let h = fnv_extender::restore(&f.data, World::restore(&f.forms, &f.refs, &snap.sim).unwrap(), g.cfg, &snap).unwrap();
    assert_eq!(h.awareness.actors, g.awareness.actors, "scripted too");
    let again = h.snapshot();
    assert_eq!((again.awareness, again.scripted_combat), (snap.awareness, snap.scripted_combat), "and saved the same again");
    g.observe_threat(watchman, raider, &Detection { value: 100.0, band: Band::Detected, ..Detection::default() }, [100.0, 0.0, 0.0]);
    let mut h = reloaded(&f, &g, false);
    assert!(h.awareness.get(watchman).unwrap().scripted.is_empty());
    for _ in 0..40 {
        round(&mut h, 1.0, &[], &[]);
    }
    assert_eq!(h.awareness.state(watchman), State::Normal);
}

#[test]
fn what_measures_nothing_loses_nothing() {
    let f = fixture();
    let (raider, watchman, player) = (FormId(RAIDER_REF), FormId(WATCHMAN_REF), FormId::PLAYER_REF);
    // No rounds at all (a headless run): the fight goes on.
    let mut g = game(&f);
    fight(&mut g, raider, player);
    for _ in 0..400 {
        g.time += 1.0;
        g.settle_awareness();
    }
    assert!(danger(&g, raider));
    // The player unseen (tdetect, the test aid): its pairs are not measured, others are.
    let mut g = game(&f);
    measured_fight(&mut g, raider, player);
    measured_fight(&mut g, raider, watchman);
    for _ in 0..40 {
        g.time += 1.0;
        g.detection.measures_player = false;
        g.detection.forget_older_than(g.time - 1.0);
        g.lose_unmeasured(&[raider].into_iter().collect());
        g.settle_awareness();
    }
    let bands: Vec<_> = [player, watchman].iter().map(|t| g.awareness.get(raider).and_then(|a| a.targets.get(t)).map(|x| x.band)).collect();
    assert_eq!(bands, vec![Some(Band::Detected), None], "the player kept, the watchman hidden and forgotten");
    // AI off: it measures nothing and nothing of its changes.
    let mut g = game(&f);
    measured_fight(&mut g, raider, player);
    g.extra.entry(raider).or_default().ai_off = true;
    for _ in 0..40 {
        round(&mut g, 1.0, &[raider], &[]);
    }
    assert!(danger(&g, raider));
}

#[test]
fn abandon_unreachable_alert_suppresses_noticed_until_timeout_or_detection() {
    // #3031: abandoning an unreachable Alert drops its alarm and suppresses Band::Noticed
    // for Timers::alarm seconds, while Band::Detected still enters Combat immediately.
    let f = fixture();
    let mut g = game(&f);
    let (raider, player) = (FormId(RAIDER_REF), FormId::PLAYER_REF);
    let noticed = Detection { value: -10.0, band: Band::Noticed, ..Detection::default() };
    let detected = Detection { value: 50.0, band: Band::Detected, ..Detection::default() };

    g.observe_threat(raider, player, &noticed, [5000.0, 5000.0, 1000.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Alert);

    g.abandon_unreachable_alert(raider, player);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Normal);

    // Within the cooldown, Band::Noticed does not re-enter Alert.
    g.time += 5.0;
    g.observe_threat(raider, player, &noticed, [5000.0, 5000.0, 1000.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Normal);

    // Real detection clears the suppression immediately and enters Combat.
    g.observe_threat(raider, player, &detected, [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Combat);

    // After cooldown expires (without detection), Band::Noticed can alert again.
    g.stop_combat(raider);
    g.observe_threat(raider, player, &noticed, [5000.0, 5000.0, 1000.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Alert);
    g.abandon_unreachable_alert(raider, player);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Normal);
    g.time += fnv_game::awareness::Timers::default().alarm + 1.0;
    g.observe_threat(raider, player, &noticed, [5000.0, 5000.0, 1000.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(raider), State::Alert);
}
