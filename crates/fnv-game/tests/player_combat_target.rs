//! Player `GetCombatTarget` (plus `IsCombatTarget`, `IsInCombatWith`, and CTDA
//! `RunOn::CombatTarget`) on a synthetic plugin: reticle/auto-aim actor within
//! `fAutoAimMaxDistance` and recent player-hit fallback without spurious
//! `pctargetchange` events.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::PLAYER_HIT_TARGET_SECONDS;
use fnv_game::combat::HitInfo;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::detection::{Band, Detection};
use fnv_game::functions::senses::Reticle;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::{ArgValue, Value, XVal};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL_A: u32 = 0x200;
const CELL_B: u32 = 0x201;
const GUARD_REF: FormId = FormId(0x300);
const RAIDER_REF: FormId = FormId(0x301);
const GECKO_REF: FormId = FormId(0x302);
const DOOR_REF: FormId = FormId(0x303);
const FAR_GUARD_REF: FormId = FormId(0x304);

const GUARD: u32 = 0x800;
const RAIDER: u32 = 0x801;
const GECKO: u32 = 0x802;
const DOOR: u32 = 0x803;
const GMST_AUTOAIM: u32 = 0x805;

const TARGET_HITS: u32 = 0xA00;
const TARGET_UDF: u32 = 0xB00;

const GET_IS_REFERENCE: u16 = 0x1088;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn glob(id: u32, edid: &str) -> Vec<u8> {
    record(b"GLOB", 0, id, &[sub(b"EDID", z(edid)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())])
}

fn udf(id: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
    fields.push(sub(b"SCTX", source.as_bytes().to_vec()));
    record(b"SCPT", 0, id, &fields)
}

fn npc(id: u32, edid: &str) -> Vec<u8> {
    let mut acbs = vec![0u8; 20];
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    let data = [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    record(b"NPC_", 0, id, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs), sub(b"DATA", data)])
}

fn crea(id: u32, edid: &str) -> Vec<u8> {
    let mut acbs = vec![0u8; 20];
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    let mut data = vec![0u8; 17];
    data[1..3].copy_from_slice(&50u16.to_le_bytes());
    record(b"CREA", 0, id, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs), sub(b"DATA", data)])
}

fn placed(sig: &[u8; 4], id: FormId, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, 0, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn fixture() -> Fixture {
    let globs = glob(TARGET_HITS, "TargetHits");
    let scpts = udf(
        TARGET_UDF,
        "TargetUdf",
        "scn TargetUdf\nref rTarget\nstring_var sMarker\nBegin Function {rTarget}\n  set TargetHits to TargetHits + 1\nEnd\n",
    );
    let gmst = record(b"GMST", 0, GMST_AUTOAIM, &[sub(b"EDID", z("fAutoAimMaxDistance")), sub(b"DATA", 1800f32.to_le_bytes().to_vec())]);
    let npcs = [npc(0x7, "Player"), npc(GUARD, "TestGuard"), npc(RAIDER, "TestRaider")].concat();
    let creas = crea(GECKO, "TestGecko");
    let door = record(b"DOOR", 0, DOOR, &[sub(b"EDID", z("TestDoor"))]);
    let refs_a = [
        placed(b"ACHR", FormId::PLAYER_REF, "PlayerREF", 0x7, 0.0),
        placed(b"ACHR", GUARD_REF, "GuardRef", GUARD, 200.0),
        placed(b"ACHR", RAIDER_REF, "RaiderRef", RAIDER, 2200.0),
        placed(b"ACRE", GECKO_REF, "GeckoRef", GECKO, 400.0),
        placed(b"REFR", DOOR_REF, "DoorRef", DOOR, 100.0),
    ]
    .concat();
    let refs_b = placed(b"ACHR", FAR_GUARD_REF, "FarGuardRef", GUARD, 200.0);
    let cell_a = [
        record(b"CELL", 0, CELL_A, &[sub(b"EDID", z("TestCellA"))]),
        group(CELL_A.to_le_bytes(), 6, &group(CELL_A.to_le_bytes(), 9, &refs_a)),
    ]
    .concat();
    let cell_b = [
        record(b"CELL", 0, CELL_B, &[sub(b"EDID", z("TestCellB"))]),
        group(CELL_B.to_le_bytes(), 6, &group(CELL_B.to_le_bytes(), 9, &refs_b)),
    ]
    .concat();
    let cells = [cell_a, cell_b].concat();
    let bytes = [
        tes4(),
        top(b"GMST", &gmst),
        top(b"GLOB", &globs),
        top(b"SCPT", &scpts),
        top(b"DOOR", &door),
        top(b"NPC_", &npcs),
        top(b"CREA", &creas),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "PlayerCombatTarget.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    assert!(data.source_units.iter().all(|u| u.error.is_none()), "UDF source compile errors: {:?}", data.source_units);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut world = World::new(&f.forms, &f.refs, SimConfig::default());
    if let Ok(p) = world.get(FormId::PLAYER_REF) {
        p.cell = Some(FormId(CELL_A));
        p.pos = [0.0, 0.0, 0.0];
    }
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.loaded_cells.insert(FormId(CELL_A));
    g
}

fn run(g: &mut Game, body: &str) -> XVal {
    g.run_query(
        &format!("Begin Function {{ }}\n{body}\nEnd\n"),
        RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() },
    )
    .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn global(g: &Game, id: u32) -> f32 {
    g.world.global(FormId(id)).unwrap()
}

fn form(g: &mut Game, expr: &str) -> FormId {
    match run(g, &format!("ref r\nset r to {expr}\nSetFunctionValue r")) {
        XVal::Ref(id) => FormId(id),
        XVal::Num(n) => FormId(n as u32),
        other => panic!("expected ref for `{expr}`, got {other:?}"),
    }
}

fn num(g: &mut Game, expr: &str) -> f64 {
    match run(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(n) => n,
        other => panic!("expected num for `{expr}`, got {other:?}"),
    }
}

fn combat_target_is_ref(g: &mut Game, subject: FormId, expected: FormId) -> bool {
    let c = [Condition {
        function: GET_IS_REFERENCE - 0x1000,
        cmp: Cmp::Eq,
        rhs: Operand::Value(1.0),
        run_on: RunOn::CombatTarget,
        params: vec![ArgValue::Value(Value::Ref(expected.0))],
        or: false,
    }];
    g.conditions_pass(&c, Some(subject), None, "player_combat_target_test")
}

#[test]
fn player_get_combat_target_reticle_range_and_conditions() {
    let f = fixture();
    let mut g = game(&f);

    // Nothing targeted -> 0.
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
    assert_eq!(num(&mut g, "PlayerREF.IsCombatTarget GuardRef"), 0.0);
    assert_eq!(num(&mut g, "PlayerREF.IsInCombatWith GuardRef"), 0.0);
    assert!(!combat_target_is_ref(&mut g, FormId::PLAYER_REF, GUARD_REF));

    // Aiming at a non-actor (DOOR) or PlayerRef -> 0.
    g.set_crosshair_ref(Some(DOOR_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
    g.set_crosshair_ref(Some(FormId::PLAYER_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // Aiming at a living NPC_ within activation/auto-aim range -> returns GuardRef.
    // Out-of-combat aiming does NOT make PlayerREF.IsInCombatWith true.
    g.set_crosshair_ref(Some(GUARD_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    assert_eq!(num(&mut g, "PlayerREF.IsCombatTarget GuardRef"), 1.0);
    assert_eq!(num(&mut g, "PlayerREF.IsInCombatWith GuardRef"), 0.0);
    assert!(combat_target_is_ref(&mut g, FormId::PLAYER_REF, GUARD_REF));
    assert!(!combat_target_is_ref(&mut g, FormId::PLAYER_REF, GECKO_REF));

    // Aiming at a living CREA via explicit set_pc_target -> returns GeckoRef.
    g.set_crosshair_ref(None);
    g.set_pc_target(Some(GECKO_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GECKO_REF);
    assert_eq!(num(&mut g, "PlayerREF.IsCombatTarget GeckoRef"), 1.0);
    assert!(combat_target_is_ref(&mut g, FormId::PLAYER_REF, GECKO_REF));

    // Clearing crosshair -> returns 0.
    g.set_pc_target(None);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // Beyond fAutoAimMaxDistance (1800) via crosshair_far + reticle.hit -> 0.
    g.senses.reticle = Some(Reticle { start: [0.0; 3], dir: [1.0, 0.0, 0.0], hit: Some(2200.0), limb: None });
    g.senses.crosshair_far = Some(RAIDER_REF);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // Raising fAutoAimMaxDistance to 2500 brings RaiderRef into range immediately (even before a tick).
    run(&mut g, "SetNumericGameSetting fAutoAimMaxDistance 2500");
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), RAIDER_REF);
    assert!(combat_target_is_ref(&mut g, FormId::PLAYER_REF, RAIDER_REF));

    // Target dying -> returns 0 cleanly.
    g.extra.entry(RAIDER_REF).or_default().dead = true;
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
    assert_eq!(num(&mut g, "PlayerREF.IsCombatTarget RaiderRef"), 0.0);
    assert!(!combat_target_is_ref(&mut g, FormId::PLAYER_REF, RAIDER_REF));

    // Actor in another unloaded cell is rejected even if set via set_pc_target.
    g.senses.crosshair_far = None;
    g.senses.reticle = None;
    g.tick();
    g.set_pc_target(Some(FAR_GUARD_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
}

#[test]
fn player_get_combat_target_recent_hit_fallback_without_spurious_pctargetchange() {
    let f = fixture();
    let mut g = game(&f);

    run(&mut g, "SetOnPCTargetChangeEventHandler TargetUdf 1");
    assert_eq!(global(&g, TARGET_HITS), 0.0);

    // Player hits GuardRef (e.g. explosive or melee hit while not aimed at it):
    // GetCombatTarget returns GuardRef, and OnPCTargetChange does NOT fire.
    let info = HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() };
    let _ = g.hit(GUARD_REF, 10.0, info);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    assert_eq!(num(&mut g, "PlayerREF.IsCombatTarget GuardRef"), 1.0);
    assert_eq!(global(&g, TARGET_HITS), 0.0, "player hit must not fire pctargetchange");

    // Locking reticle onto a different actor (GeckoRef) supersedes the hit target and
    // clears it so looking away afterward does not revert to GuardRef.
    g.set_crosshair_ref(Some(GECKO_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GECKO_REF);
    assert_eq!(global(&g, TARGET_HITS), 1.0);
    g.set_crosshair_ref(None);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
    assert_eq!(global(&g, TARGET_HITS), 2.0);

    // Fresh hit expires cleanly after PLAYER_HIT_TARGET_SECONDS.
    let _ = g.hit(GUARD_REF, 5.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    g.time += PLAYER_HIT_TARGET_SECONDS + 0.1;
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // Fatal hit clears immediately because dead actors are excluded.
    let _ = g.hit(GECKO_REF, 500.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert!(g.is_dead(GECKO_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // Disabled target clears immediately.
    let _ = g.hit(GUARD_REF, 5.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    g.world.set_enabled(GUARD_REF, false).unwrap();
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));
}

#[test]
fn player_get_combat_target_audit_edge_cases() {
    let f = fixture();
    let mut g = game(&f);

    // 1. Explicit set_pc_target on a fresh Game before any tick() or set_crosshair_ref() works immediately.
    assert_eq!(g.set_pc_target(Some(GUARD_REF)), 0);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);

    // 2. ITR ForceCombatTarget on PLAYER_REF overrides both reticle and recent-hit targets.
    run(&mut g, "PlayerREF.ForceCombatTarget GeckoRef");
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GECKO_REF);
    run(&mut g, "PlayerREF.ForceCombatTarget");
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);

    // 3. Sweeping crosshair over a dead actor does NOT wipe an active living player_hit_target.
    g.set_pc_target(None);
    g.extra.entry(RAIDER_REF).or_default().dead = true;
    let _ = g.hit(GUARD_REF, 5.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    g.set_crosshair_ref(Some(RAIDER_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    g.set_crosshair_ref(None);
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);

    // 4. Time going backward invalidates player_hit_target cleanly.
    g.time = 10.0;
    let _ = g.hit(GUARD_REF, 5.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    g.time = 9.0;
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), FormId(0));

    // 5. snapshot + restore clears transient player_hit_target.
    g.time = 10.0;
    let _ = g.hit(GUARD_REF, 5.0, HitInfo { attacker: Some(FormId::PLAYER_REF), ..HitInfo::default() });
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GUARD_REF);
    let snap = g.snapshot();
    let mut world2 = World::new(&f.forms, &f.refs, SimConfig::default());
    if let Ok(p) = world2.get(FormId::PLAYER_REF) {
        p.cell = Some(FormId(CELL_A));
        p.pos = [0.0, 0.0, 0.0];
    }
    let mut g2 = fnv_extender::restore(&f.data, world2, GameConfig { strict: true, ..GameConfig::default() }, &snap).unwrap();
    g2.loaded_cells.insert(FormId(CELL_A));
    assert_eq!(form(&mut g2, "PlayerREF.GetCombatTarget"), FormId(0));

    // 6. GetNumActorsInRangeFromRef flag 4: out-of-combat player aiming is NOT counted;
    //    player actually in combat IS counted when detected, and PlayerREF.IsInCombatWith flips to 1.
    g2.set_crosshair_ref(Some(GECKO_REF));
    g2.detection.record(
        GUARD_REF,
        FormId::PLAYER_REF,
        Detection { value: 100.0, band: Band::Detected, ..Detection::default() },
        0.0,
    );
    assert_eq!(num(&mut g2, "PlayerREF.IsInCombatWith GuardRef"), 0.0);
    assert_eq!(num(&mut g2, "GuardRef.GetNumActorsInRangeFromRef 1000 4"), 0.0);
    g2.start_combat(GUARD_REF, FormId::PLAYER_REF);
    assert_eq!(num(&mut g2, "PlayerREF.IsInCombatWith GuardRef"), 1.0);
    assert_eq!(num(&mut g2, "GuardRef.GetNumActorsInRangeFromRef 1000 4"), 1.0);
}

#[test]
fn npc_get_combat_target_unchanged_and_aiming_does_not_mark_player_in_combat() {
    let f = fixture();
    let mut g = game(&f);

    // Negative control: NPC GetCombatTarget still follows StartCombat / Awareness.
    assert_eq!(form(&mut g, "GuardRef.GetCombatTarget"), FormId(0));
    g.start_combat(GUARD_REF, RAIDER_REF);
    assert_eq!(form(&mut g, "GuardRef.GetCombatTarget"), RAIDER_REF);
    assert_eq!(num(&mut g, "GuardRef.IsCombatTarget RaiderRef"), 1.0);
    assert!(combat_target_is_ref(&mut g, GUARD_REF, RAIDER_REF));

    // Aiming at a neutral actor out of combat does NOT mark the player as in combat.
    g.set_crosshair_ref(Some(GECKO_REF));
    assert_eq!(form(&mut g, "PlayerREF.GetCombatTarget"), GECKO_REF);
    assert_eq!(num(&mut g, "PlayerREF.IsInCombat"), 0.0);
}
