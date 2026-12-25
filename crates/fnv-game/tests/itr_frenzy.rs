//! ITR:OnFrenzy through compiled actor-value commands and the shared damage path.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{actor_values::BRAIN_CONDITION, combat::LimbHit, Game, GameConfig, GameData};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

fn with_game(test: impl for<'a> FnOnce(&mut Game<'a>, &'a FormStore, &'a RefTable)) {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let leveled = record(b"LVLN", 0, 0x810, &[
        sub(b"LVLD", vec![0]),
        sub(b"LVLF", vec![0]),
        sub(b"LVLO", u32s(&[1, 7, 1])),
    ]);
    let cell = 0x200u32;
    let placed = record(b"ACHR", 0, 0x301, &[
        sub(b"EDID", z("FrenzyTarget")),
        sub(b"NAME", u32s(&[0x810])),
        sub(b"DATA", vec![0; 24]),
    ]);
    let cell_record = record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]);
    let children = group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &placed));
    let av = u32::from(BRAIN_CONDITION);
    let effect = 0x820;
    let effect_data = [
        u32s(&[2 | 4, 0, 0]), vec![0xFF; 8], vec![0; 44], u32s(&[0, av]),
    ].concat();
    let effect_record = record(b"MGEF", 0, effect, &[sub(b"DATA", effect_data)]);
    let spell = record(b"SPEL", 0, 0x821, &[
        sub(b"EDID", z("FrenzySpell")),
        sub(b"SPIT", vec![0; 16]),
        sub(b"EFID", u32s(&[effect])),
        sub(b"EFIT", u32s(&[10, 0, 30, 0, av])),
    ]);
    let bytes = [
        tes4(),
        top(b"MGEF", &effect_record),
        top(b"SPEL", &spell),
        top(b"NPC_", &player),
        top(b"LVLN", &leveled),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell_record, children].concat()))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "Frenzy.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let world = World::new(&forms, &refs, Default::default());
    let mut game = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..Default::default() });
    test(&mut game, &forms, &refs);
}

fn run(game: &mut Game<'_>, body: &str) -> XVal {
    game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), Default::default())
        .unwrap_or_else(|error| panic!("{body}: {error}"))
}

fn listen(game: &mut Game<'_>, callback: &str) {
    assert_eq!(
        run(game, &format!(r#"SetFunctionValue (SetEventHandler "ITR:OnFrenzy" (Begin Function {{ref actor}}
PrintC "Frenzy %i" actor
{callback}
End))"#)),
        XVal::Num(1.0),
    );
}

#[test]
fn damage_fires_once_and_restore_rearms_the_event() {
    with_game(|game, _, _| {
        listen(game, "");
        run(game, "PlayerRef.SetAV BrainCondition 10");
        run(game, "PlayerRef.DamageAV BrainCondition 9");
        assert!(game.console_out.is_empty());
        run(game, "PlayerRef.DamageAV BrainCondition 10");
        run(game, "PlayerRef.DamageAV BrainCondition 1");
        assert_eq!(game.console_out, ["Frenzy 00000014"]);

        run(game, "PlayerRef.RestoreAV BrainCondition 10");
        run(game, "PlayerRef.SetAV BrainCondition -5");
        assert_eq!(game.console_out, ["Frenzy 00000014", "Frenzy 00000014"]);
    });
}

#[test]
fn modifier_commands_use_the_effective_value() {
    with_game(|game, _, _| {
        listen(game, "");
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        run(game, "PlayerRef.ModAV BrainCondition -11");
        run(game, "PlayerRef.ModAV BrainCondition -1");
        assert_eq!(game.console_out, ["Frenzy 00000014"]);
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        run(game, "PlayerRef.ForceAV BrainCondition 0");
        assert_eq!(game.console_out, ["Frenzy 00000014", "Frenzy 00000014"]);
    });
}

#[test]
fn combat_damage_ignores_other_actor_values_and_unhandled_crossings() {
    with_game(|game, _, _| {
        run(game, "PlayerRef.SetAV BrainCondition 10");
        let brain_hit = LimbHit { condition: BRAIN_CONDITION, health_percent: 100.0, damage: 10.0, points: true };
        assert_eq!(game.damage_limb(FormId::PLAYER_REF, brain_hit, 100.0), (0.0, true));
        listen(game, "");
        run(game, "PlayerRef.SetAV Lockpick 0");
        run(game, "PlayerRef.DamageAV PerceptionCondition 200");
        assert_eq!(game.damage_limb(FormId::PLAYER_REF, brain_hit, 100.0), (0.0, false));
        assert!(game.console_out.is_empty());

        run(game, "PlayerRef.ForceAV BrainCondition 10");
        assert_eq!(game.damage_limb(FormId::PLAYER_REF, brain_hit, 100.0), (0.0, true));
        assert_eq!(game.console_out, ["Frenzy 00000014"]);
    });
}

#[test]
fn handler_writes_cannot_recursively_fire_for_the_same_actor() {
    with_game(|game, _, _| {
        run(game, "FrenzyTarget.ForceAV BrainCondition 10");
        listen(game, r#"if eval actor == PlayerRef
    FrenzyTarget.ForceAV BrainCondition 0
endif
actor.ForceAV BrainCondition 10
actor.ForceAV BrainCondition 0"#);
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        run(game, "PlayerRef.ForceAV BrainCondition 0");
        assert_eq!(game.console_out, ["Frenzy 00000014", "Frenzy 00000301"]);
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        run(game, "PlayerRef.ForceAV BrainCondition 0");
        assert_eq!(game.console_out, ["Frenzy 00000014", "Frenzy 00000301", "Frenzy 00000014"]);
    });
}

#[test]
fn session_handoff_uses_the_loaded_brain_condition() {
    with_game(|game, forms, refs| {
        listen(game, "");
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        let positive_save = game.snapshot();
        run(game, "PlayerRef.ForceAV BrainCondition 0");
        assert_eq!(game.console_out, ["Frenzy 00000014"]);

        let world = World::restore(forms, refs, &positive_save.sim).unwrap();
        let mut reloaded = fnv_extender::restore(game.data, world, game.cfg, &positive_save).unwrap();
        reloaded.put_session(game.take_session());
        listen(&mut reloaded, "");
        run(&mut reloaded, "PlayerRef.ForceAV BrainCondition 0");
        assert_eq!(reloaded.console_out, ["Frenzy 00000014"]);
    });
}

#[test]
fn frenzy_callback_can_dispel_the_modifier_that_triggered_it() {
    with_game(|game, _, _| {
        listen(game, r#"PrintC "Before %g" (actor.GetAV BrainCondition)
actor.DispelAllSpells
PrintC "After %g" (actor.GetAV BrainCondition)"#);
        run(game, "PlayerRef.ForceAV BrainCondition 10");
        run(game, r#"SetOnActorValueChangeEventHandler 1 (Begin Function {int code, float oldValue, float newValue}
PrintC "AV %g %g %g (current %g)" code oldValue newValue (PlayerRef.GetAV BrainCondition)
End) 1 31"#);
        run(game, "PlayerRef.CastImmediateOnSelf FrenzySpell");
        assert_eq!(game.console_out, [
            "AV 31 10 0 (current 0)",
            "Frenzy 00000014",
            "Before 0",
            "AV 31 0 10 (current 10)",
            "After 10",
        ]);
        assert_eq!(run(game, "SetFunctionValue (PlayerRef.IsSpellTarget FrenzySpell)"), XVal::Num(0.0));
        assert_eq!(run(game, "SetFunctionValue (PlayerRef.GetAV BrainCondition)"), XVal::Num(10.0));
    });
}
