//! #9501: a handler whose function can never run is refused and reported once, when it is
//! registered, with the cause and the registering script; one that can become callable
//! later is kept. Synthetic records only.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::codemod::{Runtime, UNKNOWN_FUNCTION};
use fnv_game::functions::Ctx;
use fnv_game::game::{GameConfig, RunCtx, COMPILED_BASE};
use fnv_game::trace::EventKind;
use fnv_game::{Game, GameData};
use fnv_script::compile::{Env, FormInfo};
use fnv_script::unit::RefSlot;
use fnv_script::vm::XVal;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const GOOD: u32 = 0x900;
const PLAIN: u32 = 0x901;
const EMPTY: u32 = 0x902;
const COUNTER: u32 = 0x903;

struct Names;
impl Env for Names {
    fn form(&self, name: &str) -> Option<FormInfo> {
        name.eq_ignore_ascii_case("OwnedCounter").then_some(FormInfo { form: COUNTER, sig: *b"GLOB" })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        Some(FormInfo { form, sig: *b"GLOB" })
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, form: u32) -> Option<u32> {
        Some(form)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn script(table: &FunctionTable, id: u32, name: &str, begin: &str) -> Vec<u8> {
    let text = format!("scn {name}\nBegin {begin}\nset OwnedCounter to OwnedCounter + 1\nEnd\n");
    let compiled = fnv_script::compile::compile(&text, table, &Names, None);
    assert!(compiled.errors().next().is_none(), "{name}: {:?}", compiled.diags);
    let refs: Vec<_> = compiled.refs.iter().map(|r| if let RefSlot::Form(f) = r { *f } else { panic!("a form") }).collect();
    let mut fields = vec![sub(b"EDID", z(name))];
    fields.extend(unit(0, &compiled.bytes, &[], &refs));
    record(b"SCPT", 0, id, &fields)
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let path = root.join("script/functions.json");
    let table = FunctionTable::load(&path).unwrap();
    let scripts = [
        script(&table, GOOD, "OwnedGood", "Function {}"),
        script(&table, PLAIN, "OwnedPlain", "GameMode"),
        record(b"SCPT", 0, EMPTY, &[sub(b"EDID", z("OwnedEmpty"))]),
    ]
    .concat();
    let global = record(
        b"GLOB",
        0,
        COUNTER,
        &[sub(b"EDID", z("OwnedCounter")), sub(b"FNAM", b"f".to_vec()), sub(b"FLTV", 0f32.to_le_bytes().to_vec())],
    );
    let npc = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"GLOB", &global), top(b"NPC_", &npc), top(b"SCPT", &scripts)].concat();
    let plugins = [Plugin::parse(&bytes, "OwnedUncallable.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn errors(g: &Game) -> Vec<(String, String)> {
    g.events
        .iter()
        .filter_map(|e| if let EventKind::ScriptError { unit, error } = &e.kind { Some((unit.clone(), error.clone())) } else { None })
        .collect()
}

fn count(g: &Game) -> f32 {
    g.world.global(FormId(COUNTER)).unwrap()
}

/// Each way to register `f` for something that then happens twice.
fn register_everywhere(g: &mut Game, f: &str) -> [XVal; 3] {
    [
        q(g, &format!("SetFunctionValue (SetEventHandler \"OwnedEvent\" {f})")),
        q(g, &format!("SetFunctionValue (SetOnHitEventHandler {f} 1 0)")),
        q(g, &format!("SetFunctionValue (SetJohnnyOnStartQuestEventHandler 1 {f} 0)")),
    ]
}

fn fire(g: &mut Game) -> usize {
    (0..2).map(|_| g.dispatch_event("OwnedEvent", Vec::new(), None) + g.jip_event("hit", Some(FormId::PLAYER_REF), Vec::new())).sum()
}

/// `f` is refused by the three families, each says `cause` once and names the script that
/// registered it, and no event attempts it.
fn refused(f: &str, cause: &str) {
    let fx = fixture();
    let mut g = game(&fx);
    for _ in 0..2 {
        assert_eq!(register_everywhere(&mut g, f), [XVal::Num(0.0), XVal::Num(0.0), XVal::Num(0.0)]);
    }
    let told = errors(&g);
    assert_eq!(told.len(), 3, "once per handler kind, not once per registration: {told:?}");
    for ((unit, error), kind) in told.iter().zip(["event handler for OwnedEvent", "JIP hit handler", "setjohnnyonstartquesteventhandler"]) {
        assert!(unit.starts_with(&format!("{kind} registered by query")), "{unit}");
        assert_eq!(error, cause);
    }
    assert_eq!(fire(&mut g), 0, "no handler is there to run");
    assert_eq!(errors(&g).len(), 3, "events add nothing");
}

#[test]
fn an_unresolved_name_is_refused() {
    refused("\"OwnedMissingUdf\"", "cannot register text: OwnedMissingUdf is an unresolved name");
}

#[test]
fn a_script_without_a_compiled_unit_is_refused() {
    refused("OwnedEmpty", "cannot register: OwnedEmpty has no compiled unit");
}

#[test]
fn a_script_without_a_function_block_is_refused() {
    refused("OwnedPlain", "cannot register: OwnedPlain has no Function block");
}

#[test]
fn a_record_that_is_no_script_and_a_null_are_refused() {
    refused("OwnedCounter", "cannot register a record of type GLOB: OwnedCounter is not a function script");
    refused("(GetFormFromMod \"NoSuchPlugin.esp\" \"800\")", "cannot register a null function: 0x00000000 is not a function script");
}

#[test]
fn a_function_script_and_a_lambda_register_and_run_without_a_word() {
    let fx = fixture();
    let mut g = game(&fx);
    register_everywhere(&mut g, "OwnedGood");
    register_everywhere(&mut g, "(Begin Function {}\nset OwnedCounter to OwnedCounter + 1\nEnd)");
    assert_eq!(fire(&mut g), 8);
    assert_eq!(count(&g), 8.0);
    assert_eq!(errors(&g), []);
}

/// Removing takes the same functions and is never refused or reported.
#[test]
fn a_removal_is_not_checked() {
    let fx = fixture();
    let mut g = game(&fx);
    for f in ["OwnedPlain", "\"OwnedMissingUdf\""] {
        q(&mut g, &format!("SetOnHitEventHandler {f} 0 0\nSetJohnnyOnStartQuestEventHandler 0 {f} 0\nRemoveEventHandler \"OwnedEvent\" {f}"));
    }
    assert_eq!(errors(&g), []);
}

/// A code mod's function, there once `ready` is set.
struct Late(Arc<AtomicBool>);
impl Runtime for Late {
    fn knows(&self, _: &Game<'_>, name: &str) -> bool {
        self.0.load(Ordering::Relaxed) && name == "OwnedLate"
    }
    fn call(&self, game: &mut Game<'_>, name: &str, _: &Ctx, _: Vec<XVal>) -> Result<XVal, String> {
        if !self.knows(game, name) {
            return Err(format!("{UNKNOWN_FUNCTION}{name}"));
        }
        let n = count(game);
        game.world.set_global(FormId(COUNTER), n + 1.0).unwrap();
        Ok(XVal::Num(0.0))
    }
}

/// With code mods installed a name can be answered later: the handler is kept, reported
/// at registration, says no more than once per kind while it cannot run, and then runs.
#[test]
fn a_name_a_code_mod_may_still_answer_is_kept_until_it_does() {
    let fx = fixture();
    let mut g = game(&fx);
    g.expect_code_mods();
    let registered = register_everywhere(&mut g, "\"OwnedLate\"");
    assert_eq!(registered[..2], [XVal::Num(1.0), XVal::Num(1.0)]);
    let cause = "cannot run until a code mod has this function: OwnedLate is an unresolved name";
    let told = errors(&g);
    assert_eq!(told.iter().map(|(_, e)| e.as_str()).collect::<Vec<_>>(), [cause; 3]);

    let ready = Arc::new(AtomicBool::new(false));
    g.set_code_mod_runtime(Some(Arc::new(Late(Arc::clone(&ready)))));
    for _ in 0..5 {
        fire(&mut g);
    }
    assert_eq!(errors(&g).len(), 5, "one more per handler kind, not one per event");
    assert_eq!(count(&g), 0.0);

    ready.store(true, Ordering::Relaxed);
    fire(&mut g);
    assert_eq!(count(&g), 4.0, "both kept handlers run, twice each");
    assert_eq!(errors(&g).len(), 5);
}

/// A name the attached code mods have registers without a report.
#[test]
fn a_code_mods_function_registers_without_a_word() {
    let fx = fixture();
    let mut g = game(&fx);
    g.set_code_mod_runtime(Some(Arc::new(Late(Arc::new(AtomicBool::new(true))))));
    register_everywhere(&mut g, "\"OwnedLate\"");
    fire(&mut g);
    assert_eq!((count(&g), errors(&g)), (4.0, vec![]));
}

/// A CompileScript handle not given out yet is kept: it runs once a script takes it.
#[test]
fn a_runtime_handle_not_given_out_yet_is_kept() {
    let fx = fixture();
    let mut g = game(&fx);
    assert_eq!(q(&mut g, &format!("SetFunctionValue (SetOnHitEventHandler {COMPILED_BASE}.0 1 0)")), XVal::Num(1.0));
    assert_eq!(g.jip_event("hit", Some(FormId::PLAYER_REF), Vec::new()), 0);
    // EvaluateString compiles a function script, which takes the first handle.
    q(&mut g, "SetFunctionValue (EvaluateString \"1\")");
    assert_eq!(g.jip_event("hit", Some(FormId::PLAYER_REF), Vec::new()), 1);
}

/// The setters that take the function elsewhere than second, or give 1 when they succeed.
#[test]
fn the_other_extender_setters_refuse_too() {
    for line in [
        "SetOnAuxTimerStopHandler 1 OwnedPlain \"*t\"",
        "SetOnAuxTimerStartHandler 1 OwnedPlain \"*t\"",
        "SetShowOffOnCornerMessageEventHandler 1 OwnedPlain",
        "SetSUPOnInterpolateFinishEvent OwnedPlain 0",
        "SetOnInstanceReconstruct 1 OwnedPlain",
        "OnAttachItemMod 1 OwnedPlain 0",
    ] {
        let fx = fixture();
        let mut g = game(&fx);
        q(&mut g, line);
        let told = errors(&g);
        assert_eq!(told.len(), 1, "{line}: {told:?}");
        assert_eq!(told[0].1, "cannot register: OwnedPlain has no Function block", "{line}");
    }
}
