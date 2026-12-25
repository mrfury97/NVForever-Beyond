//! ShowOff NVSE `ShowOff:OnProjectileImpact`, `ShowOff:OnPreProjectileExplode` and
//! `ShowOff:OnExplosionHitAnyRef` rules-layer tests (docs/spec-notes/ext-showoff.md §2a)
//! on a synthetic plugin.

use fnv_extender::traits::*;
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL_A: u32 = 0x200;
const GUARD_REF: FormId = FormId(0x300);
const SAFE_REF: FormId = FormId(0x302);
const GUARD: u32 = 0x800;
const PISTOL: u32 = 0x810;
const BULLET: u32 = 0x818;
const GRENADE_PROJ: u32 = 0x819;
const SAFE: u32 = 0x820;
const KNIFE: u32 = 0x811;
const FISTS: u32 = 0x812;
const WEAPON_CHECK: u32 = 0xB00;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn npc(id: u32, edid: &str) -> Vec<u8> {
    let mut acbs = vec![0u8; 20];
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    let data = [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    record(b"NPC_", 0, id, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs), sub(b"DATA", data)])
}

fn weap(id: u32, edid: &str, anim: u32, skill: i32, damage: i16) -> Vec<u8> {
    let data = [10i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 1.0f32.to_le_bytes().to_vec(), damage.to_le_bytes().to_vec(), vec![0]].concat();
    let mut dnam = vec![0u8; 204];
    dnam[0..4].copy_from_slice(&anim.to_le_bytes());
    // WEAP DNAM `skill` (an actor value) sits at byte offset 104 (schemas/fnv/objects.json).
    dnam[104..108].copy_from_slice(&skill.to_le_bytes());
    record(b"WEAP", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", data), sub(b"DNAM", dnam)])
}

fn udf(id: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
    fields.push(sub(b"SCTX", source.as_bytes().to_vec()));
    record(b"SCPT", 0, id, &fields)
}

/// Forced Entry's weapon checks, each a bit: 1 `rWeaponInvRef.isWeaponRanged`, 2
/// `isWeaponRanged rWeaponInvRef`, 4 `isWeaponRanged rHitWeaponBase`, 8 `== fists`, 16
/// `GetDamage rHitWeaponBase == 0`, 32 thrown/mine/placed type, 64 its melee rejection line
/// as written, 128 `rWeaponInvRef.GetDamage == 0`.
const WEAPON_CHECK_SRC: &str = "scn FEWeaponCheck\nref rWeaponInvRef\nref rHitWeaponBase\nint iMask\nint iUnused\nstring_var sMarker\nBegin Function {iUnused}\n\
  set rWeaponInvRef to player.GetEquippedItemRef 5\n\
  set rHitWeaponBase to rWeaponInvRef.GBO\n\
  set iMask to 0\n\
  if rWeaponInvRef.isWeaponRanged\n set iMask to iMask + 1\n endif\n\
  if eval isWeaponRanged rWeaponInvRef\n set iMask to iMask + 2\n endif\n\
  if eval isWeaponRanged rHitWeaponBase\n set iMask to iMask + 4\n endif\n\
  if eval rHitWeaponBase == fists\n set iMask to iMask + 8\n endif\n\
  if eval GetDamage rHitWeaponBase == 0\n set iMask to iMask + 16\n endif\n\
  if eval GetWeaponType rHitWeaponBase == 11 || GetWeaponType rHitWeaponBase == 12 || GetWeaponType rHitWeaponBase == 10\n set iMask to iMask + 32\n endif\n\
  if eval rHitWeaponBase == fists || isWeaponRanged rHitWeaponBase || GetDamage rHitWeaponBase == 0 || GetWeaponType rHitWeaponBase == 11 || GetWeaponType rHitWeaponBase == 12 || GetWeaponType rHitWeaponBase == 10\n set iMask to iMask + 64\n endif\n\
  if rWeaponInvRef.GetDamage == 0\n set iMask to iMask + 128\n endif\n\
  SetFunctionValue iMask\nEnd\n";

fn placed(kind: &[u8; 4], id: FormId, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(kind, 0, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn fixture() -> Fixture {
    let npcs = [npc(0x7, "Player"), npc(GUARD, "TestGuard")].concat();
    // Guns 41, Melee Weapons 38, Unarmed 45 (actor value codes).
    let weaps = [weap(PISTOL, "TestPistol", 3, 41, 19), weap(KNIFE, "TestKnife", 1, 38, 15), weap(FISTS, "Fists", 0, 45, 0)].concat();
    let scpts = udf(WEAPON_CHECK, "FEWeaponCheck", WEAPON_CHECK_SRC);
    let projs = [
        record(b"PROJ", 0, BULLET, &[sub(b"EDID", z("TestBullet"))]),
        record(b"PROJ", 0, GRENADE_PROJ, &[sub(b"EDID", z("TestGrenadeProjectile"))]),
    ]
    .concat();
    let safe = record(b"ACTI", 0, SAFE, &[sub(b"EDID", z("TestSafe"))]);
    let refs = [
        placed(b"ACHR", FormId::PLAYER_REF, "PlayerREF", 0x7, 0.0),
        placed(b"ACHR", GUARD_REF, "GuardRef", GUARD, 200.0),
        placed(b"REFR", SAFE_REF, "SafeRef", SAFE, 100.0),
    ]
    .concat();
    let cell = [
        record(b"CELL", 0, CELL_A, &[sub(b"EDID", z("TestCellA"))]),
        group(CELL_A.to_le_bytes(), 6, &group(CELL_A.to_le_bytes(), 9, &refs)),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"SCPT", &scpts),
        top(b"ACTI", &safe),
        top(b"WEAP", &weaps),
        top(b"PROJ", &projs),
        top(b"NPC_", &npcs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "ShowOffImpactExplosionEvents.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    assert!(data.source_units.iter().all(|u| u.error.is_none()), "UDF source compile errors: {:?}", data.source_units);
    let unit = data.script(FormId(WEAPON_CHECK)).expect("FEWeaponCheck SCPT");
    assert!(unit.unit.source.is_some(), "FEWeaponCheck must compile from SCTX: {:?}", data.source_units);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() })
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() })
        .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn num(g: &mut Game, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(n) => n,
        v => panic!("{expr}: {v:?}"),
    }
}

fn aux_size(g: &mut Game, key: &str) -> f64 {
    num(g, &format!("PlayerREF.AuxVarSize \"{key}\""))
}

fn aux_flt(g: &mut Game, key: &str, idx: u32) -> f64 {
    num(g, &format!("PlayerREF.AuxVarGetFlt \"{key}\" {idx}"))
}

fn aux_ref(g: &mut Game, key: &str, idx: u32) -> FormId {
    match q(g, &format!("SetFunctionValue (PlayerREF.AuxVarGetRef \"{key}\" {idx})")) {
        XVal::Ref(r) => FormId(r),
        v => panic!("AuxVarGetRef {key}[{idx}]: {v:?}"),
    }
}

#[test]
fn showoff_on_projectile_impact_passes_owner_weapon_and_hit_ref() {
    let f = fixture();
    let mut g = game(&f);

    // Vanilla-unchanged control: no handler, the impact still reports the shot.
    let r0 = g.projectile_fired(FormId(BULLET), FormId::PLAYER_REF, FormId(PISTOL), 10.0, [0.0; 3]).unwrap();
    assert!(g.projectile_impact(r0, SAFE_REF, None).is_some());

    // [documented: ShowOff:OnProjectileImpact] calling ref = projectile, args
    // (rProjOwner, rWeapon, rImpactedRef), filters by argument index.
    q(
        &mut g,
        "SetEventHandlerAlt \"ShowOff:OnProjectileImpact\" (Begin Function {ref rOwner, ref rWeapon, ref rHit}\n\
           PlayerREF.AuxVarSetRef \"*pi_p\" (GetSelfAlt) -1\n\
           PlayerREF.AuxVarSetRef \"*pi_o\" rOwner -1\n\
           PlayerREF.AuxVarSetRef \"*pi_w\" rWeapon -1\n\
           PlayerREF.AuxVarSetRef \"*pi_h\" rHit -1\n\
         End) 1::PlayerREF",
    );
    let r = g.projectile_fired(FormId(BULLET), FormId::PLAYER_REF, FormId(PISTOL), 10.0, [0.0; 3]).unwrap();
    g.projectile_impact(r, SAFE_REF, None);
    assert_eq!(aux_size(&mut g, "*pi_p"), 1.0, "one impact, one call");
    assert_eq!(aux_ref(&mut g, "*pi_p", 0), r, "GetSelfAlt is the projectile");
    assert_eq!(aux_ref(&mut g, "*pi_o", 0), FormId::PLAYER_REF);
    assert_eq!(aux_ref(&mut g, "*pi_w", 0), FormId(PISTOL));
    assert_eq!(aux_ref(&mut g, "*pi_h", 0), SAFE_REF);

    // The 1::PlayerREF filter keeps out an NPC's shot.
    g.tick();
    let n = g.projectile_fired(FormId(BULLET), GUARD_REF, FormId(PISTOL), 10.0, [200.0, 0.0, 0.0]).unwrap();
    g.projectile_impact(n, SAFE_REF, None);
    assert_eq!(aux_size(&mut g, "*pi_p"), 1.0, "1::PlayerREF filters the guard's shot out");
}

fn weapon_checks(g: &mut Game, weapon: u32) -> u32 {
    g.world.add_item(FormId::PLAYER_REF, FormId(weapon), 1).unwrap();
    g.world.equip(FormId::PLAYER_REF, FormId(weapon)).unwrap();
    num(g, "Call FEWeaponCheck 0") as u32
}

#[test]
fn is_weapon_ranged_reads_an_inventory_reference() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(num(&mut g, "IsWeaponRanged TestPistol"), 1.0);
    assert_eq!(num(&mut g, "IsWeaponRanged TestKnife"), 0.0);
    // Forced Entry's projectile roll: `rWeaponInvRef.IsWeaponRanged` (1) and
    // `IsWeaponRanged rWeaponInvRef` (2) on `player.GetEquippedItemRef 5`, as the base (4).
    let mask = weapon_checks(&mut g, PISTOL);
    assert_eq!(mask & 0b111, 0b111, "a gun's inventory reference reads as ranged: mask {mask:#010b}");
}

/// Forced Entry's melee rejection line (`SCPTMeleeOnHitForced`) lets a melee weapon
/// through: no part of it reads a knife as fists, ranged, without damage or a thrown
/// explosive.
#[test]
fn forced_entry_melee_check_passes_a_knife() {
    let f = fixture();
    let mut g = game(&f);
    let mask = weapon_checks(&mut g, KNIFE);
    assert_eq!(mask, 0, "knife: bits set {mask:#010b} (1 ref.isWeaponRanged, 2 isWeaponRanged ref, 4 isWeaponRanged base, 8 == fists, 16 GetDamage base == 0, 32 thrown type, 64 the whole line, 128 ref.GetDamage == 0)");
}

#[test]
fn showoff_on_pre_projectile_explode_reports_owner_and_can_prevent() {
    let f = fixture();
    let mut g = game(&f);
    let r = g.projectile_fired(FormId(GRENADE_PROJ), FormId::PLAYER_REF, FormId(PISTOL), 10.0, [0.0; 3]).unwrap();

    // No handler: it goes off, at no cost.
    assert!(g.pre_projectile_explode(r, Some(FormId::PLAYER_REF)));

    // [documented: ShowOff:OnPreProjectileExplode] args (rProjOwner, bIsDetonationNotPrevented);
    // calling ref the projectile; 0:: filters by the projectile's type.
    q(
        &mut g,
        "SetEventHandlerAlt \"ShowOff:OnPreProjectileExplode\" (Begin Function {ref rOwner, int bNotPrevented}\n\
           PlayerREF.AuxVarSetRef \"*pe_p\" (GetSelfAlt) -1\n\
           PlayerREF.AuxVarSetRef \"*pe_o\" rOwner -1\n\
           PlayerREF.AuxVarSetFlt \"*pe_n\" bNotPrevented -1\n\
         End) 0::TestGrenadeProjectile",
    );
    assert!(g.pre_projectile_explode(r, Some(FormId::PLAYER_REF)), "a handler that sets no value does not prevent");
    assert_eq!(aux_size(&mut g, "*pe_p"), 1.0);
    assert_eq!(aux_ref(&mut g, "*pe_p", 0), r);
    assert_eq!(aux_ref(&mut g, "*pe_o", 0), FormId::PLAYER_REF);
    assert_eq!(aux_flt(&mut g, "*pe_n", 0), 1.0);

    // A bullet does not match 0::TestGrenadeProjectile.
    let b = g.projectile_fired(FormId(BULLET), FormId::PLAYER_REF, FormId(PISTOL), 10.0, [0.0; 3]).unwrap();
    assert!(g.pre_projectile_explode(b, Some(FormId::PLAYER_REF)));
    assert_eq!(aux_size(&mut g, "*pe_p"), 1.0, "0:: filter keeps the bullet out");

    // A higher-priority handler's SetFunctionValue 0 prevents it; the later one sees 0.
    q(
        &mut g,
        "SetEventHandlerAlt \"ShowOff:OnPreProjectileExplode\" (Begin Function {ref rOwner, int bNotPrevented}\n\
           SetFunctionValue 0\n\
         End) \"priority\"::5",
    );
    assert!(!g.pre_projectile_explode(r, Some(FormId::PLAYER_REF)), "one handler preventing is enough");
    assert_eq!(aux_flt(&mut g, "*pe_n", 1), 0.0, "bIsDetonationNotPrevented is 0 after an earlier handler prevented it");
}

#[test]
fn showoff_on_explosion_hit_any_ref_reaches_objects_and_changes_damage() {
    let f = fixture();
    let mut g = game(&f);
    let e = g.explosion_placed(FormId(SAFE), Some(FormId::PLAYER_REF), [100.0, 0.0, 0.0], 200.0);
    assert!(e.is_some());

    // No handler: nothing is asked and the damage stands.
    assert!(!g.explosion_hit_any_ref_heard());
    assert_eq!(g.explosion_hit_any_ref(e, SAFE_REF, Some(FormId::PLAYER_REF), 50.0), 50.0);

    // [documented: ShowOff:OnExplosionHitAnyRef] args (rHitRef, rSourceActor), calling ref
    // the explosion, Get/SetExplosionHitDamage usable inside.
    q(
        &mut g,
        "SetEventHandlerAlt \"ShowOff:OnExplosionHitAnyRef\" (Begin Function {ref rHit, ref rSource}\n\
           PlayerREF.AuxVarSetRef \"*ea_e\" ThisAlt -1\n\
           PlayerREF.AuxVarSetRef \"*ea_h\" rHit -1\n\
           PlayerREF.AuxVarSetRef \"*ea_s\" rSource -1\n\
           PlayerREF.AuxVarSetFlt \"*ea_d\" (GetExplosionHitDamage) -1\n\
           SetExplosionHitDamage 7\n\
         End)",
    );
    assert!(g.explosion_hit_any_ref_heard());
    let out = g.explosion_hit_any_ref(e, SAFE_REF, Some(FormId::PLAYER_REF), 50.0);
    assert_eq!(out, 7.0, "SetExplosionHitDamage changes the damage dealt");
    assert_eq!(aux_ref(&mut g, "*ea_e", 0), e.unwrap(), "the calling ref is the explosion");
    assert_eq!(aux_ref(&mut g, "*ea_h", 0), SAFE_REF, "a non-actor reference is reached");
    assert_eq!(aux_ref(&mut g, "*ea_s", 0), FormId::PLAYER_REF);
    assert_eq!(aux_flt(&mut g, "*ea_d", 0), 50.0);

    // The damage chains from ShowOff:OnExplosionHit to the AnyRef handlers for an actor.
    q(
        &mut g,
        "SetEventHandlerAlt \"ShowOff:OnExplosionHit\" (Begin Function {ref rHit, ref rSource}\n\
           SetExplosionHitDamage 20\n\
         End)",
    );
    let first = g.explosion_hit_with_context(e, GUARD_REF, Some(FormId::PLAYER_REF), 50.0);
    assert_eq!(first, 20.0);
    let then = g.explosion_hit_any_ref(e, GUARD_REF, Some(FormId::PLAYER_REF), first);
    assert_eq!(aux_flt(&mut g, "*ea_d", 1), 20.0, "AnyRef sees OnExplosionHit's damage");
    assert_eq!(then, 7.0);
}
