//! Synthetic controls for invocation-local console word dispatch (#5850).

use crate::common::{record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    functions::console::{call_words, Called},
    game::{Game, GameConfig, RunCtx},
    trace::EventKind,
    GameData,
};
use fnv_script::{
    vm::{Value, XVal},
    FunctionTable,
};
use fnv_sim::{world::SimError, FormId, FormStore, RefTable, World};

const BOOK: FormId = FormId(0x800);
const OUTER: FormId = FormId(0xFF000101);
const INNER: FormId = FormId(0xFF000102);
const LEAF: FormId = FormId(0xFF000103);
const NO_INVENTORY: FormId = FormId(0xFF000104);
const HANDLER: &str = "query|QURY 0x00000000 unit 0";

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

impl Fixture {
    fn new() -> Self {
        let bytes = [
            tes4(),
            top(
                b"NPC_",
                &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]),
            ),
            top(
                b"BOOK",
                &record(b"BOOK", 0, BOOK.0, &[sub(b"EDID", z("FixtureBook"))]),
            ),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "ConsoleCallTest.esm".into()).unwrap()];
        let load = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let forms = FormStore::build(&load, &schema);
        let refs = RefTable::build(&load, &schema);
        let data = GameData::build(
            &load,
            &schema,
            FunctionTable::load(&path).unwrap(),
            &catalogue,
            &refs,
        );
        Self { data, forms, refs }
    }

    fn game(&self) -> Game<'_> {
        let mut game = fnv_extender::new_game(
            &self.data,
            World::new(&self.forms, &self.refs, Default::default()),
            GameConfig {
                strict: true,
                ..Default::default()
            },
        );
        for reference in [OUTER, INNER, LEAF, NO_INVENTORY] {
            game.world
                .place_as(reference, BOOK, None, [0.0; 3], [0.0; 3])
                .unwrap();
        }
        game
    }
}

fn query(game: &mut Game<'_>, receiver: Option<FormId>, body: &str) -> XVal {
    game.run_query(
        &format!("Begin Function {{}}\n{body}\nEnd"),
        RunCtx {
            self_ref: receiver,
            ..Default::default()
        },
    )
    .unwrap_or_else(|error| panic!("{error}: {body}\n{:?}", game.events.last()))
}

fn on_activate(game: &mut Game<'_>, body: &str) {
    query(
        game,
        None,
        &format!(
        "SetEventHandler \"OnActivate\" (Begin Function {{ref target, ref actor}}\n{body}\nEnd)"
    ),
    );
}

fn install_failing_count(game: &mut Game<'_>) {
    on_activate(
        game,
        "SetModLocalData \"callback.result\" ((target.GetItemCount FixtureBook) + 1)",
    );
}

fn failures<'a>(game: &'a Game<'_>) -> Vec<(&'a str, &'a str, &'a str, &'a str)> {
    game.events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::CallFailed {
                opcode,
                name,
                unit,
                error,
            } => Some((
                opcode.as_str(),
                name.as_str(),
                unit.as_str(),
                error.as_str(),
            )),
            _ => None,
        })
        .collect()
}

fn books(game: &mut Game<'_>) -> i32 {
    game.world.item_count(FormId::PLAYER_REF, BOOK).unwrap()
}

fn activate(game: &mut Game<'_>, actor: FormId) -> Result<Called, String> {
    call_words(
        game,
        Some(OUTER),
        "Activate",
        &[format!("{:08X}", actor.0)],
        "Console",
    )
}

#[test]
fn direct_and_console_activate_keep_the_nested_count_failure_in_its_unit() {
    let fixture = Fixture::new();
    let nested_error = SimError::NoInventory(OUTER).to_string();
    for via_console in [false, true] {
        let mut game = fixture.game();
        install_failing_count(&mut game);
        if via_console {
            query(&mut game, Some(OUTER), r#"Console "Activate PlayerREF""#);
            assert!(
                game.console_out
                    .iter()
                    .all(|line| !line.starts_with("Script error:")),
                "{:?}",
                game.console_out
            );
        } else {
            assert_eq!(
                activate(&mut game, FormId::PLAYER_REF).unwrap().name,
                "Activate"
            );
        }
        assert_eq!(books(&mut game), 1);
        assert_eq!(
            query(
                &mut game,
                None,
                r#"SetFunctionValue (GetModLocalData "callback.result")"#
            ),
            XVal::Num(1.0)
        );
        assert_eq!(
            failures(&game),
            [("0x102F", "GetItemCount", HANDLER, nested_error.as_str())]
        );
    }
}

#[test]
fn show_book_menu_opens_standalone_menu_without_triggering_activate() {
    let fixture = Fixture::new();
    // `ShowBookMenu` opens standalone `BookMenu` (1026) cleanly without calling `Activate`
    // or failing with `'Activate: <ref> has no inventory'`, and Take transfers the book.
    let mut game = fixture.game();
    install_failing_count(&mut game);
    query(&mut game, Some(OUTER), r#"Console "ShowBookMenu""#);
    assert!(
        game.console_out
            .iter()
            .all(|line| !line.starts_with("Script error:")),
        "{:?}",
        game.console_out
    );
    assert_eq!(game.menu, Some(fnv_game::game::menus::BOOK));
    assert_eq!(books(&mut game), 0);
    assert!(failures(&game).is_empty());
    assert!(game.take_open_book().unwrap());
    assert_eq!(game.menu, None);
    assert_eq!(books(&mut game), 1);
}

#[test]
fn console_direct_failure_is_returned_and_traced() {
    let fixture = Fixture::new();
    let mut game = fixture.game();
    let result = call_words(&mut game, None, "Activate", &[], "Console");
    assert_eq!(result.unwrap_err(), "Activate: no calling reference");
    assert_eq!(
        failures(&game),
        [("0x100D", "Activate", "Console", "no calling reference")]
    );
}

#[test]
fn console_direct_failure_after_nested_failure_wins_and_keeps_both_traces() {
    let fixture = Fixture::new();
    let mut game = fixture.game();
    install_failing_count(&mut game);
    let nested_error = SimError::NoInventory(OUTER).to_string();
    let direct_error = SimError::NoInventory(NO_INVENTORY).to_string();
    assert_eq!(
        activate(&mut game, NO_INVENTORY).unwrap_err(),
        format!("Activate: {direct_error}")
    );
    assert_eq!(
        failures(&game),
        [
            ("0x102F", "GetItemCount", HANDLER, nested_error.as_str()),
            ("0x100D", "Activate", "Console", direct_error.as_str()),
        ]
    );
    assert_eq!(books(&mut game), 0);
}

#[test]
fn console_reentrant_activate_has_independent_results_at_the_same_opcode_and_unit() {
    let fixture = Fixture::new();
    let direct_error = SimError::NoInventory(NO_INVENTORY).to_string();
    for outer_fails in [false, true] {
        let mut game = fixture.game();
        let inner_actor = if outer_fails {
            FormId::PLAYER_REF
        } else {
            NO_INVENTORY
        };
        on_activate(
            &mut game,
            &format!(
                r#"int depth = GetModLocalData "activation.depth"
SetModLocalData "activation.depth" (depth + 1)
if depth == 0
    Console "{INNER}.Activate {:08X}"
elseif depth == 1
    Console "{LEAF}.Activate PlayerREF"
endif"#,
                inner_actor.0,
            ),
        );
        let outer_actor = if outer_fails {
            NO_INVENTORY
        } else {
            FormId::PLAYER_REF
        };
        let result = activate(&mut game, outer_actor);
        assert_eq!(
            books(&mut game),
            2,
            "both successful invocations picked up a book"
        );
        assert_eq!(
            query(
                &mut game,
                None,
                r#"SetFunctionValue (GetModLocalData "activation.depth")"#
            ),
            XVal::Num(3.0)
        );
        assert_eq!(
            failures(&game),
            [("0x100D", "Activate", "Console", direct_error.as_str())]
        );
        if outer_fails {
            assert_eq!(result.unwrap_err(), format!("Activate: {direct_error}"));
            assert!(
                game.console_out.is_empty(),
                "both nested console calls succeeded"
            );
        } else {
            assert!(result.is_ok());
            assert_eq!(
                game.console_out,
                [format!("Script error: console: Activate: {direct_error}")]
            );
        }
    }
}

#[test]
fn console_zero_result_is_successful() {
    let fixture = Fixture::new();
    let mut game = fixture.game();
    let called = call_words(
        &mut game,
        Some(FormId::PLAYER_REF),
        "GetItemCount",
        &["FixtureBook".into()],
        "Console",
    )
    .unwrap();
    assert_eq!(called.value, Value::Num(0.0));
    assert!(called.stub.is_none());
    assert!(failures(&game).is_empty());
}

#[test]
fn console_stub_and_unhandled_command_keep_their_zero_result_and_traces() {
    let fixture = Fixture::new();
    let mut game = fixture.game();
    let called = call_words(&mut game, None, "ToggleWireframe", &[], "Console").unwrap();
    assert_eq!(called.value, Value::ZERO);
    assert_eq!(
        called.stub,
        Some("rendering (wireframe: the renderer does not ask the GPU for its line mode)")
    );
    let opcode = format!("0x{:04X}", called.opcode);
    assert!(game.events.iter().any(|event| matches!(&event.kind,
        EventKind::Stub { name, unit, opcode: traced, .. }
            if name == "ToggleWireframe" && unit == "Console" && traced == &opcode
    )));
    for _ in 0..2 {
        let called = call_words(&mut game, None, "GetAmountSoldStolen", &[], "Console").unwrap();
        assert_eq!(called.value, Value::ZERO);
        assert!(called.stub.is_none());
    }
    let unhandled = game
        .events
        .iter()
        .filter(|event| {
            matches!(&event.kind,
                EventKind::Unhandled { name, unit, opcode }
                    if name == "GetAmountSoldStolen" && unit == "Console" && opcode == "0x10BE"
            )
        })
        .count();
    assert_eq!(unhandled, 1);
    assert!(failures(&game).is_empty());
}

/// The seen-sets keyed by the unit's shared key (no text copied per call) trace a stub
/// once per unit and signature and an unimplemented function once per unit, while every
/// call is still counted; another unit traces again.
#[test]
fn stub_and_unhandled_traces_stay_once_per_unit_and_count_every_call() {
    let fixture = Fixture::new();
    let mut game = fixture.game();
    let stubs = |game: &Game<'_>, unit_name: &str| {
        game.events.iter().filter(|event| matches!(&event.kind,
            EventKind::Stub { name, unit, .. } if name == "ToggleWireframe" && unit == unit_name)).count()
    };
    let unhandled = |game: &Game<'_>, unit_name: &str| {
        game.events.iter().filter(|event| matches!(&event.kind,
            EventKind::Unhandled { name, unit, .. } if name == "GetAmountSoldStolen" && unit == unit_name)).count()
    };
    let mut stub_opcode = 0;
    for _ in 0..3 {
        stub_opcode = call_words(&mut game, None, "ToggleWireframe", &[], "Console").unwrap().opcode;
        call_words(&mut game, None, "GetAmountSoldStolen", &[], "Console").unwrap();
    }
    assert_eq!((stubs(&game, "Console"), unhandled(&game, "Console")), (1, 1));
    assert_eq!(game.stubbed.get(&stub_opcode).copied(), Some(3), "every stub call counted");
    assert_eq!(game.unhandled.get(&0x10BE).copied(), Some(3), "every unhandled call counted");
    call_words(&mut game, None, "ToggleWireframe", &[], "Other").unwrap();
    call_words(&mut game, None, "GetAmountSoldStolen", &[], "Other").unwrap();
    assert_eq!((stubs(&game, "Other"), unhandled(&game, "Other")), (1, 1), "another unit traces again");
    assert!(failures(&game).is_empty());
}
