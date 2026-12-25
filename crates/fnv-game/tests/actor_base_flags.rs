//! Live consumers of `SetActorBaseFlagsLow` and `SetActorBaseFlagsHigh` (`ACBS/flags`,
//! docs/spec-notes/ext-last-core.md §10): record-type guards (`NPC_` vs `CREA`), low/high
//! half preservation, template inheritance boundaries, and placed `LVLN`/`LVLC` resolution.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const CLASS_VENDOR: u32 = 0x700;
const NPC_BASE: u32 = 0x800;
const CREA_BASE: u32 = 0x801;
const CREA_TEMPLATE: u32 = 0x802;
const CREA_CHILD: u32 = 0x803;
const CREA_LEVELED_MEMBER: u32 = 0x804;
const CREA_LVLC: u32 = 0x805;
const CREA_FLYER: u32 = 0x806;
const CREA_FLYER_LVLC: u32 = 0x807;
const CREA_MODEL_CHILD: u32 = 0x808;
const CREA_BASE_CHILD: u32 = 0x809;
const CREA_MUTANT: u32 = 0x80A;
const CREA_TRAITS_CHILD: u32 = 0x80B;
const CREA_STATS_CHILD: u32 = 0x80C;
const CREA_MUTANT_LVLC: u32 = 0x80D;
const CREA_GRANDCHILD: u32 = 0x80E;
const CREA_SCREEN: u32 = 0x80F;
const CREA_LISTED_BASE: u32 = 0x810;

const NPC_REF: FormId = FormId(0x300);
const CREA_REF: FormId = FormId(0x301);
const CREA_CHILD_REF: FormId = FormId(0x302);
const CREA_LEVELED_REF: FormId = FormId(0x303);
const FLYER_LEVELED_REF: FormId = FormId(0x304);
const MODEL_CHILD_REF: FormId = FormId(0x305);
const BASE_CHILD_REF: FormId = FormId(0x306);
const TRAITS_CHILD_REF: FormId = FormId(0x307);
const STATS_CHILD_REF: FormId = FormId(0x308);
const MUTANT_LEVELED_REF: FormId = FormId(0x309);
const CREA_GRANDCHILD_REF: FormId = FormId(0x30A);
const SCREEN_REF: FormId = FormId(0x30B);
const LISTED_BASE_REF: FormId = FormId(0x30C);

/// ACBS "Flies" (bit 5) and "Immobile" (bit 23) as authored in the record.
const FLIES: u32 = 1 << 5;
const IMMOBILE: u32 = 1 << 23;

/// ACBS Not Pushable (27), No Rotating To Head-track (30) and CREA No Head, No Right Arm,
/// No Left Arm (15-17).
const MINOR: u32 = (1 << 27) | (1 << 30) | (1 << 15) | (1 << 16) | (1 << 17);

const TMPL_TRAITS: u16 = 1;
const TMPL_STATS: u16 = 1 << 1;
const TMPL_MODEL: u16 = 1 << 6;
const TMPL_BASE: u16 = 1 << 7;

fn acbs_full(flags: u32, level_raw: u16, calc_min: u16, calc_max: u16, template_flags: u16) -> fnv_esm::raw::Subrecord {
    let mut d = Vec::with_capacity(24);
    d.extend(flags.to_le_bytes()); // flags (4)
    d.extend(50u16.to_le_bytes()); // fatigue (2)
    d.extend(0u16.to_le_bytes()); // barter_gold (2)
    d.extend(level_raw.to_le_bytes()); // level_or_level_mult_raw (2)
    d.extend(calc_min.to_le_bytes()); // calc_min (2)
    d.extend(calc_max.to_le_bytes()); // calc_max (2)
    d.extend(100u16.to_le_bytes()); // speed_multiplier (2)
    d.extend(0f32.to_le_bytes()); // karma (4)
    d.extend(0i16.to_le_bytes()); // disposition_base (2)
    d.extend(template_flags.to_le_bytes()); // template_flags (2)
    sub(b"ACBS", d)
}

fn aidt(aggression: u8, assistance: u8, services: u32) -> fnv_esm::raw::Subrecord {
    let mut d = vec![0u8; 20];
    d[0] = aggression;
    d[1] = 2; // confidence
    d[2] = 50; // energy
    d[3] = 50; // responsibility
    d[4] = 0; // mood
    d[8..12].copy_from_slice(&services.to_le_bytes());
    d[15] = assistance;
    sub(b"AIDT", d)
}

fn clas(fid: u32, edid: &str, services: u32) -> Vec<u8> {
    // CLAS DATA: tag_skills[4] (16), flags (4), buys_sells_services (4), teaches (1), max_training (1), unused (2) = 28 bytes
    let mut d = vec![0u8; 28];
    d[20..24].copy_from_slice(&services.to_le_bytes());
    record(b"CLAS", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"DATA", d)])
}

fn npc(fid: u32, edid: &str, flags: u32, level_raw: u16, class_id: u32, ai_services: u32) -> Vec<u8> {
    let subs = vec![
        sub(b"EDID", z(edid)),
        sub(b"FULL", z(edid)),
        acbs_full(flags, level_raw, 1, 20, 0),
        sub(b"CNAM", class_id.to_le_bytes().to_vec()),
        sub(b"DATA", [50i32.to_le_bytes().to_vec(), vec![5; 7]].concat()),
        aidt(0, 0, ai_services),
    ];
    record(b"NPC_", 0, fid, &subs)
}

fn crea(fid: u32, edid: &str, flags: u32, level_raw: u16, template: Option<(u32, u16)>) -> Vec<u8> {
    let mut subs = vec![
        sub(b"EDID", z(edid)),
        sub(b"FULL", z(edid)),
        acbs_full(flags, level_raw, 1, 20, template.map_or(0, |(_, tf)| tf)),
        aidt(0, 0, 0),
    ];
    if let Some((t, _)) = template {
        subs.push(sub(b"TPLT", t.to_le_bytes().to_vec()));
    }
    record(b"CREA", 0, fid, &subs)
}

/// A creature with a CREA DATA (type, then the stats; schema `gameplay.json`).
fn crea_typed(fid: u32, edid: &str, kind: u8, template: Option<(u32, u16)>) -> Vec<u8> {
    let mut data = vec![kind, 50, 0, 0];
    data.extend(10i16.to_le_bytes()); // health
    data.extend([0, 0]); // unused
    data.extend(5i16.to_le_bytes()); // damage
    data.extend([5u8; 7]); // attributes
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), acbs_full(0, 5, 1, 20, template.map_or(0, |(_, tf)| tf)), aidt(0, 0, 0), sub(b"DATA", data)];
    if let Some((t, _)) = template {
        subs.push(sub(b"TPLT", t.to_le_bytes().to_vec()));
    }
    record(b"CREA", 0, fid, &subs)
}

fn placed(sig: &[u8; 4], fid: FormId, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let classes = clas(CLASS_VENDOR, "TestVendorClass", 0x0002); // Apparel service bit
    let npcs = npc(NPC_BASE, "TestNpcBase", 0, 5, CLASS_VENDOR, 0x0001); // Weapons service bit
    let creas = [
        crea(CREA_BASE, "TestCreaBase", 0, 1000, None),
        crea(CREA_TEMPLATE, "TestCreaTemplate", 0, 5, None),
        crea(CREA_CHILD, "TestCreaChild", 0, 5, Some((CREA_TEMPLATE, TMPL_BASE | TMPL_MODEL))),
        crea(CREA_LEVELED_MEMBER, "TestCreaLeveledMember", 0, 5, None),
        crea(CREA_FLYER, "TestCreaFlyer", FLIES | IMMOBILE | MINOR, 5, None),
        crea(CREA_MODEL_CHILD, "TestCreaModelChild", 0, 5, Some((CREA_FLYER, TMPL_MODEL))),
        crea(CREA_BASE_CHILD, "TestCreaBaseChild", 0, 5, Some((CREA_FLYER, TMPL_BASE))),
        // Super Mutant (4) template; children of type Animal (0) taking Traits or the rest.
        crea_typed(CREA_MUTANT, "TestCreaMutant", 4, None),
        crea_typed(CREA_TRAITS_CHILD, "TestCreaTraitsChild", 0, Some((CREA_MUTANT, TMPL_TRAITS))),
        crea_typed(CREA_STATS_CHILD, "TestCreaStatsChild", 0, Some((CREA_MUTANT, TMPL_STATS | TMPL_BASE | TMPL_MODEL))),
        crea(CREA_GRANDCHILD, "TestCreaGrandchild", 0, 5, Some((CREA_CHILD, TMPL_BASE))),
        // Immobile itself, base data from the walking TestCreaBase; and none of its own,
        // base data from the list that picks the Immobile flyer.
        crea(CREA_SCREEN, "TestCreaScreen", IMMOBILE, 5, Some((CREA_BASE, TMPL_BASE))),
        crea(CREA_LISTED_BASE, "TestCreaListedBase", 0, 5, Some((CREA_FLYER_LVLC, TMPL_BASE))),
    ]
    .concat();
    let lvlo = [1i16.to_le_bytes().to_vec(), vec![0; 2], CREA_LEVELED_MEMBER.to_le_bytes().to_vec(), 1i16.to_le_bytes().to_vec(), vec![0; 2]].concat();
    let lvlc = record(b"LVLC", 0, CREA_LVLC, &[sub(b"EDID", z("TestCreaLvlc")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", lvlo)]);
    let flyer_lvlo = [1i16.to_le_bytes().to_vec(), vec![0; 2], CREA_FLYER.to_le_bytes().to_vec(), 1i16.to_le_bytes().to_vec(), vec![0; 2]].concat();
    let flyer_lvlc = record(b"LVLC", 0, CREA_FLYER_LVLC, &[sub(b"EDID", z("TestCreaFlyerLvlc")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", flyer_lvlo)]);

    let mutant_lvlo = [1i16.to_le_bytes().to_vec(), vec![0; 2], CREA_TRAITS_CHILD.to_le_bytes().to_vec(), 1i16.to_le_bytes().to_vec(), vec![0; 2]].concat();
    let mutant_lvlc = record(b"LVLC", 0, CREA_MUTANT_LVLC, &[sub(b"EDID", z("TestCreaMutantLvlc")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", mutant_lvlo)]);
    let refs = [
        placed(b"ACHR", NPC_REF, NPC_BASE, 100.0),
        placed(b"ACRE", CREA_REF, CREA_BASE, 200.0),
        placed(b"ACRE", CREA_CHILD_REF, CREA_CHILD, 300.0),
        placed(b"ACRE", CREA_LEVELED_REF, CREA_LVLC, 400.0),
        placed(b"ACRE", FLYER_LEVELED_REF, CREA_FLYER_LVLC, 500.0),
        placed(b"ACRE", MODEL_CHILD_REF, CREA_MODEL_CHILD, 600.0),
        placed(b"ACRE", BASE_CHILD_REF, CREA_BASE_CHILD, 700.0),
        placed(b"ACRE", TRAITS_CHILD_REF, CREA_TRAITS_CHILD, 800.0),
        placed(b"ACRE", STATS_CHILD_REF, CREA_STATS_CHILD, 900.0),
        placed(b"ACRE", MUTANT_LEVELED_REF, CREA_MUTANT_LVLC, 1000.0),
        placed(b"ACRE", CREA_GRANDCHILD_REF, CREA_GRANDCHILD, 1100.0),
        placed(b"ACRE", SCREEN_REF, CREA_SCREEN, 1200.0),
        placed(b"ACRE", LISTED_BASE_REF, CREA_LISTED_BASE, 1300.0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestFlagsCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"CLAS", &classes),
        top(b"NPC_", &npcs),
        top(b"CREA", &creas),
        top(b"LVLC", &[lvlc, flyer_lvlc, mutant_lvlc].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "ActorBaseFlags.esm".into()).unwrap()];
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

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap()
}

fn q_on(g: &mut Game, on: FormId, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx { self_ref: Some(on), ..RunCtx::default() }).unwrap()
}

fn is_essential(g: &mut Game, on: FormId) -> bool {
    q_on(g, on, "SetFunctionValue (IsEssential)") == XVal::Num(1.0)
}

#[test]
fn high_flags_drive_consumers_and_respect_record_type_guards() {
    let f = fixture();
    let mut g = game(&f);

    // Baseline creature: no high flags set.
    assert!(g.can_knock_down(CREA_REF));
    assert!(!g.no_vats_melee(CREA_REF));
    assert!(!g.allows_pc_dialogue(CREA_REF));
    assert!(!g.cant_open_doors(CREA_REF));
    assert!(!g.is_fixture(CREA_REF));
    assert!(!g.is_ghost(CREA_REF));
    assert!(!g.is_immune(CREA_REF));
    assert!(!g.no_combat_in_water(CREA_REF));
    assert!(g.pickpocket_refusal(CREA_REF).is_some());
    assert_eq!(q(&mut g, "SetFunctionValue (GetIsImmobile TestCreaBase)"), XVal::Num(0.0));

    // Set a low bit first (Essential = bit 1) to verify SetActorBaseFlagsHigh preserves low 16 bits.
    q(&mut g, "SetActorBaseFlagsLow 2 TestCreaBase");
    assert!(is_essential(&mut g, CREA_REF));

    // High bit 10 = No Knockdowns (ACBS bit 26), matching SetBit (GetActorBaseFlagsHigh r) 10.
    q(&mut g, "SetActorBaseFlagsHigh (SetBit (GetActorBaseFlagsHigh TestCreaBase) 10) TestCreaBase");
    assert_eq!(q(&mut g, "SetFunctionValue (GetActorBaseFlagsHigh TestCreaBase)"), XVal::Num(1024.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GetActorBaseFlagsLow TestCreaBase)"), XVal::Num(2.0));
    assert!(!g.can_knock_down(CREA_REF));
    assert!(!g.push_actor_away(None, CREA_REF, 10.0));
    assert!(is_essential(&mut g, CREA_REF), "low half preserved");

    // Set remaining creature high flags: No Right Arm (0), No Left Arm (1), No Combat in Water (2),
    // No VATS Melee (4), Allow PC Dialogue (5), Can't Open Doors (6), Immobile (7),
    // No Knockdowns (10), Not Pushable (11), Allow Pickpocket (12), Is Ghost (13),
    // No Rotating To Head-track (14), Invulnerable (15).
    let high_all: u32 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 10) | (1 << 11) | (1 << 12) | (1 << 13) | (1 << 14) | (1 << 15);
    q(&mut g, &format!("SetActorBaseFlagsHigh {high_all} TestCreaBase"));
    assert!(g.no_vats_melee(CREA_REF));
    assert!(g.allows_pc_dialogue(CREA_REF));
    assert!(g.cant_open_doors(CREA_REF));
    assert!(g.is_fixture(CREA_REF));
    assert!(g.is_ghost(CREA_REF));
    assert!(g.is_immune(CREA_REF));
    assert!(g.no_combat_in_water(CREA_REF));
    assert_eq!(q(&mut g, "SetFunctionValue (GetIsImmobile TestCreaBase)"), XVal::Num(1.0));
    let at = g.leveled_at(CREA_REF);
    let minor = g.runtime_minor_flags(FormId(CREA_BASE), CREA_REF, at);
    assert!(minor.no_right_arm && minor.no_left_arm && minor.not_pushable && minor.no_head_track);

    // Clear Is Ghost so pickpocket checks Allow Pickpocket (bit 28 / high bit 12) cleanly.
    let without_ghost = high_all & !(1 << 13);
    q(&mut g, &format!("SetActorBaseFlagsHigh {without_ghost} TestCreaBase"));
    assert!(!g.is_ghost(CREA_REF));
    assert!(g.is_immune(CREA_REF), "Invulnerable bit 31 still active");
    assert_eq!(g.pickpocket_refusal(CREA_REF), None, "Allow Pickpocket allows creature pickpocket");

    // Clear all high flags: consumers revert immediately.
    q(&mut g, "SetActorBaseFlagsHigh 0 TestCreaBase");
    assert!(g.can_knock_down(CREA_REF));
    assert!(!g.no_vats_melee(CREA_REF));
    assert!(!g.allows_pc_dialogue(CREA_REF));
    assert!(!g.cant_open_doors(CREA_REF));
    assert!(!g.is_fixture(CREA_REF));
    assert!(!g.is_immune(CREA_REF));
    assert!(g.pickpocket_refusal(CREA_REF).is_some());
    assert_eq!(q(&mut g, "SetFunctionValue (GetIsImmobile TestCreaBase)"), XVal::Num(0.0));

    // NPC_ record-type guards: CREA-only bits must NOT leak onto NPC_, while shared bits and
    // NPC_-only Autocalc Service (bit 23 / high bit 7) DO take effect.
    assert_eq!(g.services(NPC_REF), 0x0001, "authored AI services before Autocalc Service");
    q(&mut g, &format!("SetActorBaseFlagsHigh {high_all} TestNpcBase"));
    assert!(!g.can_knock_down(NPC_REF), "NPC No Knockdowns");
    assert!(g.no_vats_melee(NPC_REF), "NPC No VATS Melee");
    assert_eq!(g.services(NPC_REF), 0x0002, "NPC Autocalc Service (bit 23) switches to class services");
    assert!(!g.is_ghost(NPC_REF), "CREA bit 29 ignored on NPC_");
    assert!(!g.is_immune(NPC_REF), "CREA bit 31 ignored on NPC_");
    assert!(!g.is_fixture(NPC_REF), "CREA bit 23 Immobile ignored on NPC_");
    assert!(!g.allows_pc_dialogue(NPC_REF), "CREA bit 21 ignored on NPC_");
    assert!(!g.cant_open_doors(NPC_REF), "CREA bit 22 ignored on NPC_");
    assert!(!g.no_combat_in_water(NPC_REF), "CREA bit 18 ignored on NPC_");
    assert_eq!(q(&mut g, "SetFunctionValue (GetIsImmobile TestNpcBase)"), XVal::Num(0.0));
    let npc_minor = g.runtime_minor_flags(FormId(NPC_BASE), NPC_REF, g.leveled_at(NPC_REF));
    assert!(npc_minor.not_pushable && npc_minor.no_head_track);
    assert!(!npc_minor.no_right_arm && !npc_minor.no_left_arm, "CREA limb bits ignored on NPC_");
}

#[test]
fn low_flags_drive_consumers_and_preserve_high_half() {
    let f = fixture();
    let mut g = game(&f);

    // Set a high bit first (No VATS Melee = high bit 4) to verify SetActorBaseFlagsLow preserves it.
    q(&mut g, "SetActorBaseFlagsHigh 16 TestNpcBase");
    assert!(g.no_vats_melee(NPC_REF));

    let hp_before = g.max_health(NPC_REF);
    assert!(!g.actor_female(NPC_REF));
    assert!(!is_essential(&mut g, NPC_REF));
    assert!(!g.respawns(NPC_REF));
    assert!(!g.no_low_level_processing(NPC_REF));
    assert_eq!(g.no_blood(NPC_REF), (false, false));

    // NPC low flags: Female (0), Essential (1), Respawn (3), Auto-calc stats (4),
    // No Low Level Processing (9), No Blood Spray (11), No Blood Decal (12), plus bit 15 (CREA No Head).
    let npc_low: u32 = (1 << 0) | (1 << 1) | (1 << 3) | (1 << 4) | (1 << 9) | (1 << 11) | (1 << 12) | (1 << 15);
    q(&mut g, &format!("SetActorBaseFlagsLow {npc_low} TestNpcBase"));
    assert_eq!(q(&mut g, "SetFunctionValue (GetActorBaseFlagsHigh TestNpcBase)"), XVal::Num(16.0));
    assert!(g.no_vats_melee(NPC_REF), "high half preserved");
    assert!(g.actor_female(NPC_REF));
    assert!(is_essential(&mut g, NPC_REF));
    assert!(g.respawns(NPC_REF));
    assert!(g.no_low_level_processing(NPC_REF));
    assert_eq!(g.no_blood(NPC_REF), (true, true));
    assert!(g.max_health(NPC_REF) > hp_before, "Auto-calc stats adds level health bonus");
    let npc_minor = g.runtime_minor_flags(FormId(NPC_BASE), NPC_REF, g.leveled_at(NPC_REF));
    assert!(!npc_minor.no_head, "CREA bit 15 No Head ignored on NPC_");

    // Saved SetEssential override still takes precedence over session ACBS Essential bit.
    q(&mut g, "SetEssential TestNpcBase 0");
    assert!(!is_essential(&mut g, NPC_REF), "explicit SetEssential 0 wins over ACBS bit 1");

    // Creature low flags: bit 0 (Biped, NOT Female), Flies (5), Walks (6), PC Level Mult (7), No Head (15).
    assert_eq!(g.actor_level(CREA_REF), 1000.0);
    assert!(!g.keeps_out_of_water(CREA_REF));
    assert_eq!(g.vats_untargetable(CREA_REF), None);
    let crea_low: u32 = (1 << 0) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 15);
    q(&mut g, &format!("SetActorBaseFlagsLow {crea_low} TestCreaBase"));
    assert!(!g.actor_female(CREA_REF), "bit 0 is Biped on CREA, not Female");
    assert!(g.keeps_out_of_water(CREA_REF), "Walks/Flies without Swims keeps out of water");
    assert_eq!(g.vats_untargetable(CREA_REF), Some("an unaggressive flying creature"));
    assert_eq!(g.actor_level(CREA_REF), 1.0, "PC Level Mult 1000 at player level 1 => level 1");
    let crea_minor = g.runtime_minor_flags(FormId(CREA_BASE), CREA_REF, g.leveled_at(CREA_REF));
    assert!(crea_minor.no_head, "CREA bit 15 No Head active");

    // Setting Swims (bit 4) clears keeps_out_of_water.
    q(&mut g, &format!("SetActorBaseFlagsLow {} TestCreaBase", crea_low | (1 << 4)));
    assert!(!g.keeps_out_of_water(CREA_REF), "Swims allows water triangles");
}

#[test]
fn template_inheritance_and_leveled_actor_resolution() {
    let f = fixture();
    let mut g = game(&f);

    // Child uses template for Base Data + Model/Animation.
    // 1) Own-record flags (No Knockdowns = high bit 10, No VATS Melee = high bit 4) set on the
    //    template must NOT affect child, and neither do a creature's Is Ghost (high bit 13)
    //    and Invulnerable (high bit 15): VHDYesMan is Invulnerable, its Base Data template
    //    VMQTopsYesMan is not (#6518).
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaTemplate", (1 << 4) | (1 << 10) | (1 << 13) | (1 << 15)));
    assert!(g.can_knock_down(CREA_CHILD_REF), "Base Data template does not supply No Knockdowns");
    assert!(!g.no_vats_melee(CREA_CHILD_REF), "Base Data template does not supply No VATS Melee");
    assert!(!g.is_immune(CREA_CHILD_REF), "Base Data template does not supply Invulnerable");
    assert!(!g.is_ghost(CREA_CHILD_REF), "Base Data template does not supply Is Ghost");

    // Setting them on the child's own base DOES take effect, one at a time for the two
    // that both make it immune.
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaChild", (1 << 4) | (1 << 10) | (1 << 15)));
    assert!(!g.can_knock_down(CREA_CHILD_REF));
    assert!(g.no_vats_melee(CREA_CHILD_REF));
    assert!(g.is_immune(CREA_CHILD_REF), "the child's own Invulnerable holds");
    assert!(!g.is_ghost(CREA_CHILD_REF));
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaChild", (1 << 4) | (1 << 10) | (1 << 13)));
    assert!(g.is_ghost(CREA_CHILD_REF), "the child's own Is Ghost holds");
    // The template's own flags are cleared again for what follows.
    q(&mut g, "SetActorBaseFlagsHigh 0 TestCreaTemplate");
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaChild", (1 << 4) | (1 << 10)));

    // Base Data + Model/Animation low flags (Essential = 1, Respawn = 3, Walks = 6, No Blood Spray = 11)
    // on the template propagate to child.
    q(&mut g, &format!("SetActorBaseFlagsLow {} TestCreaTemplate", (1 << 1) | (1 << 3) | (1 << 6) | (1 << 11)));
    assert!(is_essential(&mut g, CREA_CHILD_REF));
    assert!(g.respawns(CREA_CHILD_REF));
    assert!(g.keeps_out_of_water(CREA_CHILD_REF));
    assert_eq!(g.no_blood(CREA_CHILD_REF), (true, false));

    // 2) Placed leveled creature (ACRE -> LVLC -> CREA_LEVELED_MEMBER): calling SetActorBaseFlagsHigh
    //    with the placed reference as receiver resolves the LVLC carrier to the spawned CREA base.
    assert!(g.can_knock_down(CREA_LEVELED_REF));
    q_on(&mut g, CREA_LEVELED_REF, "SetActorBaseFlagsHigh 1024");
    assert_eq!(q_on(&mut g, CREA_LEVELED_REF, "SetFunctionValue (GetActorBaseFlagsHigh)"), XVal::Num(1024.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GetActorBaseFlagsHigh TestCreaLeveledMember)"), XVal::Num(1024.0));
    assert!(!g.can_knock_down(CREA_LEVELED_REF));
}

#[test]
fn set_essential_on_a_base_data_template_reaches_its_children() {
    // Child -> Template and Grandchild -> Child -> Template, each link Use Base Data (#7072).
    let f = fixture();
    let mut g = game(&f);
    assert!(!is_essential(&mut g, CREA_CHILD_REF));
    assert!(!is_essential(&mut g, CREA_GRANDCHILD_REF));

    // 0 -> 1 on the template: both children read it.
    q(&mut g, "SetEssential TestCreaTemplate 1");
    assert!(is_essential(&mut g, CREA_CHILD_REF), "SetEssential on the Base Data template reaches the child");
    assert!(is_essential(&mut g, CREA_GRANDCHILD_REF), "and a two-link chain");
    // 1 -> 0 on the template.
    q(&mut g, "SetEssential TestCreaTemplate 0");
    assert!(!is_essential(&mut g, CREA_CHILD_REF));
    assert!(!is_essential(&mut g, CREA_GRANDCHILD_REF));

    // A write on the child, or on the middle link, is hidden by the template, as the
    // child's own ACBS bit is.
    q(&mut g, "SetEssential TestCreaChild 1");
    q(&mut g, "SetEssential TestCreaGrandchild 1");
    assert!(!is_essential(&mut g, CREA_CHILD_REF), "the child's own SetEssential is hidden by its Base Data template");
    assert!(!is_essential(&mut g, CREA_GRANDCHILD_REF), "neither link's SetEssential reaches past the template");

    // An actor without a Base Data template still reads its own base.
    q(&mut g, "SetEssential TestCreaBase 1");
    assert!(is_essential(&mut g, CREA_REF));
}

#[test]
fn set_essential_0_on_a_template_clears_its_acbs_essential_for_children() {
    let f = fixture();
    let mut g = game(&f);
    // Essential (bit 1) on the template's ACBS reaches the child through Base Data.
    q(&mut g, "SetActorBaseFlagsLow 2 TestCreaTemplate");
    assert!(is_essential(&mut g, CREA_CHILD_REF));
    assert!(is_essential(&mut g, CREA_GRANDCHILD_REF));
    q(&mut g, "SetEssential TestCreaTemplate 0");
    assert!(!is_essential(&mut g, CREA_CHILD_REF), "SetEssential 0 on the template clears the child (#7072)");
    assert!(!is_essential(&mut g, CREA_GRANDCHILD_REF));
}

#[test]
fn a_placed_leveled_creature_still_reads_its_placed_base_essential_write() {
    // A reference placed with a leveled list reads SetEssential's write on the list it
    // was placed with, not on the actor the list picked (unchanged by #7072).
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "SetEssential TestCreaLeveledMember 1");
    assert!(!is_essential(&mut g, CREA_LEVELED_REF), "the picked actor's write is not read");
    // What `SetEssential` stores for a base form named directly (`set_essential`).
    g.forms.essential.insert(FormId(CREA_LVLC), true);
    assert!(is_essential(&mut g, CREA_LEVELED_REF), "the placed list's write is read");
}

/// A creature placed through a leveled list is Immobile and Flies when its pick is: the
/// list's own record has no ACBS to read (#7069).
#[test]
fn a_leveled_creatures_pick_gives_it_immobile_and_flies() {
    let f = fixture();
    let g = game(&f);
    assert!(g.is_immobile(FLYER_LEVELED_REF), "the LVLC's pick is Immobile");
    assert!(g.flies(FLYER_LEVELED_REF), "the LVLC's pick Flies");
    assert!(!g.is_immobile(CREA_LEVELED_REF) && !g.flies(CREA_LEVELED_REF), "a pick with neither flag");
    assert!(!g.is_immobile(CREA_REF) && !g.flies(CREA_REF));
    assert!(!g.is_immobile(NPC_REF) && !g.flies(NPC_REF), "CREA bits ignored on NPC_");
}

/// A creature that Flies does not set off a floor mine, owned or not, its flag read
/// from a leveled list's pick or a "Use Model/Animation" template as anywhere else; a
/// walking creature does [documented: GECK wiki Animation Tab, "floor projectiles like
/// mines do not get triggered"] (#7360).
#[test]
fn a_flying_creature_does_not_set_off_a_mine() {
    use fnv_game::functions::sets_off_mine;
    let f = fixture();
    let g = game(&f);
    for owner in [None, Some(FormId(0x7F_0000))] {
        for flyer in [FLYER_LEVELED_REF, MODEL_CHILD_REF] {
            assert!(!sets_off_mine(&g, owner, flyer), "{flyer:?} flies (owner {owner:?})");
        }
        for walker in [CREA_REF, CREA_LEVELED_REF, BASE_CHILD_REF, NPC_REF] {
            assert!(sets_off_mine(&g, owner, walker), "{walker:?} walks (owner {owner:?})");
        }
    }
}

/// Flies comes through a template with "Use Model/Animation" (#7069), Immobile through no
/// actor template (#9900).
#[test]
fn a_templated_creature_takes_flies_with_its_model_and_immobile_from_no_actor_template() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.flies(MODEL_CHILD_REF), "Use Model/Animation supplies Flies");
    assert!(!g.is_immobile(MODEL_CHILD_REF), "Use Model/Animation does not supply Immobile");
    assert!(!g.is_immobile(BASE_CHILD_REF), "nor does Use Base Data from a creature");
    assert!(!g.flies(BASE_CHILD_REF), "Use Base Data does not supply Flies");
    // A session override on the template reaches the child too.
    q(&mut g, "SetActorBaseFlagsLow 0 TestCreaFlyer");
    assert!(!g.flies(MODEL_CHILD_REF));
    assert!(!g.flies(FLYER_LEVELED_REF));
}

/// #9900: Yes Man's screen. A creature flagged Immobile itself is so, and a fixture, though
/// the creature that supplies its base data walks; one whose base data comes from a
/// leveled list is as the list's pick is.
#[test]
fn a_creatures_own_immobile_flag_holds_over_its_base_data_template() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.is_immobile(SCREEN_REF), "flagged itself, its template not");
    assert!(g.is_fixture(SCREEN_REF), "calm and unarmed: it takes no part in a fight");
    assert!(g.is_immobile(LISTED_BASE_REF), "the pick of the list that supplies its base data");
    // Set on a template in play, it does not reach the child either.
    q(&mut g, "SetActorBaseFlagsHigh 128 TestCreaTemplate");
    assert!(!g.is_immobile(CREA_CHILD_REF));
    q(&mut g, "SetActorBaseFlagsHigh 0 TestCreaScreen");
    assert!(!g.is_immobile(SCREEN_REF) && !g.is_fixture(SCREEN_REF), "its own flag cleared in play");
}

/// Not Pushable, No Rotating To Head-track and the creatures' No Head / No Arm flags come
/// through a "Use Model/Animation" template (the Animation and Model List tabs), not a
/// "Use Base Data" one, in the record view and the session's (#7380).
#[test]
fn minor_flags_come_with_the_model_template() {
    let f = fixture();
    let mut g = game(&f);
    let all = |m: fnv_game::templates::MinorFlags| m.not_pushable && m.no_head_track && m.no_head && m.no_right_arm && m.no_left_arm;
    let none = |m: fnv_game::templates::MinorFlags| !(m.not_pushable || m.no_head_track || m.no_head || m.no_right_arm || m.no_left_arm);
    let (model_at, base_at) = (g.leveled_at(MODEL_CHILD_REF), g.leveled_at(BASE_CHILD_REF));
    assert!(all(g.data.minor_flags(FormId(CREA_MODEL_CHILD), MODEL_CHILD_REF, model_at)), "Use Model/Animation supplies them");
    assert!(none(g.data.minor_flags(FormId(CREA_BASE_CHILD), BASE_CHILD_REF, base_at)), "Use Base Data does not");
    assert!(all(g.runtime_minor_flags(FormId(CREA_MODEL_CHILD), MODEL_CHILD_REF, model_at)));
    assert!(none(g.runtime_minor_flags(FormId(CREA_BASE_CHILD), BASE_CHILD_REF, base_at)));
    // A session override of the template's No Rotating To Head-track (high bit 14) reaches the
    // model child (head_look.rs reads this view).
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaFlyer", (1 << 11) | (1 << 7)));
    let m = g.runtime_minor_flags(FormId(CREA_MODEL_CHILD), MODEL_CHILD_REF, model_at);
    assert!(m.not_pushable && !m.no_head_track, "the override clears No Rotating To Head-track");
    q(&mut g, &format!("SetActorBaseFlagsHigh {} TestCreaFlyer", (1 << 11) | (1 << 7) | (1 << 14)));
    assert!(g.runtime_minor_flags(FormId(CREA_MODEL_CHILD), MODEL_CHILD_REF, model_at).no_head_track);
}

/// Every reader of a creature's type takes it from the "Use Traits" source, a leveled
/// list's pick included: GetIsCreatureType, GetCreatureType (a reference or a base form),
/// `Game::creature_type` and re-arming (#7380).
#[test]
fn creature_type_follows_the_traits_template_everywhere() {
    let f = fixture();
    let mut g = game(&f);
    for (r, want) in [(TRAITS_CHILD_REF, 4), (MUTANT_LEVELED_REF, 4), (STATS_CHILD_REF, 0)] {
        assert_eq!(g.creature_type(r), Some(want), "{r:?}");
        assert_eq!(q_on(&mut g, r, "SetFunctionValue (GetIsCreatureType 4)"), XVal::Num(f64::from(u8::from(want == 4))), "{r:?}");
        assert_eq!(q_on(&mut g, r, "SetFunctionValue (GetCreatureType)"), XVal::Num(want as f64), "{r:?}");
        assert_eq!(g.rearms(r), want == 4, "{r:?} re-arms as a super mutant");
    }
    assert_eq!(q(&mut g, "SetFunctionValue (GetCreatureType TestCreaTraitsChild)"), XVal::Num(4.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GetCreatureType TestCreaStatsChild)"), XVal::Num(0.0));
    assert_eq!(q(&mut g, "SetFunctionValue (GetCreatureType TestNpcBase)"), XVal::Num(-1.0));
    assert_eq!(g.creature_type(NPC_REF), None);
}
