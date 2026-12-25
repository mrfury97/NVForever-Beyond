//! ITR active-effect events and their script arguments on a synthetic spell.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::data::{EffectItem, MagicEffectDef};
use fnv_game::functions::set_actor_value_current;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::{ArgValue, Value, XVal};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const PLAYER: FormId = FormId::PLAYER_REF;
const CASTER: FormId = FormId(0x301);
const CELL: FormId = FormId(0x200);
const SPELL: FormId = FormId(0x860);
const CONDITIONAL: FormId = FormId(0x861);
const AID: FormId = FormId(0x862);
const EFFECT: FormId = FormId(0x850);
const RESISTANCE: u16 = 19;

fn with_game(test: impl FnOnce(&mut Game)) {
    let npc = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let spells = [
        record(b"SPEL", 0, SPELL.0, &[sub(b"EDID", z("TestSpell"))]),
        record(b"SPEL", 0, CONDITIONAL.0, &[sub(b"EDID", z("ConditionalSpell"))]),
    ].concat();
    let cell = record(b"CELL", 0, CELL.0, &[sub(b"DATA", vec![1])]);
    let caster = record(b"ACHR", 0, CASTER.0, &[sub(b"NAME", u32s(&[7])), sub(b"DATA", vec![0; 24])]);
    let children = group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &caster));
    let cells = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    let aid = record(b"ALCH", 0, AID.0, &[sub(b"EDID", z("TestAid"))]);
    let bytes = [tes4(), top(b"NPC_", &npc), top(b"SPEL", &spells), top(b"ALCH", &aid), top(b"CELL", &cells)].concat();
    let plugins = [Plugin::parse(&bytes, "EffectEvents.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &json, &refs);
    data.magic_effects.insert(EFFECT, MagicEffectDef {
        flags: MagicEffectDef::HOSTILE,
        archetype: 0,
        script: None,
        actor_value: None,
        shader: None,
        resistance: Some(RESISTANCE),
        effect_sound: None,
        hit_sound: None,
    });
    let effect = |duration| EffectItem { effect: EFFECT, magnitude: 1, area: 0, duration, actor_value: None, conditions: Vec::new() };
    data.effect_items.insert(SPELL, vec![effect(1), effect(5)]);
    data.effect_items.insert(CONDITIONAL, vec![EffectItem {
        conditions: vec![Condition { cmp: Cmp::Ge, or: false, run_on: RunOn::Subject, function: 80, params: Vec::new(), rhs: Operand::Value(2.0) }],
        ..effect(5)
    }]);
    let hardcore = |rhs| Condition { cmp: Cmp::Eq, or: false, run_on: RunOn::Subject, function: 586, params: Vec::new(), rhs: Operand::Value(rhs) };
    let has_perk = |rhs| Condition {
        cmp: Cmp::Eq, or: false, run_on: RunOn::Subject, function: 449,
        params: vec![ArgValue::Value(Value::Ref(0x863))], rhs: Operand::Value(rhs),
    };
    data.effect_items.insert(AID, vec![
        EffectItem { conditions: vec![hardcore(1.0), has_perk(0.0)], ..effect(0) },
        EffectItem { conditions: vec![hardcore(0.0), has_perk(1.0)], ..effect(0) },
        EffectItem { conditions: vec![hardcore(1.0), has_perk(0.0)], ..effect(5) },
        EffectItem { conditions: vec![hardcore(1.0), has_perk(1.0)], ..effect(5) },
    ]);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(CELL));
    set_actor_value_current(&mut g, PLAYER, RESISTANCE, 0.0).unwrap();
    for name in ["Applied", "Removed"] {
        let register = format!(r#"SetEventHandler "ITR:OnEffect{name}" (begin function {{ref rTarget, ref rParent, int iIndex, ref rCaster}}
PlayerREF.NX_SetEVFo "{name}Target" rTarget
PlayerREF.NX_SetEVFo "{name}Parent" rParent
PlayerREF.NX_SetEVFo "{name}Caster" rCaster
PlayerREF.NX_SetEVFl "{name}Slots" ((PlayerREF.NX_GetEVFl "{name}Slots") * 10 + iIndex + 1)
end)"#);
        run(&mut g, &register);
    }
    test(&mut g);
}

fn run(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn slots(g: &mut Game, name: &str) -> XVal {
    run(g, &format!(r#"SetFunctionValue (PlayerREF.NX_GetEVFl "{name}Slots")"#))
}

fn assert_refs(g: &mut Game, name: &str, caster: u32) {
    for (key, form) in [("Target", PLAYER.0), ("Parent", SPELL.0), ("Caster", caster)] {
        let got = run(g, &format!(r#"SetFunctionValue (PlayerREF.NX_GetEVFo "{name}{key}")"#));
        assert_eq!(got, XVal::Ref(form), "{name}{key}");
    }
}

#[test]
fn spell_slots_are_reported_with_the_same_arguments_on_expiry_and_dispel() {
    with_game(|g| {
        assert_eq!(g.apply_magic_item(PLAYER, SPELL, Some(CASTER), false).len(), 2);
        assert_refs(g, "Applied", CASTER.0);
        assert_eq!(slots(g, "Applied"), XVal::Num(12.0));
        assert_eq!(slots(g, "Removed"), XVal::Num(0.0));
        g.advance_effects(1.0);
        assert_refs(g, "Removed", CASTER.0);
        assert_eq!(slots(g, "Removed"), XVal::Num(1.0));
        assert_eq!(g.dispel(PLAYER, None, |effect| effect.source == SPELL), 1);
        assert_refs(g, "Removed", CASTER.0);
        assert_eq!(slots(g, "Removed"), XVal::Num(12.0));
    });
}

#[test]
fn stimpak_shaped_equip_reports_every_slot_and_dispel_removes_only_timed_slots() {
    with_game(|g| {
        let recorded_slots = |g: &mut Game, event: &str| {
            let XVal::Num(mut encoded) = slots(g, event) else { panic!("missing {event} slots") };
            let mut indices = Vec::new();
            while encoded > 0.0 {
                indices.push(encoded as usize % 10 - 1);
                encoded = (encoded / 10.0).floor();
            }
            indices.reverse();
            indices
        };
        g.player.hardcore = Some(true);
        run(g, "PlayerREF.AddItem TestAid 1\nPlayerREF.EquipItem TestAid");
        assert_eq!(recorded_slots(g, "Applied"), [0, 1, 2, 3]);
        assert!(recorded_slots(g, "Removed").is_empty());
        let timed: Vec<_> = g.effects.iter().filter(|effect| effect.source == AID).map(|e| (e.index, e.inactive)).collect();
        assert_eq!(timed, [(2, false), (3, true)]);
        run(g, "PlayerREF.DispelAllSpells");
        assert_eq!(recorded_slots(g, "Removed"), [2, 3]);
    });
}

#[test]
fn fully_resisted_hit_emits_neither_event() {
    with_game(|g| {
        set_actor_value_current(g, PLAYER, RESISTANCE, 100.0).unwrap();
        assert!(g.apply_hit_effect(PLAYER, SPELL, None).is_empty());
        assert_eq!(slots(g, "Applied"), XVal::Num(0.0));
        assert_eq!(slots(g, "Removed"), XVal::Num(0.0));
    });
}

fn register_dispelling_handlers(g: &mut Game) {
    for (name, digit, dispel) in [
        ("Applied", 1, "rTarget.Dispel rParent"),
        ("Applied", 2, ""),
        ("Removed", 3, ""),
        ("Removed", 4, ""),
    ] {
        run(g, &format!(r#"SetEventHandler "ITR:OnEffect{name}" (begin function {{ref rTarget, ref rParent}}
PlayerREF.NX_SetEVFl "EventOrder" ((PlayerREF.NX_GetEVFl "EventOrder") * 10 + {digit})
{dispel}
end)"#));
    }
}

fn assert_dispatch_order(g: &mut Game, spell: FormId) {
    assert_eq!(run(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "EventOrder")"#), XVal::Num(1234.0));
    assert!(g.effects.iter().all(|effect| effect.source != spell));
}

#[test]
fn every_applied_handler_runs_before_reentrant_dispel_notifies_removal() {
    with_game(|g| {
        register_dispelling_handlers(g);
        let mods = fnv_game::aid::Mods { only: Some(0), ..Default::default() };
        assert_eq!(g.apply_magic_item_with(PLAYER, SPELL, Some(CASTER), false, &mods).len(), 1);
        assert_dispatch_order(g, SPELL);
    });
}

#[test]
fn conditional_activation_keeps_the_same_reentrant_dispatch_order() {
    with_game(|g| {
        register_dispelling_handlers(g);
        g.player.level = Some(1);
        g.apply_magic_item(PLAYER, CONDITIONAL, Some(CASTER), false);
        assert_eq!(run(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "EventOrder")"#), XVal::Num(0.0));
        g.player.level = Some(2);
        g.advance_effects(0.25);
        assert_dispatch_order(g, CONDITIONAL);
    });
}

#[test]
fn reentrant_fifo_dispatches_exactly_256_combined_events_and_discards_the_tail() {
    with_game(|g| {
        for (name, expected_delta, actions) in [
            ("Applied", 0, "rTarget.Dispel rParent\nrTarget.CastImmediateOnSelf rParent"),
            ("Removed", 1, ""),
        ] {
            run(g, &format!(r#"SetEventHandler "ITR:OnEffect{name}" (begin function {{ref rTarget, ref rParent}}
if rParent == ConditionalSpell
    if (PlayerREF.NX_GetEVFl "FifoApplied") - (PlayerREF.NX_GetEVFl "FifoRemoved") != {expected_delta}
        PlayerREF.NX_SetEVFl "FifoOutOfOrder" 1
    endif
    PlayerREF.NX_SetEVFl "Fifo{name}" ((PlayerREF.NX_GetEVFl "Fifo{name}") + 1)
    {actions}
endif
end)"#));
        }
        let count = |g: &mut Game, key: &str| run(g, &format!(r#"SetFunctionValue (PlayerREF.NX_GetEVFl "Fifo{key}")"#));
        g.player.level = Some(2);
        g.apply_magic_item(PLAYER, CONDITIONAL, Some(CASTER), false);
        assert_eq!(count(g, "Applied"), XVal::Num(128.0));
        assert_eq!(count(g, "Removed"), XVal::Num(128.0));
        assert_eq!(count(g, "OutOfOrder"), XVal::Num(0.0));
        // The last Applied handler recast the spell, queueing a 257th notification.
        assert!(g.effects.iter().any(|e| e.source == CONDITIONAL && !e.inactive));
        g.apply_magic_item(PLAYER, SPELL, Some(CASTER), false);
        assert_eq!(count(g, "Applied"), XVal::Num(128.0));
        assert_eq!(count(g, "Removed"), XVal::Num(128.0));
        assert_refs(g, "Applied", CASTER.0);
    });
}
