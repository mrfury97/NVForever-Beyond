//! Authored abilities and worn enchantments as active effects, on a synthetic plugin (no
//! game data): an actor's record and race SPLO, the template's "Actor Effect List",
//! enchanted armour while worn, conditions, RemoveSpell / Dispel / DispelAllSpells and
//! saving. docs/spec-notes/aid-items.md §13.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::{actor_value, set_actor_value_current, Ctx};
use fnv_game::game::{Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::{ArgValue, Value};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const RACE_GHOUL: u32 = 0x300;
const RACE_HUMAN: u32 = 0x301;
const MOD_DT: u32 = 0x850;
const MOD_RAD: u32 = 0x851;
const MOD_PER: u32 = 0x852;
const REDUCE_AGI: u32 = 0x853;
const DT_ABILITY: u32 = 0x870;
const RAD_IMMUNITY: u32 = 0x871;
const AURA: u32 = 0x872;
const GHOUL_RAD: u32 = 0x873;
const REDUCE_PER: u32 = 0x854;
const MOD_DR: u32 = 0x855;
const TOUGHNESS: u32 = 0x878;
const MUTANT: u32 = 0x403;
const MUTANT_REF: u32 = 0x503;
const DAMAGE_RESISTANCE: u16 = 18;
const HEAD_CRIPPLED: u32 = 0x874;
const ENCH_HAT: u32 = 0x880;
const ENCH_GLASSES: u32 = 0x881;
const ENCH_METAL: u32 = 0x882;
const HAT: u32 = 0x890;
const GLASSES: u32 = 0x891;
const METAL: u32 = 0x892;
/// As the masters' EnchFourEyesHat (the Ballcap with Glasses): Perception +2 with the
/// perk, +1 without it (#8387).
const ENCH_FOUR_EYES: u32 = 0x88A;
const FOUR_EYES_HAT: u32 = 0x89A;
const PERK_SPELL_1: u32 = 0x875;
const PERK_SPELL_2: u32 = 0x876;
const CONCUSSED: u32 = 0x877;
const SHARP_EYES: u32 = 0x8A0;
const ROBOT: u32 = 0x400;
const ROBOT_TEMPLATE: u32 = 0x401;
/// Takes its actor effects from the robot, so from the robot's template.
const ROBOT_COPY: u32 = 0x40F;
const GHOUL: u32 = 0x402;
const ROBOT_REF: u32 = 0x500;
const GHOUL_REF: u32 = 0x501;
/// A second cell, with a ghoul of its own.
const OTHER_CELL: u32 = 0x201;
const OTHER_GHOUL_REF: u32 = 0x502;
/// A leveled actor list of two picks (#7044): a ghoul with DT_ABILITY of its own (and its
/// race's GHOUL_RAD), and a human with TOUGHNESS.
const PICK_GHOUL: u32 = 0x404;
const PICK_HUMAN: u32 = 0x405;
const LIST_PICK: u32 = 0x406;
const LIST_PICK_REF: u32 = 0x504;

const P: FormId = FormId::PLAYER_REF;
const PERCEPTION: u16 = 6;
const AGILITY: u16 = 10;
const LUCK: u16 = 11;
const RAD_RESIST: u16 = 20;
const DAMAGE_THRESHOLD: u16 = 76;

const ADD_SPELL: u16 = 0x101C;
const REMOVE_SPELL: u16 = 0x101D;
const DISPEL: u16 = 0x1142;
const DISPEL_ALL: u16 = 0x1148;
const IS_SPELL_TARGET: u16 = 0x10DF;
const HAS_MAGIC_EFFECT: u16 = 0x10D6;
const GET_AV: u16 = 0x100E;
const GET_PERMANENT_AV: u16 = 0x11EF;
const GET_BASE_AV: u16 = 0x1115;
const EQUIP: u16 = 0x10EE;
const UNEQUIP: u16 = 0x10EF;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// MGEF DATA (72 bytes): flags, archetype and actor value; everything else empty.
fn mgef(fid: u32, edid: &str, flags: u32, av: i32) -> Vec<u8> {
    let data = [u32s(&[flags]), f32b(0.0), u32s(&[0]), vec![0xFF; 8], vec![0; 4], vec![0; 4], f32b(1.0), vec![0; 24], vec![0; 8], u32s(&[0]), av.to_le_bytes().to_vec()].concat();
    record(b"MGEF", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", data)])
}

/// EFID + EFIT (magnitude, area, duration, type Self, actor value), with conditions.
fn effect(base: u32, magnitude: u32, av: i32, conds: Vec<fnv_esm::raw::Subrecord>) -> Vec<fnv_esm::raw::Subrecord> {
    effect_for(base, magnitude, 0, av, conds)
}

/// [`effect`] with a duration in seconds (EFIT duration).
fn effect_for(base: u32, magnitude: u32, duration: u32, av: i32, conds: Vec<fnv_esm::raw::Subrecord>) -> Vec<fnv_esm::raw::Subrecord> {
    let mut v = vec![sub(b"EFID", base.to_le_bytes().to_vec()), sub(b"EFIT", [u32s(&[magnitude, 0, duration, 0]), av.to_le_bytes().to_vec()].concat())];
    v.extend(conds);
    v
}

/// A condition `GetActorValue PerceptionCondition <= 0` on the subject, as the masters'
/// `HeadCrippleEffect` has it (comparison byte 0xA0).
fn head_crippled() -> fnv_esm::raw::Subrecord {
    let mut d = vec![0xA0, 0, 0, 0];
    d.extend(0f32.to_le_bytes());
    d.extend(14u16.to_le_bytes());
    d.extend([0, 0]);
    d.extend(25u32.to_le_bytes());
    d.extend([0; 12]);
    sub(b"CTDA", d)
}

/// A condition `HasPerk perk == value` on the subject (condition function 449,
/// comparison byte 0x00).
fn has_perk(perk: u32, value: f32) -> fnv_esm::raw::Subrecord {
    let mut d = vec![0x00, 0, 0, 0];
    d.extend(value.to_le_bytes());
    d.extend(449u16.to_le_bytes());
    d.extend([0, 0]);
    d.extend(perk.to_le_bytes());
    d.extend([0; 12]);
    sub(b"CTDA", d)
}

/// A condition `GetActorValue Luck >= value` on the subject.
fn luck_at_least(value: f32) -> fnv_esm::raw::Subrecord {
    let mut d = vec![0x60, 0, 0, 0];
    d.extend(value.to_le_bytes());
    d.extend(14u16.to_le_bytes());
    d.extend([0, 0]);
    d.extend(u32::from(LUCK).to_le_bytes());
    d.extend([0; 12]);
    sub(b"CTDA", d)
}

fn spel(fid: u32, edid: &str, kind: u32, effects: Vec<Vec<fnv_esm::raw::Subrecord>>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SPIT", [u32s(&[kind, 0, 0]), vec![0; 4]].concat())];
    subs.extend(effects.into_iter().flatten());
    record(b"SPEL", 0, fid, &subs)
}

/// ENCH with ENIT (type, charge, cost, flags) and effects.
fn ench(fid: u32, edid: &str, kind: u32, effects: Vec<Vec<fnv_esm::raw::Subrecord>>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"ENIT", [u32s(&[kind, 0, 0]), vec![0; 4]].concat())];
    subs.extend(effects.into_iter().flatten());
    record(b"ENCH", 0, fid, &subs)
}

/// ARMO in one biped slot with its object effect.
fn armo(fid: u32, edid: &str, slot: u32, ench: u32) -> Vec<u8> {
    let bmdt = [u32s(&[slot]), vec![0; 4]].concat();
    let data = [u32s(&[1, 100]), f32b(1.0)].concat();
    record(b"ARMO", 0, fid, &[sub(b"EDID", z(edid)), sub(b"EITM", ench.to_le_bytes().to_vec()), sub(b"BMDT", bmdt), sub(b"DATA", data)])
}

/// ACBS with template flags (0x08 Actor Effect List [documented: xEdit]).
fn acbs(template_flags: u16) -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    for v in [50u16, 0, 1, 0, 0, 100] {
        d.extend(v.to_le_bytes());
    }
    d.extend(0f32.to_le_bytes());
    d.extend(0i16.to_le_bytes());
    d.extend(template_flags.to_le_bytes());
    sub(b"ACBS", d)
}

fn splo(spell: u32) -> fnv_esm::raw::Subrecord {
    sub(b"SPLO", spell.to_le_bytes().to_vec())
}

fn npc(fid: u32, edid: &str, extra: Vec<fnv_esm::raw::Subrecord>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())];
    subs.extend(extra);
    record(b"NPC_", 0, fid, &subs)
}

fn placed(fid: u32, base: u32) -> Vec<u8> {
    record(b"ACHR", 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes() -> Vec<u8> {
    // MGEF flag 2 Recover, 4 Detrimental.
    let mgefs = [mgef(MOD_DT, "IncDT", 2, 76), mgef(MOD_RAD, "IncRad", 2, 20), mgef(MOD_PER, "IncPer", 2, 6), mgef(REDUCE_AGI, "RedAgi", 2 | 4, 10), mgef(REDUCE_PER, "ReducePerception", 2 | 4, 6), mgef(MOD_DR, "IncDR", 2, 18)].concat();
    let spels = [
        spel(DT_ABILITY, "RobotDT", 4, vec![effect(MOD_DT, 15, 76, vec![])]),
        spel(RAD_IMMUNITY, "RadImmunity", 4, vec![effect(MOD_RAD, 100, 20, vec![])]),
        spel(AURA, "Aura", 0, vec![effect(MOD_PER, 1, 6, vec![])]),
        spel(GHOUL_RAD, "GhoulRad", 4, vec![effect(MOD_RAD, 50, 20, vec![])]),
        spel(TOUGHNESS, "NightkinToughness", 4, vec![effect(MOD_DR, 15, 18, vec![])]),
        spel(HEAD_CRIPPLED, "HeadCrippleEffect", 4, vec![effect(REDUCE_PER, 4, 6, vec![head_crippled()])]),
        spel(PERK_SPELL_1, "PerkSharpEyes1", 4, vec![effect(MOD_PER, 1, 6, vec![])]),
        spel(PERK_SPELL_2, "PerkSharpEyes2", 4, vec![effect(MOD_PER, 2, 6, vec![])]),
        // As the masters' PlayerConcussed: an Actor Effect lasting ten years, its Reduced
        // Perception only while the head is crippled.
        spel(CONCUSSED, "PlayerConcussed", 0, vec![effect_for(REDUCE_PER, 4, 315_360_000, 6, vec![head_crippled()])]),
    ]
    .concat();
    // A perk of two ranks, an ability each holding the whole bonus (as Action Boy's).
    let perk_subs = vec![
        sub(b"EDID", z("SharpEyes")),
        sub(b"DATA", vec![0, 1, 2, 1, 0]),
        sub(b"PRKE", vec![1, 0, 0]),
        sub(b"DATA", PERK_SPELL_1.to_le_bytes().to_vec()),
        sub(b"PRKF", Vec::new()),
        sub(b"PRKE", vec![1, 1, 0]),
        sub(b"DATA", PERK_SPELL_2.to_le_bytes().to_vec()),
        sub(b"PRKF", Vec::new()),
    ];
    let perks = record(b"PERK", 0, SHARP_EYES, &perk_subs);
    let enchs = [
        ench(ENCH_HAT, "EnchHat", 3, vec![effect(MOD_PER, 1, 6, vec![])]),
        ench(ENCH_GLASSES, "EnchGlasses", 3, vec![effect(MOD_PER, 2, 6, vec![luck_at_least(7.0)])]),
        ench(ENCH_METAL, "EnchMetal", 3, vec![effect(REDUCE_AGI, 1, 10, vec![])]),
        ench(ENCH_FOUR_EYES, "EnchFourEyes", 3, vec![effect(MOD_PER, 2, 6, vec![has_perk(SHARP_EYES, 1.0)]), effect(MOD_PER, 1, 6, vec![has_perk(SHARP_EYES, 0.0)])]),
    ]
    .concat();
    let armos = [
        armo(HAT, "Hat", 1 << 0, ENCH_HAT),
        armo(GLASSES, "Glasses", 1 << 15, ENCH_GLASSES),
        armo(METAL, "Metal", 1 << 2, ENCH_METAL),
        armo(FOUR_EYES_HAT, "FourEyesHat", 1 << 1, ENCH_FOUR_EYES),
    ]
    .concat();
    let races = [
        record(b"RACE", 0, RACE_GHOUL, &[sub(b"EDID", z("Ghoul")), splo(GHOUL_RAD)]),
        record(b"RACE", 0, RACE_HUMAN, &[sub(b"EDID", z("Human"))]),
    ]
    .concat();
    let npcs = [
        npc(0x7, "Player", vec![acbs(0), sub(b"RNAM", RACE_HUMAN.to_le_bytes().to_vec())]),
        // The robot's own SPLO is ignored: its template supplies the actor effects.
        npc(ROBOT, "Robot", vec![acbs(0x08), sub(b"TPLT", ROBOT_TEMPLATE.to_le_bytes().to_vec()), splo(RAD_IMMUNITY)]),
        npc(ROBOT_COPY, "RobotCopy", vec![acbs(0x08), sub(b"TPLT", ROBOT.to_le_bytes().to_vec())]),
        npc(ROBOT_TEMPLATE, "RobotTemplate", vec![acbs(0), splo(DT_ABILITY), splo(RAD_IMMUNITY), splo(AURA)]),
        npc(GHOUL, "Ghoul", vec![acbs(0), sub(b"RNAM", RACE_GHOUL.to_le_bytes().to_vec())]),
        npc(MUTANT, "Mutant", vec![acbs(0), splo(TOUGHNESS)]),
        npc(PICK_GHOUL, "PickGhoul", vec![acbs(0), sub(b"RNAM", RACE_GHOUL.to_le_bytes().to_vec()), splo(DT_ABILITY)]),
        npc(PICK_HUMAN, "PickHuman", vec![acbs(0), sub(b"RNAM", RACE_HUMAN.to_le_bytes().to_vec()), splo(TOUGHNESS)]),
    ]
    .concat();
    let lvlo = |form: u32| sub(b"LVLO", [1i16.to_le_bytes().to_vec(), vec![0; 2], form.to_le_bytes().to_vec(), 1i16.to_le_bytes().to_vec(), vec![0; 2]].concat());
    let lists = record(b"LVLN", 0, LIST_PICK, &[sub(b"EDID", z("ListPick")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), lvlo(PICK_GHOUL), lvlo(PICK_HUMAN)]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let refs = [placed(ROBOT_REF, ROBOT), placed(GHOUL_REF, GHOUL), placed(MUTANT_REF, MUTANT), placed(LIST_PICK_REF, LIST_PICK)].concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let other = record(b"CELL", 0, OTHER_CELL, &[sub(b"EDID", z("OtherCell"))]);
    let other_children = group(OTHER_CELL.to_le_bytes(), 6, &group(OTHER_CELL.to_le_bytes(), 9, &placed(OTHER_GHOUL_REF, GHOUL)));
    [
        tes4(),
        top(b"MGEF", &mgefs),
        top(b"RACE", &races),
        top(b"NPC_", &npcs),
        top(b"LVLN", &lists),
        top(b"SPEL", &spels),
        top(b"PERK", &perks),
        top(b"ENCH", &enchs),
        top(b"ARMO", &armos),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children, other, other_children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Abilities.esm".into()).unwrap()];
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

/// The player in the test cell with Perception 5, Agility 5 and Luck 5.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    for (code, v) in [(PERCEPTION, 5.0), (AGILITY, 5.0), (LUCK, 5.0)] {
        set_actor_value_current(&mut g, P, code, v).unwrap();
    }
    g
}

fn call(g: &mut Game, on: FormId, op: u16, args: &[ArgValue]) -> f64 {
    let ctx = Ctx { unit: "test".into(), opcode: op, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let before = g.events.len();
    let v = g.call_function(&ctx, args);
    for e in &g.events[before..] {
        if let EventKind::CallFailed { name, error, .. } | EventKind::Unhandled { name, unit: error, .. } = &e.kind {
            panic!("0x{op:04X} {name}: {error}");
        }
    }
    match v {
        Value::Num(x) => x,
        Value::Ref(f) => f as f64,
    }
}

fn form(x: u32) -> ArgValue {
    ArgValue::Value(Value::Ref(x))
}

fn code(c: u16) -> ArgValue {
    ArgValue::Value(Value::Num(f64::from(c)))
}

fn target(g: &mut Game, on: FormId, item: u32) -> f64 {
    call(g, on, IS_SPELL_TARGET, &[form(item)])
}

fn av(g: &mut Game, on: FormId, c: u16) -> f64 {
    call(g, on, GET_AV, &[code(c)])
}

#[test]
fn records_are_read() {
    let f = fixture();
    let d = &f.data;
    assert_eq!(d.actors[&FormId(ROBOT_TEMPLATE)].spells, vec![FormId(DT_ABILITY), FormId(RAD_IMMUNITY), FormId(AURA)]);
    assert!(d.actors[&FormId(ROBOT)].template_spells);
    assert_eq!(d.race_spells[&FormId(RACE_GHOUL)], vec![FormId(GHOUL_RAD)]);
    assert_eq!(d.armor_enchantments[&FormId(HAT)], FormId(ENCH_HAT));
    assert_eq!(d.enchantment_types[&FormId(ENCH_HAT)], 3);
}

/// The template's abilities (not the record's own list, not the Actor Effect "Aura")
/// are on the robot before it is loaded, as soon as a script asks; they raise its
/// values in the temporary pool (GECK wiki ActorValue: the permanent pool only for the
/// player).
#[test]
fn authored_abilities_are_effects() {
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    assert_eq!(target(&mut g, robot, DT_ABILITY), 1.0);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 1.0);
    assert_eq!(target(&mut g, robot, AURA), 0.0);
    assert_eq!(call(&mut g, robot, HAS_MAGIC_EFFECT, &[form(MOD_DT)]), 1.0);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 15.0);
    assert_eq!(call(&mut g, robot, GET_PERMANENT_AV, &[code(DAMAGE_THRESHOLD)]), 0.0);
    // The race's ability.
    assert_eq!(target(&mut g, FormId(GHOUL_REF), GHOUL_RAD), 1.0);
    let base = call(&mut g, FormId(GHOUL_REF), GET_BASE_AV, &[code(RAD_RESIST)]);
    assert_eq!(av(&mut g, FormId(GHOUL_REF), RAD_RESIST), base + 50.0);
    // Given once: a frame after the one that loads every actor adds nothing.
    g.tick();
    let n = g.effects.len();
    g.tick();
    assert_eq!(g.effects.len(), n);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 15.0);
    // The player has none.
    assert_eq!(target(&mut g, P, RAD_IMMUNITY), 0.0);
}

/// An ability's Damage Resistance counts twice, in the base value and as the effect: the
/// original's nightkin (NightkinToughness +15) reads 30 with a base of 15, where an
/// ability's Damage Threshold counts once (the alpha deathclaw's 15, base 0) [observed
/// 2026-11-21, #3219]. Dispelled, both go.
#[test]
fn an_ability_s_damage_resistance_counts_twice() {
    let f = fixture();
    let mut g = game(&f);
    let mutant = FormId(MUTANT_REF);
    assert_eq!(target(&mut g, mutant, TOUGHNESS), 1.0);
    assert_eq!(av(&mut g, mutant, DAMAGE_RESISTANCE), 30.0);
    assert_eq!(call(&mut g, mutant, GET_BASE_AV, &[code(DAMAGE_RESISTANCE)]), 15.0);
    assert_eq!(call(&mut g, mutant, GET_PERMANENT_AV, &[code(DAMAGE_RESISTANCE)]), 15.0);
    // Damage Threshold from an ability: once.
    assert_eq!(av(&mut g, FormId(ROBOT_REF), DAMAGE_THRESHOLD), 15.0);
    assert_eq!(call(&mut g, FormId(ROBOT_REF), GET_BASE_AV, &[code(DAMAGE_THRESHOLD)]), 0.0);
    call(&mut g, mutant, DISPEL, &[form(TOUGHNESS)]);
    assert_eq!(av(&mut g, mutant, DAMAGE_RESISTANCE), 0.0);
}

/// The loaded actors get theirs in the frame, without a script asking.
#[test]
fn loaded_actors_get_abilities_in_the_frame() {
    let f = fixture();
    let mut g = game(&f);
    g.tick();
    assert!(g.effects.iter().any(|e| e.target == FormId(ROBOT_REF) && e.source == FormId(DT_ABILITY)));
    assert!(g.effects.iter().any(|e| e.target == FormId(GHOUL_REF) && e.source == FormId(GHOUL_RAD)));
}

#[test]
fn the_frame_rechecks_actor_presence_with_the_same_loaded_cells() {
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    let has_effect = |g: &Game| g.effects.iter().any(|e| e.target == robot && e.source == FormId(DT_ABILITY));
    // Warm the placement list while the robot is disabled and has no effects.
    g.world.set_enabled(robot, false).unwrap();
    g.tick();
    assert!(!has_effect(&g));
    g.world.set_enabled(robot, true).unwrap();
    g.tick();
    assert!(has_effect(&g));
    g.loaded_cells.clear();
    g.tick();
    assert!(!has_effect(&g));
    g.loaded_cells.insert(FormId(CELL));
    g.tick();
    assert!(has_effect(&g));
}

/// Another loaded cell, as many as before: its own actor gets its abilities in the frame,
/// and the first cell's lose theirs.
#[test]
fn the_frame_follows_the_loaded_cells_to_another_actor() {
    let f = fixture();
    let mut g = game(&f);
    let rad = |g: &Game, r: u32| g.effects.iter().any(|e| e.target == FormId(r) && e.source == FormId(GHOUL_RAD));
    g.tick();
    assert!(rad(&g, GHOUL_REF) && !rad(&g, OTHER_GHOUL_REF));
    g.loaded_cells = [FormId(OTHER_CELL)].into();
    g.tick();
    assert!(!rad(&g, GHOUL_REF) && rad(&g, OTHER_GHOUL_REF));
}

/// Abilities are on an actor only while it is loaded (capture abilities-1: Victor, Rex
/// and Lily out of the loaded area read 0), and come back when it is loaded again.
#[test]
fn abilities_only_while_loaded() {
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    g.loaded_cells.remove(&FormId(CELL));
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 0.0);
    g.loaded_cells.insert(FormId(CELL));
    g.tick();
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 15.0);
    // Leaving the loaded area ends them in the frame.
    g.loaded_cells.remove(&FormId(CELL));
    g.tick();
    assert!(!g.effects.iter().any(|e| e.target == robot));
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 0.0);
}

/// With every ability dispelled the actor has no ability's effect left; leaving the
/// loaded area still ends the dispels, so the abilities come back when it is loaded again
/// (#1992: the frame's sync keeps such an actor until then).
#[test]
fn every_ability_dispelled_comes_back_after_a_stay_away() {
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    call(&mut g, robot, DISPEL, &[form(DT_ABILITY)]);
    call(&mut g, robot, DISPEL, &[form(RAD_IMMUNITY)]);
    g.tick();
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 0.0);
    g.loaded_cells.remove(&FormId(CELL));
    g.tick();
    g.loaded_cells.insert(FormId(CELL));
    g.tick();
    assert_eq!(target(&mut g, robot, DT_ABILITY), 1.0);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 1.0);
}

/// Dispel takes an ability off while the actor stays loaded; DispelAllSpells leaves the
/// others; RemoveSpell takes one away for good; AddSpell puts it back (capture
/// abilities-1, Victor).
#[test]
fn remove_spell_takes_an_authored_ability() {
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    call(&mut g, robot, DISPEL, &[form(DT_ABILITY)]);
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 0.0);
    g.tick();
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    call(&mut g, robot, DISPEL_ALL, &[]);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 1.0);
    // Loaded again: the dispelled ability is back.
    g.loaded_cells.remove(&FormId(CELL));
    g.tick();
    g.loaded_cells.insert(FormId(CELL));
    g.tick();
    assert_eq!(target(&mut g, robot, DT_ABILITY), 1.0);
    call(&mut g, robot, REMOVE_SPELL, &[form(DT_ABILITY)]);
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 0.0);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 1.0);
    for _ in 0..3 {
        g.tick();
    }
    assert_eq!(target(&mut g, robot, DT_ABILITY), 0.0);
    call(&mut g, robot, ADD_SPELL, &[form(DT_ABILITY)]);
    assert_eq!(av(&mut g, robot, DAMAGE_THRESHOLD), 15.0);
}

/// A RemoveSpell with no reference in a script that has none (the doctors' cure in a
/// quest stage result, VDoctors / Doctors stage 20) acts on the player (o5_03, observer
/// check 42, #1110).
#[test]
fn remove_spell_with_no_reference_acts_on_the_player() {
    let f = fixture();
    let mut g = game(&f);
    call(&mut g, P, ADD_SPELL, &[form(DT_ABILITY)]);
    assert_eq!(target(&mut g, P, DT_ABILITY), 1.0);
    let ctx = Ctx { unit: "stage".into(), opcode: REMOVE_SPELL, on: None, self_ref: None, action_ref: None, quest: Some(FormId(0x999)), inst: None, in_condition: false };
    let before = g.events.len();
    g.call_function(&ctx, &[form(DT_ABILITY)]);
    assert!(!g.events[before..].iter().any(|e| matches!(e.kind, EventKind::CallFailed { .. })), "no call error");
    assert_eq!(target(&mut g, P, DT_ABILITY), 0.0);
    assert_eq!(av(&mut g, P, DAMAGE_THRESHOLD), 0.0);
    // A script with its own reference still removes the spell from that reference.
    let robot = FormId(ROBOT_REF);
    let ctx = Ctx { self_ref: Some(robot), quest: None, ..ctx };
    g.call_function(&ctx, &[form(RAD_IMMUNITY)]);
    assert_eq!(target(&mut g, robot, RAD_IMMUNITY), 0.0);
    assert_eq!(target(&mut g, robot, DT_ABILITY), 1.0);
}

/// A worn item's enchantment is active while it is equipped, in the temporary pool,
/// and ends when it is unequipped or leaves the inventory.
#[test]
fn worn_enchantments_follow_equipment() {
    let f = fixture();
    let mut g = game(&f);
    g.world.add_item(P, FormId(HAT), 1).unwrap();
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    call(&mut g, P, EQUIP, &[form(HAT)]);
    assert_eq!(target(&mut g, P, ENCH_HAT), 1.0);
    assert_eq!(call(&mut g, P, HAS_MAGIC_EFFECT, &[form(MOD_PER)]), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);
    assert_eq!(call(&mut g, P, GET_PERMANENT_AV, &[code(PERCEPTION)]), 5.0);
    // DispelAllSpells and RemoveSpell leave a worn enchantment; Dispel takes it off
    // until the item is equipped again (capture abilities-1, the gambler hat).
    call(&mut g, P, DISPEL_ALL, &[]);
    call(&mut g, P, REMOVE_SPELL, &[form(ENCH_HAT)]);
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);
    call(&mut g, P, DISPEL, &[form(ENCH_HAT)]);
    g.tick();
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    call(&mut g, P, UNEQUIP, &[form(HAT)]);
    call(&mut g, P, EQUIP, &[form(HAT)]);
    assert_eq!(target(&mut g, P, ENCH_HAT), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);
    call(&mut g, P, UNEQUIP, &[form(HAT)]);
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    // Equipped outside a script (the Pip-Boy): the frame picks it up.
    g.world.equip(P, FormId(HAT)).unwrap();
    g.tick();
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);
    g.world.remove_item(P, FormId(HAT), 1).unwrap();
    g.tick();
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    // A harmful one lowers the value while worn.
    g.world.add_item(P, FormId(METAL), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(METAL)]);
    assert_eq!(av(&mut g, P, AGILITY), 4.0);
    call(&mut g, P, UNEQUIP, &[form(METAL)]);
    assert_eq!(av(&mut g, P, AGILITY), 5.0);
}

/// An effect whose conditions fail is listed but changes nothing, and takes hold once
/// they pass (checked every second).
#[test]
fn conditions_are_checked_while_worn() {
    let f = fixture();
    let mut g = game(&f);
    g.world.add_item(P, FormId(GLASSES), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(GLASSES)]);
    assert_eq!(target(&mut g, P, ENCH_GLASSES), 1.0);
    // Listed while its conditions fail (capture abilities-1, the Four Eyes glasses).
    assert_eq!(call(&mut g, P, HAS_MAGIC_EFFECT, &[form(MOD_PER)]), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    set_actor_value_current(&mut g, P, LUCK, 8.0).unwrap();
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(call(&mut g, P, HAS_MAGIC_EFFECT, &[form(MOD_PER)]), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 7.0);
    set_actor_value_current(&mut g, P, LUCK, 2.0).unwrap();
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    call(&mut g, P, UNEQUIP, &[form(GLASSES)]);
    assert_eq!(target(&mut g, P, ENCH_GLASSES), 0.0);
    assert_eq!(actor_value(&mut g, P, PERCEPTION).unwrap(), 5.0);
}

/// An item card's effects leave out an enchantment's effect whose conditions fail for the
/// player now, as the EFF list does (#8387, #2495): the Four Eyes hat shows +1 without
/// the perk and +2 with it [hypothesis: the original's card hides them].
#[test]
fn item_card_leaves_out_effects_whose_conditions_fail() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(g.item_effect_text(P, FormId(FOUR_EYES_HAT)), "Perception +1");
    assert_eq!(g.effects_holding(P, FormId(ENCH_FOUR_EYES)), [false, true]);
    // The unconditioned list still holds both.
    assert_eq!(g.magic_changes(FormId(ENCH_FOUR_EYES)).len(), 2);
    fnv_game::perks::gain_rank(&mut g, FormId(SHARP_EYES));
    assert_eq!(g.item_effect_text(P, FormId(FOUR_EYES_HAT)), "Perception +2");
    assert_eq!(g.effects_holding(P, FormId(ENCH_FOUR_EYES)), [true, false]);
    // An effect with no conditions always shows.
    assert_eq!(g.item_effect_text(P, FormId(HAT)), "Perception +1");
}

/// The player's race abilities follow a race chosen in the character creator.
#[test]
fn a_race_change_swaps_race_abilities() {
    let f = fixture();
    let mut g = game(&f);
    g.tick();
    assert_eq!(target(&mut g, P, GHOUL_RAD), 0.0);
    let base = av(&mut g, P, RAD_RESIST);
    let look = serde_json::json!({ "race": serde_json::to_value(FormId(RACE_GHOUL)).unwrap(), "female": false });
    g.player.look = Some(serde_json::from_value(look).unwrap());
    g.tick();
    assert_eq!(target(&mut g, P, GHOUL_RAD), 1.0);
    // A player's ability without conditions is in the permanent pool.
    assert_eq!(call(&mut g, P, GET_PERMANENT_AV, &[code(RAD_RESIST)]), base + 50.0);
    g.player.look.as_mut().unwrap().race = FormId(RACE_HUMAN);
    g.tick();
    assert_eq!(target(&mut g, P, GHOUL_RAD), 0.0);
    assert_eq!(av(&mut g, P, RAD_RESIST), base);
}

/// #7044: ResurrectActor rolls a dead leveled actor's pick again; when the new pick is the
/// other record, the old pick's record and race abilities leave it with their effects and
/// the new pick's come, while an ability a script added stays.
#[test]
fn a_resurrection_roll_swaps_the_old_picks_abilities_for_the_new_ones() {
    let f = fixture();
    let mut g = game(&f);
    let r = FormId(LIST_PICK_REF);
    let ghoul_at = |g: &mut Game, rolls: u32| {
        g.extra.entry(r).or_default().rolls = rolls;
        g.record_abilities(r) == [FormId(DT_ABILITY)]
    };
    // Rolls that keep the first pick (abilities may have been given at 0 already) and a
    // next roll that gives the other one.
    let was_ghoul = ghoul_at(&mut g, 0);
    let rolls = (0..64).find(|&k| ghoul_at(&mut g, k) == was_ghoul && ghoul_at(&mut g, k + 1) != was_ghoul).expect("a roll that gives the other pick");
    assert_eq!(ghoul_at(&mut g, rolls), was_ghoul);
    let (old, new): (&[u32], &[u32]) = if was_ghoul { (&[DT_ABILITY, GHOUL_RAD], &[TOUGHNESS]) } else { (&[TOUGHNESS], &[DT_ABILITY, GHOUL_RAD]) };
    for &s in old {
        assert_eq!(target(&mut g, r, s), 1.0, "the first pick's {s:#x}");
    }
    call(&mut g, r, ADD_SPELL, &[form(RAD_IMMUNITY)]);
    assert_eq!(target(&mut g, r, RAD_IMMUNITY), 1.0);
    g.extra.get_mut(&r).unwrap().dead = true;
    g.resurrect(r, false);
    assert_eq!(g.rolls(r), rolls + 1);
    assert_eq!(ghoul_at(&mut g, rolls + 1), !was_ghoul, "the other pick now");
    for &s in old {
        assert!(!g.effects.iter().any(|e| e.target == r && e.source == FormId(s)), "the old pick's {s:#x} ended");
        assert_eq!(target(&mut g, r, s), 0.0, "the old pick's {s:#x}");
    }
    for &s in new {
        assert_eq!(target(&mut g, r, s), 1.0, "the new pick's {s:#x}");
    }
    assert_eq!(target(&mut g, r, RAD_IMMUNITY), 1.0, "a script's AddSpell stays");
    // Given once: the frames after add and take nothing more.
    g.tick();
    for &s in old {
        assert_eq!(target(&mut g, r, s), 0.0, "the old pick's {s:#x} after a frame");
    }
}

/// Saved and restored: abilities are not given twice, worn effects stay tied to their
/// item.
#[test]
fn abilities_and_worn_effects_are_saved() {
    let f = fixture();
    let mut g = game(&f);
    g.world.add_item(P, FormId(HAT), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(HAT)]);
    g.tick();
    call(&mut g, FormId(ROBOT_REF), REMOVE_SPELL, &[form(DT_ABILITY)]);
    let s = g.snapshot();
    let text = serde_json::to_string(&s).unwrap();
    let back: fnv_game::game::GameSnapshot = serde_json::from_str(&text).unwrap();
    let world = World::restore(&f.forms, &f.refs, &back.sim).unwrap();
    let mut h = fnv_extender::restore(&f.data, world, g.cfg, &back).unwrap();
    let n = h.effects.len();
    h.tick();
    assert_eq!(h.effects.len(), n);
    assert_eq!(target(&mut h, FormId(ROBOT_REF), DT_ABILITY), 0.0);
    assert_eq!(target(&mut h, FormId(ROBOT_REF), RAD_IMMUNITY), 1.0);
    assert_eq!(av(&mut h, P, PERCEPTION), 6.0);
    call(&mut h, P, UNEQUIP, &[form(HAT)]);
    assert_eq!(av(&mut h, P, PERCEPTION), 5.0);
}

/// Every actor but the player has the engine's "Head Crippled" ability
/// (docs/spec-notes/crippled-limbs.md §2), though no record lists it: Perception −4 while
/// the head's condition is at 0 or below, back when it heals. The player's comes from the
/// masters' own script (`PlayerConcussed`).
#[test]
fn a_crippled_head_lowers_perception() {
    use fnv_game::functions::{add_actor_value_damage, restore_actor_value_damage};
    let f = fixture();
    let mut g = game(&f);
    let robot = FormId(ROBOT_REF);
    set_actor_value_current(&mut g, robot, PERCEPTION, 5.0).unwrap();
    g.tick();
    assert_eq!(target(&mut g, robot, HEAD_CRIPPLED), 1.0);
    assert_eq!(target(&mut g, P, HEAD_CRIPPLED), 0.0);
    assert_eq!(av(&mut g, robot, PERCEPTION), 5.0);
    add_actor_value_damage(&mut g, robot, 25, 100.0);
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(av(&mut g, robot, PERCEPTION), 1.0);
    restore_actor_value_damage(&mut g, robot, 25, 100.0);
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(av(&mut g, robot, PERCEPTION), 5.0);
}

/// A lasting spell cast while its effect's conditions fail keeps the effect, inactive:
/// it takes hold once they pass (the masters' `PlayerConcussed`, cast by `GenericScript`
/// while the head is whole; docs/spec-notes/crippled-limbs.md §2).
#[test]
fn a_lasting_spell_cast_before_its_conditions_pass_takes_hold_later() {
    use fnv_game::functions::{add_actor_value_damage, restore_actor_value_damage};
    let f = fixture();
    let mut g = game(&f);
    g.tick();
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    g.apply_magic_item(P, FormId(CONCUSSED), None, false);
    assert_eq!(call(&mut g, P, HAS_MAGIC_EFFECT, &[form(REDUCE_PER)]), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    add_actor_value_damage(&mut g, P, 25, 100.0);
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(av(&mut g, P, PERCEPTION), 1.0);
    restore_actor_value_damage(&mut g, P, 25, 100.0);
    for _ in 0..90 {
        g.tick();
    }
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
}

/// A perk's ability is on the player while the perk is held: the highest rank's alone,
/// and gone with the perk (docs/spec-notes/levelup.md §9).
#[test]
fn perk_abilities_follow_the_perks() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    fnv_game::perks::gain_rank(&mut g, FormId(SHARP_EYES));
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);
    assert_eq!(target(&mut g, P, PERK_SPELL_1), 1.0);
    // Rank 2: its own ability (+2) in place of rank 1's.
    fnv_game::perks::gain_rank(&mut g, FormId(SHARP_EYES));
    assert_eq!(av(&mut g, P, PERCEPTION), 7.0);
    assert_eq!(target(&mut g, P, PERK_SPELL_1), 0.0);
    // RemovePerk: the ability goes.
    g.player.perks.remove(&FormId(SHARP_EYES));
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    assert_eq!(target(&mut g, P, PERK_SPELL_2), 0.0);
}

/// GetBaseSpellListSpells reads the Use Actor Effect List template's list through NPC
/// records, in record order (actors.md §2.2; observed: tmpl3, #1057).
#[test]
fn base_spell_list_follows_the_actor_effect_template() {
    use fnv_script::vm::XVal;
    let f = fixture();
    let mut g = game(&f);
    let mut q = |body: &str| g.run_query(&format!("Begin Function {{ }}
{body}
End
"), Default::default()).expect("the query runs");
    for npc in ["Robot", "RobotCopy"] {
        assert_eq!(q(&format!("SetFunctionValue (ar_Size (GetBaseSpellListSpells {npc}))")), XVal::Num(3.0), "{npc}");
        assert_eq!(q(&format!("SetFunctionValue ((GetBaseSpellListSpells {npc})[0])")), XVal::Ref(DT_ABILITY), "{npc}");
    }
    // GenericAddForm starts from the same list: the template's three, then the new one.
    q("GenericAddForm 6, RobotCopy, GhoulRad, -2");
    assert_eq!(q("SetFunctionValue (ar_Size (GetBaseSpellListSpells RobotCopy))"), XVal::Num(4.0));
    assert_eq!(q("SetFunctionValue ((GetBaseSpellListSpells RobotCopy)[0])"), XVal::Ref(DT_ABILITY));
    assert_eq!(q("SetFunctionValue ((GetBaseSpellListSpells RobotCopy)[3])"), XVal::Ref(GHOUL_RAD));
}

/// The player's speed follows Speed Mult at once: SetAV and ModAV count without an
/// equipment change (issue #1742: the original waited for one, which the owner ruled a
/// bug; actors.md §8.10, The player).
#[test]
fn player_speed_follows_speed_mult_at_once() {
    const SET_AV: u16 = 0x100F;
    const MOD_AV: u16 = 0x1010;
    let speed = code(fnv_game::actor_values::SPEED_MULTIPLIER);
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(g.move_speed_mult(P), 1.0);
    call(&mut g, P, SET_AV, &[speed.clone(), ArgValue::Value(Value::Num(150.0))]);
    assert_eq!(g.move_speed_mult(P), 1.5);
    call(&mut g, P, MOD_AV, &[speed, ArgValue::Value(Value::Num(-100.0))]);
    assert_eq!(g.move_speed_mult(P), 0.5);
}

fn object_effect_fixture() -> Fixture {
    const PLAIN_HOOD: u32 = 0x893;
    const ENCH_BURN: u32 = 0x883;
    const ENCH_SHOCK: u32 = 0x884;
    const PISTOL: u32 = 0x894;
    const PLAIN_RIFLE: u32 = 0x895;
    const BLAST: u32 = 0x896;
    const TIN_CAN: u32 = 0x897;

    let mgefs = [
        mgef(MOD_PER, "IncPer", 2, 6),
        mgef(REDUCE_AGI, "RedAgi", 2 | 4, 10),
        mgef(REDUCE_PER, "ReducePerception", 2 | 4, 6),
    ]
    .concat();
    let enchs = [
        ench(ENCH_HAT, "EnchHat", 3, vec![effect(MOD_PER, 1, 6, vec![])]),
        ench(ENCH_METAL, "EnchMetal", 3, vec![effect(REDUCE_AGI, 1, 10, vec![])]),
        ench(ENCH_BURN, "EnchBurn", 2, vec![effect(REDUCE_PER, 2, 6, vec![])]),
        ench(ENCH_SHOCK, "EnchShock", 2, vec![effect(REDUCE_AGI, 2, 10, vec![])]),
    ]
    .concat();
    let plain_hood = {
        let bmdt = [u32s(&[1 << 0]), vec![0; 4]].concat();
        let data = [u32s(&[1, 100]), f32b(1.0)].concat();
        record(b"ARMO", 0, PLAIN_HOOD, &[sub(b"EDID", z("PlainHood")), sub(b"BMDT", bmdt), sub(b"DATA", data)])
    };
    let armos = [armo(HAT, "Hat", 1 << 0, ENCH_HAT), plain_hood].concat();
    let weaps = [
        record(b"WEAP", 0, PISTOL, &[sub(b"EDID", z("TestPistol")), sub(b"EITM", ENCH_BURN.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 15])]),
        record(b"WEAP", 0, PLAIN_RIFLE, &[sub(b"EDID", z("PlainRifle")), sub(b"DATA", vec![0; 15])]),
    ]
    .concat();
    let expls = record(b"EXPL", 0, BLAST, &[sub(b"EDID", z("TestBlast"))]);
    let miscs = record(b"MISC", 0, TIN_CAN, &[sub(b"EDID", z("TinCan"))]);
    let races = record(b"RACE", 0, RACE_HUMAN, &[sub(b"EDID", z("Human"))]);
    let npcs = npc(0x7, "Player", vec![acbs(0), sub(b"RNAM", RACE_HUMAN.to_le_bytes().to_vec())]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let bytes = [
        tes4(),
        top(b"MGEF", &mgefs),
        top(b"RACE", &races),
        top(b"NPC_", &npcs),
        top(b"ENCH", &enchs),
        top(b"ARMO", &armos),
        top(b"WEAP", &weaps),
        top(b"EXPL", &expls),
        top(b"MISC", &miscs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "ObjectEffects.esm".into()).unwrap()];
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

/// SetObjectEffect updates worn enchantments, actor values, GetObjectEffect, and
/// item_effect_text / GetItemEffectString live — including clearing while worn, adding to
/// unenchanted armor, and replacing a previously dispelled worn enchantment.
#[test]
fn set_object_effect_updates_worn_enchantments_and_item_effect_text_live() {
    use fnv_script::vm::XVal;
    const PLAIN_HOOD: u32 = 0x893;

    let f = object_effect_fixture();
    let mut g = game(&f);
    let q = |g: &mut Game<'_>, body: &str| {
        g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).expect("query runs")
    };

    // Authored baseline on Hat (ARMO EITM = ENCH_HAT, Perception +1).
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect Hat)"), XVal::Ref(ENCH_HAT));
    assert_eq!(g.item_effect_text(P, FormId(HAT)), "Perception +1");
    assert_eq!(q(&mut g, "SetFunctionValue (GetItemEffectString Hat)"), XVal::Str("Perception +1".into()));

    g.world.add_item(P, FormId(HAT), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(HAT)]);
    assert_eq!(target(&mut g, P, ENCH_HAT), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);

    // Clearing Hat's enchantment with omitted 2nd arg removes worn effects immediately.
    q(&mut g, "SetObjectEffect Hat");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect Hat)"), XVal::Ref(0));
    assert_eq!(g.object_effect(FormId(HAT)), None);
    assert_eq!(g.object_effect_override(FormId(HAT)), Some(None));
    assert_eq!(g.item_effect_text(P, FormId(HAT)), "");
    assert_eq!(q(&mut g, "SetFunctionValue (GetItemEffectString Hat)"), XVal::Str(String::new()));
    assert!(g.worn_enchantments(P).is_empty());
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);

    // Adding an Apparel enchantment to an already-worn plain hood activates immediately.
    g.world.add_item(P, FormId(PLAIN_HOOD), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(PLAIN_HOOD)]);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);
    assert_eq!(g.item_effect_text(P, FormId(PLAIN_HOOD)), "");

    q(&mut g, "SetObjectEffect PlainHood EnchHat");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect PlainHood)"), XVal::Ref(ENCH_HAT));
    assert_eq!(g.item_effect_text(P, FormId(PLAIN_HOOD)), "Perception +1");
    assert_eq!(q(&mut g, "SetFunctionValue (GetItemEffectString PlainHood)"), XVal::Str("Perception +1".into()));
    assert_eq!(target(&mut g, P, ENCH_HAT), 1.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 6.0);

    // Replacing an enchantment after Dispel clears stale worn_dispelled and applies the new one.
    call(&mut g, P, DISPEL, &[form(ENCH_HAT)]);
    g.tick();
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(av(&mut g, P, PERCEPTION), 5.0);

    q(&mut g, "SetObjectEffect PlainHood EnchMetal");
    assert_eq!(target(&mut g, P, ENCH_HAT), 0.0);
    assert_eq!(target(&mut g, P, ENCH_METAL), 1.0);
    assert_eq!(av(&mut g, P, AGILITY), 4.0);
    assert_eq!(g.item_effect_text(P, FormId(PLAIN_HOOD)), "Agility -1");
}

/// SetObjectEffect supports WEAP and EXPL (Weapon enchantments), keeps weapon enchantments
/// out of worn_enchantments / apparel card text, and refuses invalid form or enchantment kinds.
#[test]
fn set_object_effect_handles_weapons_explosions_and_refuses_invalid_kinds() {
    use fnv_script::vm::XVal;
    const ENCH_BURN: u32 = 0x883;
    const ENCH_SHOCK: u32 = 0x884;
    const PISTOL: u32 = 0x894;
    const PLAIN_RIFLE: u32 = 0x895;
    const BLAST: u32 = 0x896;
    const TIN_CAN: u32 = 0x897;

    let f = object_effect_fixture();
    let mut g = game(&f);
    let q = |g: &mut Game<'_>, body: &str| {
        g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).expect("query runs")
    };

    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestPistol)"), XVal::Ref(ENCH_BURN));
    assert_eq!(g.object_effect_override(FormId(PISTOL)), None);

    // Replace and clear on WEAP (both omitted 2nd arg and explicit null 0).
    q(&mut g, "SetObjectEffect TestPistol EnchShock");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestPistol)"), XVal::Ref(ENCH_SHOCK));
    assert_eq!(g.object_effect_override(FormId(PISTOL)), Some(Some(FormId(ENCH_SHOCK))));
    q(&mut g, "SetObjectEffect TestPistol 0");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestPistol)"), XVal::Ref(0));
    assert_eq!(g.object_effect_override(FormId(PISTOL)), Some(None));
    q(&mut g, "SetObjectEffect TestPistol EnchBurn");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestPistol)"), XVal::Ref(ENCH_BURN));
    q(&mut g, "SetObjectEffect TestPistol");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestPistol)"), XVal::Ref(0));
    assert_eq!(g.object_effect_override(FormId(PISTOL)), Some(None));

    // Set on EXPL (Weapon enchantment type 2).
    q(&mut g, "SetObjectEffect TestBlast EnchBurn");
    assert_eq!(q(&mut g, "SetFunctionValue (GetObjectEffect TestBlast)"), XVal::Ref(ENCH_BURN));
    assert_eq!(g.object_effect(FormId(BLAST)), Some(FormId(ENCH_BURN)));

    // Equipped WEAP with Weapon enchantment must not leak into worn_enchantments or item_effect_text.
    q(&mut g, "SetObjectEffect PlainRifle EnchBurn");
    g.world.add_item(P, FormId(PLAIN_RIFLE), 1).unwrap();
    call(&mut g, P, EQUIP, &[form(PLAIN_RIFLE)]);
    assert!(g.worn_enchantments(P).is_empty());
    assert_eq!(g.item_effect_text(P, FormId(PLAIN_RIFLE)), "");

    // Mismatched enchantment kinds, non-form 2nd args, and non-ARMO/WEAP/EXPL forms are refused without mutation.
    q(&mut g, "SetObjectEffect PlainRifle EnchHat");
    assert_eq!(g.object_effect(FormId(PLAIN_RIFLE)), Some(FormId(ENCH_BURN)));
    q(&mut g, "SetObjectEffect Hat EnchBurn");
    assert_eq!(g.object_effect(FormId(HAT)), Some(FormId(ENCH_HAT)));
    q(&mut g, "SetObjectEffect Hat TinCan");
    assert_eq!(g.object_effect(FormId(HAT)), Some(FormId(ENCH_HAT)));
    q(&mut g, "SetObjectEffect Hat -1");
    assert_eq!(g.object_effect(FormId(HAT)), Some(FormId(ENCH_HAT)));
    q(&mut g, "SetObjectEffect TinCan EnchHat");
    q(&mut g, "SetObjectEffect TinCan EnchBurn");
    assert_eq!(g.object_effect(FormId(TIN_CAN)), None);
    assert_eq!(g.object_effect_override(FormId(TIN_CAN)), None);
}

/// TempCloneForm clones snapshot effective SetObjectEffect overrides at clone time, isolate
/// post-clone edits in both directions (including clone-of-clone chains), and loaded
/// base-form overrides carry across take_session / put_session (excluding transient clones).
#[test]
fn set_object_effect_isolates_temp_clones_and_persists_base_overrides_in_session() {
    use fnv_script::vm::XVal;
    const PLAIN_HOOD: u32 = 0x893;
    const ENCH_SHOCK: u32 = 0x884;
    const PISTOL: u32 = 0x894;

    let f = object_effect_fixture();
    let mut g = game(&f);
    let q = |g: &mut Game<'_>, body: &str| {
        g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).expect("query runs")
    };

    // Clone of an unmodified form snapshots its authored EITM and stays isolated from later base edits.
    let XVal::Ref(unmod_clone_id) = q(
        &mut g,
        "ref rUnmod\nlet rUnmod := TempCloneForm Hat\nSetFunctionValue rUnmod",
    ) else {
        panic!("TempCloneForm must return a ref");
    };
    let unmod_clone = FormId(unmod_clone_id);
    assert_eq!(g.object_effect(unmod_clone), Some(FormId(ENCH_HAT)));

    // Pre-clone override on PlainHood carries over to its clone and clone-of-clone.
    q(&mut g, "SetObjectEffect PlainHood EnchMetal");
    let XVal::Ref(clone_id) = q(
        &mut g,
        "ref rClone\nlet rClone := TempCloneForm PlainHood\nPlayer.AuxVarSetRef \"*clone\" rClone\nSetFunctionValue rClone",
    ) else {
        panic!("TempCloneForm must return a ref");
    };
    let clone = FormId(clone_id);
    assert_eq!(g.object_effect(clone), Some(FormId(ENCH_METAL)));

    let XVal::Ref(chain_id) = q(
        &mut g,
        "ref rClone\nref rChain\nlet rClone := Player.AuxVarGetRef \"*clone\"\nlet rChain := TempCloneForm rClone\nSetFunctionValue rChain",
    ) else {
        panic!("TempCloneForm must return a ref");
    };
    let chain = FormId(chain_id);
    assert_eq!(g.object_effect(chain), Some(FormId(ENCH_METAL)));

    // Override clone independently without mutating base PlainHood or clone-of-clone.
    q(&mut g, "ref rClone\nlet rClone := Player.AuxVarGetRef \"*clone\"\nSetObjectEffect rClone EnchHat");
    assert_eq!(g.object_effect(clone), Some(FormId(ENCH_HAT)));
    assert_eq!(g.object_effect(FormId(PLAIN_HOOD)), Some(FormId(ENCH_METAL)));
    assert_eq!(g.object_effect(chain), Some(FormId(ENCH_METAL)));

    // Explicit clear on clone stops at clone and does not fall through to base PlainHood.
    q(&mut g, "ref rClone\nlet rClone := Player.AuxVarGetRef \"*clone\"\nSetObjectEffect rClone");
    assert_eq!(g.object_effect(clone), None);
    assert_eq!(g.object_effect(FormId(PLAIN_HOOD)), Some(FormId(ENCH_METAL)));
    assert_eq!(g.object_effect(chain), Some(FormId(ENCH_METAL)));

    // Post-clone edits on base Hat and PlainHood do not leak into earlier clones.
    q(&mut g, "SetObjectEffect Hat");
    q(&mut g, "SetObjectEffect PlainHood EnchHat");
    q(&mut g, "SetObjectEffect TestPistol EnchShock");
    assert_eq!(g.object_effect(unmod_clone), Some(FormId(ENCH_HAT)));
    assert_eq!(g.object_effect(clone), None);
    assert_eq!(g.object_effect(chain), Some(FormId(ENCH_METAL)));

    // Session handoff carries loaded base-form overrides and excludes transient clones.
    let session = g.take_session();

    let mut g2 = game(&f);
    g2.put_session(session);
    assert_eq!(g2.object_effect(FormId(HAT)), None);
    assert_eq!(g2.object_effect_override(FormId(HAT)), Some(None));
    assert_eq!(g2.object_effect(FormId(PLAIN_HOOD)), Some(FormId(ENCH_HAT)));
    assert_eq!(g2.object_effect(FormId(PISTOL)), Some(FormId(ENCH_SHOCK)));
    assert_eq!(g2.object_effect_override(clone), None);
    assert_eq!(g2.object_effect_override(unmod_clone), None);
    assert_eq!(g2.object_effect_override(chain), None);

    g2.world.add_item(P, FormId(HAT), 1).unwrap();
    call(&mut g2, P, EQUIP, &[form(HAT)]);
    assert_eq!(av(&mut g2, P, PERCEPTION), 5.0);
    assert_eq!(g2.item_effect_text(P, FormId(HAT)), "");

    g2.world.add_item(P, FormId(PLAIN_HOOD), 1).unwrap();
    call(&mut g2, P, EQUIP, &[form(PLAIN_HOOD)]);
    assert_eq!(av(&mut g2, P, PERCEPTION), 6.0);
    assert_eq!(g2.item_effect_text(P, FormId(PLAIN_HOOD)), "Perception +1");
}

mod add_spell_reentrancy;

const SET_AV: u16 = 0x100F;
const MOD_AV: u16 = 0x1010;
const ADD_ITEM: u16 = 0x1002;
const GET_ITEM_COUNT: u16 = 0x102F;
const KILL_ACTOR: u16 = 0x108B;
const RESURRECT_ACTOR: u16 = 0x108C;
const STRENGTH: u16 = 5;
const ENDURANCE: u16 = 7;

/// A spawned Mutant (its record: S.P.E.C.I.A.L. 5, no item list, TOUGHNESS) given what
/// #7395's capture t4b_07 gave two spawned settlers: a SetAV, a ModAV of Strength, an
/// item and an AddSpell'd ability; then killed.
fn given_and_killed(g: &mut Game) -> FormId {
    let r = g.create_at(FormId(MUTANT), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    g.tick();
    assert_eq!(target(g, r, TOUGHNESS), 1.0);
    call(g, r, SET_AV, &[code(DAMAGE_THRESHOLD), ArgValue::Value(Value::Num(7.0))]);
    call(g, r, SET_AV, &[code(ENDURANCE), ArgValue::Value(Value::Num(9.0))]);
    call(g, r, MOD_AV, &[code(STRENGTH), ArgValue::Value(Value::Num(3.0))]);
    call(g, r, ADD_ITEM, &[form(HAT), ArgValue::Value(Value::Num(1.0))]);
    call(g, r, ADD_SPELL, &[form(RAD_IMMUNITY)]);
    assert_eq!(call(g, r, GET_BASE_AV, &[code(DAMAGE_THRESHOLD)]), 7.0);
    assert_eq!(av(g, r, ENDURANCE), 9.0);
    assert_eq!(av(g, r, STRENGTH), 8.0);
    assert_eq!(call(g, r, GET_ITEM_COUNT, &[form(HAT)]), 1.0);
    assert_eq!(target(g, r, RAD_IMMUNITY), 1.0);
    call(g, r, KILL_ACTOR, &[]);
    assert!(g.is_dead(r));
    r
}

/// #7395: `ResurrectActor 0` is a full reset [observed: w6d7_38, ModAV and items; o43,
/// #7739, SetAV Variable05 1 to 0; hypothesis: reported in #7395 from t4b_07,
/// IsSpellTarget JasonBrightGlowSpell 1 to 0]: the SetAV,
/// the ModAV, the added item and the added ability go; what the record gives stays.
#[test]
fn resurrect_actor_0_takes_back_what_scripts_gave() {
    let f = fixture();
    let mut g = game(&f);
    let r = given_and_killed(&mut g);
    let dt_record = {
        let fresh = g.create_at(FormId(MUTANT), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
        call(&mut g, fresh, GET_BASE_AV, &[code(DAMAGE_THRESHOLD)])
    };
    call(&mut g, r, RESURRECT_ACTOR, &[ArgValue::Value(Value::Num(0.0))]);
    g.tick();
    assert!(!g.is_dead(r));
    assert_eq!(call(&mut g, r, GET_BASE_AV, &[code(DAMAGE_THRESHOLD)]), dt_record, "the SetAV is gone");
    assert_eq!(av(&mut g, r, ENDURANCE), 5.0, "the SetAV of an attribute is gone");
    assert_eq!(av(&mut g, r, STRENGTH), 5.0, "the ModAV is gone");
    assert_eq!(call(&mut g, r, GET_PERMANENT_AV, &[code(STRENGTH)]), 5.0);
    assert_eq!(call(&mut g, r, GET_ITEM_COUNT, &[form(HAT)]), 0.0, "the added item is gone");
    assert_eq!(target(&mut g, r, RAD_IMMUNITY), 0.0, "the added ability is gone");
    assert!(!g.effects.iter().any(|e| e.target == r && e.source == FormId(RAD_IMMUNITY)));
    assert_eq!(target(&mut g, r, TOUGHNESS), 1.0, "its record's ability stays");
    assert_eq!(g.rolls(r), 1);
    // Frames after do not give the ability back (AddSpell put it on the base too).
    g.tick();
    assert_eq!(target(&mut g, r, RAD_IMMUNITY), 0.0);
}

/// #7395: `ResurrectActor 1` keeps the actor as it was [observed: w6d7_38, ModAV and the
/// added items kept; hypothesis: reported in #7395 from t4b_07, Variable05 2 to 2,
/// Strength 8 to 8, Caps 131 to 131, IsSpellTarget JasonBrightGlowSpell 1 to 1]: nothing
/// goes, and nothing is rolled again [hypothesis: observer check 7395-resurrect-actor-items-and-picks].
#[test]
fn resurrect_actor_1_keeps_what_scripts_gave_and_rolls_nothing() {
    let f = fixture();
    let mut g = game(&f);
    let r = given_and_killed(&mut g);
    call(&mut g, r, RESURRECT_ACTOR, &[ArgValue::Value(Value::Num(1.0))]);
    g.tick();
    assert!(!g.is_dead(r));
    assert_eq!(call(&mut g, r, GET_BASE_AV, &[code(DAMAGE_THRESHOLD)]), 7.0);
    assert_eq!(av(&mut g, r, ENDURANCE), 9.0);
    assert_eq!(av(&mut g, r, STRENGTH), 8.0);
    assert_eq!(call(&mut g, r, GET_ITEM_COUNT, &[form(HAT)]), 1.0);
    assert_eq!(target(&mut g, r, RAD_IMMUNITY), 1.0);
    assert_eq!(target(&mut g, r, TOUGHNESS), 1.0);
    assert_eq!(g.rolls(r), 0, "not rolled again");
    let raised = g.take_resurrections();
    assert_eq!((raised.len(), raised[0].animate, raised[0].regenerated, raised[0].rolls), (1, true, true, 0));

    // A placed leveled actor keeps its pick: no roll, its pick's abilities as they were.
    let p = FormId(LIST_PICK_REF);
    let pick = g.record_abilities(p);
    for rolls in 0..8 {
        g.extra.entry(p).or_default().rolls = rolls;
        g.extra.get_mut(&p).unwrap().dead = true;
        call(&mut g, p, RESURRECT_ACTOR, &[ArgValue::Value(Value::Num(1.0))]);
        assert_eq!(g.rolls(p), rolls, "ResurrectActor 1 rolls nothing");
    }
    g.extra.get_mut(&p).unwrap().rolls = 0;
    assert_eq!(g.record_abilities(p), pick);
}
