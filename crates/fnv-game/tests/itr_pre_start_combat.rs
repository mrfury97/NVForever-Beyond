//! ITR's `ITR:OnPreStartCombat` (#5775): sent with (actor, target) before an actor starts
//! combat, through the script's StartCombat, ForceCombatTarget and `Game::start_combat`;
//! `SetFunctionValue 0` vetoes (docs/spec-notes/ext-itr.md).

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{Game, GameConfig, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const RAIDER: FormId = FormId(0x810);
const OTHER: FormId = FormId(0x811);
const PLAYER: FormId = FormId::PLAYER_REF;

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let achr = |fid: u32, edid: &str| record(b"ACHR", 0, fid, &[
        sub(b"EDID", z(edid)),
        sub(b"NAME", 0x900u32.to_le_bytes().to_vec()),
        sub(b"DATA", vec![0; 24]),
    ]);
    let refs = [achr(RAIDER.0, "ProbeRaider"), achr(OTHER.0, "ProbeOther")].concat();
    let cell = record(b"CELL", 0, 0x800, &[sub(b"DATA", vec![1])]);
    let child = group(0x800u32.to_le_bytes(), 6, &group(0x800u32.to_le_bytes(), 9, &refs));
    let cells = top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, child].concat())));
    let stats = || [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    let npcs = [
        record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"DATA", stats())]),
        record(b"NPC_", 0, 0x900, &[sub(b"EDID", z("ProbeRaiderBase")), sub(b"DATA", stats())]),
    ]
    .concat();
    let plugin = Plugin::parse(&[tes4(), top(b"NPC_", &npcs), cells].concat(), "PreStartCombat.esm".into()).unwrap();
    let plugins = [plugin];
    let load = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    test(&mut g);
}

fn fighting(g: &Game<'_>, actor: FormId) -> Option<FormId> {
    g.combat_target_of(actor)
}

#[test]
fn no_listener_leaves_startcombat_unchanged() {
    with_game(|g| {
        g.run_source("ProbeRaider.StartCombat Player", Default::default()).unwrap();
        assert_eq!(fighting(g, RAIDER), Some(PLAYER));
        assert!(g.console_out.is_empty());
    });
}

#[test]
fn startcombat_passes_actor_and_target_and_a_nonzero_or_void_return_allows() {
    for line in ["", "SetFunctionValue 1", "SetFunctionValue 2"] {
        with_game(|g| {
            g.run_source(&format!(r#"SetEventHandler "ITR:OnPreStartCombat" (Begin Function {{ref actor, ref target}}
PrintC "%i|%i|%i" actor target (GetSelf)
{line}
End)"#), Default::default()).unwrap();
            g.run_source("ProbeRaider.StartCombat Player", Default::default()).unwrap();
            assert_eq!(g.console_out, [format!("{:08X}|00000014|{:08X}", RAIDER.0, RAIDER.0)], "{line:?}");
            assert_eq!(fighting(g, RAIDER), Some(PLAYER), "{line:?}");
        });
    }
}

#[test]
fn a_zero_return_vetoes_and_a_later_handler_cannot_allow_again() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreStartCombat" (Begin Function {ref actor, ref target}
SetFunctionValue 0
End)
SetEventHandler "ITR:OnPreStartCombat" (Begin Function {ref actor, ref target}
PrintC "later"
SetFunctionValue 1
End)"#, Default::default()).unwrap();
        g.run_source("ProbeRaider.StartCombat Player", Default::default()).unwrap();
        assert_eq!(g.console_out, ["later"]);
        assert_eq!(fighting(g, RAIDER), None);
        assert!(!g.start_combat(RAIDER, OTHER));
        assert_eq!(fighting(g, RAIDER), None);
        g.run_source(r#"PrintC "%g" (ProbeRaider.IsInCombat)"#, Default::default()).unwrap();
        assert_eq!(g.console_out.last().map(String::as_str), Some("0"));
    });
}

#[test]
fn the_veto_can_name_one_target_and_spare_another() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreStartCombat" (Begin Function {ref actor, ref target}
if target == PlayerREF
SetFunctionValue 0
endif
End)"#, Default::default()).unwrap();
        assert!(!g.start_combat(RAIDER, PLAYER));
        assert!(g.start_combat(RAIDER, OTHER));
        assert_eq!(fighting(g, RAIDER), Some(OTHER));
    });
}

#[test]
fn force_combat_target_vetoed_returns_zero_and_forces_nothing() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreStartCombat" (Begin Function {ref actor, ref target}
SetFunctionValue 0
End)
int r
let r := ProbeRaider.ForceCombatTarget ProbeOther
PrintC "%g" r"#, Default::default()).unwrap();
        assert_eq!(g.console_out, ["0"]);
        assert_eq!(fighting(g, RAIDER), None);
    });
}

#[test]
fn a_start_inside_the_handler_is_not_asked_again_and_an_ongoing_fight_is_not_asked() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreStartCombat" (Begin Function {ref actor, ref target}
PrintC "asked %i" target
if target == PlayerREF
actor.StartCombat ProbeOther
endif
End)"#, Default::default()).unwrap();
        assert!(g.start_combat(RAIDER, PLAYER));
        assert_eq!(g.console_out, ["asked 00000014"]);
        // The nested order went ahead unasked, and re-issuing either order to an actor
        // already fighting that target asks no one (an AI package repeats its order).
        assert!(g.start_combat(RAIDER, OTHER));
        assert!(g.start_combat(RAIDER, PLAYER));
        assert_eq!(g.console_out, ["asked 00000014"]);
    });
}
