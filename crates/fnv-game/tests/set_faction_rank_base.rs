//! `SetFactionRank` writes to both the calling actor reference and its base factions
//! source (`docs/design/script-function-audit-2026-10-19.md` §2; `schemas/script/notes.json`
//! `SetFactionRank` / `AddToFaction`).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::{faction_rank, factions_of};
use fnv_game::game::{Game, GameConfig, GameSnapshot, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const FAC_ONE: u32 = 0x900;
const FAC_TWO: u32 = 0x901;
const PLAYER_FAC: u32 = 0x902;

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

/// ACBS "Use Factions" template flag (bit 2 -> 0x4).
const TEMPLATE_FACTIONS: u16 = 0x4;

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

fn placed(sig: &[u8; 4], fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x.to_le_bytes().to_vec(), 0f32.to_le_bytes().to_vec(), 0f32.to_le_bytes().to_vec(), vec![0; 12]].concat();
    record(sig, 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", u32s(&[base])), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    // FAC_ONE treats PLAYER_FAC as Enemy (1) so faction relation cache invalidation can be verified.
    let xnam_enemy = [u32s(&[PLAYER_FAC]), 0i32.to_le_bytes().to_vec(), u32s(&[1])].concat();
    let facts = [
        record(b"FACT", 0, FAC_ONE, &[sub(b"EDID", z("FacOne")), sub(b"XNAM", xnam_enemy)]),
        record(b"FACT", 0, FAC_TWO, &[sub(b"EDID", z("FacTwo"))]),
        record(b"FACT", 0, PLAYER_FAC, &[sub(b"EDID", z("PlayerFac"))]),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"SNAM", [u32s(&[PLAYER_FAC]), vec![0, 0, 0, 0]].concat())]),
        record(b"NPC_", 0, SHARED_NPC, &[sub(b"EDID", z("SharedNpc"))]),
        record(b"NPC_", 0, SOURCE_NPC, &[sub(b"EDID", z("SourceNpc"))]),
        record(b"NPC_", 0, TEMPLATED_NPC, &[sub(b"EDID", z("TemplatedNpc")), acbs(TEMPLATE_FACTIONS), sub(b"TPLT", u32s(&[SOURCE_NPC]))]),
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
        top(b"FACT", &facts),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "SetFactionRankBase.esm".into()).unwrap()];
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
    g.run_query(&format!("ref rSpawn\nref rClone\nBegin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn n(g: &mut Game, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

fn spawn_npc(g: &mut Game, base_edid: &str) -> FormId {
    match q(g, &format!("let rSpawn := Player.PlaceAtMe {base_edid} 1\nSetFunctionValue rSpawn")) {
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
fn set_faction_rank_propagates_to_siblings_and_newly_spawned_actors() {
    let f = fixture();
    let mut g = game(&f);

    // Warm FactionKeep on RefB before RefA.SetFactionRank to ensure the keep cache invalidates
    // for sibling references as well as the caller.
    g.begin_faction_frame();
    assert!(factions_of(&g, FormId(REF_B)).is_empty());
    assert_eq!(n(&mut g, "RefB.GetFactionRelation Player"), 0.0);

    q(&mut g, "RefA.SetFactionRank FacOne 2");
    assert_eq!(n(&mut g, "RefA.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut g, "RefA.GetFactionRank FacOne"), 2.0);
    assert_eq!(n(&mut g, "RefB.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), 2.0);
    assert_eq!(n(&mut g, "RefA.SameFaction RefB"), 1.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne SharedNpc"), 2.0);
    assert_eq!(factions_of(&g, FormId(REF_B)), vec![FormId(FAC_ONE)]);
    assert_eq!(n(&mut g, "RefB.GetFactionRelation Player"), 1.0);

    let spawned = spawn_npc(&mut g, "SharedNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_ONE)), 2);
    assert_eq!(factions_of(&g, spawned), vec![FormId(FAC_ONE)]);

    // Creature bases propagate symmetrically across sibling ACRE references and spawns.
    q(&mut g, "CreaRefA.SetFactionRank FacOne 4");
    assert_eq!(n(&mut g, "CreaRefB.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut g, "CreaRefB.GetFactionRank FacOne"), 4.0);
    let spawned_crea = spawn_npc(&mut g, "SharedCrea");
    assert_eq!(faction_rank(&g, spawned_crea, FormId(FAC_ONE)), 4);
}

#[test]
fn add_to_faction_stays_reference_only_while_set_faction_rank_updates_base() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.AddToFaction FacTwo 1");
    assert_eq!(n(&mut g, "RefA.GetInFaction FacTwo"), 1.0);
    assert_eq!(n(&mut g, "RefA.GetFactionRank FacTwo"), 1.0);
    assert_eq!(n(&mut g, "RefB.GetInFaction FacTwo"), 0.0);
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacTwo"), -1.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacTwo SharedNpc"), -1.0);

    let spawned = spawn_npc(&mut g, "SharedNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_TWO)), -1);
}

#[test]
fn set_faction_rank_negative_removes_siblings_while_preserving_caller_raw_rank() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.SetFactionRank FacOne 3");
    assert_eq!(n(&mut g, "RefB.GetInFaction FacOne"), 1.0);

    q(&mut g, "RefA.SetFactionRank FacOne -5");
    assert_eq!(n(&mut g, "RefA.GetFactionRank FacOne"), -5.0);
    assert_eq!(n(&mut g, "RefA.GetInFaction FacOne"), 0.0);
    assert_eq!(n(&mut g, "RefB.GetInFaction FacOne"), 0.0);
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), -1.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne SharedNpc"), -1.0);
    assert!(factions_of(&g, FormId(REF_B)).is_empty());

    let spawned = spawn_npc(&mut g, "SharedNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_ONE)), -1);
}

#[test]
fn per_reference_override_takes_precedence_over_sibling_set_faction_rank() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefB.AddToFaction FacOne 4");
    q(&mut g, "RefB.RemoveFromFaction FacTwo");
    q(&mut g, "RefA.SetFactionRank FacOne 1");
    q(&mut g, "RefA.SetFactionRank FacTwo 2");

    assert_eq!(n(&mut g, "RefA.GetFactionRank FacOne"), 1.0);
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), 4.0);
    assert_eq!(n(&mut g, "RefA.GetFactionRank FacTwo"), 2.0);
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacTwo"), -1.0);

    let spawned = spawn_npc(&mut g, "SharedNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_ONE)), 1);
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_TWO)), 2);
}

#[test]
fn set_faction_rank_propagates_through_template_factions_source() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "TmplRefA.SetFactionRank FacOne 3");
    assert_eq!(n(&mut g, "TmplRefA.GetFactionRank FacOne"), 3.0);
    assert_eq!(n(&mut g, "TmplRefB.GetFactionRank FacOne"), 3.0);
    assert_eq!(n(&mut g, "SourceRef.GetFactionRank FacOne"), 3.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne TemplatedNpc"), 3.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne SourceNpc"), 3.0);

    let spawned = spawn_npc(&mut g, "TemplatedNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_ONE)), 3);
}

#[test]
fn set_faction_rank_called_on_base_form_propagates_without_extra_pollution() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "BaseOnlyNpc.SetFactionRank FacTwo 5");
    assert!(g.extra.get(&FormId(BASE_ONLY_NPC)).is_none(), "base-form receiver must not pollute Game::extra");
    assert_eq!(n(&mut g, "BaseOnlyRef.GetInFaction FacTwo"), 1.0);
    assert_eq!(n(&mut g, "BaseOnlyRef.GetFactionRank FacTwo"), 5.0);
    assert_eq!(n(&mut g, "BaseOnlyNpc.GetFactionRank FacTwo"), 5.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacTwo BaseOnlyNpc"), 5.0);

    let spawned = spawn_npc(&mut g, "BaseOnlyNpc");
    assert_eq!(faction_rank(&g, spawned, FormId(FAC_TWO)), 5);

    // Subsequent ref call updates the base without being shadowed by stale g.extra[BASE_ONLY_NPC].
    q(&mut g, "BaseOnlyRef.SetFactionRank FacTwo 1");
    assert!(g.extra.get(&FormId(BASE_ONLY_NPC)).is_none());
    assert_eq!(n(&mut g, "BaseOnlyRef.GetFactionRank FacTwo"), 1.0);
    assert_eq!(n(&mut g, "BaseOnlyNpc.GetFactionRank FacTwo"), 1.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacTwo BaseOnlyNpc"), 1.0);

    // Negative base-form call clamps base override to -1 without polluting g.extra[BASE_ONLY_NPC].
    q(&mut g, "BaseOnlyNpc.SetFactionRank FacTwo -5");
    assert!(g.extra.get(&FormId(BASE_ONLY_NPC)).is_none());
    assert_eq!(n(&mut g, "GetBaseFactionRank FacTwo BaseOnlyNpc"), -1.0);
    assert_eq!(n(&mut g, "BaseOnlyNpc.GetInFaction FacTwo"), 0.0);
    assert_eq!(n(&mut g, "BaseOnlyNpc.GetFactionRank FacTwo"), -1.0);
    // BaseOnlyRef keeps its own per-ref override (1), while a freshly spawned actor sees -1.
    assert_eq!(n(&mut g, "BaseOnlyRef.GetFactionRank FacTwo"), 1.0);
    let spawned_after = spawn_npc(&mut g, "BaseOnlyNpc");
    assert_eq!(faction_rank(&g, spawned_after, FormId(FAC_TWO)), -1);
}

#[test]
fn set_faction_rank_persists_across_snapshot_restore_and_layers_with_set_base_faction_rank() {
    let f = fixture();
    let mut g = game(&f);

    // Earlier session SetBaseFactionRank is overridden by SetFactionRank in the same session.
    q(&mut g, "SetBaseFactionRank FacOne 4 SharedNpc");
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), 4.0);
    q(&mut g, "RefA.SetFactionRank FacOne 2");
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), 2.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne SharedNpc"), 2.0);

    // A later session-only SetBaseFactionRank wins in the current session,
    // while SetFactionRank's saved rank in FormChanges survives save/restore.
    q(&mut g, "SetBaseFactionRank FacOne 6 SharedNpc");
    assert_eq!(n(&mut g, "RefB.GetFactionRank FacOne"), 6.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank FacOne SharedNpc"), 6.0);
    // RefA keeps its per-reference extra (2) while RefB reads the session base override (6).
    assert_eq!(n(&mut g, "RefA.GetFactionRank FacOne"), 2.0);

    let mut restored = roundtrip(&g);
    assert_eq!(n(&mut restored, "RefA.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut restored, "RefA.GetFactionRank FacOne"), 2.0);
    assert_eq!(n(&mut restored, "RefB.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut restored, "RefB.GetFactionRank FacOne"), 2.0);
    assert_eq!(n(&mut restored, "GetBaseFactionRank FacOne SharedNpc"), 2.0);
    assert_eq!(factions_of(&restored, FormId(REF_B)), vec![FormId(FAC_ONE)]);

    let post_load_spawn = spawn_npc(&mut restored, "SharedNpc");
    assert_eq!(faction_rank(&restored, post_load_spawn, FormId(FAC_ONE)), 2);
    assert_eq!(factions_of(&restored, post_load_spawn), vec![FormId(FAC_ONE)]);

    // A fresh Game / different save does not leak base_faction_ranks edits.
    let mut fresh = game(&f);
    assert_eq!(n(&mut fresh, "RefB.GetInFaction FacOne"), 0.0);
    assert_eq!(n(&mut fresh, "RefB.GetFactionRank FacOne"), -1.0);
    assert_eq!(n(&mut fresh, "GetBaseFactionRank FacOne SharedNpc"), -1.0);
}

#[test]
fn player_set_faction_rank_and_remove_from_faction_sanity() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "Player.SetFactionRank FacOne 2");
    assert_eq!(n(&mut g, "Player.GetInFaction FacOne"), 1.0);
    assert_eq!(n(&mut g, "Player.GetFactionRank FacOne"), 2.0);

    q(&mut g, "Player.RemoveFromFaction FacOne");
    assert_eq!(n(&mut g, "Player.GetInFaction FacOne"), 0.0);
    assert_eq!(n(&mut g, "Player.GetFactionRank FacOne"), -1.0);
}

#[test]
fn set_faction_rank_ignores_non_fact_forms_for_base_writes() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, "RefA.SetFactionRank TestMisc 2");
    q(&mut g, "BaseOnlyNpc.SetFactionRank TestMisc 2");
    assert!(g.forms.base_faction_ranks.is_empty(), "non-FACT form must not enter base_faction_ranks");
    assert!(g.extra.get(&FormId(BASE_ONLY_NPC)).is_none());
}

#[test]
fn set_faction_rank_admits_cloned_actor_bases_and_rejects_cloned_non_actors() {
    let f = fixture();
    let mut g = game(&f);

    // Direct base-form call on a cloned actor base writes to that clone's base_faction_ranks
    // without polluting g.extra or the original SharedNpc base.
    let cloned_npc = match q(&mut g, "let rClone := TempCloneForm SharedNpc 0\nrClone.SetFactionRank FacOne 3\nSetFunctionValue rClone") {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm SharedNpc: {v:?}"),
    };
    assert_ne!(cloned_npc, FormId(SHARED_NPC));
    assert!(g.extra.get(&cloned_npc).is_none());
    assert_eq!(g.forms.base_faction_ranks.get(&cloned_npc).and_then(|m| m.get(&FormId(FAC_ONE))), Some(&3));
    assert!(!g.forms.base_faction_ranks.contains_key(&FormId(SHARED_NPC)));
    assert_eq!(faction_rank(&g, cloned_npc, FormId(FAC_ONE)), 3);
    assert_eq!(factions_of(&g, cloned_npc), vec![FormId(FAC_ONE)]);

    // Cloned non-actors (MISC, WEAP), a placed ref of a cloned WEAP, and uncloned WEAP must
    // be rejected for base_faction_ranks.
    let cloned_misc = match q(&mut g, "let rClone := TempCloneForm TestMisc 0\nrClone.SetFactionRank FacOne 2\nSetFunctionValue rClone") {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm TestMisc: {v:?}"),
    };
    let cloned_weap = match q(
        &mut g,
        "let rClone := TempCloneForm TestWeap 1\nrClone.SetFactionRank FacOne 2\nlet rSpawn := Player.PlaceAtMe rClone 1\nrSpawn.SetFactionRank FacOne 2\nSetFunctionValue rClone",
    ) {
        XVal::Ref(id) => FormId(id),
        v => panic!("TempCloneForm TestWeap: {v:?}"),
    };
    q(&mut g, "TestWeap.SetFactionRank FacOne 2");
    assert!(!g.forms.base_faction_ranks.contains_key(&cloned_misc));
    assert!(!g.forms.base_faction_ranks.contains_key(&cloned_weap));
    assert!(!g.forms.base_faction_ranks.contains_key(&FormId(TEST_WEAP)));
}
