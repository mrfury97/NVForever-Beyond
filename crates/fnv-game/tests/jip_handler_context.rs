//! Owned synthetic dispatch controls; no installed game or native extender needed.
mod common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, COMPILED_BASE, LAMBDA_BASE};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::{EventCall, XVal};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use fnv_ui::MemSource;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<Fields>>>);

struct Values(Fields);

impl Visit for Values {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

impl<S: Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut values = Values(BTreeMap::new());
        event.record(&mut values);
        if values.0.contains_key("handler_context") {
            self.0.lock().unwrap().push(values.0);
        }
    }
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let bytes = [tes4(), top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]))].concat();
    let plugins = vec![Plugin::parse(&bytes, "OwnedHandlers.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let catalog = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let table = FunctionTable::load(&path).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalog, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut game = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..Default::default() });
    let source = MemSource::default().with("owned.xml", r#"<menu name="HUDMainMenu"><rect name="Probe"><_calls>0</_calls></rect></menu>"#);
    game.ui_tree.load_menu(&source, "owned.xml").unwrap();
    game.ui_tree.update();
    game
}

fn neighbor(game: &mut Game) -> XVal {
    game.run_query(
        "Begin Function { }\nSetFunctionValue (Begin Function { }\nSetUIFloat \"HUDMainMenu/Probe/_calls\" ((GetUIFloat \"HUDMainMenu/Probe/_calls\") + 1)\nEnd)\nEnd\n",
        Default::default(),
    ).unwrap()
}

fn register(game: &mut Game<'_>, func: XVal, filters: Vec<XVal>) {
    assert_eq!(game.event_call(EventCall::JipSet {
        event: "hit".into(), func, add: true, filters,
    }, "OwnedHandlers.esm").unwrap(), XVal::Num(1.0));
}

// Remove only after all dispatch/error/context assertions. Successful removal
// proves the failed dispatch retained that exact registration; removing again
// must report that it no longer exists.
fn assert_retained(game: &mut Game<'_>, func: XVal, filters: Vec<XVal>) {
    for expected in [1.0, 0.0] {
        assert_eq!(game.event_call(EventCall::JipSet {
            event: "hit".into(), func: func.clone(), add: false, filters: filters.clone(),
        }, "OwnedHandlers.esm").unwrap(), XVal::Num(expected));
    }
}

fn errors<'a>(game: &'a Game<'_>) -> Vec<(&'a str, &'a str)> {
    game.events.iter().filter_map(|event| match &event.kind {
        EventKind::ScriptError { unit, error } => Some((unit.as_str(), error.as_str())),
        _ => None,
    }).collect()
}

#[test]
fn invalid_callables_are_identified_without_stopping_a_valid_neighbor() {
    let f = fixture();
    let mut game = game(&f);
    let valid = neighbor(&mut game);
    let bad_a = LAMBDA_BASE + 90_000;
    let bad_b = LAMBDA_BASE + 90_001;
    let registrations = [valid, XVal::Ref(bad_a), XVal::Ref(bad_b)];
    for func in &registrations { register(&mut game, func.clone(), vec![XVal::Ref(0)]); }
    let warnings = Warnings::default();
    let subscriber = tracing_subscriber::registry().with(warnings.clone());
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(game.jip_event("hit", Some(FormId::PLAYER_REF), vec![]), 1);
        assert_eq!(game.jip_event("hit", Some(FormId::PLAYER_REF), vec![]), 1);
    });
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_calls"), Some(2.0));
    // Each error names the handler and the function it runs (#6809); the newest first.
    let (unit_a, unit_b) = (format!("JIP hit handler (0x{bad_a:08X})"), format!("JIP hit handler (0x{bad_b:08X})"));
    let units = [unit_b.as_str(), unit_a.as_str(), unit_b.as_str(), unit_a.as_str()];
    assert_eq!(errors(&game), units.iter().map(|u| (*u, "an unknown lambda")).collect::<Vec<_>>());
    let captured = warnings.0.lock().unwrap();
    assert_eq!(captured.len(), 4, "unknown lambda keeps its ordinary reporting frequency");
    for pair in captured.as_chunks::<2>().0 {
        assert!(pair[0]["handler_context"].contains(&format!("registration=3 callable=ref:0x{bad_b:08X}")));
        assert!(pair[1]["handler_context"].contains(&format!("registration=2 callable=ref:0x{bad_a:08X}")));
        assert!(pair[0]["handler_context"].contains("receiver=0x00000014 args=0 filters(total=1)=[ref:0x00000000]"));
        assert_eq!(pair[0]["frame"], "0");
        assert_eq!(pair[0]["unit"], unit_b);
        assert_eq!(pair[1]["unit"], unit_a);
        assert_eq!(pair[0]["error"], "an unknown lambda");
    }
    for func in registrations { assert_retained(&mut game, func, vec![XVal::Ref(0)]); }
}

#[test]
fn changing_context_does_not_bypass_unusable_error_dedup_or_skip_neighbors() {
    let f = fixture();
    let mut game = game(&f);
    let valid = neighbor(&mut game);
    // Distinct wildcard filter vectors are distinct public registrations, while
    // both match this hit. Identical tuples would be deduplicated at registration.
    // The callable is a CompileScript handle not given out yet, which registers (#9501).
    let later = COMPILED_BASE + 90;
    let registrations = [(valid, vec![XVal::Ref(0)]),
        (XVal::Ref(later), vec![XVal::Ref(0)]), (XVal::Ref(later), vec![])];
    for (func, filters) in &registrations { register(&mut game, func.clone(), filters.clone()); }
    let warnings = Warnings::default();
    let subscriber = tracing_subscriber::registry().with(warnings.clone());
    tracing::subscriber::with_default(subscriber, || {
        for _ in 0..3 {
            assert_eq!(game.jip_event("hit", Some(FormId::PLAYER_REF), vec![]), 1);
        }
    });
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_calls"), Some(3.0));
    let errors = errors(&game);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, format!("JIP hit handler (0x{later:08X})"));
    assert_eq!(errors[0].1, format!("0x{later:08X} is not a function script"));
    let captured = warnings.0.lock().unwrap();
    assert_eq!(captured.len(), 1, "original kind/error key also gates contextual warnings");
    assert!(captured[0]["handler_context"].contains("registration=3"));
    for (func, filters) in registrations { assert_retained(&mut game, func, filters); }
}

#[test]
fn actual_failure_context_bounds_unicode_strings_and_filters_without_reading_arrays() {
    let f = fixture();
    let mut game = game(&f);
    // Code mods are installed, so a name nothing answers yet is registered (#9501).
    game.expect_code_mods();
    let text = format!("\n\r\t\0\"\\{}", "漢🦀".repeat(200));
    let func = XVal::Str(text.clone());
    let filters = vec![XVal::Ref(0), XVal::Str(text), XVal::Array(u32::MAX), XVal::Num(-2.5), XVal::Str("OMITTED-FILTER-SENTINEL".into())];
    register(&mut game, func.clone(), filters.clone());
    let warnings = Warnings::default();
    let subscriber = tracing_subscriber::registry().with(warnings.clone());
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(game.jip_event("hit", Some(FormId::PLAYER_REF), vec![]), 0);
    });
    let errors = errors(&game);
    assert_eq!(errors.len(), 2, "the registration's report, then the event's");
    assert!(errors[0].1.ends_with(" is an unresolved name") && errors[0].1.chars().count() < 400, "{}", errors[0].1);
    assert!(!errors[0].1.contains(['\n', '\r', '\t', '\0']));
    assert_eq!(errors[1].1, "Call needs a function script or a lambda");
    // The code mod function's name is cut and escaped in the unit (#6809).
    let unit = errors[1].0;
    assert!(unit.starts_with("JIP hit handler (code mod function \\n\\r\\t\\0"), "{unit}");
    assert!(!unit.contains(['\n', '\r', '\t', '\0']) && unit.chars().count() < 400, "{unit}");
    let captured = warnings.0.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let context = &captured[0]["handler_context"];
    assert!(context.len() < 1600, "{} bytes: {context}", context.len());
    assert!(!context.contains(['\n', '\r', '\t', '\0']));
    assert!(context.contains("\\n\\r\\t\\0"));
    assert!(context.contains("漢🦀"));
    assert!(context.contains("<truncated>"));
    assert!(context.contains("filters(total=5)="));
    assert!(context.contains("array:4294967295"));
    assert!(context.contains("number:-2.5"));
    assert!(!context.contains("OMITTED-FILTER-SENTINEL"));
    assert_retained(&mut game, func, filters);
}

#[test]
fn on_menu_close_exposes_closing_menu_id_to_get_active_menu_mode() {
    let f = fixture();
    let mut game = game(&f);
    let handler = game.run_query(
        "Begin Function { }\nSetFunctionValue (Begin Function { int menu }\nSetUIFloat \"HUDMainMenu/Probe/_calls\" (GetActiveMenuMode)\nEnd)\nEnd\n",
        Default::default(),
    ).unwrap();
    assert_eq!(
        game.event_call(
            EventCall::JipSet {
                event: "menuclose".into(),
                func: handler,
                add: true,
                filters: vec![XVal::Num(1009.0)],
            },
            "OwnedHandlers.esm",
        )
        .unwrap(),
        XVal::Num(1.0),
    );
    game.open_menu(1009);
    assert_eq!(
        game.run_query("Begin Function { }\nSetFunctionValue (GetActiveMenuMode)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(1009.0),
    );
    game.close_menu();
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_calls"), Some(1009.0));
    assert_eq!(
        game.run_query("Begin Function { }\nSetFunctionValue (GetActiveMenuMode)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(0.0),
    );
}

#[test]
fn real_dialogue_start_and_end_dispatch_dialog_menu_events_and_active_mode() {
    use fnv_game::data::topic_type;
    use fnv_game::quest::START_GAME_ENABLED;

    const QUEST: u32 = 0x900;
    const NPC_BASE: u32 = 0x920;
    const NPC_REF: u32 = 0x320;
    const CELL: u32 = 0x200;
    const GREETING: u32 = 0x930;
    const LINE: u32 = 0xF01;

    let u32b = |v: u32| v.to_le_bytes().to_vec();
    let npcs = [
        record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, NPC_BASE, &[sub(b"EDID", z("Talker"))]),
    ]
    .concat();
    let quest = record(
        b"QUST",
        0,
        QUEST,
        &[sub(b"EDID", z("DialogEventQuest")), sub(b"DATA", [vec![START_GAME_ENABLED, 0, 0, 0], 0f32.to_le_bytes().to_vec()].concat())],
    );
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let info = record(
        b"INFO",
        0,
        LINE,
        &[
            sub(b"EDID", z("GreetingLine")),
            sub(b"DATA", vec![topic_type::CONVERSATION, 0, 0, 0]),
            sub(b"QSTI", u32b(QUEST)),
            sub(b"TRDT", trdt),
            sub(b"NAM1", z("Hello there.")),
            sub(b"NAM2", z("")),
            sub(b"NAM3", z("")),
            sub(b"ANAM", u32b(NPC_BASE)),
        ],
    );
    let dial = [
        record(b"DIAL", 0, GREETING, &[sub(b"EDID", z("GREETING")), sub(b"DATA", vec![topic_type::CONVERSATION, 0])]),
        group(GREETING.to_le_bytes(), 7, &info),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TalkCell"))]);
    let achr = record(b"ACHR", 0, NPC_REF, &[sub(b"NAME", u32b(NPC_BASE)), sub(b"DATA", vec![0; 24])]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &achr))].concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"QUST", &quest),
        top(b"DIAL", &dial),
        top(b"CELL", &cells),
    ]
    .concat();

    let plugins = vec![Plugin::parse(&bytes, "OwnedDialogue.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let catalog = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let table = FunctionTable::load(&path).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalog, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut game = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..Default::default() });
    let source = MemSource::default().with(
        "owned.xml",
        r#"<menu name="HUDMainMenu"><rect name="Probe"><_hook>0</_hook><_hook_at_open>0</_hook_at_open><_open_mode>0</_open_mode><_close_mode>0</_close_mode></rect></menu>"#,
    );
    game.ui_tree.load_menu(&source, "owned.xml").unwrap();
    game.ui_tree.update();
    game.new_game();

    game.ui_dialogue_hook = Some(Box::new(|g| {
        assert!(g.dialogue.is_some());
        g.ui_tree.set_float("HUDMainMenu/Probe/_hook", 1.0);
    }));

    let on_open = game
        .run_query(
            "Begin Function { }\nSetFunctionValue (Begin Function { int menu }\nSetUIFloat \"HUDMainMenu/Probe/_hook_at_open\" (GetUIFloat \"HUDMainMenu/Probe/_hook\")\nSetUIFloat \"HUDMainMenu/Probe/_open_mode\" (GetActiveMenuMode)\nEnd)\nEnd\n",
            Default::default(),
        )
        .unwrap();
    let on_close = game
        .run_query(
            "Begin Function { }\nSetFunctionValue (Begin Function { int menu }\nSetUIFloat \"HUDMainMenu/Probe/_close_mode\" (GetActiveMenuMode)\nEnd)\nEnd\n",
            Default::default(),
        )
        .unwrap();
    assert_eq!(
        game.event_call(
            EventCall::JipSet { event: "menuopen".into(), func: on_open, add: true, filters: vec![XVal::Num(1009.0)] },
            "OwnedDialogue.esm",
        )
        .unwrap(),
        XVal::Num(1.0),
    );
    assert_eq!(
        game.event_call(
            EventCall::JipSet { event: "menuclose".into(), func: on_close, add: true, filters: vec![XVal::Num(1009.0)] },
            "OwnedDialogue.esm",
        )
        .unwrap(),
        XVal::Num(1.0),
    );

    assert_eq!(game.start_dialogue(FormId(NPC_REF), None), Ok(FormId(LINE)));
    // (a) dialogue_transition populated UI state before menuopen fired.
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_hook_at_open"), Some(1.0));
    // (b) GetActiveMenuMode returned 1009 inside menuopen AND during active dialogue.
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_open_mode"), Some(1009.0));
    assert!(game.menu.is_none() && game.dialogue.is_some());
    assert_eq!(
        game.run_query("Begin Function { }\nSetFunctionValue (GetActiveMenuMode)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(1009.0),
    );

    // (c) end_dialogue() fires menuclose (1009) with GetActiveMenuMode == 1009 inside handler
    // and reverts to 0 once the handler returns.
    game.end_dialogue();
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/Probe/_close_mode"), Some(1009.0));
    assert!(game.dialogue.is_none());
    assert_eq!(
        game.run_query("Begin Function { }\nSetFunctionValue (GetActiveMenuMode)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(0.0),
    );
}
