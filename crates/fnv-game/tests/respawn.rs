//! Cell resets (fnv_game::respawn, docs/spec-notes/dead-on-spawn.md §4): dead actors whose
//! base (or template, with "Base Data") has Respawn come back alive when their cell is
//! loaded again after iHoursToRespawnCell (72 h without a setting); on a synthetic plugin.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

/// Base Health 0 and Respawn: a corpse that comes back alive.
const RESPAWN_CORPSE: u32 = 0x830;
/// Base Health 0 without Respawn: stays a corpse.
const CORPSE: u32 = 0x831;
/// Alive, Respawn: killed, then back.
const RESPAWN_LIVING: u32 = 0x832;
/// Alive, no Respawn: killed, stays dead.
const LIVING: u32 = 0x833;
/// No Respawn of its own; its template (RESPAWN_LIVING) supplies the base data.
const FROM_TEMPLATE: u32 = 0x834;
/// Respawn of its own; its template (LIVING) supplies the base data.
const OWN_FLAG_IGNORED: u32 = 0x835;
const CELL_A: u32 = 0x200;
const CELL_B: u32 = 0x201;
const CELL_RESPAWN: u32 = 0x202;
const CELL_SAFE: u32 = 0x203;
const CELL_CONT: u32 = 0x204;
const ZONE_RESPAWN: u32 = 0x100;
const ZONE_SAFE: u32 = 0x101;
const LOOT: u32 = 0x860;
const STASH: u32 = 0x861;
const CHEST_BASE: u32 = 0x870;
const SAFE_CHEST_BASE: u32 = 0x871;
const CHEST_RESPAWN: u32 = 0x350;
const CHEST_SAFE: u32 = 0x351;
const ACTOR_SAFE: u32 = 0x352;
const CONT_CHEST_RESPAWN: u32 = 0x360;
const CONT_CHEST_SAFE: u32 = 0x361;
const MERCHANT_RESPAWN_BOX: u32 = 0x362;
const MERCHANT_SAFE_BOX: u32 = 0x363;
const MERCHANT_A: u32 = 0x364;
const MERCHANT_B: u32 = 0x365;
const BASES: [u32; 6] = [RESPAWN_CORPSE, CORPSE, RESPAWN_LIVING, LIVING, FROM_TEMPLATE, OWN_FLAG_IGNORED];
const RESPAWN: u32 = 0x8;
const BASE_DATA: u16 = 0x80;

fn reference(base: u32) -> FormId {
    FormId(0x300 + (base - 0x800))
}

fn acbs(flags: u32, template_flags: u16) -> fnv_esm::raw::Subrecord {
    let mut d = flags.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(template_flags.to_le_bytes());
    sub(b"ACBS", d)
}

fn npc(fid: u32, edid: &str, health: i32, flags: u32, template: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), acbs(flags, if template.is_some() { BASE_DATA } else { 0 })];
    if let Some(t) = template {
        subs.push(sub(b"TPLT", t.to_le_bytes().to_vec()));
    }
    subs.push(sub(b"DATA", [health.to_le_bytes().to_vec(), vec![5; 7]].concat()));
    record(b"NPC_", 0, fid, &subs)
}

fn glob(fid: u32, edid: &str, v: f32) -> Vec<u8> {
    record(b"GLOB", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", v.to_le_bytes().to_vec())])
}

fn placed(base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", 0, reference(base).0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn cell_with_zone(fid: u32, edid: &str, zone: Option<u32>, refs: &[u8]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid))];
    if let Some(z) = zone {
        subs.push(sub(b"XEZN", z.to_le_bytes().to_vec()));
    }
    let c = record(b"CELL", 0, fid, &subs);
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 9, refs))].concat()
}

fn cell(fid: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    cell_with_zone(fid, edid, None, refs)
}

fn plugin_bytes() -> Vec<u8> {
    let item = |fid: u32, edid: &str| record(b"MISC", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let cnto = |item: u32, count: i32| sub(b"CNTO", [item.to_le_bytes(), count.to_le_bytes()].concat());
    let cont = |fid: u32, edid: &str, flags: u8| {
        record(b"CONT", 0, fid, &[sub(b"EDID", z(edid)), cnto(LOOT, 1), sub(b"DATA", [&[flags][..], &10f32.to_le_bytes()[..]].concat())])
    };
    let refr = |fid: u32, base: u32| record(b"REFR", 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let named_refr = |fid: u32, edid: &str, base: u32| {
        record(b"REFR", 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
    };
    let merchant = |fid: u32, box_fid: u32| {
        record(b"ACHR", 0, fid, &[sub(b"NAME", LIVING.to_le_bytes().to_vec()), sub(b"XMRC", box_fid.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
    };
    let eczn = |fid: u32, edid: &str, flags: u8| {
        record(b"ECZN", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", [0u32.to_le_bytes().to_vec(), vec![0, 0, flags, 0]].concat())])
    };
    let npcs = [
        npc(RESPAWN_CORPSE, "TestFiendDEAD", 0, RESPAWN, None),
        npc(CORPSE, "TestGhoulDEAD", 0, 0, None),
        npc(RESPAWN_LIVING, "TestFiend", 30, RESPAWN, None),
        npc(LIVING, "TestSettler", 30, 0, None),
        npc(FROM_TEMPLATE, "TestFiendCopy", 30, 0, Some(RESPAWN_LIVING)),
        npc(OWN_FLAG_IGNORED, "TestSettlerCopy", 30, RESPAWN, Some(LIVING)),
    ]
    .concat();
    let globs = [
        glob(0x900, "GameYear", 2281.0),
        glob(0x901, "GameMonth", 9.0),
        glob(0x902, "GameDay", 19.0),
        glob(0x903, "GameHour", 9.0),
        glob(0x904, "GameDaysPassed", 1.0),
    ]
    .concat();
    let refs: Vec<u8> = BASES.iter().enumerate().flat_map(|(i, &b)| placed(b, 100.0 * i as f32)).collect();
    let safe_actor = record(b"ACHR", 0, ACTOR_SAFE, &[sub(b"NAME", RESPAWN_LIVING.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cont_refs = [
        named_refr(CONT_CHEST_RESPAWN, "ChestRespawnRef", CHEST_BASE),
        named_refr(CONT_CHEST_SAFE, "ChestSafeRef", SAFE_CHEST_BASE),
        named_refr(MERCHANT_RESPAWN_BOX, "MerchantRespawnBox", CHEST_BASE),
        named_refr(MERCHANT_SAFE_BOX, "MerchantSafeBox", SAFE_CHEST_BASE),
        merchant(MERCHANT_A, MERCHANT_RESPAWN_BOX),
        merchant(MERCHANT_B, MERCHANT_SAFE_BOX),
    ]
    .concat();
    let cells = [
        cell(CELL_A, "TestCellA", &refs),
        cell(CELL_B, "TestCellB", &[]),
        cell_with_zone(CELL_RESPAWN, "RespawnZoneCell", Some(ZONE_RESPAWN), &refr(CHEST_RESPAWN, CHEST_BASE)),
        cell_with_zone(CELL_SAFE, "SafeZoneCell", Some(ZONE_SAFE), &[refr(CHEST_SAFE, CHEST_BASE), safe_actor].concat()),
        cell(CELL_CONT, "TestContCell", &cont_refs),
    ]
    .concat();
    // The ash pile AttachAshPile places (`fnv_game::ash_piles::ASH_PILE`, #7044).
    let ash = record(b"ACTI", 0, 0x1B, &[sub(b"EDID", z("DefaultAshPile1")), sub(b"FULL", z("Ash Pile")), sub(b"MODL", z("Effects\\AshPile01.NIF"))]);
    [
        tes4(),
        top(b"ACTI", &ash),
        top(b"GLOB", &globs),
        top(b"MISC", &[item(LOOT, "RespawnLoot"), item(STASH, "PlayerStash")].concat()),
        top(b"CONT", &[cont(CHEST_BASE, "RespawnChest", 2), cont(SAFE_CHEST_BASE, "SafeChest", 0)].concat()),
        top(b"NPC_", &npcs),
        top(b"ECZN", &[eczn(ZONE_RESPAWN, "RespawnZone", 0), eczn(ZONE_SAFE, "SafeZone", 1)].concat()),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Respawn.esm".into()).unwrap()];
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
    fnv_extender::new_game(&f.data, world, GameConfig::default())
}

fn dead(g: &Game, bases: &[u32]) -> Vec<u32> {
    bases.iter().copied().filter(|&b| g.is_dead(reference(b))).collect()
}

#[test]
fn the_respawn_flag_follows_the_base_data_template_flag() {
    let f = fixture();
    let g = game(&f);
    let respawns: Vec<u32> = BASES.iter().copied().filter(|&b| g.respawns(reference(b))).collect();
    assert_eq!(respawns, vec![RESPAWN_CORPSE, RESPAWN_LIVING, FROM_TEMPLATE]);
}

#[test]
fn respawning_actors_come_back_when_their_cell_is_entered_after_three_days() {
    let f = fixture();
    let mut g = game(&f);
    g.new_game();
    g.player_entered(Some(FormId(CELL_A)));
    assert_eq!(dead(&g, &BASES), vec![RESPAWN_CORPSE, CORPSE]);
    for b in [RESPAWN_LIVING, LIVING, FROM_TEMPLATE, OWN_FLAG_IGNORED] {
        assert!(g.kill(reference(b), Some(FormId::PLAYER_REF)));
    }
    // The killed Fiend lies elsewhere.
    g.world.get(reference(RESPAWN_LIVING)).unwrap().pos = [900.0, 900.0, 0.0];
    let everyone_dead = BASES.to_vec();
    assert_eq!(dead(&g, &BASES), everyone_dead);

    // Back after 71 hours: too early (and the clock starts again when it is left).
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(71.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    assert_eq!(dead(&g, &BASES), everyone_dead, "71 h is not enough");
    assert!(g.take_cell_resets().is_empty());

    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    assert_eq!(dead(&g, &BASES), vec![CORPSE, LIVING, OWN_FLAG_IGNORED], "the ones flagged Respawn came back");
    let resets = g.take_cell_resets();
    assert_eq!(resets.len(), 1);
    assert_eq!(resets[0].cell, FormId(CELL_A));
    assert!((resets[0].hours_away - 72.0).abs() < 0.01, "{}", resets[0].hours_away);
    assert_eq!(resets[0].respawned, [RESPAWN_CORPSE, RESPAWN_LIVING, FROM_TEMPLATE].map(reference).to_vec());
    // At its authored place, with no killer, and moved for the AI to pick it up there.
    let s = g.world.peek(reference(RESPAWN_LIVING)).unwrap();
    assert_eq!(s.pos, [200.0, 0.0, 0.0]);
    assert!(g.extra.get(&reference(RESPAWN_LIVING)).is_none_or(|e| e.killer.is_none()));
    assert!(g.take_teleported().contains(&reference(RESPAWN_LIVING)));
    // Staying in the cell resets nothing more.
    g.world.advance_hours(100.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.take_cell_resets().is_empty());
}

/// #7044: a Respawn actor turned to ash comes back without its pile, which no longer opens
/// its inventory, and without the death shaders scripts played on its body; its culled
/// body is listed for the engine to draw again.
#[test]
fn a_respawned_actor_leaves_no_ash_pile_or_death_shader_behind() {
    let f = fixture();
    let mut g = game(&f);
    g.new_game();
    g.player_entered(Some(FormId(CELL_A)));
    let fiend = reference(RESPAWN_LIVING);
    assert!(g.kill(fiend, Some(FormId::PLAYER_REF)));
    let pile = g.attach_ash_pile(fiend, 1).unwrap();
    let (goo, other) = (FormId(0x0009BA49), FormId(0x0009BA4B));
    assert!(g.script_looks.play(fiend, goo, None, |_| None));
    assert!(g.script_looks.play(FormId::PLAYER_REF, other, None, |_| None));
    g.extra.get_mut(&fiend).unwrap().critical_stage = fnv_game::functions::CRITICAL_DISINTEGRATE_END;
    assert!(g.culled(fiend));
    g.script_looks.critical_changed.clear();

    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.take_cell_resets()[0].respawned.contains(&fiend));
    assert!(!g.is_dead(fiend));
    assert!(g.world.peek(pile).is_none_or(|s| s.deleted()), "the pile goes");
    assert_eq!(g.ash_pile_source(pile), None, "and leads to no inventory");
    let on = |g: &Game, r: FormId| g.script_looks.shaders.iter().filter(|p| p.on == r).map(|p| p.shader).collect::<Vec<_>>();
    assert!(on(&g, fiend).is_empty(), "its death shaders stop");
    assert_eq!(on(&g, FormId::PLAYER_REF), [other]);
    assert!(!g.culled(fiend));
    assert!(g.script_looks.critical_changed.contains(&fiend), "drawn again");
}

/// #7044 follow-up: what the dead instance left outside its extra data does not come back
/// with the respawned actor: effects that outlived its death, its fights and the fights
/// scripts ordered, the yield it forgave, a pending walk-up greeting and a held Look.
/// Crimes against the player stay, and so does an effect on another actor.
#[test]
fn a_respawned_actor_keeps_no_effect_fight_or_script_order_of_the_dead_one() {
    let f = fixture();
    let mut g = game(&f);
    g.new_game();
    g.player_entered(Some(FormId(CELL_A)));
    let (fiend, p) = (reference(RESPAWN_LIVING), FormId::PLAYER_REF);
    assert!(g.kill(fiend, Some(p)));
    // A burn with "No Death Dispel" still running and a spell a script added (permanent),
    // both on the body; one on the player that must stay.
    let effect = |id: u32, target: FormId, permanent: bool| fnv_game::game::ActiveEffect {
        id,
        target,
        source: FormId(0x0009_0001),
        effect: FormId(0x0009_0002),
        index: 0,
        magnitude: 5,
        duration: 1.0e6,
        elapsed: 0.0,
        permanent,
        caster: None,
        script: None,
        change: None,
        usage: 0.0,
        worn: None,
        inactive: false,
        aid_state: Default::default(),
    };
    let base = g.next_effect;
    g.effects.push(effect(base, fiend, false));
    g.effects.push(effect(base + 1, fiend, true));
    g.effects.push(effect(base + 2, p, false));
    g.next_effect = base + 3;
    g.awareness.forced.insert((fiend, p));
    g.fighting.insert(fiend);
    g.provocations.forgiven.insert(fiend, 1.0);
    g.walk_up_greets.insert(fiend, None);
    g.senses.looks.insert(fiend, fnv_game::functions::senses::Look { target: p, rotate_body: false });
    g.player.crime_enemies.insert(fiend);

    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.take_cell_resets()[0].respawned.contains(&fiend));
    assert!(!g.effects.iter().any(|e| e.target == fiend), "its effects end: {:?}", g.effects);
    assert!(g.effects.iter().any(|e| e.id == base + 2), "the player's stays");
    assert!(!g.awareness.forced.iter().any(|&(a, _)| a == fiend), "no StartCombat order left");
    assert!(!g.fighting.contains(&fiend));
    assert!(!g.provocations.forgiven.contains_key(&fiend));
    assert!(!g.walk_up_greets.contains_key(&fiend), "no walk-up greeting left");
    assert!(!g.senses.looks.contains_key(&fiend), "no Look held");
    assert!(g.player.crime_enemies.contains(&fiend), "crimes against the player stay");
}

/// Fallout 3's ResetInterior: the cell resets at its next load whenever it was left, and
/// no dead actor comes back (respawn.rs, module notes).
#[test]
fn reset_interior_resets_at_the_next_load_without_bringing_actors_back() {
    let f = fixture();
    let mut g = game(&f);
    g.new_game();
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.kill(reference(RESPAWN_LIVING), Some(FormId::PLAYER_REF)));
    let ctx = fnv_game::functions::Ctx { unit: "test".into(), opcode: 0x1127, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.call_function(&ctx, &[fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(CELL_A))]);
    assert!(g.forms.expired_cells.contains(&FormId(CELL_A)));
    // Staying does not reset it: it is reset when loaded again, an hour later.
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.take_cell_resets().is_empty());
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(1.0).unwrap();
    g.player_entered(Some(FormId(CELL_A)));
    let resets = g.take_cell_resets();
    assert_eq!(resets.len(), 1);
    assert!(resets[0].respawned.is_empty(), "a scripted reset brings nobody back");
    assert!(g.is_dead(reference(RESPAWN_LIVING)));
    assert!(g.forms.expired_cells.is_empty());
    // Once only.
    g.player_entered(Some(FormId(CELL_B)));
    g.player_entered(Some(FormId(CELL_A)));
    assert!(g.take_cell_resets().is_empty());
}

/// Session `SetZoneFlag` bit 1 and `SetCellEncounterZone` overrides must govern both
/// respawning containers (`World::attach_cell_with_never_resets`) and respawning actors
/// inside `Game::cell_entered`.
#[test]
fn session_zone_overrides_govern_container_and_actor_cell_resets() {
    let f = fixture();
    let mut g = game(&f);
    let q = |g: &mut Game, body: &str| {
        g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), fnv_game::game::RunCtx::default()).unwrap()
    };
    g.new_game();

    // (a) Turning Never Resets ON via session SetZoneFlag prevents container wipe in RespawnZoneCell.
    g.player_entered(Some(FormId(CELL_RESPAWN)));
    assert_eq!(g.world.item_count(FormId(CHEST_RESPAWN), FormId(LOOT)).unwrap(), 1);
    g.world.remove_item(FormId(CHEST_RESPAWN), FormId(LOOT), 1).unwrap();
    g.world.add_item(FormId(CHEST_RESPAWN), FormId(STASH), 1).unwrap();
    q(&mut g, "SetZoneFlag RespawnZone 1 1");
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_RESPAWN)));
    assert!(g.take_cell_resets().is_empty(), "SetZoneFlag 1 1 must suppress timed cell reset");
    assert_eq!(g.world.item_count(FormId(CHEST_RESPAWN), FormId(STASH)).unwrap(), 1, "container stash must not be wiped under SetZoneFlag 1 1");
    assert_eq!(g.world.item_count(FormId(CHEST_RESPAWN), FormId(LOOT)).unwrap(), 0);

    // (b) Reassigning RespawnZoneCell to SafeZone via SetCellEncounterZone also preserves containers.
    q(&mut g, "SetZoneFlag RespawnZone 1 0\nSetCellEncounterZone RespawnZoneCell SafeZone");
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_RESPAWN)));
    assert!(g.take_cell_resets().is_empty(), "SetCellEncounterZone SafeZone must suppress timed cell reset");
    assert_eq!(g.world.item_count(FormId(CHEST_RESPAWN), FormId(STASH)).unwrap(), 1, "container stash must not be wiped under SetCellEncounterZone SafeZone");

    // (c) Turning Never Resets OFF on authored SafeZone via SetZoneFlag 1 0 resets BOTH
    // respawning containers and dead respawning actors after 72 h.
    g.player_entered(Some(FormId(CELL_SAFE)));
    assert_eq!(g.world.item_count(FormId(CHEST_SAFE), FormId(LOOT)).unwrap(), 1);
    g.world.remove_item(FormId(CHEST_SAFE), FormId(LOOT), 1).unwrap();
    g.world.add_item(FormId(CHEST_SAFE), FormId(STASH), 1).unwrap();
    assert!(g.kill(FormId(ACTOR_SAFE), Some(FormId::PLAYER_REF)));
    q(&mut g, "SetZoneFlag SafeZone 1 0");
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_SAFE)));
    let resets = g.take_cell_resets();
    assert_eq!(resets.len(), 1, "SetZoneFlag SafeZone 1 0 must enable timed cell reset");
    assert_eq!(resets[0].cell, FormId(CELL_SAFE));
    assert_eq!(resets[0].containers, vec![FormId(CHEST_SAFE)], "respawning container must be reset under SetZoneFlag 1 0");
    assert_eq!(resets[0].respawned, vec![FormId(ACTOR_SAFE)]);
    assert!(!g.is_dead(FormId(ACTOR_SAFE)));
    assert_eq!(g.world.item_count(FormId(CHEST_SAFE), FormId(LOOT)).unwrap(), 1, "container authored loot must be restored");
    assert_eq!(g.world.item_count(FormId(CHEST_SAFE), FormId(STASH)).unwrap(), 0, "container stash must be cleared on reset");
}

/// Session `SetContainerRespawns` overrides must reach `GetContainerRespawns`, timed cell
/// container resets, `ResetInterior`, and merchant restocking, while ignoring non-containers,
/// resetting on a fresh-run restore, and surviving a same-run `WorldSession` load (#2272).
#[test]
fn set_container_respawns_reaches_cell_reset_reset_interior_and_merchant_restock() {
    let f = fixture();
    let mut g = game(&f);
    let q = |g: &mut Game, body: &str| {
        g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), fnv_game::game::RunCtx::default()).unwrap()
    };
    let num = |g: &mut Game, expr: &str| match q(g, &format!("SetFunctionValue ({expr})")) {
        fnv_script::vm::XVal::Num(n) => n,
        other => panic!("{expr}: expected number, got {other:?}"),
    };
    let swap_to_stash = |g: &mut Game, chest: u32| {
        assert_eq!(g.world.item_count(FormId(chest), FormId(LOOT)).unwrap(), 1);
        g.world.remove_item(FormId(chest), FormId(LOOT), 1).unwrap();
        g.world.add_item(FormId(chest), FormId(STASH), 1).unwrap();
    };
    g.new_game();

    // Baseline authored flags and non-container guard.
    assert_eq!(num(&mut g, "GetContainerRespawns RespawnChest"), 1.0);
    assert_eq!(num(&mut g, "GetContainerRespawns SafeChest"), 0.0);
    assert_eq!(num(&mut g, "ChestRespawnRef.GetContainerRespawns"), 1.0);
    assert_eq!(num(&mut g, "ChestSafeRef.GetContainerRespawns"), 0.0);
    q(&mut g, "SetContainerRespawns 1 RespawnLoot");
    assert_eq!(num(&mut g, "GetContainerRespawns RespawnLoot"), 0.0, "non-CONT form must stay 0");

    // Flip both bases: explicit base arg turns RespawnChest off; reference receiver turns SafeChest on.
    q(&mut g, "SetContainerRespawns 0 RespawnChest\nChestSafeRef.SetContainerRespawns 1");
    assert_eq!(num(&mut g, "GetContainerRespawns RespawnChest"), 0.0);
    assert_eq!(num(&mut g, "ChestRespawnRef.GetContainerRespawns"), 0.0);
    assert_eq!(num(&mut g, "GetContainerRespawns SafeChest"), 1.0);
    assert_eq!(num(&mut g, "ChestSafeRef.GetContainerRespawns"), 1.0);

    // 1. Timed 72 h cell respawn: RespawnChest preserves stash; SafeChest resets to authored loot.
    g.player_entered(Some(FormId(CELL_CONT)));
    swap_to_stash(&mut g, CONT_CHEST_RESPAWN);
    swap_to_stash(&mut g, CONT_CHEST_SAFE);
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(72.0).unwrap();
    g.player_entered(Some(FormId(CELL_CONT)));
    let resets = g.take_cell_resets();
    assert_eq!(resets.len(), 1);
    assert!(resets[0].containers.contains(&FormId(CONT_CHEST_SAFE)));
    assert!(!resets[0].containers.contains(&FormId(CONT_CHEST_RESPAWN)));
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_RESPAWN), FormId(STASH)).unwrap(), 1, "disabled respawn container must preserve stash");
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_RESPAWN), FormId(LOOT)).unwrap(), 0);
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_SAFE), FormId(LOOT)).unwrap(), 1, "enabled respawn container must reset to authored loot");
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_SAFE), FormId(STASH)).unwrap(), 0);

    // 2. ResetInterior (0x1127) obeys the same session SetContainerRespawns overrides.
    swap_to_stash(&mut g, CONT_CHEST_SAFE);
    let ctx = fnv_game::functions::Ctx { unit: "test".into(), opcode: 0x1127, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.call_function(&ctx, &[fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(CELL_CONT))]);
    g.player_entered(Some(FormId(CELL_B)));
    g.world.advance_hours(1.0).unwrap();
    g.player_entered(Some(FormId(CELL_CONT)));
    let resets = g.take_cell_resets();
    assert_eq!(resets.len(), 1);
    assert!(resets[0].containers.contains(&FormId(CONT_CHEST_SAFE)));
    assert!(!resets[0].containers.contains(&FormId(CONT_CHEST_RESPAWN)));
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_RESPAWN), FormId(STASH)).unwrap(), 1);
    assert_eq!(g.world.item_count(FormId(CONT_CHEST_SAFE), FormId(LOOT)).unwrap(), 1);

    // 3. Merchant restocking across a restock midnight obeys SetContainerRespawns.
    swap_to_stash(&mut g, MERCHANT_RESPAWN_BOX);
    swap_to_stash(&mut g, MERCHANT_SAFE_BOX);
    // Advance 96 h (4 full days) so GameDaysPassed is guaranteed to cross a restock midnight (day % 7 in {0, 3}).
    g.world.advance_hours(96.0).unwrap();
    assert_eq!(g.world.item_count(FormId(MERCHANT_RESPAWN_BOX), FormId(STASH)).unwrap(), 1, "merchant box overridden to 0 must not restock");
    assert_eq!(g.world.item_count(FormId(MERCHANT_RESPAWN_BOX), FormId(LOOT)).unwrap(), 0);
    assert_eq!(g.world.item_count(FormId(MERCHANT_SAFE_BOX), FormId(LOOT)).unwrap(), 1, "merchant box overridden to 1 must restock");
    assert_eq!(g.world.item_count(FormId(MERCHANT_SAFE_BOX), FormId(STASH)).unwrap(), 0);

    // 4a. Fresh-run restore (without WorldSession transfer) resets session-only overrides to authored CONT flags.
    let snap: fnv_game::game::GameSnapshot = serde_json::from_str(&serde_json::to_string(&g.checked_snapshot().unwrap()).unwrap()).unwrap();
    let fresh_world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let mut fresh = fnv_extender::restore(&f.data, fresh_world, GameConfig::default(), &snap).unwrap();
    assert_eq!(num(&mut fresh, "GetContainerRespawns RespawnChest"), 1.0);
    assert_eq!(num(&mut fresh, "GetContainerRespawns SafeChest"), 0.0);

    // 4b. Same-run restore transferring WorldSession preserves SetContainerRespawns overrides (e.g., gr_*.txt / MenuMode 1013 startup scripts).
    let world_session = g.world.take_session();
    assert!(!world_session.is_empty());
    let game_session = g.take_session();
    let mut same_run_world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    same_run_world.put_session(world_session);
    let mut same_run = fnv_extender::restore(&f.data, same_run_world, GameConfig::default(), &snap).unwrap();
    same_run.put_session(game_session);
    assert_eq!(num(&mut same_run, "GetContainerRespawns RespawnChest"), 0.0);
    assert_eq!(num(&mut same_run, "GetContainerRespawns SafeChest"), 1.0);
    swap_to_stash(&mut same_run, CONT_CHEST_SAFE);
    same_run.call_function(&ctx, &[fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(CELL_CONT))]);
    same_run.player_entered(Some(FormId(CELL_B)));
    same_run.world.advance_hours(1.0).unwrap();
    same_run.player_entered(Some(FormId(CELL_CONT)));
    assert_eq!(same_run.world.item_count(FormId(CONT_CHEST_RESPAWN), FormId(STASH)).unwrap(), 1, "same-run override must keep RespawnChest safe after load");
    assert_eq!(same_run.world.item_count(FormId(CONT_CHEST_SAFE), FormId(LOOT)).unwrap(), 1, "same-run override must keep SafeChest respawning after load");
}
