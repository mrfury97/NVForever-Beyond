//! Drivables lifecycle commands through the script compiler and the session host.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{cond, drivables::VehicleSpec, Game, GameConfig, GameData};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

const CAR: FormId = FormId(0x301);
const HORSE: FormId = FormId(0x302);
const NPC: FormId = FormId(0x303);
const CREATURE: FormId = FormId(0x304);
const PROP: FormId = FormId(0x305);
const BASE: FormId = FormId(0x800);
const COMPONENT: FormId = FormId(0x805);
const PLAYER: FormId = FormId::PLAYER_REF;

const COMMANDS: [(&str, u16); 13] = [
    ("DrvRepairVehicle", 0x42E1),
    ("DrvRefuel", 0x42E2),
    ("DrvSetFuel", 0x42E6),
    ("DrvSpawnVehicle", 0x42E7),
    ("DrvMount", 0x42E8),
    ("DrvDismount", 0x42E9),
    ("DrvRecoverVehicle", 0x42EA),
    ("DrvDamageVehicle", 0x42EB),
    ("DrvPopTyre", 0x42EC),
    ("DrvSetVehicleLocked", 0x42ED),
    ("DrvSetVehicleFault", 0x42F2),
    ("DrvSetVehicleRestoration", 0x42F4),
    ("DrvRestoreVehicle", 0x42F5),
];

fn with_game(test: impl for<'a> FnOnce(&mut Game<'a>, &'a FormStore, &'a RefTable)) {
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
    struct NoNames;
    impl fnv_script::compile::Env for NoNames {
        fn form(&self, _: &str) -> Option<fnv_script::compile::FormInfo> { None }
        fn info(&self, _: u32) -> Option<fnv_script::compile::FormInfo> { None }
        fn editor_id(&self, _: u32) -> Option<String> { None }
        fn local_form(&self, _: u32) -> Option<u32> { None }
        fn script_vars(&self, _: u32) -> Option<Vec<fnv_script::VarDecl>> { None }
    }
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let functions = schemas.join("script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let handler = fnv_script::compile::compile(
        "scn ReloadHandler\nBegin Function {}\nEnd\n",
        &table,
        &NoNames,
        None,
    );
    assert!(handler.errors().next().is_none(), "{:?}", handler.diags);
    let mut handler_record = unit(0, &handler.bytes, &[], &[]);
    handler_record.push(sub(b"EDID", z("ReloadHandler")));
    let bytes = [
        tes4(),
        top(b"SCPT", &record(b"SCPT", 0, 0x810, &handler_record)),
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"CREA", &record(b"CREA", 0, 0x802, &[sub(b"EDID", z("CreatureBase"))])),
        top(b"MISC", &record(b"MISC", 0, COMPONENT.0, &[sub(b"EDID", z("TestComponent"))])),
        top(b"STAT", &record(b"STAT", 0, 0x800, &[sub(b"EDID", z("TestStatic"))])),
        top(b"LVLN", &leveled(b"LVLN", 0x811, 7)),
        top(b"LVLC", &leveled(b"LVLC", 0x812, 0x802)),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "DrivablesLifecycle.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(cell_id));
    game.set_loaded([FormId(cell_id)].into_iter().collect());
    assert!(game.other.drivables.register_base(BASE, VehicleSpec {
        max_health: 100.0, fuel_capacity: Some(20.0), tyre_count: 4,
    }));
    test(&mut game, &forms, &refs);
}


fn run(game: &mut Game<'_>, body: &str) -> XVal {
    game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), Default::default())
        .unwrap_or_else(|error| panic!("{body}: {error}"))
}

fn query(game: &mut Game<'_>, call: &str) -> XVal {
    run(game, &format!("SetFunctionValue ({call})"))
}

fn result(game: &mut Game<'_>, call: &str, expected: f64) {
    assert_eq!(query(game, call), XVal::Num(expected), "{call}");
}

#[test]
fn observed_opcodes_and_typed_spawn_are_available_in_source() {
    with_game(|game, _, _| {
        for (name, opcode) in COMMANDS {
            assert_eq!(game.data.table.by_name(name), Some(opcode));
            assert!(game.data.table.get(opcode).unwrap().condition_index.is_none());
            result(game, &format!(r#"GetCommandOpcode "{name}""#), f64::from(opcode));
        }
        assert_eq!(query(game, "DrvSpawnVehicle TestComponent"), XVal::Ref(0));
        assert_eq!(query(game, "DrvSpawnVehicle TestCar"), XVal::Ref(0));
        game.world.get(PROP).unwrap().pos = [12.0, 13.0, 0.0];
        game.world.get(PROP).unwrap().rot[2] = 1.5;
        let spawned = run(game, "ref vehicle\nlet vehicle := DrvSpawnVehicle TestStatic ConditionProp\nSetFunctionValue vehicle");
        let XVal::Ref(vehicle) = spawned else { panic!("spawn did not return a reference: {spawned:?}") };
        let vehicle = FormId(vehicle);
        assert!(vehicle.is_dynamic());
        let reference = game.world.peek(vehicle).unwrap();
        assert_eq!(reference.base, BASE);
        assert_eq!(reference.pos, [12.0, 13.0, 0.0]);
        assert_eq!(reference.rot[2], 1.5);
        assert_eq!(game.other.drivables.vehicle(vehicle).unwrap().fuel_litres, Some(20.0));

        let caller = query(game, "ConditionProp.DrvSpawnVehicle TestStatic");
        let XVal::Ref(caller) = caller else { panic!("missing caller-anchored spawn") };
        assert_eq!(game.world.peek(FormId(caller)).unwrap().pos, [12.0, 13.0, 0.0]);
        let default = query(game, "DrvSpawnVehicle TestStatic");
        let XVal::Ref(default) = default else { panic!("missing player-anchored spawn") };
        assert_eq!(game.world.peek(FormId(default)).unwrap().pos, game.world.peek(PLAYER).unwrap().pos);
    });
}

#[test]
fn fuel_damage_repair_recovery_and_regulated_service() {
    with_game(|game, _, _| {
        result(game, "DrvRefuel", 0.0);
        result(game, "TestCar.DrvSetFuel -4", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fuel_litres, Some(0.0));
        result(game, "DrvSetFuel 99 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fuel_litres, Some(20.0));
        result(game, "DrvSetFuel 2.5 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fuel_litres, Some(2.5));

        let condition = cond::parse(&serde_json::json!({
            "type": 0, "function": 0x32E2, "comparison_value_raw": 1.0f32.to_bits(),
            "parameter1_raw": 0, "parameter2_raw": 0, "run_on": 0,
        }), &game.data.param_types, &|_| None).unwrap();
        assert_eq!(game.eval_conditions(&[condition], Some(CAR), None, "lifecycle is script-only")[0].value, 0.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fuel_litres, Some(2.5));

        result(game, "TestCar.DrvDamageVehicle -20", 0.0);
        result(game, "DrvDamageVehicle 17.5 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().health, Some(82.5));
        result(game, "TestCar.DrvPopTyre 2", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().punctured, [2].into_iter().collect());
        result(game, "DrvPopTyre 6 TestCar", 0.0);
        result(game, "DrvPopTyre -1 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().punctured, [0, 1, 2, 3].into_iter().collect());

        assert!(game.other.drivables.set_restrictions(CAR, true, true));
        result(game, "DrvRefuel TestCar", 0.0);
        result(game, "TestCar.DrvRepairVehicle", 0.0);
        game.world.get(CAR).unwrap().pos = [50.0, 0.0, 0.0];
        result(game, "DrvRecoverVehicle TestCar", 0.0);
        assert_eq!(game.world.peek(CAR).unwrap().pos, [50.0, 0.0, 0.0]);

        assert!(game.other.drivables.set_restrictions(CAR, false, false));
        result(game, "DrvRefuel TestCar", 1.0);
        result(game, "TestCar.DrvRepairVehicle", 1.0);
        result(game, "TestCar.DrvRecoverVehicle", 1.0);
        let status = game.other.drivables.vehicle(CAR).unwrap();
        assert_eq!(status.fuel_litres, Some(20.0));
        assert_eq!(status.health, Some(100.0));
        assert!(status.punctured.is_empty());
        assert_eq!(game.world.peek(CAR).unwrap().pos, [0.0; 3]);
    });
}

#[test]
fn restoration_requires_access_skill_and_one_component() {
    with_game(|game, _, _| {
        result(game, r#"DrvSetVehicleFault "Needs a component" TestCar"#, 1.0);
        result(game, "DrvSetVehicleRestoration TestStatic 50 TestCar", 0.0);
        result(game, "DrvSetVehicleRestoration TestComponent 101 TestCar", 0.0);
        result(game, "DrvSetVehicleRestoration TestComponent 50 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fault.as_deref(), Some("Needs a component"));
        result(game, "DrvMount TestCar", 0.0);
        result(game, "DrvRestoreVehicle TestCar", 0.0);

        game.world.add_item(PLAYER, COMPONENT, 2).unwrap();
        run(game, "PlayerREF.SetAV Repair 10");
        result(game, "TestCar.DrvRestoreVehicle", 0.0);
        run(game, "PlayerREF.SetAV Repair 65");
        result(game, "DrvSetVehicleLocked 2 TestCar", 0.0);
        result(game, "DrvSetVehicleLocked 1 TestCar", 1.0);
        result(game, "DrvRestoreVehicle TestCar", 0.0);
        result(game, "TestCar.DrvSetVehicleLocked 0", 1.0);
        game.world.get(CAR).unwrap().pos = [512.0, 0.0, 0.0];
        result(game, "DrvRestoreVehicle TestCar", 0.0);
        game.world.get(CAR).unwrap().pos = [16.0, 0.0, 0.0];
        assert_eq!(game.world.peek(PLAYER).unwrap().inventory.as_ref().unwrap().count(COMPONENT), 2);

        result(game, "DrvRestoreVehicle TestCar", 1.0);
        assert_eq!(game.world.peek(PLAYER).unwrap().inventory.as_ref().unwrap().count(COMPONENT), 1);
        assert!(game.other.drivables.vehicle(CAR).unwrap().fault.is_none());
        result(game, "DrvRestoreVehicle TestCar", 0.0);
        result(game, r#"TestCar.DrvSetVehicleFault "Fault""#, 1.0);
        result(game, r#"TestCar.DrvSetVehicleFault """#, 1.0);
        assert!(game.other.drivables.vehicle(CAR).unwrap().fault.is_none());
    });
}

#[test]
fn seats_and_wreck_events_follow_committed_transitions_once() {
    with_game(|game, _, _| {
        for (event, label) in [("Drv:OnMount", "Mount"), ("Drv:OnDismount", "Dismount")] {
            assert_eq!(run(game, &format!(r#"SetFunctionValue (SetEventHandler "{event}" (Begin Function {{ref vehicle, ref actor}}
PrintC "{label} %i %i" vehicle actor
End))"#)), XVal::Num(1.0));
        }
        assert_eq!(run(game, r#"SetFunctionValue (SetEventHandler "Drv:OnVehicleWrecked" (Begin Function {ref vehicle}
PrintC "Wreck %i" vehicle
End))"#), XVal::Num(1.0));

        result(game, "DrvDismount", 0.0);
        result(game, "TestCar.DrvMount", 1.0);
        result(game, "DrvMount TestHorse", 0.0);
        result(game, "DrvDismount", 1.0);
        assert!(game.mount_drivable_actor(CAR, NPC));
        assert!(!game.mount_drivable_actor(HORSE, NPC));
        assert!(!game.mount_drivable_actor(HORSE, PROP));
        assert!(game.mount_drivable_actor(HORSE, CREATURE));
        assert_eq!(game.other.drivables.vehicle(HORSE).unwrap().driver, Some(CREATURE));
        assert!(game.dismount_drivable_actor(CREATURE));

        result(game, "DrvDamageVehicle 999 TestCar", 1.0);
        let status = game.other.drivables.vehicle(CAR).unwrap();
        assert!(status.wrecked);
        assert_eq!(status.health, Some(0.0));
        assert_eq!(status.driver, None);
        result(game, "DrvDamageVehicle 20 TestCar", 0.0);
        result(game, "DrvMount TestCar", 0.0);
        assert_eq!(game.console_out, [
            "Mount 00000301 00000014", "Dismount 00000301 00000014",
            "Mount 00000301 00000303", "Mount 00000302 00000304",
            "Dismount 00000302 00000304", "Dismount 00000301 00000303",
            "Wreck 00000301",
        ]);
        result(game, "DrvRepairVehicle TestCar", 1.0);
        assert!(!game.other.drivables.vehicle(CAR).unwrap().wrecked);
        result(game, "DrvMount TestCar", 1.0);
        assert_eq!(game.console_out.last().unwrap(), "Mount 00000301 00000014");
    });
}

#[test]
fn native_arguments_are_deferred_while_source_and_console_calls_succeed() {
    with_game(|game, _, _| {
        for (name, opcode) in COMMANDS {
            let fault = opcode == 0x42F2;
            let body: &[u8] = if fault {
                // This formerly decoded as one length-prefixed string.
                &[1, 0, 3, 0, b'O', b'l', b'd']
            } else {
                &[]
            };
            let bytes = [opcode.to_le_bytes().as_slice(), &(body.len() as u16).to_le_bytes(), body].concat();
            let decoded = fnv_script::decode(&bytes, &game.data.table);
            if name == "DrvDismount" {
                assert_eq!(decoded.report.raw_total(), 0);
                assert!(decoded.report.issues.is_empty());
            } else {
                assert_eq!(decoded.report.raw_args, 1, "{name}");
                assert_eq!(decoded.report.issues[0].kind, "native_decode_deferred");
                assert!(matches!(&decoded.program.top[..], [fnv_script::Stmt::Call { call }]
                    if call.opcode == opcode && call.args == [fnv_script::Arg::Raw(body.to_vec())]));
            }
        }
        let fault = game.data.table.get(0x42F2).unwrap();
        assert_eq!(fault.encoding_source, fnv_script::table::EncodingSource::Default);
        result(game, "DrvSetFuel 8.5 TestCar", 1.0);
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fuel_litres, Some(8.5));

        let source = r#"string_var reason
let reason := "Needs service"
TestCar.DrvSetVehicleFault reason
SetFunctionValue (1)"#;
        assert_eq!(run(game, source), XVal::Num(1.0));
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fault.as_deref(), Some("Needs service"));
        let console = game.run_console_line(r#"TestCar.DrvSetVehicleFault "Inspection""#, Default::default()).unwrap();
        assert_eq!(console.value.as_deref(), Some("1"));
        assert_eq!(game.other.drivables.vehicle(CAR).unwrap().fault.as_deref(), Some("Inspection"));
    });
}

#[test]
fn reload_preserves_vehicle_state_and_flushes_named_drivables_handlers() {
    with_game(|game, forms, refs| {
        let events = ["Drv:OnMount", "Drv:OnDismount", "Drv:OnVehicleWrecked", "OtherEvent"];
        for event in events {
            result(game, &format!(r#"SetEventHandler "{event}" ReloadHandler"#), 1.0);
            assert_eq!(game.dispatch_event(event, vec![], None), 1);
        }
        let vehicle = spawn_vehicle(game);
        let driver = spawn_ref(game, FormId(7));
        assert!(game.mount_drivable_actor(vehicle, driver));
        result(game, "DrvMount TestCar", 1.0);
        result(game, "DrvSetFuel 8.5 TestCar", 1.0);
        result(game, "DrvDamageVehicle 17.5 TestCar", 1.0);

        let world = World::restore(forms, refs, &game.world.snapshot()).unwrap();
        let mut reloaded = fnv_extender::new_game(game.data, world, game.cfg);
        reloaded.put_session(game.take_session());
        assert_eq!(reloaded.other.drivables.vehicle(vehicle).unwrap().driver, Some(driver));
        let state = reloaded.other.drivables.vehicle(CAR).unwrap();
        assert_eq!(state.fuel_litres, Some(8.5));
        assert_eq!(state.health, Some(82.5));
        assert_eq!(state.driver, Some(PLAYER));
        for event in &events[..3] {
            assert_eq!(reloaded.dispatch_event(event, vec![], None), 0, "{event}");
        }
        assert_eq!(reloaded.dispatch_event("OtherEvent", vec![], None), 1);

        assert_eq!(query(&mut reloaded, "DrvDismount"), XVal::Num(1.0));
        assert_eq!(reloaded.other.drivables.vehicle(CAR).unwrap().driver, None);
        assert!(matches!(query(&mut reloaded, "DrvSpawnVehicle TestStatic TestCar"), XVal::Ref(id) if FormId(id).is_dynamic()));
    });
}

fn spawn_vehicle(game: &mut Game<'_>) -> FormId {
    let spawned = query(game, "DrvSpawnVehicle TestStatic TestCar");
    let XVal::Ref(id) = spawned else { panic!("expected a vehicle reference: {spawned:?}") };
    let vehicle = FormId(id);
    assert!(vehicle.is_dynamic());
    vehicle
}

fn spawn_ref(game: &mut Game<'_>, base: FormId) -> FormId {
    game.create_at(base, Some(FormId(0x200)), [0.0; 3], [0.0; 3]).unwrap()
}

#[test]
fn pre_spawn_reload_releases_missing_vehicles_and_drivers_before_id_reuse() {
    with_game(|game, forms, refs| {
        let pre_spawn = game.world.snapshot();
        let vehicle = spawn_vehicle(game);
        let driver = spawn_ref(game, FormId(7));
        assert!(game.mount_drivable_actor(vehicle, PLAYER));
        assert!(game.mount_drivable_actor(CAR, driver));
        game.other.drivables.set_restrictions(vehicle, true, true);

        let world = World::restore(forms, refs, &pre_spawn).unwrap();
        let mut reloaded = fnv_extender::new_game(game.data, world, game.cfg);
        reloaded.put_session(game.take_session());
        assert!(reloaded.other.drivables.vehicle(vehicle).is_none());
        assert_eq!(reloaded.other.drivables.vehicle(CAR).unwrap().driver, None);
        result(&mut reloaded, "DrvDismount", 0.0);
        result(&mut reloaded, "DrvMount TestCar", 1.0);

        // Reuse the IDs through ordinary reference creation, which does not
        // reset a vehicle record the way DrvSpawnVehicle does.
        assert_eq!(spawn_ref(&mut reloaded, BASE), vehicle);
        assert_eq!(spawn_ref(&mut reloaded, FormId(7)), driver);
        assert!(reloaded.mount_drivable_actor(vehicle, driver));
        let state = reloaded.other.drivables.vehicle(vehicle).unwrap();
        assert!(!state.service_restricted && !state.recovery_restricted);
        assert_eq!(state.driver, Some(driver));
    });
}

#[test]
fn lifecycle_writers_share_game_other_drivables_with_status_queries() {
    with_game(|game, _, _| {
        result(game, "DrvSetFuel 7.5 TestCar", 1.0);
        result(game, "DrvGetFuel TestCar", 7.5);
        result(game, "TestCar.DrvGetFuelCapacity", 20.0);

        result(game, "DrvDamageVehicle 25 TestCar", 1.0);
        result(game, "DrvGetVehicleHealth TestCar", 75.0);
        result(game, "TestCar.DrvGetVehicleCondition", 75.0);
        result(game, "TestCar.IsVehicleWrecked", 0.0);

        result(game, r#"DrvSetVehicleFault "Starter" TestCar"#, 1.0);
        result(game, "DrvHasVehicleFault TestCar", 1.0);
        result(game, r#"DrvSetVehicleFault "" TestCar"#, 1.0);
        result(game, "DrvHasVehicleFault TestCar", 0.0);

        result(game, "DrvSetVehicleLocked 1 TestCar", 1.0);
        result(game, "TestCar.IsVehicleLocked", 1.0);
        result(game, "DrvSetVehicleLocked 0 TestCar", 1.0);
        result(game, "TestCar.IsVehicleLocked", 0.0);

        result(game, "DrvMount TestCar", 1.0);
        assert_eq!(query(game, "DrvGetPlayerVehicle"), XVal::Ref(CAR.0));
        assert_eq!(query(game, "TestCar.DrvGetVehicleDriver"), XVal::Ref(PLAYER.0));
        result(game, "TestCar.IsVehicleOccupied", 1.0);
        result(game, "DrvDismount", 1.0);
        assert_eq!(query(game, "DrvGetPlayerVehicle"), XVal::Ref(0));
        result(game, "TestCar.IsVehicleOccupied", 0.0);
    });
}
