//! `AddSpell` on non-player actor bases persists to `FormChanges::base_spells` and
//! propagates to sibling and newly spawned references (`docs/design/script-function-audit-2026-10-19.md`
//! §2; `schemas/script/notes.json` `AddSpell`).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, GameSnapshot, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const MOD_DT: u32 = 0x800;
const CURE_ADDICTION_MGEF: u32 = 0x801;
const BUFF_ABILITY: u32 = 0x810;
const EXTRA_ABILITY: u32 = 0x811;
const ADDICTION_SPELL: u32 = 0x812;
const CURE_ADDICTION_SPELL: u32 = 0x813;
const TEST_ENCH: u32 = 0x814;
const TEST_ALCH: u32 = 0x815;

const SHARED_NPC: u32 = 0x910;
const SOURCE_NPC: u32 = 0x911;
const TEMPLATED_NPC: u32 = 0x912;
const SHARED_CREA: u32 = 0x913;
const BASE_ONLY_NPC: u32 = 0x914;

const REF_A: u32 = 0x920;
const REF_B: u32 = 0x921;
const SOURCE_REF: u32 = 0x922;
const TMPL_REF_A: u32 = 0x923;
const TMPL_REF_B: u32 = 0x924;
const CREA_REF_A: u32 = 0x925;
const CREA_REF_B: u32 = 0x926;
const BASE_ONLY_REF: u32 = 0x927;
const TEST_MISC: u32 = 0x930;
const TEST_WEAP: u32 = 0x931;

/// ACBS "Actor Effect List" template flag (bit 3 -> 0x8).
const TEMPLATE_SPELLS: u16 = 0x8;
/// DamageThreshold actor value code.
const AV_DT: i32 = 76;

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

fn mgef(fid: u32, edid: &str, flags: u32, archetype: u32, av: i32) -> Vec<u8> {
    let data = [
        u32s(&[flags]),
        0.0f32.to_le_bytes().to_vec(),
        u32s(&[0]),
        vec![0xFF; 8],
        vec![0; 4],
        vec![0; 4],
        1.0f32.to_le_bytes().to_vec(),
        vec![0; 24],
        vec![0; 8],
        u32s(&[archetype]),
        av.to_le_bytes().to_vec(),
    ]
    .concat();
    record(b"MGEF", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", data)])
}

fn spell_rec(fid: u32, edid: &str, kind: u32, ef: u32, mag: u32, av: i32) -> Vec<u8> {
    record(
        b"SPEL",
        0,
        fid,
        &[
            sub(b"EDID", z(edid)),
            sub(b"SPIT", u32s(&[kind, 0, 0, 0])),
            sub(b"EFID", ef.to_le_bytes().to_vec()),
            sub(b"EFIT", [u32s(&[mag, 0, 0, 0]), av.to_le_bytes().to_vec()].concat()),
        ],
    )
}

fn placed(sig: &[u8; 4], fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x.to_le_bytes().to_vec(), 0f32.to_le_bytes().to_vec(), 0f32.to_le_bytes().to_vec(), vec![0; 12]].concat();
    record(sig, 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", u32s(&[base])), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    // MGEF flag 2 = Recover; archetype 0 = Value Modifier, 31 = Cure Addiction.
    let mgefs = [
        mgef(MOD_DT, "ModDT", 2, 0, AV_DT),
        mgef(CURE_ADDICTION_MGEF, "CureAddictionEf", 0, 31, -1),
    ]
    .concat();
    // SPIT types: 4 = Ability, 10 = Addiction, 0 = Actor Effect.
    let spels = [
        spell_rec(BUFF_ABILITY, "BuffAbility", 4, MOD_DT, 15, AV_DT),
        spell_rec(EXTRA_ABILITY, "ExtraAbility", 4, MOD_DT, 5, AV_DT),
        spell_rec(ADDICTION_SPELL, "TestAddiction", 10, MOD_DT, 7, AV_DT),
        spell_rec(CURE_ADDICTION_SPELL, "CureAddictionSpell", 0, CURE_ADDICTION_MGEF, 0, -1),
    ]
    .concat();
    let enchs = record(
        b"ENCH",
        0,
        TEST_ENCH,
        &[
            sub(b"EDID", z("TestEnch")),
            sub(b"ENIT", u32s(&[3, 0, 0, 0])),
            sub(b"EFID", MOD_DT.to_le_bytes().to_vec()),
            sub(b"EFIT", [u32s(&[5, 0, 0, 0]), AV_DT.to_le_bytes().to_vec()].concat()),
        ],
    );
    let alchs = record(
        b"ALCH",
        0,
        TEST_ALCH,
        &[
            sub(b"EDID", z("TestAlch")),
            sub(b"ENIT", u32s(&[10, 0, 0, 0, 0])),
            sub(b"EFID", MOD_DT.to_le_bytes().to_vec()),
            sub(b"EFIT", [u32s(&[5, 0, 0, 0]), AV_DT.to_le_bytes().to_vec()].concat()),
        ],
    );
    let npcs = [
        record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, SHARED_NPC, &[sub(b"EDID", z("SharedNpc"))]),
        record(b"NPC_", 0, SOURCE_NPC, &[sub(b"EDID", z("SourceNpc"))]),
        record(b"NPC_", 0, TEMPLATED_NPC, &[sub(b"EDID", z("TemplatedNpc")), acbs(TEMPLATE_SPELLS), sub(b"TPLT", u32s(&[SOURCE_NPC]))]),
        record(b"NPC_", 0, BASE_ONLY_NPC, &[sub(b"EDID", z("BaseOnlyNpc"))]),
    ]
    .concat();
    let creas = record(b"CREA", 0, SHARED_CREA, &[sub(b"EDID", z("SharedCrea"))]);
    let miscs = record(b"MISC", 0, TEST_MISC, &[sub(b"EDID", z("TestMisc"))]);
    let weaps = record(b"WEAP", 0, TEST_WEAP, &[sub(b"EDID", z("TestWeap"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let refs = [
        placed(b"ACHR", REF_A, "RefA", SHARED_NPC, 100.0),
        placed(b"ACHR", REF_B, "RefB", SHARED_NPC, 200.0),
        placed(b"ACHR", SOURCE_REF, "SourceRef", SOURCE_NPC, 300.0),
        placed(b"ACHR", TMPL_REF_A, "TmplRefA", TEMPLATED_NPC, 400.0),
        placed(b"ACHR", TMPL_REF_B, "TmplRefB", TEMPLATED_NPC, 500.0),
        placed(b"ACRE", CREA_REF_A, "CreaRefA", SHARED_CREA, 600.0),
        placed(b"ACRE", CREA_REF_B, "CreaRefB", SHARED_CREA, 700.0),
        placed(b"ACHR", BASE_ONLY_REF, "BaseOnlyRef", BASE_ONLY_NPC, 800.0),
    ]
    .concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"MGEF", &mgefs),
        top(b"SPEL", &spels),
        top(b"ENCH", &enchs),
        top(b"ALCH", &alchs),
        top(b"MISC", &miscs),
        top(b"WEAP", &weaps),
        top(b"NPC_", &npcs),
        top(b"CREA", &creas),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "AddSpellBase.esm".into()).unwrap()];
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
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("ref rSpawn\nref rClone\narray_var aSpells\nBegin Function {{ }}\n{body}\nEnd\n"), RunCtx::default())
        .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn n(g: &mut Game, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

fn spawn_actor(g: &mut Game, base_edid: &str) -> FormId {
    match q(g, &format!("let rSpawn := RefA.PlaceAtMe {base_edid} 1\nSetFunctionValue rSpawn")) {
        XVal::Ref(r) => FormId(r),
        v => panic!("PlaceAtMe {base_edid}: {v:?}"),
    }
}

fn roundtrip<'a>(g: &Game<'a>) -> Game<'a> {
    let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
    let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
    let world = World::restore(g.world.forms, g.world.placed, &snapshot.sim).unwrap();
    fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap()
}

#[test]
fn add_spell_propagates_to_siblings_creatures_and_newly_spawned_actors() {
    let f = fixture();
    let mut g = game(&f);

    // Pre-sync RefB so its `abilities_given` fast path is already warm before RefA.AddSpell.
    g.sync_actor_effects(FormId(REF_B));
    assert_eq!(n(&mut g, "RefB.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut g, "RefB.GetAV DamageThreshold"), 0.0);

    q(&mut g, "RefA.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "RefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "RefA.GetAV DamageThreshold"), 15.0);
    assert_eq!(n(&mut g, "RefB.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "RefB.GetAV DamageThreshold"), 15.0);
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 1.0);
    assert_eq!(n(&mut g, "GetNthActorEffect 0 SharedNpc"), f64::from(BUFF_ABILITY));
    assert_eq!(
        q(&mut g, "let aSpells := GetBaseSpellListSpells SharedNpc\nSetFunctionValue (ar_Size aSpells)"),
        XVal::Num(1.0)
    );

    let spawned = spawn_actor(&mut g, "SharedNpc");
    g.sync_actor_effects(spawned);
    assert!(g.effects.iter().any(|e| e.target == spawned && e.source == FormId(BUFF_ABILITY)));
    assert_eq!(g.ability_value(spawned, AV_DT as u16), 15.0);

    // Creature bases propagate symmetrically across sibling ACRE references and spawns.
    g.sync_actor_effects(FormId(CREA_REF_B));
    q(&mut g, "CreaRefA.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "CreaRefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "CreaRefB.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "CreaRefB.GetAV DamageThreshold"), 15.0);
    let spawned_crea = spawn_actor(&mut g, "SharedCrea");
    g.sync_actor_effects(spawned_crea);
    assert!(g.effects.iter().any(|e| e.target == spawned_crea && e.source == FormId(BUFF_ABILITY)));
    assert_eq!(g.ability_value(spawned_crea, AV_DT as u16), 15.0);
}

#[test]
fn add_spell_on_base_form_propagates_without_extra_pollution() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "BaseOnlyNpc.AddSpell BuffAbility");
    assert!(g.extra.get(&FormId(BASE_ONLY_NPC)).is_none(), "base-form receiver must not pollute Game::extra");
    assert_eq!(n(&mut g, "BaseOnlyRef.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "BaseOnlyRef.GetAV DamageThreshold"), 15.0);
    assert_eq!(n(&mut g, "GetNumActorEffects BaseOnlyNpc"), 1.0);

    let spawned = spawn_actor(&mut g, "BaseOnlyNpc");
    g.sync_actor_effects(spawned);
    assert!(g.effects.iter().any(|e| e.target == spawned && e.source == FormId(BUFF_ABILITY)));
    assert_eq!(g.ability_value(spawned, AV_DT as u16), 15.0);
}

#[test]
fn remove_spell_excludes_only_target_sibling_without_affecting_other_siblings_or_spawns() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "RefB.IsSpellTarget BuffAbility"), 1.0);

    q(&mut g, "RefB.RemoveSpell BuffAbility");
    g.sync_actor_effects(FormId(REF_B));
    assert_eq!(n(&mut g, "RefB.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut g, "RefB.GetAV DamageThreshold"), 0.0);
    assert_eq!(n(&mut g, "RefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "RefA.GetAV DamageThreshold"), 15.0);

    let spawned = spawn_actor(&mut g, "SharedNpc");
    g.sync_actor_effects(spawned);
    assert!(g.effects.iter().any(|e| e.target == spawned && e.source == FormId(BUFF_ABILITY)));

    // Calling AddSpell again on RefB puts it back.
    q(&mut g, "RefB.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "RefB.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "RefB.GetAV DamageThreshold"), 15.0);
}

#[test]
fn add_spell_on_a_templated_base_stays_off_its_template() {
    let f = fixture();
    let mut g = game(&f);

    // The spell lands on the reference's own base: its siblings carry it, the record its
    // "Actor Effect List" flag names and that record's own references do not (Victor's
    // face spell, added to Victor, is not every templated Securitron's).
    q(&mut g, "TmplRefA.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "TmplRefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "TmplRefB.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "SourceRef.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut g, "SourceRef.GetAV DamageThreshold"), 0.0);
    assert!(!g.forms.base_spells.contains_key(&FormId(SOURCE_NPC)));
    assert_eq!(g.forms.base_spells.get(&FormId(TEMPLATED_NPC)), Some(&vec![FormId(BUFF_ABILITY)]));
    assert_eq!(
        q(&mut g, "let aSpells := GetBaseSpellListSpells TemplatedNpc\nSetFunctionValue (ar_Size aSpells)"),
        XVal::Num(1.0)
    );

    let spawned = spawn_actor(&mut g, "TemplatedNpc");
    g.sync_actor_effects(spawned);
    assert!(g.effects.iter().any(|e| e.target == spawned && e.source == FormId(BUFF_ABILITY)));

    // A spell added to the template record itself reaches the actors that read its list.
    q(&mut g, "SourceRef.AddSpell ExtraAbility");
    assert_eq!(n(&mut g, "SourceRef.IsSpellTarget ExtraAbility"), 1.0);
    assert_eq!(n(&mut g, "TmplRefB.IsSpellTarget ExtraAbility"), 1.0);
}

#[test]
fn add_spell_admits_cloned_actor_bases_and_rejects_cloned_non_actors() {
    let f = fixture();
    let mut g = game(&f);

    let cloned_npc = match q(&mut g, "let rClone := TempCloneForm SharedNpc 0\nrClone.AddSpell BuffAbility\nSetFunctionValue rClone") {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm SharedNpc: {v:?}"),
    };
    assert_ne!(cloned_npc, FormId(SHARED_NPC));
    assert!(g.extra.get(&cloned_npc).is_none());
    assert_eq!(g.forms.base_spells.get(&cloned_npc), Some(&vec![FormId(BUFF_ABILITY)]));
    assert!(!g.forms.base_spells.contains_key(&FormId(SHARED_NPC)));

    let cloned_misc = match q(&mut g, "let rClone := TempCloneForm TestMisc 0\nrClone.AddSpell BuffAbility\nSetFunctionValue rClone") {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm TestMisc: {v:?}"),
    };
    let cloned_weap = match q(
        &mut g,
        "let rClone := TempCloneForm TestWeap 1\nrClone.AddSpell BuffAbility\nlet rSpawn := Player.PlaceAtMe rClone 1\nrSpawn.AddSpell BuffAbility\nSetFunctionValue rClone",
    ) {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm TestWeap: {v:?}"),
    };
    q(&mut g, "TestWeap.AddSpell BuffAbility");
    assert!(!g.forms.base_spells.contains_key(&cloned_misc));
    assert!(!g.forms.base_spells.contains_key(&cloned_weap));
    assert!(!g.forms.base_spells.contains_key(&FormId(TEST_WEAP)));
}

#[test]
fn add_spell_base_persists_across_snapshot_restore_without_cross_save_leak() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.AddSpell BuffAbility");
    // Exclude CreaRefB after adding to CreaRefA so removed_spells persistence is also verified.
    q(&mut g, "CreaRefA.AddSpell BuffAbility");
    q(&mut g, "CreaRefB.RemoveSpell BuffAbility");

    let mut restored = roundtrip(&g);
    assert_eq!(n(&mut restored, "RefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut restored, "RefB.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut restored, "RefB.GetAV DamageThreshold"), 15.0);
    assert_eq!(n(&mut restored, "CreaRefA.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut restored, "CreaRefB.IsSpellTarget BuffAbility"), 0.0);

    let post_load_spawn = spawn_actor(&mut restored, "SharedNpc");
    restored.sync_actor_effects(post_load_spawn);
    assert!(restored.effects.iter().any(|e| e.target == post_load_spawn && e.source == FormId(BUFF_ABILITY)));
    assert_eq!(restored.ability_value(post_load_spawn, AV_DT as u16), 15.0);

    // Fresh game / different save must not leak base_spells.
    let mut fresh = game(&f);
    assert_eq!(n(&mut fresh, "RefB.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut fresh, "RefB.GetAV DamageThreshold"), 0.0);
    assert!(fresh.forms.base_spells.is_empty());
}

#[test]
fn player_add_spell_and_remove_spell_stay_per_reference() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "Player.AddSpell BuffAbility");
    assert!(g.forms.base_spells.is_empty(), "PlayerRef AddSpell must stay per-reference");
    assert_eq!(n(&mut g, "Player.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.GetAV DamageThreshold"), 15.0);

    q(&mut g, "Player.RemoveSpell BuffAbility");
    assert_eq!(n(&mut g, "Player.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut g, "Player.GetAV DamageThreshold"), 0.0);
}

#[test]
fn add_spell_propagates_non_ability_addiction_and_cure_addiction_records_removed_spells() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.AddSpell TestAddiction");
    assert_eq!(n(&mut g, "RefA.IsSpellTarget TestAddiction"), 1.0);
    assert_eq!(n(&mut g, "RefB.IsSpellTarget TestAddiction"), 1.0);

    // Repeated syncs must not duplicate the non-ability effect on RefB.
    let count_before = g.effects.iter().filter(|e| e.target == FormId(REF_B) && e.source == FormId(ADDICTION_SPELL)).count();
    assert_eq!(count_before, 1);
    g.sync_actor_effects(FormId(REF_B));
    g.sync_actor_effects(FormId(REF_B));
    assert_eq!(g.effects.iter().filter(|e| e.target == FormId(REF_B) && e.source == FormId(ADDICTION_SPELL)).count(), 1);

    let spawned = spawn_actor(&mut g, "SharedNpc");
    g.sync_actor_effects(spawned);
    assert!(g.effects.iter().any(|e| e.target == spawned && e.source == FormId(ADDICTION_SPELL)));

    // Curing RefB via ARCHETYPE_CURE_ADDICTION records removed_spells so subsequent syncs
    // do not re-inflict the base addiction on RefB, while RefA keeps it.
    q(&mut g, "RefB.CastImmediateOnSelf CureAddictionSpell");
    g.sync_actor_effects(FormId(REF_B));
    assert_eq!(n(&mut g, "RefB.IsSpellTarget TestAddiction"), 0.0);
    assert!(g.extra.get(&FormId(REF_B)).is_some_and(|e| e.removed_spells.contains(&FormId(ADDICTION_SPELL))));
    assert_eq!(n(&mut g, "RefA.IsSpellTarget TestAddiction"), 1.0);
}

#[test]
fn add_spell_ignores_non_spel_magic_items_for_base_spells() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.AddSpell TestAlch");
    q(&mut g, "RefA.AddSpell TestEnch");
    q(&mut g, "BaseOnlyNpc.AddSpell TestAlch");
    q(&mut g, "BaseOnlyNpc.AddSpell TestEnch");
    assert!(g.forms.base_spells.is_empty(), "ALCH/ENCH must never enter FormChanges::base_spells");
    assert_eq!(
        q(&mut g, "let aSpells := GetBaseSpellListSpells SharedNpc\nSetFunctionValue (ar_Size aSpells)"),
        XVal::Num(0.0)
    );
    assert_eq!(n(&mut g, "GetNumActorEffects BaseOnlyNpc"), 0.0);
}

#[test]
fn add_spell_syncs_cached_jip8_and_generic_base_spell_lists_in_same_session() {
    let f = fixture();
    let mut g = game(&f);

    // Populate session caches via JIP AddBaseEffectListEffect and xNVSE GenericAddForm 6
    // BEFORE calling AddSpell in the same session.
    q(&mut g, "AddBaseEffectListEffect ExtraAbility SharedNpc");
    q(&mut g, "GenericAddForm 6 TemplatedNpc ExtraAbility 0");
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 1.0);
    assert_eq!(n(&mut g, "GetNumActorEffects SourceNpc"), 0.0);

    q(&mut g, "RefA.AddSpell BuffAbility");
    q(&mut g, "TmplRefA.AddSpell BuffAbility");

    // JIP8 GetNumActorEffects / GetNthActorEffect and xNVSE GetBaseSpellListSpells /
    // GenericGetForm 6 must all see BuffAbility immediately in the same session.
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 2.0);
    assert_eq!(n(&mut g, "GetNthActorEffect 0 SharedNpc"), f64::from(EXTRA_ABILITY));
    assert_eq!(n(&mut g, "GetNthActorEffect 1 SharedNpc"), f64::from(BUFF_ABILITY));
    assert_eq!(
        q(&mut g, "let aSpells := GetBaseSpellListSpells SharedNpc\nSetFunctionValue (ar_Size aSpells)"),
        XVal::Num(2.0)
    );
    assert_eq!(n(&mut g, "GenericGetForm 6 SharedNpc 1"), f64::from(BUFF_ABILITY));
    assert_eq!(
        q(&mut g, "let aSpells := GetBaseSpellListSpells TemplatedNpc\nSetFunctionValue (ar_Size aSpells)"),
        XVal::Num(2.0)
    );
    assert_eq!(n(&mut g, "GenericGetForm 6 TemplatedNpc 1"), f64::from(BUFF_ABILITY));
}

/// The cached lists found through their index by source take AddSpell's spell as the walk
/// over every cached list did: given again, listed once; a RemoveBaseEffectListEffect
/// after it rewrites the cached list without the spell, and the next AddSpell puts it
/// back; a list cached after it takes it too.
#[test]
fn add_spell_again_after_a_cached_list_lost_the_spell_puts_it_back() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "AddBaseEffectListEffect ExtraAbility SharedNpc");
    q(&mut g, "GenericAddForm 6 TemplatedNpc ExtraAbility 0");

    for _ in 0..3 {
        q(&mut g, "RefA.AddSpell BuffAbility");
        q(&mut g, "TmplRefA.AddSpell BuffAbility");
    }
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 2.0, "given three times, listed once");
    assert_eq!(n(&mut g, "GenericGetForm 6 TemplatedNpc 1"), f64::from(BUFF_ABILITY));

    q(&mut g, "RemoveBaseEffectListEffect BuffAbility SharedNpc");
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 1.0, "the cached list lost it");
    q(&mut g, "RefA.AddSpell BuffAbility");
    assert_eq!(n(&mut g, "GetNumActorEffects SharedNpc"), 2.0, "the next AddSpell walks the lists again");
    assert_eq!(n(&mut g, "GetNthActorEffect 1 SharedNpc"), f64::from(BUFF_ABILITY));

    // A list cached after the pair was synced is built from the base's list, which holds
    // the added spell; the next AddSpell finds it there and lists it no second time.
    q(&mut g, "GenericAddForm 6 SharedNpc ExtraAbility 0");
    q(&mut g, "RefA.AddSpell BuffAbility");
    let XVal::Num(size) = q(&mut g, "let aSpells := GetBaseSpellListSpells SharedNpc\nSetFunctionValue (ar_Size aSpells)") else {
        panic!("GetBaseSpellListSpells SharedNpc: no size")
    };
    let buffs = (0..size as i64).filter(|i| n(&mut g, &format!("GenericGetForm 6 SharedNpc {i}")) == f64::from(BUFF_ABILITY)).count();
    assert_eq!(buffs, 1, "the cached list holds the added spell once");
}

#[test]
fn add_spell_add_spell_ns_and_remove_spell_return_the_observed_codes() {
    // #4615 (`w6d12_01_addspell_addspellns_removespell_returns_and_pools`):
    // add(1,0,is=1)|rem(1,1,is=1)|ns(1,0,is=1,r=1).
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "Player.AddSpell BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.AddSpell BuffAbility"), 0.0, "already had it");
    assert_eq!(n(&mut g, "Player.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.RemoveSpell BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.RemoveSpell BuffAbility"), 1.0, "a second removal still reads 1");
    assert_eq!(n(&mut g, "Player.IsSpellTarget BuffAbility"), 0.0);
    assert_eq!(n(&mut g, "Player.AddSpellNS BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.AddSpellNS BuffAbility"), 0.0, "already had it");
    assert_eq!(n(&mut g, "Player.IsSpellTarget BuffAbility"), 1.0);
    assert_eq!(n(&mut g, "Player.RemoveSpell BuffAbility"), 1.0);
    // An enchantment or ingestible is no SPEL: 0.
    for form in ["TestEnch", "TestAlch"] {
        assert_eq!(n(&mut g, &format!("Player.AddSpell {form}")), 0.0, "{form}");
        assert_eq!(n(&mut g, &format!("Player.AddSpellNS {form}")), 0.0, "{form}");
    }
    // A non-player actor: newly added 1, then 0.
    assert_eq!(n(&mut g, "RefA.AddSpell ExtraAbility"), 1.0);
    assert_eq!(n(&mut g, "RefA.AddSpell ExtraAbility"), 0.0);
}
