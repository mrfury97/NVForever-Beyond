//! Regression tests: `Begin Function` UDF `SCPT` records saved with
//! `SCHR.flags & 1 == 0` (the `"Enabled"` bit cleared) must still enter `GameData::scripts`
//! and execute via `Call` and event handlers (`SetEventHandler`), whether compiled into
//! `SCDA` or source-only (`comp_sz == 0`, `SCTX` only), while non-UDF scripts and
//! attached quest/object/effect blocks with `SCHR.flags & 1 == 0` must remain disabled.

use crate::common::*;
use crate::digest;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{ActMode, Game, GameConfig, RunCtx};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::Path;

const GLOB_EVENT_ACC: u32 = 0x800;
const GLOB_DISABLED_QUEST: u32 = 0x801;
const GLOB_DISABLED_OBJ: u32 = 0x802;
const GLOB_MIXED_GAMEMODE: u32 = 0x803;
const GLOB_MIXED_ACTIVATE: u32 = 0x804;
const GLOB_OBJ_EVENT: u32 = 0x805;
const GLOB_ENABLED_QUEST: u32 = 0x806;
const GLOB_ENABLED_ACTIVATE: u32 = 0x807;

const CELL_TEST: u32 = 0x810;
const ACTI_DISABLED: u32 = 0x820;
const ACTI_MIXED: u32 = 0x821;
const ACTI_ENABLED: u32 = 0x822;
const ACTI_PLAIN: u32 = 0x823;
const REFR_DISABLED: u32 = 0x830;
const REFR_MIXED: u32 = 0x831;
const REFR_ENABLED: u32 = 0x832;
const REFR_PLAIN: u32 = 0x833;

const QUEST_DISABLED: u32 = 0x840;
const QUEST_MIXED: u32 = 0x841;
const QUEST_OBJ: u32 = 0x842;
const QUEST_ENABLED: u32 = 0x843;

const SCPT_COMPILED_UDF: u32 = 0x850;
const SCPT_COMPILED_EVENT_UDF: u32 = 0x851;
const SCPT_SOURCE_ONLY_UDF: u32 = 0x852;
const SCPT_SOURCE_ONLY_EMPTY_SCDA_UDF: u32 = 0x853;
const SCPT_SOURCE_ONLY_EVENT_UDF: u32 = 0x854;
const SCPT_DISABLED_NON_UDF: u32 = 0x855;
const SCPT_MIXED_UDF_AND_GAMEMODE: u32 = 0x856;
const SCPT_ENABLED_QUEST: u32 = 0x857;
const SCPT_ENABLED_ACTI: u32 = 0x858;
const SCPT_SOURCE_ONLY_MULTILINE_LAMBDA: u32 = 0x859;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

struct CompileEnv {
    forms: Vec<(&'static str, u32, [u8; 4])>,
}

impl fnv_script::compile::Env for CompileEnv {
    fn form(&self, name: &str) -> Option<fnv_script::compile::FormInfo> {
        self.forms
            .iter()
            .find(|(edid, _, _)| edid.eq_ignore_ascii_case(name))
            .map(|&(_, form, sig)| fnv_script::compile::FormInfo { form, sig })
    }

    fn info(&self, form: u32) -> Option<fnv_script::compile::FormInfo> {
        self.forms
            .iter()
            .find(|&&(_, f, _)| f == form)
            .map(|&(_, form, sig)| fnv_script::compile::FormInfo { form, sig })
    }

    fn editor_id(&self, form: u32) -> Option<String> {
        self.forms
            .iter()
            .find(|&&(_, f, _)| f == form)
            .map(|&(edid, _, _)| edid.to_string())
    }

    fn local_form(&self, form: u32) -> Option<u32> {
        self.info(form).map(|_| form)
    }

    fn script_vars(&self, _: u32) -> Option<Vec<fnv_script::unit::VarDecl>> {
        None
    }
}

fn schr_unit(kind: u16, flags: u16, scda: &[u8], emit_empty_scda: bool, vars: &[(u32, &str, u8)], refs: &[u32]) -> Vec<fnv_esm::raw::Subrecord> {
    let mut schr = vec![0u8; 4];
    schr.extend((refs.len() as u32).to_le_bytes());
    schr.extend((scda.len() as u32).to_le_bytes());
    schr.extend((vars.len() as u32).to_le_bytes());
    schr.extend(kind.to_le_bytes());
    schr.extend(flags.to_le_bytes());
    let mut out = vec![sub(b"SCHR", schr)];
    if !scda.is_empty() || emit_empty_scda {
        out.push(sub(b"SCDA", scda.to_vec()));
    }
    for (i, n, t) in vars {
        let mut slsd = i.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(*t);
        slsd.extend([0u8; 7]);
        out.push(sub(b"SLSD", slsd));
        out.push(sub(b"SCVR", z(n)));
    }
    for r in refs {
        out.push(sub(b"SCRO", r.to_le_bytes().to_vec()));
    }
    out
}

fn compiled_scpt(table: &FunctionTable, env: &CompileEnv, id: u32, edid: &str, flags: u16, src: &str, include_sctx: bool) -> Vec<u8> {
    let compiled = fnv_script::compile::compile(src, table, env, None);
    assert!(compiled.errors().next().is_none(), "{edid}: {:?}", compiled.diags);
    let refs: Vec<u32> = compiled
        .refs
        .iter()
        .map(|r| match r {
            fnv_script::unit::RefSlot::Form(f) => *f,
            other => panic!("unexpected ref slot in {edid}: {other:?}"),
        })
        .collect();
    let vars: Vec<(u32, &str, u8)> = compiled
        .variables
        .iter()
        .map(|v| {
            let ty = match v.ty {
                fnv_script::unit::VarType::Int => 1,
                _ => 0,
            };
            (v.index, v.name.as_str(), ty)
        })
        .collect();
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(schr_unit(0, flags, &compiled.bytes, false, &vars, &refs));
    if include_sctx {
        fields.push(sub(b"SCTX", src.as_bytes().to_vec()));
    }
    record(b"SCPT", 0, id, &fields)
}

fn source_only_scpt(id: u32, edid: &str, flags: u16, emit_empty_scda: bool, src: &str) -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(schr_unit(0, flags, &[], emit_empty_scda, &[], &[]));
    fields.push(sub(b"SCTX", src.as_bytes().to_vec()));
    record(b"SCPT", 0, id, &fields)
}

fn glob(id: u32, edid: &str) -> Vec<u8> {
    record(
        b"GLOB",
        0,
        id,
        &[sub(b"EDID", z(edid)), sub(b"FNAM", vec![b's']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())],
    )
}

fn quest(id: u32, edid: &str, script: Option<u32>, objectives: &[i32]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid))];
    if let Some(s) = script {
        subs.push(sub(b"SCRI", s.to_le_bytes().to_vec()));
    }
    // Start game enabled, 0.01s delay.
    subs.push(sub(b"DATA", [vec![1u8, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat()));
    for &idx in objectives {
        subs.push(sub(b"QOBJ", idx.to_le_bytes().to_vec()));
        subs.push(sub(b"NNAM", z(&format!("Objective {idx}"))));
    }
    record(b"QUST", 0, id, &subs)
}

fn build_plugin_bytes(table: &FunctionTable) -> Vec<u8> {
    let env = CompileEnv {
        forms: vec![
            ("gEventAcc", GLOB_EVENT_ACC, *b"GLOB"),
            ("gDisabledQuest", GLOB_DISABLED_QUEST, *b"GLOB"),
            ("gDisabledObj", GLOB_DISABLED_OBJ, *b"GLOB"),
            ("gMixedGameMode", GLOB_MIXED_GAMEMODE, *b"GLOB"),
            ("gMixedActivate", GLOB_MIXED_ACTIVATE, *b"GLOB"),
            ("gObjEvent", GLOB_OBJ_EVENT, *b"GLOB"),
            ("gEnabledQuest", GLOB_ENABLED_QUEST, *b"GLOB"),
            ("gEnabledActivate", GLOB_ENABLED_ACTIVATE, *b"GLOB"),
            ("ObjectiveQuest", QUEST_OBJ, *b"QUST"),
        ],
    };

    let globs = [
        glob(GLOB_EVENT_ACC, "gEventAcc"),
        glob(GLOB_DISABLED_QUEST, "gDisabledQuest"),
        glob(GLOB_DISABLED_OBJ, "gDisabledObj"),
        glob(GLOB_MIXED_GAMEMODE, "gMixedGameMode"),
        glob(GLOB_MIXED_ACTIVATE, "gMixedActivate"),
        glob(GLOB_OBJ_EVENT, "gObjEvent"),
        glob(GLOB_ENABLED_QUEST, "gEnabledQuest"),
        glob(GLOB_ENABLED_ACTIVATE, "gEnabledActivate"),
    ]
    .concat();

    let scripts = [
        compiled_scpt(
            table,
            &env,
            0x85A,
            "SwitchableUdf",
            1,
            "scn SwitchableUdf\nBegin Function {}\n  SetFunctionValue 42\nEnd\n",
            false,
        ),
        // Compiled SCDA only (no SCTX), SCHR.flags == 0: proves compiled bytecode path works without source_compile.
        compiled_scpt(
            table,
            &env,
            SCPT_COMPILED_UDF,
            "CompiledUdfZeroFlags",
            0,
            "scn CompiledUdfZeroFlags\nint x\nBegin Function {x}\n  SetFunctionValue (x * 2)\nEnd\n",
            false,
        ),
        // Compiled SCDA (no SCTX), SCHR.flags == 0, invoked via SetEventHandler.
        compiled_scpt(
            table,
            &env,
            SCPT_COMPILED_EVENT_UDF,
            "CompiledEventUdfZeroFlags",
            0,
            "scn CompiledEventUdfZeroFlags\nint iKey\nBegin Function {iKey}\n  set gEventAcc to gEventAcc + iKey\nEnd\n",
            false,
        ),
        // Source-only SCTX (comp_sz == 0, no SCDA), SCHR.flags == 0, no extender-only var declarations.
        source_only_scpt(
            SCPT_SOURCE_ONLY_UDF,
            "SourceOnlyUdfZeroFlags",
            0,
            false,
            "scn SourceOnlyUdfZeroFlags\nint x\nBegin Function {x}\n  SetFunctionValue (x + 10)\nEnd\n",
        ),
        // Source-only SCTX with explicit 0-byte SCDA, SCHR.flags == 0.
        source_only_scpt(
            SCPT_SOURCE_ONLY_EMPTY_SCDA_UDF,
            "SourceOnlyEmptyScdaUdfZeroFlags",
            0,
            true,
            "scn SourceOnlyEmptyScdaUdfZeroFlags\nint x\nBegin Function {x}\n  SetFunctionValue (x + 5)\nEnd\n",
        ),
        // Source-only SCTX (comp_sz == 0, no SCDA), SCHR.flags == 0, invoked via ShowOff:OnDisplayObjective.
        source_only_scpt(
            SCPT_SOURCE_ONLY_EVENT_UDF,
            "SourceOnlyEventUdfZeroFlags",
            0,
            false,
            "scn SourceOnlyEventUdfZeroFlags\nref rQuest\nint iObj\nBegin Function {rQuest, iObj}\n  set gObjEvent to gObjEvent + iObj\nEnd\n",
        ),
        // Non-UDF SCPT with SCHR.flags == 0: must stay disabled for quest and object ticking.
        compiled_scpt(
            table,
            &env,
            SCPT_DISABLED_NON_UDF,
            "DisabledNonUdfScript",
            0,
            "scn DisabledNonUdfScript\nBegin GameMode\n  set gDisabledQuest to gDisabledQuest + 1\nEnd\nBegin OnActivate\n  set gDisabledObj to gDisabledObj + 1\nEnd\n",
            true,
        ),
        // Mixed SCPT with SCHR.flags == 0 containing BOTH Begin Function and Begin GameMode/MenuMode/OnActivate:
        // Call must execute Begin Function, while automatic ticking/activation must NOT execute the non-UDF blocks.
        compiled_scpt(
            table,
            &env,
            SCPT_MIXED_UDF_AND_GAMEMODE,
            "MixedUdfZeroFlags",
            0,
            "scn MixedUdfZeroFlags\nint x\nBegin Function {x}\n  if GetStage ObjectiveQuest >= 0\n    SetFunctionValue (x * 3)\n  endif\nEnd\nBegin GameMode\n  set gMixedGameMode to gMixedGameMode + 1\nEnd\nBegin MenuMode\n  set gMixedGameMode to gMixedGameMode + 100\nEnd\nBegin OnActivate\n  set gMixedActivate to gMixedActivate + 1\nEnd\n",
            true,
        ),
        // Positive controls with SCHR.flags == 1: prove quest GameMode and object OnActivate paths actually run when enabled.
        compiled_scpt(
            table,
            &env,
            SCPT_ENABLED_QUEST,
            "EnabledQuestScript",
            1,
            "scn EnabledQuestScript\nBegin GameMode\n  set gEnabledQuest to gEnabledQuest + 1\nEnd\n",
            false,
        ),
        compiled_scpt(
            table,
            &env,
            SCPT_ENABLED_ACTI,
            "EnabledActiScript",
            1,
            "scn EnabledActiScript\nBegin OnActivate\n  if GetStage ObjectiveQuest >= 0\n    set gEnabledActivate to gEnabledActivate + 1\n  endif\nEnd\n",
            false,
        ),
        // Source-only non-UDF SCPT with SCHR.flags == 0 whose GameMode contains a multiline parenthesized lambda:
        // must NOT be picked as a top-level Begin Function UDF by source_compile.
        source_only_scpt(
            SCPT_SOURCE_ONLY_MULTILINE_LAMBDA,
            "SourceOnlyMultilineLambdaQuest",
            0,
            false,
            "scn SourceOnlyMultilineLambdaQuest\nref cb\nBegin GameMode\n  let cb := (\n    Begin Function {}\n      SetFunctionValue 1\n    End\n  )\nEnd\n",
        ),
    ]
    .concat();

    let actis = [
        record(
            b"ACTI",
            0,
            ACTI_DISABLED,
            &[sub(b"EDID", z("DisabledActi")), sub(b"SCRI", SCPT_DISABLED_NON_UDF.to_le_bytes().to_vec())],
        ),
        record(
            b"ACTI",
            0,
            ACTI_MIXED,
            &[sub(b"EDID", z("MixedActi")), sub(b"SCRI", SCPT_MIXED_UDF_AND_GAMEMODE.to_le_bytes().to_vec())],
        ),
        record(
            b"ACTI",
            0,
            ACTI_ENABLED,
            &[sub(b"EDID", z("EnabledActi")), sub(b"SCRI", SCPT_ENABLED_ACTI.to_le_bytes().to_vec())],
        ),
        record(
            b"ACTI",
            0,
            ACTI_PLAIN,
            &[sub(b"EDID", z("PlainActi"))],
        ),
    ]
    .concat();

    let quests = [
        quest(QUEST_DISABLED, "DisabledQuest", Some(SCPT_DISABLED_NON_UDF), &[]),
        quest(QUEST_MIXED, "MixedQuest", Some(SCPT_MIXED_UDF_AND_GAMEMODE), &[]),
        quest(QUEST_OBJ, "ObjectiveQuest", None, &[10, 20]),
        quest(QUEST_ENABLED, "EnabledQuest", Some(SCPT_ENABLED_QUEST), &[]),
    ]
    .concat();

    let placed = [
        record(
            b"REFR",
            0,
            REFR_DISABLED,
            &[
                sub(b"EDID", z("DisabledActiRef")),
                sub(b"NAME", ACTI_DISABLED.to_le_bytes().to_vec()),
                sub(b"DATA", vec![0; 24]),
            ],
        ),
        record(
            b"REFR",
            0,
            REFR_MIXED,
            &[
                sub(b"EDID", z("MixedActiRef")),
                sub(b"NAME", ACTI_MIXED.to_le_bytes().to_vec()),
                sub(b"DATA", vec![0; 24]),
            ],
        ),
        record(
            b"REFR",
            0,
            REFR_ENABLED,
            &[
                sub(b"EDID", z("EnabledActiRef")),
                sub(b"NAME", ACTI_ENABLED.to_le_bytes().to_vec()),
                sub(b"DATA", vec![0; 24]),
            ],
        ),
        record(
            b"REFR",
            0,
            REFR_PLAIN,
            &[
                sub(b"EDID", z("PlainActiRef")),
                sub(b"NAME", ACTI_PLAIN.to_le_bytes().to_vec()),
                sub(b"DATA", vec![0; 24]),
            ],
        ),
    ]
    .concat();

    let cell = [
        record(b"CELL", 0, CELL_TEST, &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![1])]),
        group(
            CELL_TEST.to_le_bytes(),
            6,
            &group(CELL_TEST.to_le_bytes(), 9, &placed),
        ),
    ]
    .concat();

    [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"GLOB", &globs),
        top(b"SCPT", &scripts),
        top(b"ACTI", &actis),
        top(b"QUST", &quests),
        top(b"CELL", &cell),
    ]
    .concat()
}

fn fixture() -> Fixture {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let fn_path = root.join("script/functions.json");
    let fn_json: Json = serde_json::from_str(&std::fs::read_to_string(&fn_path).unwrap()).unwrap();
    let table = FunctionTable::load(&fn_path).unwrap();
    let bytes = build_plugin_bytes(&table);
    let plugins = vec![Plugin::parse(&bytes, "UdfZeroFlags.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &fn_json, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig { strict: true, ..Default::default() },
    );
    g.new_game();
    g.set_loaded(BTreeSet::from([FormId(CELL_TEST)]));
    g
}

fn query(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap()
}

fn no_errors(g: &Game) {
    assert!(
        !g.events.iter().any(|e| matches!(e.kind, EventKind::ScriptError { .. })),
        "unexpected script errors: {:?}",
        g.events
    );
}

#[test]
fn compiled_udf_with_cleared_enabled_flag_runs_via_call_and_event_handler() {
    let f = fixture();
    assert!(f.data.scripts.contains_key(&FormId(SCPT_COMPILED_UDF)));
    assert!(f.data.scripts.contains_key(&FormId(SCPT_COMPILED_EVENT_UDF)));
    assert!(f.data.enabled_script(FormId(SCPT_COMPILED_UDF)).is_none());
    assert!(
        !f.data
            .source_units
            .iter()
            .any(|u| u.key.contains("00000850") || u.key.contains("00000851")),
        "compiled UDFs without extender syntax must not require source_compile: {:?}",
        f.data.source_units
    );

    let mut g = game(&f);
    assert_eq!(query(&mut g, "SetFunctionValue (Call CompiledUdfZeroFlags 21)"), XVal::Num(42.0));

    query(&mut g, "SetEventHandler \"OnControlUp:6\" CompiledEventUdfZeroFlags");
    g.dispatch_event("OnControlUp:6", vec![XVal::Num(6.0)], None);
    assert_eq!(query(&mut g, "SetFunctionValue gEventAcc"), XVal::Num(6.0));
    no_errors(&g);
}

#[test]
fn source_only_udf_with_cleared_enabled_flag_compiles_and_runs_via_call_and_event_handler() {
    let f = fixture();
    assert!(f.data.scripts.contains_key(&FormId(SCPT_SOURCE_ONLY_UDF)));
    assert!(f.data.scripts.contains_key(&FormId(SCPT_SOURCE_ONLY_EMPTY_SCDA_UDF)));
    assert!(f.data.scripts.contains_key(&FormId(SCPT_SOURCE_ONLY_EVENT_UDF)));
    assert!(!f.data.script(FormId(SCPT_SOURCE_ONLY_UDF)).unwrap().unit.has_scda);
    assert!(f.data.source_units.iter().all(|u| u.error.is_none()), "{:?}", f.data.source_units);
    assert_eq!(f.data.source_units.len(), 3, "exact source-only UDFs picked: {:?}", f.data.source_units);

    let mut g = game(&f);
    assert_eq!(query(&mut g, "SetFunctionValue (Call SourceOnlyUdfZeroFlags 32)"), XVal::Num(42.0));
    assert_eq!(query(&mut g, "SetFunctionValue (Call SourceOnlyEmptyScdaUdfZeroFlags 37)"), XVal::Num(42.0));

    query(&mut g, "SetEventHandler \"ShowOff:OnDisplayObjective\" SourceOnlyEventUdfZeroFlags");
    assert!(g.set_objective(FormId(QUEST_OBJ), 10, Some(true), None));
    assert_eq!(query(&mut g, "SetFunctionValue gObjEvent"), XVal::Num(10.0));
    no_errors(&g);
}

#[test]
fn disabled_non_udf_and_non_function_blocks_on_flags_zero_scripts_stay_disabled() {
    let f = fixture();
    // Non-UDF SCPT with flags == 0 must not enter d.scripts or attach to bases.
    assert!(!f.data.scripts.contains_key(&FormId(SCPT_DISABLED_NON_UDF)));
    assert!(f.data.script_of_base(FormId(ACTI_DISABLED)).is_none());

    // Mixed SCPT with flags == 0 enters d.scripts for Begin Function, but must NOT attach as an enabled base script.
    assert!(f.data.scripts.contains_key(&FormId(SCPT_MIXED_UDF_AND_GAMEMODE)));
    assert!(f.data.enabled_script(FormId(SCPT_MIXED_UDF_AND_GAMEMODE)).is_none());
    assert!(f.data.script_of_base(FormId(ACTI_MIXED)).is_none());
    assert_eq!(f.data.script_of_base(FormId(ACTI_ENABLED)), Some(FormId(SCPT_ENABLED_ACTI)));

    let mut g = game(&f);
    // The Function block on the mixed flags == 0 script still executes when called.
    assert_eq!(query(&mut g, "SetFunctionValue (Call MixedUdfZeroFlags 7)"), XVal::Num(21.0));

    // GameMode ticks, MenuMode ticks, and OnActivate must NOT execute on either flags == 0 script,
    // while the enabled flags == 1 positive controls DO execute.
    g.frames(5);
    g.menu = Some(1009);
    g.frames(3);
    g.menu = None;
    let _ = g.activate(FormId::PLAYER_REF, FormId(REFR_DISABLED), ActMode::Hand);
    let _ = g.activate(FormId::PLAYER_REF, FormId(REFR_MIXED), ActMode::Hand);
    let _ = g.activate(FormId::PLAYER_REF, FormId(REFR_ENABLED), ActMode::Hand);

    assert_eq!(query(&mut g, "SetFunctionValue gDisabledQuest"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue gDisabledObj"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue gMixedGameMode"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue gMixedActivate"), XVal::Num(0.0));
    assert!(query(&mut g, "SetFunctionValue gEnabledQuest").num().unwrap() >= 1.0);
    assert_eq!(query(&mut g, "SetFunctionValue gEnabledActivate"), XVal::Num(1.0));
    no_errors(&g);
}

#[test]
fn set_script_and_set_script_disabled_do_not_expose_cleared_enabled_udfs() {
    let f = fixture();
    let mut g = game(&f);

    // SetScript attaching a mixed flags == 0 UDF must NOT expose it through base_script / ref_script or run its blocks.
    query(&mut g, "SetScript MixedUdfZeroFlags PlainActi");
    assert_eq!(g.base_script(FormId(ACTI_PLAIN)), None);
    assert_eq!(g.ref_script(FormId(REFR_PLAIN)), None);
    g.frames(2);
    let _ = g.activate(FormId::PLAYER_REF, FormId(REFR_PLAIN), ActMode::Hand);
    assert_eq!(query(&mut g, "SetFunctionValue gMixedGameMode"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue gMixedActivate"), XVal::Num(0.0));

    // Positive control: SetScript with an enabled script DOES expose it and run OnActivate.
    query(&mut g, "SetScript EnabledActiScript PlainActi");
    assert_eq!(g.base_script(FormId(ACTI_PLAIN)), Some(FormId(SCPT_ENABLED_ACTI)));
    assert_eq!(g.ref_script(FormId(REFR_PLAIN)), Some(FormId(SCPT_ENABLED_ACTI)));
    let _ = g.activate(FormId::PLAYER_REF, FormId(REFR_PLAIN), ActMode::Hand);
    assert_eq!(query(&mut g, "SetFunctionValue gEnabledActivate"), XVal::Num(1.0));

    // SetScriptDisabled / GetScriptDisabled skips cleared-flag UDFs while tracking enabled scripts.
    query(&mut g, "SetScriptDisabled CompiledUdfZeroFlags 1");
    query(&mut g, "SetScriptDisabled MixedUdfZeroFlags 1");
    query(&mut g, "SetScriptDisabled EnabledActiScript 1");
    assert_eq!(query(&mut g, "SetFunctionValue (GetScriptDisabled CompiledUdfZeroFlags)"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue (GetScriptDisabled MixedUdfZeroFlags)"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue (GetScriptDisabled EnabledActiScript)"), XVal::Num(1.0));

    // Script-inspection queries preserve pre-PR visibility for cleared-flag UDFs (0 / false),
    // even when their units carry explicit refs and opcode calls, while enabled scripts report theirs.
    assert!(!f.data.script(FormId(SCPT_COMPILED_EVENT_UDF)).unwrap().unit.refs.is_empty());
    assert!(!f.data.script(FormId(SCPT_MIXED_UDF_AND_GAMEMODE)).unwrap().unit.refs.is_empty());
    assert_eq!(query(&mut g, "SetFunctionValue (GetNumExplicitRefs CompiledEventUdfZeroFlags)"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue (GetNthExplicitRef 0 CompiledEventUdfZeroFlags)"), XVal::Ref(0));
    assert_eq!(query(&mut g, "SetFunctionValue (GetNumExplicitRefs MixedUdfZeroFlags)"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue (HasScriptCommand 4154 MixedUdfZeroFlags)"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "SetFunctionValue (GetNumExplicitRefs EnabledActiScript)"), XVal::Num(2.0));
    assert_eq!(
        query(&mut g, "SetFunctionValue (GetNthExplicitRef 0 EnabledActiScript)"),
        XVal::Ref(QUEST_OBJ)
    );
    assert_eq!(query(&mut g, "SetFunctionValue (HasScriptCommand 4154 EnabledActiScript)"), XVal::Num(1.0));
    no_errors(&g);
}

#[test]
fn source_only_script_with_multiline_lambda_is_not_admitted_as_top_level_udf() {
    let f = fixture();
    assert!(
        !f.data.scripts.contains_key(&FormId(SCPT_SOURCE_ONLY_MULTILINE_LAMBDA)),
        "a source-only GameMode script with a multiline lambda must not enter GameData::scripts"
    );
    assert!(
        !f.data
            .source_units
            .iter()
            .any(|u| u.key.contains("00000859")),
        "a source-only GameMode script with a multiline lambda must not be picked by source_compile: {:?}",
        f.data.source_units
    );
}

#[test]
fn build_and_build_the_long_way_agree_on_flags_zero_udfs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let fn_path = root.join("script/functions.json");
    let fn_json: Json = serde_json::from_str(&std::fs::read_to_string(&fn_path).unwrap()).unwrap();
    let table = FunctionTable::load(&fn_path).unwrap();
    let bytes = build_plugin_bytes(&table);
    let plugins = vec![Plugin::parse(&bytes, "UdfZeroFlags.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let refs = RefTable::build(&lo, &schema);

    let fast = GameData::build(&lo, &schema, table.clone(), &fn_json, &refs);
    let slow = GameData::build_the_long_way(&lo, &schema, table, &fn_json, &refs);
    assert_eq!(digest::lines(&fast), digest::lines(&slow));
}

#[test]
fn disabling_a_function_suppresses_calls_until_reenabled() {
    let f = fixture();
    let mut g = game(&f);
    let call = "SetFunctionValue (Call SwitchableUdf)";
    assert_eq!(query(&mut g, call), XVal::Num(42.0));
    query(&mut g, "SetScriptDisabled SwitchableUdf 1");
    assert_eq!(query(&mut g, call), XVal::Num(0.0));
    query(&mut g, "SetScriptDisabled SwitchableUdf 0");
    assert_eq!(query(&mut g, call), XVal::Num(42.0));
}
