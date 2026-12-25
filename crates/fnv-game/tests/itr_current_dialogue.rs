//! GetCurrentDialogue through the script VM, with synthetic dialogue state.
use crate::common;

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::dialogue::{Conversation, Line};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

#[test]
fn returns_empty_string_when_closed_or_missing_the_speaking_actor() {
    let plugins = [Plugin::parse(&common::tes4(), "DialogueQuery.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let current = |g: &mut Game, call: &str| {
        g.run_query(&format!("Begin Function {{}}\nSetFunctionValue ({call})\nEnd\n"), Default::default()).unwrap()
    };

    assert_eq!(current(&mut g, "PlayerREF.GetCurrentDialogue"), XVal::Str(String::new()));
    let required = "Function GetCurrentDialogue requires a calling reference but none or NULL was provided";
    let call = "Begin Function {}\nSetFunctionValue (GetCurrentDialogue)\nEnd\n";
    for self_ref in [None, Some(FormId(0))] {
        let ctx = RunCtx { self_ref, ..Default::default() };
        let error = g.run_query(call, ctx).unwrap_err();
        assert!(error.contains(required), "{error}");
    }
    let explicit_null = "ref rNull\nBegin Function {}\nSetFunctionValue (rNull.GetCurrentDialogue)\nEnd\n";
    let ctx = RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() };
    let error = g.run_query(explicit_null, ctx).unwrap_err();
    assert!(error.contains(required), "{error}");
    assert_eq!(g.run_query(call, ctx).unwrap(), XVal::Str(String::new()));
    g.dialogue = Some(Conversation {
        actor: FormId(0x300),
        through: None,
        line: Some(Line { topic: FormId(0x840), info: FormId(0x841), response: 0, remaining: 1.0 }),
        choices: Vec::new(),
        topic_list: false,
        lines: 1,
        then: None,
        ending: false,
    });
    assert_eq!(current(&mut g, "PlayerREF.GetCurrentDialogue"), XVal::Str(String::new()));
    assert_eq!(current(&mut g, "TypeOf (PlayerREF.GetCurrentDialogue)"), XVal::Str("String".into()));
    g.dialogue.as_mut().unwrap().line = None;
    g.dialogue.as_mut().unwrap().topic_list = true;
    assert_eq!(current(&mut g, "PlayerREF.GetCurrentDialogue"), XVal::Str(String::new()));
}
