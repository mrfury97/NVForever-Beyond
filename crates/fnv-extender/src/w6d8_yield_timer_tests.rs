//! Regression tests for JG GetYieldTimer / SetYieldTimer countdown and raw negative storage
//! (Wave 6D-8 probe `w6d8_22_yield_timer_countdown_and_negative_bounds`).

use fnv_game::awareness::State;
use fnv_game::common::*;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::provocation::{Grudge, Note, Why};
use fnv_game::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

fn game_fixture() -> (GameData, FormStore, RefTable) {
    let bytes = [tes4(), top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]))].concat();
    let plugins = vec![Plugin::parse(&bytes, "W6d8Yld.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    (data, forms, refs)
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}
{body}
End
"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

#[test]
fn yield_timer_counts_down_positive_and_preserves_negative_raw() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });

    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(0.0));
    q(&mut g, "SetYieldTimer 10.0");
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(10.0));
    g.time += 1.5;
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(8.5));
    g.time += 20.0;
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(0.0));

    q(&mut g, "SetYieldTimer -5.0");
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(-5.0));
    q(&mut g, "SetYieldTimer 0.0");
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(0.0));
}

/// `actor` fights the player from now on over an assault (as `Game::attacked_by` leaves it).
fn assaulted(g: &mut Game, actor: FormId) {
    let since = g.time;
    g.provocations.grudges.insert((actor, FormId::PLAYER_REF), Grudge { why: Why::Assault, since });
    g.awareness.actors.entry(actor).or_default().state = State::Combat;
}

#[test]
fn a_running_positive_yield_timer_holds_the_yield_off() {
    // #7066: a positive SetYieldTimer keeps the player from yielding until it runs out or
    // is set to 0; a negative one still reads back raw and holds nothing off.
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    let (a, b, c) = (FormId(0x900), FormId(0x901), FormId(0x902));

    // Runs out after 10 s.
    q(&mut g, "SetYieldTimer 10.0");
    assaulted(&mut g, a);
    g.time += 1.0;
    assert_eq!(g.player_yields(), 0);
    assert!(g.provocations.holds(a, FormId::PLAYER_REF));
    assert!(g.provocations.take_notes().iter().any(|n| matches!(n, Note::Refuses { why: "a script's yield timer is still running", .. })));
    g.time += 10.0;
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(0.0));
    assaulted(&mut g, a);
    assert_eq!(g.player_yields(), 1);
    assert!(!g.provocations.holds(a, FormId::PLAYER_REF));

    // Set back to 0 by a script.
    q(&mut g, "SetYieldTimer 10.0");
    assaulted(&mut g, b);
    assert_eq!(g.player_yields(), 0);
    q(&mut g, "SetYieldTimer 0.0");
    assert_eq!(g.player_yields(), 1);

    // Negative: read back raw, no hold.
    q(&mut g, "SetYieldTimer -5.0");
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(-5.0));
    assaulted(&mut g, c);
    assert_eq!(g.player_yields(), 1);
    assert_eq!(q(&mut g, "SetFunctionValue (GetYieldTimer)"), XVal::Num(-5.0));
}
