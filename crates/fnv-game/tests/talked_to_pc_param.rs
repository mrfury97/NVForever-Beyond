//! `GetTalkedToPCParam` (`0x10AC`, CTDA function index 172) in both CTDA condition
//! evaluation and script execution. Independently authored synthetic plugin; no game data.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    cond,
    functions::Ctx,
    game::{Game, GameConfig, RunCtx},
    trace::EventKind,
    GameData,
};
use fnv_script::{
    vm::{ArgValue, Value, XVal},
    FunctionTable,
};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const GET_TALKED_TO_PC_PARAM_FN: u16 = 172;
const GET_TALKED_TO_PC_PARAM_OPCODE: u16 = 0x10AC;

const ACTOR_A_BASE: u32 = 0x0000_0801;
const ACTOR_B_BASE: u32 = 0x0000_0802;
const CREA_BASE: u32 = 0x0000_0803;
const BOX_BASE: u32 = 0x0000_0850;
const ACTOR_A_REF: FormId = FormId(0x0000_0901);
const ACTOR_B_REF: FormId = FormId(0x0000_0902);
const CREA_REF: FormId = FormId(0x0000_0904);
const BOX_REF: FormId = FormId(0x0000_0903);
const QUEST_ID: u32 = 0x0000_0A00;
const GREETING_DIAL: u32 = 0x0000_0A10;
const GREETING_INFO: u32 = 0x0000_0A11;
const GREETING_CREA_INFO: u32 = 0x0000_0A12;
const CELL_ID: u32 = 0x0000_0200;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn greeting_info(id: u32, speaker_base: u32) -> Vec<u8> {
    let empty_script = unit(0, &[], &[], &[]);
    let trdt = [u32s(&[0, 50, 0]), vec![1, 0, 0, 0], u32s(&[0, 0])].concat();
    let mut info_subs = vec![
        sub(b"EDID", z(&format!("TalkGreetingLine{id:X}"))),
        sub(b"DATA", vec![0, 0, 0, 0]),
        sub(b"QSTI", u32s(&[QUEST_ID])),
        sub(b"TRDT", trdt),
        sub(b"NAM1", z("Hello.")),
        sub(b"NAM2", z("")),
        sub(b"NAM3", z("")),
    ];
    info_subs.extend(empty_script.clone());
    info_subs.push(sub(b"NEXT", vec![]));
    info_subs.extend(empty_script);
    info_subs.push(sub(b"ANAM", u32s(&[speaker_base])));
    record(b"INFO", 0, id, &info_subs)
}

fn fixture() -> Fixture {
    let npc = |id, name: &str| record(b"NPC_", 0, id, &[sub(b"EDID", z(name))]);
    let placed = |sig: &[u8; 4], id, base: u32, name: &str| {
        record(
            sig,
            0,
            id,
            &[
                sub(b"EDID", z(name)),
                sub(b"NAME", u32s(&[base])),
                sub(b"DATA", vec![0; 24]),
            ],
        )
    };
    let room = record(b"CELL", 0, CELL_ID, &[sub(b"EDID", z("TalkedToRoom"))]);
    let refs = [
        placed(b"ACHR", ACTOR_A_REF.0, ACTOR_A_BASE, "TalkActorARef"),
        placed(b"ACHR", ACTOR_B_REF.0, ACTOR_B_BASE, "TalkActorBRef"),
        placed(b"ACRE", CREA_REF.0, CREA_BASE, "TalkCreaRef"),
        placed(b"REFR", BOX_REF.0, BOX_BASE, "TalkBoxRef"),
    ]
    .concat();
    let children = group(
        CELL_ID.to_le_bytes(),
        6,
        &group(CELL_ID.to_le_bytes(), 9, &refs),
    );
    let quest = record(
        b"QUST",
        0,
        QUEST_ID,
        &[
            sub(b"EDID", z("TalkTestQuest")),
            sub(b"DATA", [vec![1, 50, 0, 0], 0.0f32.to_le_bytes().to_vec()].concat()),
        ],
    );
    let dial = record(
        b"DIAL",
        0,
        GREETING_DIAL,
        &[
            sub(b"EDID", z("GREETING")),
            sub(b"FULL", z("GREETING")),
            sub(b"PNAM", 50.0f32.to_le_bytes().to_vec()),
            sub(b"DATA", vec![0, 0]),
        ],
    );
    let infos = [
        greeting_info(GREETING_INFO, ACTOR_A_BASE),
        greeting_info(GREETING_CREA_INFO, CREA_BASE),
    ]
    .concat();
    let topic = [dial, group(GREETING_DIAL.to_le_bytes(), 7, &infos)].concat();
    let bytes = [
        tes4(),
        top(
            b"NPC_",
            &[
                npc(FormId::PLAYER_BASE.0, "Player"),
                npc(ACTOR_A_BASE, "TalkActorABase"),
                npc(ACTOR_B_BASE, "TalkActorBBase"),
            ]
            .concat(),
        ),
        top(b"CREA", &record(b"CREA", 0, CREA_BASE, &[sub(b"EDID", z("TalkCreaBase"))])),
        top(b"CONT", &record(b"CONT", 0, BOX_BASE, &[sub(b"EDID", z("TalkBox"))])),
        top(b"QUST", &quest),
        top(b"DIAL", &topic),
        top(
            b"CELL",
            &group(
                0i32.to_le_bytes(),
                2,
                &group(0i32.to_le_bytes(), 3, &[room, children].concat()),
            ),
        ),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "TalkedToPCParam.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
    assert!(data.issues.is_empty(), "{:?}", data.issues);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig {
            strict: true,
            ..Default::default()
        },
    );
    g.new_game();
    g
}

fn ctda_param(g: &Game, cmp_type: u8, rhs: f32, param1_raw: u32, run_on: u32) -> cond::Condition {
    cond::parse(
        &serde_json::json!({
            "type": cmp_type,
            "function": GET_TALKED_TO_PC_PARAM_FN,
            "comparison_value_raw": rhs.to_bits(),
            "parameter1_raw": param1_raw,
            "parameter2_raw": 0,
            "run_on": run_on,
            "reference_raw": 0,
        }),
        &g.data.param_types,
        &|raw| (raw != 0 && raw != 0x00DE_ADB0).then_some(raw),
    )
    .unwrap()
}

fn call_failed_since(g: &Game, before: usize) -> Vec<String> {
    g.events[before..]
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::CallFailed { opcode, error, .. } => Some(format!("{opcode}: {error}")),
            _ => None,
        })
        .collect()
}

fn direct_call(g: &mut Game<'_>, arg: ArgValue) -> Value {
    g.call_function(
        &Ctx {
            unit: "direct_call".into(),
            opcode: GET_TALKED_TO_PC_PARAM_OPCODE,
            on: None,
            self_ref: None,
            action_ref: None,
            quest: None,
            inst: None,
            in_condition: false,
        },
        &[arg],
    )
}

fn eval_script_num(g: &mut Game<'_>, expr: &str, self_ref: Option<FormId>) -> f64 {
    let v = g
        .run_query(
            &format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd\n"),
            RunCtx {
                self_ref,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{expr}: {e}"));
    match v {
        XVal::Num(n) => n,
        other => panic!("{expr}: unexpected {other:?}"),
    }
}

#[test]
fn ctda_get_talked_to_pc_param_checks_param0_and_ignores_subject() {
    let f = fixture();
    let mut g = game(&f);

    let cond_a_eq1 = ctda_param(&g, 0x00, 1.0, ACTOR_A_REF.0, 0);
    let cond_b_eq1 = ctda_param(&g, 0x00, 1.0, ACTOR_B_REF.0, 0);
    let cond_a_target_eq1 = ctda_param(&g, 0x00, 1.0, ACTOR_A_REF.0, 1);
    let cond_a_base_eq1 = ctda_param(&g, 0x00, 1.0, ACTOR_A_BASE, 0);
    let cond_box_eq1 = ctda_param(&g, 0x00, 1.0, BOX_REF.0, 0);
    let cond_null_eq1 = ctda_param(&g, 0x00, 1.0, 0, 0);
    let cond_missing_eq1 = ctda_param(&g, 0x00, 1.0, 0x00DE_ADB0, 0);

    assert_eq!(cond_a_eq1.opcode(), GET_TALKED_TO_PC_PARAM_OPCODE);
    assert_eq!(cond_a_eq1.params, vec![ArgValue::Value(Value::Ref(ACTOR_A_REF.0))]);

    let before = g.events.len();
    let res_a_before = g.eval_conditions(std::slice::from_ref(&cond_a_eq1), Some(ACTOR_A_REF), None, "tpc_param a before");
    let res_b_before = g.eval_conditions(std::slice::from_ref(&cond_b_eq1), Some(ACTOR_B_REF), None, "tpc_param b before");
    assert_eq!((res_a_before[0].value, res_a_before[0].passed), (0.0, false));
    assert_eq!((res_b_before[0].value, res_b_before[0].passed), (0.0, false));

    // Talking to Actor A marks Actor A's reference, leaving Actor B unmarked.
    g.start_dialogue(ACTOR_A_REF, None).expect("dialogue with Actor A starts");

    let res_a_on_a = g.eval_conditions(std::slice::from_ref(&cond_a_eq1), Some(ACTOR_A_REF), None, "tpc_param a on a");
    let res_a_on_b = g.eval_conditions(std::slice::from_ref(&cond_a_eq1), Some(ACTOR_B_REF), None, "tpc_param a on b");
    let res_a_on_none = g.eval_conditions(std::slice::from_ref(&cond_a_eq1), None, None, "tpc_param a on none");
    let res_a_run_on_target = g.eval_conditions(std::slice::from_ref(&cond_a_target_eq1), Some(ACTOR_B_REF), Some(ACTOR_B_REF), "tpc_param a target b");
    let res_b_on_a = g.eval_conditions(std::slice::from_ref(&cond_b_eq1), Some(ACTOR_A_REF), None, "tpc_param b on a");

    assert_eq!((res_a_on_a[0].value, res_a_on_a[0].passed), (1.0, true));
    assert_eq!((res_a_on_b[0].value, res_a_on_b[0].passed), (1.0, true));
    assert_eq!((res_a_on_none[0].value, res_a_on_none[0].passed), (1.0, true));
    assert_eq!((res_a_run_on_target[0].value, res_a_run_on_target[0].passed), (1.0, true));
    assert_eq!((res_b_on_a[0].value, res_b_on_a[0].passed), (0.0, false));

    // Even if RefExtra::talked_to_pc is marked on a non-actor ref or base form, actor validation returns 0.0.
    g.extra.entry(BOX_REF).or_default().talked_to_pc = true;
    g.extra.entry(FormId(ACTOR_A_BASE)).or_default().talked_to_pc = true;

    for (label, cond) in [
        ("base", cond_a_base_eq1),
        ("non-actor", cond_box_eq1),
        ("null", cond_null_eq1),
        ("missing", cond_missing_eq1),
    ] {
        let r = g.eval_conditions(&[cond], Some(ACTOR_A_REF), None, label);
        assert_eq!((r[0].value, r[0].passed), (0.0, false), "{label}");
    }
    assert!(call_failed_since(&g, before).is_empty(), "unexpected CallFailed events");
}

#[test]
fn script_get_talked_to_pc_param_transitions_after_dialogue_and_handles_invalid_forms() {
    let f = fixture();
    let mut g = game(&f);

    let before = g.events.len();
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorARef", None), 0.0);
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorBRef", Some(ACTOR_A_REF)), 0.0);

    g.start_dialogue(ACTOR_A_REF, None).expect("dialogue with Actor A starts");
    g.dialogue = None;

    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorARef", None), 1.0);
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorARef", Some(ACTOR_B_REF)), 1.0);
    assert_eq!(eval_script_num(&mut g, "TalkActorBRef.GetTalkedToPCParam TalkActorARef", Some(FormId::PLAYER_REF)), 1.0);
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorBRef", Some(ACTOR_A_REF)), 0.0);

    // Placed creature (ACRE) and dynamically spawned NPC_/CREA actor references also resolve and return 1.0 after dialogue.
    g.start_dialogue(CREA_REF, None).expect("dialogue with placed creature starts");
    g.dialogue = None;
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkCreaRef", None), 1.0);
    let cond_crea = ctda_param(&g, 0x00, 1.0, CREA_REF.0, 0);
    assert_eq!(g.eval_conditions(&[cond_crea], None, None, "placed creature")[0].value, 1.0);

    let dyn_npc = g.world.place(FormId(ACTOR_A_BASE), Some(FormId(CELL_ID)), [64.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    let dyn_crea = g.world.place(FormId(CREA_BASE), Some(FormId(CELL_ID)), [96.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    assert_eq!(direct_call(&mut g, ArgValue::Value(Value::Ref(dyn_npc.0))), Value::Num(0.0));
    assert_eq!(direct_call(&mut g, ArgValue::Value(Value::Ref(dyn_crea.0))), Value::Num(0.0));

    g.start_dialogue(dyn_npc, None).expect("dialogue with dynamic NPC starts");
    g.dialogue = None;
    g.start_dialogue(dyn_crea, None).expect("dialogue with dynamic creature starts");
    g.dialogue = None;
    assert_eq!(direct_call(&mut g, ArgValue::Value(Value::Ref(dyn_npc.0))), Value::Num(1.0));
    assert_eq!(direct_call(&mut g, ArgValue::Value(Value::Ref(dyn_crea.0))), Value::Num(1.0));
    let cond_dyn_npc = ctda_param(&g, 0x00, 1.0, dyn_npc.0, 0);
    let cond_dyn_crea = ctda_param(&g, 0x00, 1.0, dyn_crea.0, 0);
    assert_eq!(g.eval_conditions(&[cond_dyn_npc], None, None, "dynamic npc")[0].value, 1.0);
    assert_eq!(g.eval_conditions(&[cond_dyn_crea], None, None, "dynamic crea")[0].value, 1.0);

    // Non-actor reference and base form return 0.0 even if RefExtra::talked_to_pc is marked.
    g.extra.entry(BOX_REF).or_default().talked_to_pc = true;
    g.extra.entry(FormId(ACTOR_A_BASE)).or_default().talked_to_pc = true;
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkActorABase", None), 0.0);
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam TalkBoxRef", None), 0.0);
    assert_eq!(eval_script_num(&mut g, "GetTalkedToPCParam 0", None), 0.0);

    let unset_ref_val = g
        .run_query(
            "Begin Function {}\nref rNone\nSetFunctionValue (GetTalkedToPCParam rNone)\nEnd\n",
            RunCtx::default(),
        )
        .expect("unset ref query runs");
    assert_eq!(unset_ref_val, XVal::Num(0.0));

    assert_eq!(direct_call(&mut g, ArgValue::Value(Value::Ref(0x00DE_ADB0))), Value::Num(0.0));

    let direct_empty = g.call_function(
        &Ctx {
            unit: "direct_empty".into(),
            opcode: GET_TALKED_TO_PC_PARAM_OPCODE,
            on: None,
            self_ref: None,
            action_ref: None,
            quest: None,
            inst: None,
            in_condition: false,
        },
        &[],
    );
    assert_eq!(direct_empty, Value::Num(0.0));
    assert!(call_failed_since(&g, before).is_empty(), "unexpected CallFailed events");
}
