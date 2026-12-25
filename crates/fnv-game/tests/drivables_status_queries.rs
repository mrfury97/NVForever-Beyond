//! Compile and run the Drivables status commands through their source and CTDA paths.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{cond, drivables::{VehicleDefinition, VehicleState, VehicleType}, Game, GameConfig, GameData};
use fnv_script::{vm::{ArgValue, Value, XVal}, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

const CAR: FormId = FormId(0x301);
const HORSE: FormId = FormId(0x302);
const NPC: FormId = FormId(0x303);
const CREATURE: FormId = FormId(0x304);
const PROP: FormId = FormId(0x305);

const COMMANDS: [(&str, u16, &str, XVal, bool); 20] = [
    ("DrvGetPlayerVehicle", 0x42E3, "DrvGetPlayerVehicle", XVal::Ref(0), false),
    ("DrvGetVehicleHealth", 0x42E4, "DrvGetVehicleHealth ConditionProp", XVal::Num(-1.0), false),
    ("DrvGetFuel", 0x42E5, "DrvGetFuel ConditionProp", XVal::Num(-1.0), false),
    ("DrvHasVehicleFault", 0x42F3, "DrvHasVehicleFault ConditionProp", XVal::Num(0.0), false),
    ("IsDriving", 0x42FA, "PlayerREF.IsDriving", XVal::Num(0.0), true),
    ("IsRiding", 0x42FB, "PlayerREF.IsRiding", XVal::Num(0.0), true),
    ("DrvGetActorVehicle", 0x42FC, "PlayerREF.DrvGetActorVehicle", XVal::Ref(0), false),
    ("DrvGetVehicleDriver", 0x42FD, "ConditionProp.DrvGetVehicleDriver", XVal::Ref(0), false),
    ("IsPassenger", 0x42FE, "PlayerREF.IsPassenger", XVal::Num(0.0), true),
    ("IsInVehicle", 0x42FF, "PlayerREF.IsInVehicle ConditionProp", XVal::Num(0.0), true),
    ("DrvGetVehicleType", 0x4301, "ConditionProp.DrvGetVehicleType", XVal::Num(0.0), true),
    ("DrvGetPassengerCount", 0x4302, "ConditionProp.DrvGetPassengerCount", XVal::Num(0.0), true),
    ("DrvGetPassenger", 0x4303, "ConditionProp.DrvGetPassenger 1", XVal::Ref(0), false),
    ("DrvGetVehicleSpeed", 0x4304, "ConditionProp.DrvGetVehicleSpeed", XVal::Num(-1.0), true),
    ("IsEngineRunning", 0x4305, "ConditionProp.IsEngineRunning", XVal::Num(0.0), true),
    ("IsVehicleLocked", 0x4306, "ConditionProp.IsVehicleLocked", XVal::Num(0.0), true),
    ("IsVehicleOccupied", 0x4307, "ConditionProp.IsVehicleOccupied", XVal::Num(0.0), true),
    ("IsVehicleWrecked", 0x4308, "ConditionProp.IsVehicleWrecked", XVal::Num(0.0), true),
    ("DrvGetVehicleCondition", 0x4309, "ConditionProp.DrvGetVehicleCondition", XVal::Num(-1.0), true),
    ("DrvGetFuelCapacity", 0x430A, "ConditionProp.DrvGetFuelCapacity", XVal::Num(-1.0), true),
];

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let placed = |sig: &[u8; 4], id: FormId, base, name| {
        record(sig, 0, id.0, &[sub(b"EDID", z(name)), sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])])
    };
    let leveled = |sig: &[u8; 4], id, base| {
        record(sig, 0, id, &[
            sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", u32s(&[1, base, 1])),
        ])
    };
    let placed_refs = [
        placed(b"REFR", CAR, 0x800, "TestCar"),
        placed(b"REFR", HORSE, 0x800, "TestHorse"),
        placed(b"ACHR", NPC, 0x811, "TestLeveledNPC"),
        placed(b"ACRE", CREATURE, 0x812, "TestLeveledCreature"),
        placed(b"REFR", PROP, 0x800, "ConditionProp"),
    ].concat();
    let cell_id = 0x200u32;
    let cell = record(b"CELL", 0, cell_id, &[sub(b"DATA", vec![1])]);
    let children = group(cell_id.to_le_bytes(), 6, &group(cell_id.to_le_bytes(), 9, &placed_refs));
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"CREA", &record(b"CREA", 0, 0x802, &[sub(b"EDID", z("CreatureBase"))])),
        top(b"STAT", &record(b"STAT", 0, 0x800, &[sub(b"EDID", z("TestStatic"))])),
        top(b"LVLN", &leveled(b"LVLN", 0x811, 7)),
        top(b"LVLC", &leveled(b"LVLC", 0x812, 0x802)),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "DrivablesStatus.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    test(&mut game);
}

fn query(game: &mut Game<'_>, expression: &str, expected: XVal) {
    let result = game.run_query(&format!("Begin Function {{}}
SetFunctionValue ({expression})
End"), Default::default())
        .unwrap_or_else(|error| panic!("{expression}: {error}"));
    assert_eq!(result, expected, "{expression}");
}

fn condition(game: &mut Game<'_>, opcode: u16, subject: FormId, vehicle: Option<FormId>) -> f64 {
    let condition = cond::parse(&serde_json::json!({
        "type": 0, "function": opcode - 0x1000, "comparison_value_raw": 1.0f32.to_bits(),
        "parameter1_raw": vehicle.map_or(0, |_| 0x1900), "parameter2_raw": 0, "run_on": 0,
    }), &game.data.param_types, &|raw| vehicle.filter(|_| raw == 0x1900).map(|id| id.0)).unwrap();
    assert_eq!(condition.opcode(), opcode);
    if let Some(vehicle) = vehicle {
        assert!(matches!(condition.params.as_slice(), [ArgValue::Value(Value::Ref(id))] if *id == vehicle.0));
    } else {
        assert!(condition.params.is_empty());
    }
    game.eval_conditions(&[condition], Some(subject), None, "Drivables status test")[0].value
}

#[test]
fn all_20_observed_opcodes_and_documented_or_probed_non_vehicle_defaults() {
    with_game(|game| {
        for (name, opcode, source, expected, supports_condition) in COMMANDS {
            assert_eq!(game.data.table.by_name(name), Some(opcode));
            assert_eq!(game.data.table.get(opcode).unwrap().condition_index, supports_condition.then_some(opcode - 0x1000));
            query(game, &format!(r#"GetCommandOpcode "{name}""#), XVal::Num(f64::from(opcode)));
            query(game, source, expected.clone());
            if let (true, XVal::Num(expected)) = (supports_condition, expected) {
                let actor = source.starts_with("PlayerREF.");
                let argument = (name == "IsInVehicle").then_some(PROP);
                assert_eq!(condition(game, opcode, if actor { FormId::PLAYER_REF } else { PROP }, argument), expected, "{name}");
            }
        }
        for (call, expected) in [("DrvGetFuel", -1.0), ("DrvGetVehicleHealth", -1.0), ("DrvHasVehicleFault", 0.0)] {
            query(game, call, XVal::Num(expected));
        }
    });
}

#[test]
fn populated_status_reports_occupants_and_exact_telemetry() {
    with_game(|game| {
        game.other.drivables.references.insert(CAR, VehicleState {
            vehicle_type: VehicleType::Road,
            driver: Some(FormId::PLAYER_REF),
            passengers: [(2, NPC)].into_iter().collect(),
            speed_mps: Some(12.5),
            health: Some(63.5),
            condition_percent: Some(64),
            fuel_litres: Some(7.25),
            fuel_capacity_litres: Some(25.0),
            engine_running: true,
            locked: true,
            wrecked: true,
            fault: Some("engine".into()),
            ..Default::default()
        });
        game.other.drivables.references.insert(HORSE, VehicleState {
            vehicle_type: VehicleType::LivingMount,
            driver: Some(CREATURE),
            engine_running: true,
            ..Default::default()
        });
        for (source, expected) in [
            ("DrvGetPlayerVehicle", CAR),
            ("PlayerREF.DrvGetActorVehicle", CAR),
            ("TestLeveledNPC.DrvGetActorVehicle", CAR),
            ("TestLeveledCreature.DrvGetActorVehicle", HORSE),
            ("TestCar.DrvGetVehicleDriver", FormId::PLAYER_REF),
            ("TestHorse.DrvGetVehicleDriver", CREATURE),
            ("TestCar.DrvGetPassenger 2", NPC),
            ("TestCar.DrvGetPassenger 0", FormId(0)),
            ("TestCar.DrvGetPassenger 1", FormId(0)),
        ] {
            query(game, source, XVal::Ref(expected.0));
        }
        for (source, expected) in [
            ("PlayerREF.IsDriving", 1.0),
            ("PlayerREF.IsRiding", 0.0),
            ("PlayerREF.IsPassenger", 0.0),
            ("TestLeveledNPC.IsPassenger", 1.0),
            ("TestLeveledNPC.IsInVehicle TestCar", 1.0),
            ("TestLeveledNPC.IsInVehicle TestHorse", 0.0),
            ("TestLeveledNPC.IsDriving", 0.0),
            ("TestLeveledCreature.IsDriving", 0.0),
            ("TestLeveledCreature.IsRiding", 1.0),
            ("TestLeveledCreature.IsInVehicle TestHorse", 1.0),
            ("TestCar.DrvGetPassengerCount", 1.0),
            ("TestCar.DrvGetVehicleType", 1.0),
            ("TestCar.DrvGetVehicleSpeed", 12.5),
            ("TestCar.IsEngineRunning", 1.0),
            ("TestHorse.IsEngineRunning", 0.0),
            ("TestCar.IsVehicleLocked", 1.0),
            ("TestCar.IsVehicleOccupied", 1.0),
            ("TestCar.IsVehicleWrecked", 1.0),
            ("DrvGetVehicleHealth TestCar", 63.5),
            ("TestCar.DrvGetVehicleHealth", 63.5),
            ("TestCar.DrvGetVehicleCondition", 64.0),
            ("DrvGetFuel TestCar", 7.25),
            ("TestCar.DrvGetFuel", 7.25),
            ("TestCar.DrvGetFuelCapacity", 25.0),
            ("DrvHasVehicleFault TestCar", 1.0),
            ("TestCar.DrvHasVehicleFault", 1.0),
            ("DrvGetFuel", -1.0),
            ("DrvGetVehicleHealth", -1.0),
            ("DrvHasVehicleFault", 0.0),
            ("TestHorse.DrvGetFuelCapacity", -1.0),
        ] {
            query(game, source, XVal::Num(expected));
        }
        assert_eq!(condition(game, 0x42FF, NPC, Some(CAR)), 1.0);
        assert_eq!(condition(game, 0x42FF, NPC, Some(HORSE)), 0.0);
        assert_eq!(condition(game, 0x42FB, CREATURE, None), 1.0);
        assert_eq!(condition(game, 0x4304, CAR, None), 12.5);
        assert_eq!(condition(game, 0x4309, CAR, None), 64.0);

        let car = game.other.drivables.references.get_mut(&CAR).unwrap();
        car.driver = None;
        car.speed_mps = Some(0.0);
        query(game, "TestCar.IsVehicleOccupied", XVal::Num(1.0));
        query(game, "TestCar.DrvGetVehicleDriver", XVal::Ref(0));
        query(game, "TestCar.DrvGetVehicleSpeed", XVal::Num(0.0));
        query(game, "DrvGetPlayerVehicle", XVal::Ref(0));
        game.other.drivables.references.remove(&CAR);
        query(game, "TestLeveledNPC.IsInVehicle TestCar", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleSpeed", XVal::Num(-1.0));
    });
}

#[test]
fn native_arguments_are_deferred_with_source_and_ctda_still_available() {
    with_game(|game| {
        for (opcode, body) in [
            (0x42E4u16, &[0, 0][..]),
            (0x42E5, &[0, 0]),
            (0x42F3, &[0, 0]),
            (0x42FC, &[]),
            (0x42FF, &[1, 0, b'r', 1, 0]),
            (0x4303, &[1, 0, b'n', 1, 0, 0, 0]),
        ] {
            let bytes = [opcode.to_le_bytes().as_slice(), &(body.len() as u16).to_le_bytes(), body].concat();
            let decoded = fnv_script::decode(&bytes, &game.data.table);
            assert_eq!(decoded.report.raw_args, 1);
            assert_eq!(decoded.report.issues[0].kind, "native_decode_deferred");
            assert!(matches!(&decoded.program.top[..], [fnv_script::Stmt::Call { call }]
                if call.args == [fnv_script::Arg::Raw(body.to_vec())]));
        }

        game.other.drivables.references.insert(CAR, VehicleState {
            driver: Some(FormId::PLAYER_REF),
            fuel_litres: Some(13.0),
            ..Default::default()
        });
        let session = game.take_session();
        query(game, "DrvGetFuel TestCar", XVal::Num(-1.0));
        game.put_session(session);
        query(game, "DrvGetFuel TestCar", XVal::Num(13.0));
        query(game, "PlayerREF.IsInVehicle TestCar", XVal::Num(1.0));
        assert_eq!(condition(game, 0x4307, CAR, None), 1.0);
        assert_eq!(condition(game, 0x42FF, FormId::PLAYER_REF, Some(CAR)), 1.0);
    });
}

#[test]
fn eligibility_and_status_queries_share_single_other_drivables_store() {
    with_game(|game| {
        game.other.drivables.definitions.insert(
            FormId(0x800),
            VehicleDefinition {
                pack: "testpack".into(),
                id: "coupe".into(),
                template: None,
                living_mount: false,
            },
        );
        // Baseline: registered vehicle is usable and reports clear status.
        query(game, "TestCar.IsDrivable", XVal::Num(1.0));
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(1.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.IsVehicleLocked", XVal::Num(0.0));
        query(game, "TestCar.DrvHasVehicleFault", XVal::Num(0.0));
        query(game, "TestCar.IsVehicleWrecked", XVal::Num(0.0));
        query(game, "TestCar.IsVehicleOccupied", XVal::Num(0.0));

        // Shared locked flag: observed by both #5738 (code 8 = Locked) and #5754.
        game.other.drivables.references.insert(CAR, VehicleState {
            locked: true,
            ..Default::default()
        });
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(8.0));
        query(game, "TestCar.IsVehicleLocked", XVal::Num(1.0));

        // Shared fault field: observed by both #5738 (code 7 = Fault) and #5754.
        game.other.drivables.references.insert(CAR, VehicleState {
            fault: Some("battery".into()),
            ..Default::default()
        });
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(7.0));
        query(game, "TestCar.DrvHasVehicleFault", XVal::Num(1.0));

        // Shared wrecked flag: observed by both #5738 (code 3 = DeadOrWrecked) and #5754.
        game.other.drivables.references.insert(CAR, VehicleState {
            wrecked: true,
            ..Default::default()
        });
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(3.0));
        query(game, "TestCar.IsVehicleWrecked", XVal::Num(1.0));

        // Shared driver field: observed by both #5738 (code 4 = Occupied) and #5754.
        game.other.drivables.references.insert(CAR, VehicleState {
            driver: Some(NPC),
            ..Default::default()
        });
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(4.0));
        query(game, "TestCar.DrvGetVehicleDriver", XVal::Ref(NPC.0));
        query(game, "TestCar.IsVehicleOccupied", XVal::Num(1.0));

        // Shared passengers map: observed by both #5738 (code 4 = Occupied, code 5 = AlreadyAboard) and #5754.
        game.other.drivables.references.insert(CAR, VehicleState {
            passengers: [(1, NPC)].into_iter().collect(),
            ..Default::default()
        });
        query(game, "TestCar.CanUseVehicle PlayerREF", XVal::Num(0.0));
        query(game, "TestCar.DrvGetVehicleUseFailure PlayerREF", XVal::Num(4.0));
        query(game, "TestCar.IsVehicleOccupied", XVal::Num(1.0));
        query(game, "TestCar.DrvGetPassengerCount", XVal::Num(1.0));
        query(game, "TestCar.DrvGetPassenger 1", XVal::Ref(NPC.0));
        query(game, "TestLeveledNPC.IsInVehicle TestCar", XVal::Num(1.0));
    });
}
