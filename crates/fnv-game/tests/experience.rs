//! Experience on a synthetic plugin (no game data): every source goes through
//! `fnv_game::experience::award`, the Adjust Experience Points entry point of the
//! player's perks changes it (Swift Learner by rank, Skilled), hacked terminals and
//! disarmed mines give their XP. docs/spec-notes/experience.md §2.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::data::TerminalDef;
use fnv_game::experience::{self, Source};
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::terminal;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const SWIFT_LEARNER: u32 = 0x890;
const SKILLED: u32 = 0x891;
const EDUCATED: u32 = 0x892;
const MINE: u32 = 0x8A0;
const MINE_PROJ: u32 = 0x8A1;
const TERMINAL: u32 = 0x8B0;
const MINE_REF: u32 = 0x300;
const TERMINAL_REF: u32 = 0x301;
const ADJUST_EXPERIENCE_POINTS: u8 = 9;
const MULTIPLY: u8 = 3;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// A perk whose rank n (from 0) multiplies the experience by `factors[n]`, as Swift
/// Learner's entries do in FalloutNV.esm.
fn perk(fid: u32, edid: &str, factors: &[f32]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", vec![0, 1, factors.len() as u8, 1, 0])];
    for (rank, f) in factors.iter().enumerate() {
        subs.extend([
            sub(b"PRKE", vec![2, rank as u8, 0]),
            sub(b"DATA", vec![ADJUST_EXPERIENCE_POINTS, MULTIPLY, 1]),
            sub(b"EPFT", vec![1]),
            sub(b"EPFD", f32b(*f)),
            sub(b"PRKF", Vec::new()),
        ]);
    }
    record(b"PERK", 0, fid, &subs)
}

fn placed(sig: &[u8; 4], fid: u32, base: u32) -> Vec<u8> {
    record(sig, 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes() -> Vec<u8> {
    // Educated: Adjust Gained Skill Points (10), Add (2) 2, as in FalloutNV.esm.
    let educated = record(
        b"PERK",
        0,
        EDUCATED,
        &[
            sub(b"EDID", z("Educated")),
            sub(b"DATA", vec![0, 1, 1, 1, 0]),
            sub(b"PRKE", vec![2, 0, 0]),
            sub(b"DATA", vec![10, 2, 1]),
            sub(b"EPFT", vec![1]),
            sub(b"EPFD", f32b(2.0)),
            sub(b"PRKF", Vec::new()),
        ],
    );
    let perks = [perk(SWIFT_LEARNER, "SwiftLearner", &[1.1, 1.2, 1.3]), perk(SKILLED, "TraitSkilled", &[0.9]), educated].concat();
    let player = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    // A mine: the weapon (DNAM projectile at +36) and the projectile placed as PGRE.
    let mut dnam = vec![0u8; 120];
    dnam[36..40].copy_from_slice(&MINE_PROJ.to_le_bytes());
    let weap_data = [&10i32.to_le_bytes()[..], &100i32.to_le_bytes(), &0.5f32.to_le_bytes(), &10i16.to_le_bytes(), &[12u8]].concat();
    let mine = record(b"WEAP", 0, MINE, &[sub(b"EDID", z("TestMine")), sub(b"DATA", weap_data), sub(b"DNAM", dnam)]);
    let proj = record(b"PROJ", 0, MINE_PROJ, &[sub(b"EDID", z("TestMineProjectile"))]);
    let stat = record(b"STAT", 0, TERMINAL, &[sub(b"EDID", z("TestTerminal"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let refs = [placed(b"PGRE", MINE_REF, MINE_PROJ), placed(b"REFR", TERMINAL_REF, TERMINAL)].concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"NPC_", &player),
        top(b"PERK", &perks),
        top(b"STAT", &stat),
        top(b"WEAP", &mine),
        top(b"PROJ", &proj),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

/// The plugin, with the terminal's TERM data put in by hand: a Hard terminal (code 3).
fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Xp.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &j, &refs);
    data.terminals.insert(FormId(TERMINAL), TerminalDef { difficulty: 3, ..TerminalDef::default() });
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

#[test]
fn swift_learner_adds_a_tenth_for_each_rank_and_skilled_takes_a_tenth() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(experience::award(&mut g, Source::Script, 100.0), 100.0);
    // Rank 1, 2 and 3: only the highest rank's entry applies (1.1, 1.2, 1.3).
    for (rank, want) in [(1, 110.0), (2, 120.0), (3, 130.0)] {
        g.player.perks.insert(FormId(SWIFT_LEARNER), rank);
        assert_eq!(experience::award(&mut g, Source::Kill, 100.0), want, "rank {rank}");
    }
    // With Skilled as well: 100 × 1.3 × 0.9 = 117.
    g.player.perks.insert(FormId(SKILLED), 1);
    assert_eq!(experience::award(&mut g, Source::Discovery, 100.0), 117.0);
    // Fractions are dropped: 54 × 1.3 × 0.9 = 63.18.
    assert_eq!(experience::award(&mut g, Source::PickLock, 54.0), 63.0);
    assert_eq!(g.player.xp, 100.0 + 110.0 + 120.0 + 130.0 + 117.0 + 63.0);
    // A loss goes through the same factors: -10 × 1.3 × 0.9 = -11.7, -11; nothing is nothing.
    assert_eq!(experience::award(&mut g, Source::Script, -10.0), -11.0);
    assert_eq!(experience::award(&mut g, Source::Script, 0.0), 0.0);
}

fn call(g: &mut Game, opcode: u16, args: &[f64]) {
    use fnv_game::functions::Ctx;
    use fnv_script::vm::{ArgValue, Value};
    let ctx = Ctx { unit: "test".into(), opcode, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let args: Vec<ArgValue> = args.iter().map(|&n| ArgValue::Value(Value::Num(n))).collect();
    g.call_function(&ctx, &args);
}

const REWARD_XP: u16 = 0x1177;
const SET_LEVEL: u16 = 0x1133;

/// #6977, observer batch o37: a loss goes
/// through the perks as a gain does, so `RewardXP -n` then `RewardXP n` nets 0 (the
/// Practice Makes Perfect mod's XP probe on every load relies on it); XP goes below 0
/// and the level stays.
#[test]
fn a_reward_xp_loss_goes_through_the_perks_and_can_go_below_zero() {
    let f = fixture();
    let mut g = game(&f);
    g.player.xp = 10.0;
    // No perk: -1000 takes 1000, 1000 gives it back.
    call(&mut g, REWARD_XP, &[-1000.0]);
    assert_eq!(g.player.xp, -990.0);
    call(&mut g, REWARD_XP, &[1000.0]);
    assert_eq!(g.player.xp, 10.0);
    // Skilled: 900 each way, 90 for 100.
    g.player.perks.insert(FormId(SKILLED), 1);
    call(&mut g, REWARD_XP, &[-1000.0]);
    assert_eq!(g.player.xp, -890.0);
    call(&mut g, REWARD_XP, &[1000.0]);
    assert_eq!(g.player.xp, 10.0);
    call(&mut g, REWARD_XP, &[-100.0]);
    assert_eq!(g.player.xp, -80.0);
    call(&mut g, REWARD_XP, &[100.0]);
    assert_eq!(g.player.xp, 10.0);
    // Swift Learner rank 1 instead: 1100 each way.
    g.player.perks.remove(&FormId(SKILLED));
    g.player.perks.insert(FormId(SWIFT_LEARNER), 1);
    call(&mut g, REWARD_XP, &[-1000.0]);
    assert_eq!(g.player.xp, -1090.0);
    call(&mut g, REWARD_XP, &[1000.0]);
    assert_eq!(g.player.xp, 10.0);
    // Nothing clamps it, and no level is taken away.
    g.player.perks.clear();
    call(&mut g, SET_LEVEL, &[3.0]);
    call(&mut g, REWARD_XP, &[-1000.0]);
    assert_eq!(g.player.xp, -450.0);
    call(&mut g, REWARD_XP, &[-1000.0]);
    assert_eq!(g.player.xp, -1450.0);
    assert_eq!(g.player.level, Some(3));
}

/// #6977, observer batch o37: the player's SetLevel sets
/// the experience to that level's total from the settings as they are, up and down,
/// and earns no level.
#[test]
fn set_level_sets_the_players_xp_to_the_levels_total() {
    let f = fixture();
    let mut g = game(&f);
    g.player.xp = 10.0;
    for (level, xp) in [(3, 550.0), (6, 2500.0), (10, 7200.0), (2, 200.0)] {
        call(&mut g, SET_LEVEL, &[level as f64]);
        assert_eq!((g.player.level, g.player.xp), (Some(level), xp), "SetLevel {level}");
        assert!(!experience::level_up_due(&g), "SetLevel {level} earns no level");
    }
    // It follows iXPBase changed at run time: 6500 at 6, 2150 at 3 with a base of 1000.
    g.world.change_setting("iXPBase", fnv_sim::settings::Setting::Int(1000)).unwrap();
    call(&mut g, SET_LEVEL, &[6.0]);
    assert_eq!(g.player.xp, 6500.0);
    call(&mut g, SET_LEVEL, &[3.0]);
    assert_eq!(g.player.xp, 2150.0);
}

#[test]
fn reward_xp_goes_through_the_perks() {
    use fnv_game::functions::Ctx;
    use fnv_script::vm::{ArgValue, Value};
    let f = fixture();
    let mut g = game(&f);
    g.player.perks.insert(FormId(SKILLED), 1);
    let ctx = Ctx { unit: "test".into(), opcode: 0x1177, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.call_function(&ctx, &[ArgValue::Value(Value::Num(50.0))]);
    assert_eq!(g.player.xp, 45.0);
}

#[test]
fn a_hacked_terminal_gives_its_class_xp_and_a_locked_out_one_none() {
    use fnv_game::hacking::Difficulty;
    let f = fixture();
    let mut g = game(&f);
    // The wiki's defaults (the test plugin sets none): 20, 30, 40, 50, 60.
    let each: Vec<f64> = [Difficulty::VeryEasy, Difficulty::Easy, Difficulty::Average, Difficulty::Hard, Difficulty::VeryHard, Difficulty::RequiresKey]
        .into_iter()
        .map(|d| terminal::xp(&g, d))
        .collect();
    assert_eq!(each, vec![20.0, 30.0, 40.0, 50.0, 60.0, 0.0]);
    assert_eq!(terminal::hacked(&mut g, FormId(TERMINAL_REF), false), 0.0);
    assert_eq!(g.player.xp, 0.0);
    // The Hard terminal, with Swift Learner rank 1: 55.
    g.player.perks.insert(FormId(SWIFT_LEARNER), 1);
    assert_eq!(terminal::hacked(&mut g, FormId(TERMINAL_REF), true), 55.0);
    assert_eq!(g.player.xp, 55.0);
    assert_eq!(g.terminals.access[&FormId(TERMINAL_REF)], terminal::Access::Hacked);
}

#[test]
fn a_mine_the_player_disarms_gives_its_xp() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(experience::mine_disarm_xp(&g), 5.0);
    let v = g.activate(FormId::PLAYER_REF, FormId(MINE_REF), ActMode::Hand).unwrap();
    assert!(v.to_string().contains("disarmed"), "{v}");
    assert_eq!(g.player.xp, 5.0);
}

/// #9239: a mine the player put down gives no disarm XP, Mines Disarmed or challenge
/// progress when the player disarms it (no farming) [hypothesis]; one an NPC or the plugin
/// put down gives them as before. The placer is the reference's `extra.owner`, which the
/// save keeps.
#[test]
fn a_mine_the_player_put_down_gives_nothing_when_disarmed() {
    let f = fixture();
    for (placer, xp, stat) in [(Some(FormId::PLAYER_REF), 0.0, 0.0), (Some(FormId(0x777)), 5.0, 1.0), (None, 5.0, 1.0)] {
        let mut g = game(&f);
        g.world.get(FormId(MINE_REF)).unwrap().extra.owner = placer;
        if placer.is_some() {
            let snap = g.snapshot();
            assert_eq!(snap.sim.refs.get(&FormId(MINE_REF)).and_then(|r| r.extra.owner), placer, "the save keeps the placer");
        }
        let v = g.activate(FormId::PLAYER_REF, FormId(MINE_REF), ActMode::Hand).unwrap();
        assert!(v.to_string().contains("disarmed"), "{v}");
        assert!(!g.present(FormId(MINE_REF)), "disarmed either way");
        assert_eq!(g.player.xp, xp, "placer {placer:?}");
        assert_eq!(g.misc_stat(fnv_game::misc_stats::MINES_DISARMED), stat, "placer {placer:?}");
    }
}

#[test]
fn guest_disarm_waits_for_the_host_before_creating_any_reward() {
    let f = fixture();
    for auto in [false, true] {
        let mut g = game(&f);
        g.coop_guest = true;
        g.tweaks.pick_up_disarmed = auto;
        let mine = FormId(MINE_REF);
        let before = g.world.created().count();
        let scripted = g.activate(FormId::PLAYER_REF, mine, ActMode::Default).unwrap();
        assert!(scripted.to_string().contains("PROJ"), "{scripted}");
        assert!(g.coop_disarms.is_empty());
        assert!(g.default_activation_by_hand(mine).unwrap().is_none());
        g.activate(FormId::PLAYER_REF, mine, ActMode::Hand).unwrap();
        assert_eq!(g.coop_disarms.iter().copied().collect::<Vec<_>>(), [mine]);
        assert!(g.present(mine));
        assert_eq!(g.world.created().count(), before);
        assert_eq!(g.player.xp, 0.0);
        assert_eq!(g.misc_stat(fnv_game::misc_stats::MINES_DISARMED), 0.0);
        g.credit_disarm();
        assert_eq!(g.misc_stat(fnv_game::misc_stats::MINES_DISARMED), 1.0);
        assert_eq!(g.player.xp, 5.0);
    }
}

/// #1615: by the player's own hand too, once.
#[test]
fn a_mine_disarmed_by_the_players_own_hand_gives_its_xp_once() {
    let f = fixture();
    let mut g = game(&f);
    g.default_activation_by_hand(FormId(MINE_REF)).unwrap().expect("not refused");
    assert_eq!(g.player.xp, 5.0);
    assert_eq!(g.misc_stat(fnv_game::misc_stats::MINES_DISARMED), 1.0);
}

/// Educated's Adjust Gained Skill Points entry adds two points a level
/// (docs/spec-notes/levelup.md §9).
#[test]
fn educated_adds_two_skill_points_a_level() {
    let f = fixture();
    let mut g = game(&f);
    let base = fnv_game::levelup::points_for(&mut g, 3);
    g.player.perks.insert(FormId(EDUCATED), 1);
    assert_eq!(fnv_game::levelup::points_for(&mut g, 3), base + 2);
    let sheet = fnv_game::levelup::SkillSheet::of_player(&mut g, 3);
    assert_eq!(sheet.points, base + 2);
}

/// #8353: a skill a worn item or a chem raises for now (its temporary modifier) opens the
/// level-up menu at the boosted value, but its "+" and the points it keeps go by its
/// permanent value.
#[test]
fn a_temporarily_boosted_skill_still_takes_points() {
    let f = fixture();
    let mut g = game(&f);
    let sheet = fnv_game::levelup::SkillSheet::of_player(&mut g, 3);
    let (i, skill) = sheet.skills.iter().copied().enumerate().next().expect("a skill row");
    let before = sheet.start[i];
    assert_eq!(sheet.permanent[i], before, "nothing boosts it yet");
    g.extra.entry(FormId::PLAYER_REF).or_default().av_temporary.insert(skill, 10.0);
    let mut sheet = fnv_game::levelup::SkillSheet::of_player(&mut g, 3);
    assert_eq!((sheet.start[i], sheet.permanent[i]), (before + 10, before));
    assert!(sheet.raise(i));
    assert_eq!(sheet.value(i), (before + 11).min(100));
    assert_eq!(sheet.gains(), vec![(skill, 1)]);
}
