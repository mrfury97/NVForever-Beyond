//! Drivables 1.0.2 horse source, console, and CTDA coverage.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    cond,
    drivables::{HorseCommand, HorseState, VehicleState, VehicleType},
    Game, GameConfig, GameData,
};
use fnv_script::{
    vm::{ArgValue, Value, XVal},
    FunctionTable,
};
use fnv_sim::{FormId, FormStore, RefTable, World};

const NPC_HORSE: FormId = FormId(0x303);
const CREATURE_HORSE: FormId = FormId(0x304);
const PROP: FormId = FormId(0x305);

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    with_games(|game, _| test(game));
}

fn with_games(test: impl FnOnce(&mut Game<'_>, &mut Game<'_>)) {
    let placed = |sig: &[u8; 4], id: FormId, base, name| {
        record(
            sig,
            0,
            id.0,
            &[
                sub(b"EDID", z(name)),
                sub(b"NAME", u32s(&[base])),
                sub(b"DATA", vec![0; 24]),
            ],
        )
    };
    let leveled = |sig: &[u8; 4], id, base| {
        record(
            sig,
            0,
            id,
            &[
                sub(b"LVLD", vec![0]),
                sub(b"LVLF", vec![0]),
                sub(b"LVLO", u32s(&[1, base, 1])),
            ],
        )
    };
    let placed_refs = [
        placed(b"ACHR", NPC_HORSE, 0x811, "StableNPC"),
        placed(b"ACRE", CREATURE_HORSE, 0x812, "StableCreature"),
        placed(b"REFR", PROP, 0x800, "StableProp"),
    ]
    .concat();
    let cell_id = 0x200u32;
    let cell = record(b"CELL", 0, cell_id, &[sub(b"DATA", vec![1])]);
    let children = group(
        cell_id.to_le_bytes(),
        6,
        &group(cell_id.to_le_bytes(), 9, &placed_refs),
    );
    let bytes = [
        tes4(),
        top(
            b"NPC_",
            &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]),
        ),
        top(
            b"CREA",
            &record(b"CREA", 0, 0x802, &[sub(b"EDID", z("CreatureBase"))]),
        ),
        top(
            b"STAT",
            &record(b"STAT", 0, 0x800, &[sub(b"EDID", z("TestStatic"))]),
        ),
        top(b"LVLN", &leveled(b"LVLN", 0x811, 7)),
        top(b"LVLC", &leveled(b"LVLC", 0x812, 0x802)),
        top(
            b"CELL",
            &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat())),
        ),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "DrivablesHorses.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let fresh = || {
        fnv_extender::new_game(
            &data,
            World::new(&forms, &refs, Default::default()),
            GameConfig {
                strict: true,
                ..Default::default()
            },
        )
    };
    test(&mut fresh(), &mut fresh());
}

fn query(game: &mut Game<'_>, expression: &str, expected: XVal) {
    let source = format!("Begin Function {{}}\nSetFunctionValue ({expression})\nEnd");
    let result = game
        .run_query(&source, Default::default())
        .unwrap_or_else(|error| panic!("{expression}: {error}"));
    assert_eq!(result, expected, "{expression}");
}

fn condition(game: &mut Game<'_>, index: u16, subject: FormId, trait_index: Option<u32>) -> f64 {
    let condition = cond::parse(
        &serde_json::json!({
            "type": 0, "function": index, "comparison_value_raw": 1.0f32.to_bits(),
            "parameter1_raw": trait_index.unwrap_or(0), "parameter2_raw": 0, "run_on": 0,
        }),
        &game.data.param_types,
        &|_| None,
    )
    .unwrap();
    assert_eq!(condition.opcode(), index + 0x1000);
    if let Some(trait_index) = trait_index {
        assert!(
            matches!(condition.params.as_slice(), [ArgValue::Value(Value::Num(n))] if *n == f64::from(trait_index))
        );
    } else {
        assert!(condition.params.is_empty());
    }
    game.eval_conditions(&[condition], Some(subject), None, "Drivables horses test")[0].value
}

#[test]
fn observed_opcodes_and_zero_baselines_with_documented_invalid_results() {
    with_game(|game| {
        for (name, opcode, explicit_args, ctda) in [
            ("DrvSetHorseTack", 0x42EEu16, true, false),
            ("DrvHorseCrap", 0x42F9, true, false),
            ("DrvGetActiveHorse", 0x430D, false, false),
            ("IsStabled", 0x430E, false, true),
            ("DrvGetHorseCommand", 0x430F, false, true),
            ("DrvSetHorseCommand", 0x4310, true, false),
            ("DrvGetHorseBond", 0x4311, false, true),
            ("DrvGetHorseTrait", 0x4312, true, true),
            ("DrvGetHorseStamina", 0x4313, false, true),
            ("IsHorsePanicking", 0x4314, false, true),
            ("DrvSetHorseName", 0x4315, true, false),
            ("DrvSetHorseBond", 0x4317, true, false),
        ] {
            assert_eq!(game.data.table.by_name(name), Some(opcode));
            let row = game.data.table.get(opcode).unwrap();
            assert_eq!(row.condition_index, ctda.then_some(opcode - 0x1000));
            query(
                game,
                &format!(r#"GetCommandOpcode "{name}""#),
                XVal::Num(f64::from(opcode)),
            );
            let body = [1, 0, b'n', 1, 0, 0, 0];
            let bytes = [
                opcode.to_le_bytes().as_slice(),
                &(body.len() as u16).to_le_bytes(),
                &body,
            ]
            .concat();
            if explicit_args {
                let decoded = fnv_script::decode(&bytes, &game.data.table);
                assert_eq!(decoded.report.raw_args, 1, "{name}");
                assert_eq!(decoded.report.issues[0].kind, "native_decode_deferred");
            } else {
                let bytes = [opcode.to_le_bytes().as_slice(), &[0, 0]].concat();
                assert_eq!(
                    fnv_script::decode(&bytes, &game.data.table)
                        .report
                        .raw_total(),
                    0,
                    "{name}"
                );
            }
        }

        query(game, "DrvGetActiveHorse", XVal::Ref(0));
        query(game, "PlayerREF.IsStabled", XVal::Num(0.0));
        query(game, "StableProp.IsStabled", XVal::Num(0.0));
        for expression in [
            "StableProp.DrvGetHorseCommand",
            "StableProp.DrvGetHorseBond",
            "StableProp.DrvGetHorseTrait 1",
            "StableProp.DrvGetHorseStamina",
        ] {
            query(game, expression, XVal::Num(-1.0));
        }
        query(game, "StableProp.IsHorsePanicking", XVal::Num(0.0));
        assert_eq!(condition(game, 0x330E, PROP, None), 0.0);
    });
}

#[test]
fn leveled_horse_state_round_trips_through_source_console_and_conditions() {
    with_game(|game| {
        game.other.drivables.horses.stable.insert(
            NPC_HORSE,
            HorseState {
                player_owned: true,
                stamina: 64.0,
                traits: [1, 4, 5],
                ..Default::default()
            },
        );
        game.other.drivables.horses
            .stable
            .insert(CREATURE_HORSE, HorseState::default());
        game.other.drivables.horses
            .stable
            .insert(PROP, HorseState::default());
        game.other.drivables.horses.selected = Some(NPC_HORSE);
        game.other.drivables.horses.mounted = Some(NPC_HORSE);

        query(game, "DrvGetActiveHorse", XVal::Ref(NPC_HORSE.0));
        for (expr, expected) in [
            ("StableNPC.IsStabled", 1.0),
            ("StableCreature.IsStabled", 1.0),
            ("StableProp.IsStabled", 0.0),
            ("StableNPC.DrvGetHorseCommand", 0.0),
            ("StableNPC.DrvSetHorseCommand 1", 1.0),
            ("StableCreature.DrvSetHorseCommand 1", 1.0),
            ("StableNPC.DrvGetHorseCommand", 2.0),
            ("StableCreature.DrvGetHorseCommand", 1.0),
            ("StableCreature.DrvSetHorseCommand 3", 0.0),
            ("StableNPC.DrvGetHorseTrait 1", 4.0),
            ("StableNPC.DrvGetHorseTrait 3", -1.0),
            ("StableNPC.DrvGetHorseStamina", 64.0),
            ("StableNPC.DrvSetHorseBond 5", 0.0),
            ("DrvSetHorseTack 0 StableNPC", 1.0),
            ("DrvHorseCrap", 1.0),
            ("DrvHorseCrap StableNPC", 0.0),
            (r#"StableNPC.DrvSetHorseName "  Dusty-Rose  ""#, 1.0),
            (r#"StableCreature.DrvSetHorseName "Cloud""#, 0.0),
        ] {
            query(game, expr, XVal::Num(expected));
        }
        assert_eq!(condition(game, 0x330E, NPC_HORSE, None), 1.0);
        assert_eq!(condition(game, 0x3312, NPC_HORSE, Some(2)), 5.0);
        assert_eq!(condition(game, 0x3313, NPC_HORSE, None), 64.0);

        let horse = game.other.drivables.horses.stable.get_mut(&NPC_HORSE).unwrap();
        assert_eq!(horse.command, HorseCommand::Wait);
        assert_eq!(horse.name.as_deref(), Some("Dusty-Rose"));
        assert!(!horse.has_tack);
        assert!(std::mem::take(&mut horse.manure_queued));
        horse.panicking = true;
        horse.stamina_enabled = false;

        assert_eq!(condition(game, 0x3314, NPC_HORSE, None), 1.0);
        query(game, "StableNPC.DrvGetHorseStamina", XVal::Num(100.0));
        query(game, "DrvHorseCrap StableNPC", XVal::Num(0.0));
        game.other.drivables.horses.mounted = None;
        query(game, "StableNPC.IsHorsePanicking", XVal::Num(0.0));
        query(game, "StableNPC.DrvSetHorseTack 1", XVal::Num(1.0));
        assert!(game.other.drivables.horses.stable[&NPC_HORSE].has_tack);

        for (expr, bond) in [
            ("StableNPC.DrvSetHorseBond 125", 100.0),
            ("StableNPC.DrvSetHorseBond -2", 0.0),
        ] {
            assert_eq!(
                game.eval_console_expression(expr, Default::default())
                    .unwrap(),
                "1"
            );
            query(game, "StableNPC.DrvGetHorseBond", XVal::Num(bond));
        }
        // The in-game console sends literal words and the selected reference
        // directly to this entry point, without compiling a console unit.
        let result = fnv_game::functions::console::call_words(
            game, Some(NPC_HORSE), "DrvSetHorseBond", &["42".into()], "console",
        ).unwrap();
        assert_eq!(result.value, fnv_script::vm::Value::Num(1.0));
        query(game, "StableNPC.DrvGetHorseBond", XVal::Num(42.0));
        query(game, "StableNPC.DrvSetHorseBond 5", XVal::Num(0.0));
        query(game, "StableNPC.DrvGetHorseBond", XVal::Num(42.0));

        let variable_name = r#"string_var name
Begin Function {}
let name := "Storm"
StableNPC.DrvSetHorseName name
SetFunctionValue (1)
End"#;
        assert_eq!(
            game.run_query(variable_name, Default::default()).unwrap(),
            XVal::Num(1.0)
        );
        assert_eq!(
            game.other.drivables.horses.stable[&NPC_HORSE].name.as_deref(),
            Some("Storm")
        );
        query(game, r#"StableNPC.DrvSetHorseName """#, XVal::Num(1.0));
        assert_eq!(game.other.drivables.horses.stable[&NPC_HORSE].name, None);
    });
}

#[test]
fn horse_snapshots_survive_a_fresh_game_session_handoff() {
    with_games(|old, fresh| {
        old.other.drivables.horses.selected = Some(NPC_HORSE);
        old.other.drivables.horses.mounted = Some(NPC_HORSE);
        old.other.drivables.horses.stable.insert(
            NPC_HORSE,
            HorseState {
                player_owned: true,
                command: HorseCommand::Wait,
                name: Some("Dusty".into()),
                bond: 42.5,
                traits: [2, 4, 5],
                stamina: 61.0,
                panicking: true,
                has_tack: false,
                manure_queued: true,
                ..HorseState::default()
            },
        );
        old.other.drivables.horses
            .stable
            .insert(CREATURE_HORSE, HorseState::default());
        assert!(fresh.other.drivables.horses.stable.is_empty());
        fresh.put_session(old.take_session());
        assert!(old.other.drivables.horses.stable.is_empty());
        assert_eq!(fresh.other.drivables.horses.mounted, Some(NPC_HORSE));
        query(fresh, "DrvGetActiveHorse", XVal::Ref(NPC_HORSE.0));
        query(fresh, "StableCreature.IsStabled", XVal::Num(1.0));
        for (expression, value) in [
            ("StableNPC.IsStabled", 1.0),
            ("StableNPC.DrvGetHorseCommand", 2.0),
            ("StableNPC.DrvGetHorseBond", 42.5),
            ("StableNPC.DrvGetHorseTrait 0", 2.0),
            ("StableNPC.DrvGetHorseTrait 1", 4.0),
            ("StableNPC.DrvGetHorseTrait 2", 5.0),
            ("StableNPC.DrvGetHorseStamina", 61.0),
            ("StableNPC.IsHorsePanicking", 1.0),
        ] {
            query(fresh, expression, XVal::Num(value));
        }
        let horse = &fresh.other.drivables.horses.stable[&NPC_HORSE];
        assert_eq!(horse.name.as_deref(), Some("Dusty"));
        assert!(!horse.has_tack);
        assert!(horse.manure_queued);
    });
}

#[test]
fn dynamic_horse_state_survives_only_when_the_spawn_is_in_the_save() {
    with_games(|old, fresh| {
        let spawn = |game: &mut Game<'_>| {
            game.create_at(FormId(0x802), Some(FormId(0x200)), [0.0; 3], [0.0; 3])
                .unwrap()
        };
        let pre_spawn = old.world.snapshot();
        let horse = spawn(old);
        assert!(horse.is_dynamic());
        old.other.drivables.horses.stable.insert(
            horse,
            HorseState {
                name: Some("Dusty".into()),
                bond: 42.5,
                ..Default::default()
            },
        );
        old.other.drivables.horses.selected = Some(horse);
        old.other.drivables.horses.mounted = Some(horse);

        let post_spawn = old.world.snapshot();
        fresh.world = World::restore(fresh.world.forms, fresh.world.placed, &post_spawn).unwrap();
        fresh.put_session(old.take_session());
        query(fresh, "DrvGetActiveHorse", XVal::Ref(horse.0));
        assert_eq!(fresh.other.drivables.horses.mounted, Some(horse));
        let state = &fresh.other.drivables.horses.stable[&horse];
        assert_eq!(state.name.as_deref(), Some("Dusty"));
        assert_eq!(state.bond, 42.5);

        old.world = World::restore(old.world.forms, old.world.placed, &pre_spawn).unwrap();
        old.put_session(fresh.take_session());
        assert!(old.world.peek(horse).is_none());
        assert_eq!(spawn(old), horse);
        assert!(!old.other.drivables.horses.stable.contains_key(&horse));
        assert_eq!(old.other.drivables.horses.selected, None);
        assert_eq!(old.other.drivables.horses.mounted, None);
        query(old, "DrvGetActiveHorse", XVal::Ref(0));
        assert_eq!(condition(old, 0x3311, horse, None), -1.0);
    });
}

#[test]
fn horse_mounts_share_game_other_drivables_with_status_queries() {
    with_game(|game| {
        game.other.drivables.horses.stable.insert(
            NPC_HORSE,
            HorseState {
                panicking: true,
                ..Default::default()
            },
        );
        game.other.drivables.references.insert(
            NPC_HORSE,
            VehicleState {
                vehicle_type: VehicleType::LivingMount,
                driver: Some(FormId::PLAYER_REF),
                ..Default::default()
            },
        );
        query(game, "PlayerREF.IsRiding", XVal::Num(1.0));
        query(game, "DrvGetPlayerVehicle", XVal::Ref(NPC_HORSE.0));
        query(game, "StableNPC.IsHorsePanicking", XVal::Num(1.0));
        game.other.drivables.horses.stable.get_mut(&NPC_HORSE).unwrap().panicking = false;
        query(game, "DrvHorseCrap", XVal::Num(1.0));
        assert!(game.other.drivables.horses.stable[&NPC_HORSE].manure_queued);
    });
}
