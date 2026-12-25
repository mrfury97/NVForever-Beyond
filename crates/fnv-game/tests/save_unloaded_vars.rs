//! #2404: after a load, a stopped quest's variables and the script variables of a
//! reference whose cell is not loaded are still there to read, with the values they had
//! when the game was saved. On a synthetic plugin (no game data): the player report had
//! base-game scripts log "VNPCFollowers runs no script" (a quest that is not running,
//! read by companion scripts) and "VFSOrrisThug01REF runs no script" (a reference read by
//! a trigger's script) after a load [observed: player reports, build 0.7.0, #2404].
//! These pass on main as written (2026-12-12) [observed]: `Game::instance_of` reads the
//! plugins' data (a quest's SCRI) and the placed references, not anything a save brings
//! back, and the saved instances come back whole, running quest or not, loaded cell or not.

use crate::common::{group, record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, GameSnapshot, InstKey, RunCtx};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarType};
use fnv_script::vm::XVal;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const HOME: u32 = 0x200;
const FAR: u32 = 0x201;
const STOPPED: u32 = 0x300;
const STOPPED_SCRIPT: u32 = 0x301;
const READER: u32 = 0x302;
const READER_SCRIPT: u32 = 0x303;
const THUG_SCRIPT: u32 = 0x310;
const THUG: u32 = 0x311;
const THUG_REF: u32 = 0x312;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

const FOLLOWERS_SRC: &str = "scn TestFollowersScript\nshort iCount\nfloat fWeight\nref rLast\nbegin GameMode\nend\n";
const READER_SRC: &str = "scn TestReaderScript\nshort iSeen\nfloat fSeen\nshort iFaking\nbegin GameMode\n  set iSeen to TestFollowers.iCount\n  set fSeen to TestFollowers.fWeight\n  set iFaking to FarThugREF.fakingdeath\nend\n";
const THUG_SRC: &str = "scn TestThugScript\nshort fakingdeath\nfloat fTimer\nbegin OnLoad\nend\n";

/// The names the scripts use, for the compiler.
struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        match editor_id.to_ascii_lowercase().as_str() {
            "testfollowers" => Some(FormInfo { form: STOPPED, sig: *b"QUST" }),
            "farthugref" => Some(FormInfo { form: THUG_REF, sig: *b"REFR" }),
            _ => None,
        }
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        match form {
            STOPPED => Some(FormInfo { form, sig: *b"QUST" }),
            THUG_REF => Some(FormInfo { form, sig: *b"REFR" }),
            _ => None,
        }
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        match form {
            STOPPED => Some("TestFollowers".into()),
            THUG_REF => Some("FarThugREF".into()),
            _ => None,
        }
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, form: u32) -> Option<Vec<VarDecl>> {
        let v = |index: u32, name: &str, ty: VarType| VarDecl { index, name: name.into(), ty };
        match form {
            STOPPED => Some(vec![v(1, "iCount", VarType::Int), v(2, "fWeight", VarType::FloatOrRef), v(3, "rLast", VarType::FloatOrRef)]),
            THUG_REF => Some(vec![v(1, "fakingdeath", VarType::Int), v(2, "fTimer", VarType::FloatOrRef)]),
            _ => None,
        }
    }
}

/// An SCPT record compiled from `src` by NVForever's compiler: SCHR, SCDA, SCTX, the
/// variables and the references.
fn compiled_script(table: &FunctionTable, fid: u32, edid: &str, kind: u16, src: &str) -> Vec<u8> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let mut schr = vec![0u8; 4];
    schr.extend((c.refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend((c.variables.len() as u32).to_le_bytes());
    schr.extend(kind.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone()), sub(b"SCTX", src.as_bytes().to_vec())];
    for v in &c.variables {
        let mut slsd = v.index.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(u8::from(matches!(v.ty, VarType::Int)));
        slsd.extend([0u8; 7]);
        subs.push(sub(b"SLSD", slsd));
        subs.push(sub(b"SCVR", z(&v.name)));
    }
    for r in &c.refs {
        if let RefSlot::Form(f) = r {
            subs.push(sub(b"SCRO", f.to_le_bytes().to_vec()));
        }
    }
    record(b"SCPT", 0, fid, &subs)
}

fn quest(fid: u32, edid: &str, script: u32) -> Vec<u8> {
    // DATA flags 0: not start-game-enabled, so it never runs unless started.
    record(b"QUST", 0, fid, &[sub(b"EDID", z(edid)), sub(b"SCRI", script.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 8])])
}

fn cell(fid: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let c = record(b"CELL", 0, fid, &[sub(b"EDID", z(edid))]);
    if refs.is_empty() {
        return c;
    }
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes(table: &FunctionTable) -> Vec<u8> {
    let scripts = [
        compiled_script(table, STOPPED_SCRIPT, "TestFollowersScript", 1, FOLLOWERS_SRC),
        compiled_script(table, READER_SCRIPT, "TestReaderScript", 1, READER_SRC),
        compiled_script(table, THUG_SCRIPT, "TestThugScript", 0, THUG_SRC),
    ]
    .concat();
    let npc = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]);
    let acti = record(b"ACTI", 0, THUG, &[sub(b"EDID", z("TestThug")), sub(b"SCRI", THUG_SCRIPT.to_le_bytes().to_vec())]);
    let quests = [quest(STOPPED, "TestFollowers", STOPPED_SCRIPT), quest(READER, "TestReader", READER_SCRIPT)].concat();
    let data = [f32b(0.0), f32b(0.0), f32b(0.0), vec![0; 12]].concat();
    let thug = record(
        b"REFR",
        0,
        THUG_REF,
        &[sub(b"EDID", z("FarThugREF")), sub(b"NAME", THUG.to_le_bytes().to_vec()), sub(b"DATA", data)],
    );
    let cells = [cell(HOME, "HomeCell", &[]), cell(FAR, "FarCell", &thug)].concat();
    [
        tes4(),
        top(b"SCPT", &scripts),
        top(b"NPC_", &npc),
        top(b"ACTI", &acti),
        top(b"QUST", &quests),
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
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin_bytes(&table), "SaveUnloadedVars.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn cfg() -> GameConfig {
    GameConfig { strict: true, ..GameConfig::default() }
}

/// A load as the engine makes one (nvf-play `restore_save`): the snapshot through its
/// serialised form, the world from the save, then the game.
fn load<'a>(f: &'a Fixture, snap: &GameSnapshot) -> Game<'a> {
    let snap: GameSnapshot = serde_json::from_str(&serde_json::to_string(snap).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    fnv_extender::restore(&f.data, world, cfg(), &snap).unwrap()
}

fn num(g: &mut Game, expr: &str) -> f64 {
    match g.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n"), RunCtx::default()) {
        Ok(XVal::Num(x)) => x,
        Ok(XVal::Ref(r)) => f64::from(r),
        other => panic!("{expr}: {other:?}"),
    }
}

fn no_script_errors(g: &Game, from: usize) {
    for e in &g.events[from..] {
        match &e.kind {
            EventKind::CallFailed { error, .. } | EventKind::ScriptError { error, .. } => panic!("script error after the load: {error}"),
            _ => {}
        }
    }
}

#[test]
fn a_stopped_quest_and_an_unloaded_reference_keep_their_variables_through_a_load() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, cfg());
    g.player_entered(Some(FormId(HOME)));
    let (stopped, thug) = (FormId(STOPPED), FormId(THUG_REF));
    g.run_source("set TestFollowers.iCount to 3\nset TestFollowers.fWeight to 2.5\nset TestFollowers.rLast to FarThugREF\nset FarThugREF.fakingdeath to 1\nset FarThugREF.fTimer to 4.25", RunCtx::default())
        .unwrap();
    assert!(!g.quest_state(stopped).running, "the quest was never started");
    assert!(!g.loaded_cells.contains(&FormId(FAR)), "the reference's cell was never loaded");

    let mut g = load(&f, &g.snapshot());
    let from = g.events.len();
    // Still stopped and still unloaded after the load.
    assert!(!g.quest_state(stopped).running);
    assert!(!g.loaded_cells.contains(&FormId(FAR)));
    // The instances the error said were missing.
    assert_eq!(g.instance_of(stopped), Some((InstKey::Quest { quest: stopped }, FormId(STOPPED_SCRIPT))));
    assert_eq!(g.instance_of(thug), Some((InstKey::Ref { reference: thug }, FormId(THUG_SCRIPT))));
    // Read through a script, as the base game's scripts read them (`quest.var`, `ref.var`).
    assert_eq!(num(&mut g, "TestFollowers.iCount"), 3.0);
    assert_eq!(num(&mut g, "TestFollowers.fWeight"), 2.5);
    assert_eq!(num(&mut g, "TestFollowers.rLast"), f64::from(THUG_REF));
    assert_eq!(num(&mut g, "FarThugREF.fakingdeath"), 1.0);
    assert_eq!(num(&mut g, "FarThugREF.fTimer"), 4.25);
    // And by index, as conditions read them (GetQuestVariable, GetScriptVariable).
    let index = |g: &Game, script: u32, var: &str| g.data.script(FormId(script)).and_then(|s| s.var_index(var)).unwrap();
    assert_eq!(g.var(InstKey::Quest { quest: stopped }, index(&g, STOPPED_SCRIPT, "iCount")).num(), 3.0);
    assert_eq!(g.var(InstKey::Ref { reference: thug }, index(&g, THUG_SCRIPT, "fTimer")).num(), 4.25);
    // Written after the load, read back.
    g.run_source("set TestFollowers.iCount to TestFollowers.iCount + 1\nset FarThugREF.fakingdeath to 0", RunCtx::default()).unwrap();
    assert_eq!(num(&mut g, "TestFollowers.iCount"), 4.0);
    assert_eq!(num(&mut g, "FarThugREF.fakingdeath"), 0.0);
    no_script_errors(&g, from);
}

/// The same reads made every frame by a running quest's GameMode block after the load, as
/// companion scripts and the Orris thugs' trigger make them.
#[test]
fn a_running_script_reads_them_every_frame_after_a_load() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, cfg());
    g.player_entered(Some(FormId(HOME)));
    g.run_source("set TestFollowers.iCount to 6\nset TestFollowers.fWeight to 0.5\nset FarThugREF.fakingdeath to 1\nSetQuestDelay TestReader 0.001\nStartQuest TestReader", RunCtx::default())
        .unwrap();

    let mut g = load(&f, &g.snapshot());
    let from = g.events.len();
    assert!(g.quest_state(FormId(READER)).running, "the reader quest runs after the load");
    for _ in 0..5 {
        g.tick();
    }
    assert_eq!(num(&mut g, "TestReader.iSeen"), 6.0);
    assert_eq!(num(&mut g, "TestReader.fSeen"), 0.5);
    assert_eq!(num(&mut g, "TestReader.iFaking"), 1.0);
    no_script_errors(&g, from);
}
