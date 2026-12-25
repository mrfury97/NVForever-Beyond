//! A Fail Quest stage on a quest already completed (#8576): the shape of Honest Hearts'
//! NVDLC02MQ04 stage 10, whose result script sets the fail stage (255) of every side quest
//! the game still reports as running. A side quest whose complete stage
//! has no StopQuest (NVDLC02MS02's 100) reads running 1 there [observed: VMS22,
//! docs/spec-notes/layer5-captures.md §5.3], so its fail stage is set; the quest stays
//! completed and, as its fail stage has no StopQuest either, running [observed: capture
//! job o47b_fail_after_complete_8576, 2026-12-20: NVDLC02MS02 read GetQuestRunning 1,
//! GetQuestCompleted 1, GetQuestFailed 0 after NVDLC02MQ04's stage 10; #9255].

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::quest::{STAGE_COMPLETE, STAGE_FAIL};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::compile::{Env, FormInfo};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

/// Turned in: complete stage 100 and fail stage 255, neither with StopQuest (the shape
/// of NVDLC02MS02, whose 255 only clears a variable and re-evaluates a package).
const TURNED_IN: u32 = 0x810;
/// Begun and not finished: the same stages, but its fail stage stops it.
const OPEN: u32 = 0x811;
/// The quest whose stage 10 fails the others "still running".
const NEXT: u32 = 0x812;

struct Names;

impl Env for Names {
    fn form(&self, e: &str) -> Option<FormInfo> {
        let form = match e.to_ascii_lowercase().as_str() {
            "turnedinq" => TURNED_IN,
            "openq" => OPEN,
            "nextq" => NEXT,
            _ => return None,
        };
        Some(FormInfo { form, sig: *b"QUST" })
    }
    fn info(&self, _: u32) -> Option<FormInfo> {
        None
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, _: u32) -> Option<u32> {
        None
    }
    fn script_vars(&self, _: u32) -> Option<Vec<fnv_script::VarDecl>> {
        None
    }
}

/// A stage result script compiled by NVForever's compiler (as tests/script_stack.rs).
fn stage_script(table: &FunctionTable, src: &str) -> Vec<fnv_esm::raw::Subrecord> {
    let c = fnv_script::compile::compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let fnv_script::unit::RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    let mut schr = vec![0u8; 4];
    schr.extend((refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend(0u32.to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut out = vec![sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone())];
    out.extend(refs.iter().map(|r| sub(b"SCRO", r.to_le_bytes().to_vec())));
    out.push(sub(b"SCTX", src.as_bytes().to_vec()));
    out
}

fn stage(table: &FunctionTable, index: i16, flags: u8, src: &str) -> Vec<fnv_esm::raw::Subrecord> {
    let mut s = vec![sub(b"INDX", index.to_le_bytes().to_vec()), sub(b"QSDT", vec![flags])];
    if !src.is_empty() {
        s.extend(stage_script(table, src));
    }
    s
}

fn plugin_bytes(table: &FunctionTable) -> Vec<u8> {
    let side = |fid: u32, edid: &str, fail_script: &str| {
        let mut q = vec![sub(b"EDID", z(edid)), sub(b"DATA", [vec![0u8, 0, 0, 0], 0f32.to_le_bytes().to_vec()].concat())];
        q.extend(stage(table, 10, 0, ""));
        q.extend(stage(table, 100, STAGE_COMPLETE, ""));
        q.extend(stage(table, 255, STAGE_FAIL, fail_script));
        record(b"QUST", 0, fid, &q)
    };
    let mut next = vec![sub(b"EDID", z("NextQ")), sub(b"DATA", [vec![0u8, 0, 0, 0], 0f32.to_le_bytes().to_vec()].concat())];
    next.extend(stage(
        table,
        10,
        0,
        "if GetQuestRunning TurnedInQ\nSetStage TurnedInQ 255\nendif\nif GetQuestRunning OpenQ\nSetStage OpenQ 255\nendif\n",
    ));
    [tes4(), top(b"QUST", &[side(TURNED_IN, "TurnedInQ", ""), side(OPEN, "OpenQ", "StopQuest OpenQ\n"), record(b"QUST", 0, NEXT, &next)].concat())].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin_bytes(&table), "FailAfter.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn failed_events(g: &Game, q: u32) -> usize {
    g.events.iter().filter(|e| matches!(&e.kind, EventKind::QuestFailed { quest } if *quest == FormId(q))).count()
}

#[test]
fn a_turned_in_quest_is_not_failed_by_a_later_fail_stage() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let (turned_in, open, next) = (FormId(TURNED_IN), FormId(OPEN), FormId(NEXT));
    g.set_stage(turned_in, 10);
    g.set_stage(turned_in, 100);
    g.set_stage(open, 10);
    let s = g.quest_state(turned_in);
    assert!(s.completed && !s.failed && s.running, "turned in, and still running: its complete stage has no StopQuest");

    g.set_stage(next, 10);

    // The turned-in quest: its fail stage was set, but it is not failed, no failure is
    // told, and it still runs: setting a stage never stops a quest, only a StopQuest in
    // its script does (the original's MS02 read GetQuestRunning 1 here).
    let s = g.quest_state(turned_in);
    assert!(s.stages_done.contains(&255), "the guarded SetStage reached the fail stage");
    assert!(s.running, "a fail stage without StopQuest leaves it running");
    assert!(s.completed && !s.failed, "it stays completed");
    assert_eq!(failed_events(&g, TURNED_IN), 0, "no failure is told");
    // The quest still open fails as before.
    let s = g.quest_state(open);
    assert!(s.completed && s.failed && !s.running);
    assert_eq!(failed_events(&g, OPEN), 1);
}

/// A quest failed stays failed whatever comes after, and a fail stage that is the first
/// to end a quest fails it (the rule only spares a quest completed before the call).
#[test]
fn a_fail_stage_still_fails_a_quest_not_completed() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let open = FormId(OPEN);
    g.set_stage(open, 255);
    let s = g.quest_state(open);
    assert!(s.failed && s.completed);
    // Its complete stage afterwards does not undo the failure.
    g.set_stage(open, 100);
    assert!(g.quest_state(open).failed);
    assert_eq!(failed_events(&g, OPEN), 1);
}
