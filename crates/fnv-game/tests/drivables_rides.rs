fn named_handler_record() -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z("ReloadHandler"))];
    fields.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
    fields.push(sub(b"SCTX", b"scn ReloadHandler\nstring_var sourceMarker\nBegin Function {}\nPrintC \"Named handler\"\nEnd\n".to_vec()));
    record(b"SCPT", 0, 0x880, &fields)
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
        placed(b"ACHR", DRIVER, 0x811, "StableNPC"),
        placed(b"ACRE", CREATURE, 0x812, "StableCreature"),
        placed(b"REFR", VEHICLE, 0x800, "StableProp"),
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
        top(b"SCPT", &named_handler_record()),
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
    let plugins = [Plugin::parse(&bytes, "drivables_rides.esm".into()).unwrap()];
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
    let mut original = fresh();
    original.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(cell_id));
    test(&mut original, &mut fresh());
}

fn run(game: &mut Game<'_>, code: &str) -> XVal {
    game.run_query(
        &format!("Begin Function {{}}\n{code}\nEnd"),
        Default::default(),
    )
    .unwrap_or_else(|error| panic!("{code}: {error}"))
}

fn query(game: &mut Game<'_>, expression: &str) -> XVal {
    run(game, &format!("SetFunctionValue ({expression})"))
}

fn numeric(game: &mut Game<'_>, expression: &str, result: f64) {
    assert_eq!(query(game, expression), XVal::Num(result), "{expression}");
}

fn register_named(game: &mut Game<'_>, event: &str) {
    numeric(
        game,
        &format!(r#"SetEventHandler "{event}" ReloadHandler"#),
        1.0,
    );
}

#[test]
fn command_lookup_and_native_deferral() {
    with_games(|game, _| {
        for (name, opcode, deferred) in COMMANDS {
            assert_eq!(game.data.table.by_name(name), Some(opcode));
            numeric(
                game,
                &format!(r#"GetCommandOpcode "{name}""#),
                f64::from(opcode),
            );
            let bytes = [opcode.to_le_bytes(), [0, 0]].concat();
            let native = fnv_script::decode(&bytes, &game.data.table);
            if deferred {
                assert_eq!(native.report.raw_total(), 1, "{name}");
                assert_eq!(native.report.issues[0].kind, "native_decode_deferred");
            } else {
                assert_eq!(native.report.raw_total(), 0, "{name}");
            }
        }
    });
}
const COMMANDS: [(&str, u16, bool); 13] = [
    ("DrvStartRide", 0x42D8, true),
    ("DrvStartRideTo", 0x42D9, true),
    ("DrvStartChase", 0x42DA, true),
    ("DrvStopRide", 0x42DB, true),
    ("DrvGetRideState", 0x42DC, true),
    ("DrvGetRideDriver", 0x42DD, true),
    ("DrvGetRideTarget", 0x42DE, true),
    ("DrvSetRideSpeed", 0x42DF, true),
    ("DrvSetRideAggression", 0x42E0, true),
    ("DrvSeatPlayer", 0x40EC, true),
    ("DrvRecordRoute", 0x40ED, true),
    ("DrvMarkRoute", 0x40EE, true),
    ("DrvContinueRide", 0x40EF, true),
];

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    drivables::{RideEnd, RideGoal, RideVehicle},
    Game, GameConfig, GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

const VEHICLE: FormId = FormId(0x305);
const DRIVER: FormId = FormId(0x303);
const CREATURE: FormId = FormId(0x304);
const EVENTS: [&str; 5] = [
    "Drv:OnRideEnd",
    "Drv:OnRideArrive",
    "Drv:OnRideWaypoint",
    "Drv:OnPassengerEnter",
    "Drv:OnPassengerExit",
];

#[test]
fn pending_ride_route_marks_and_arrival_publish_committed_events() {
    with_games(|game, _| {
        for (event, parameters, print) in [
            (EVENTS[0], "ref car, ref actor, int reason", "Ended %.0f"),
            (EVENTS[1], "ref car, ref actor", "Arrived"),
            (
                EVENTS[2],
                "ref car, ref actor, string_var mark, int stands",
                "Waypoint",
            ),
            (EVENTS[3], "ref car, ref actor", "Entered"),
            (EVENTS[4], "ref car, ref actor", "Exited"),
        ] {
            numeric(
                game,
                &format!(
                    r#"SetEventHandler "{event}" (Begin Function {{{parameters}}}
PrintC "{print}" {}
End)"#,
                    if event == EVENTS[0] { "reason" } else { "" }
                ),
                1.0,
            );
        }

        game.other.drivables.rides.vehicles.insert(
            VEHICLE,
            RideVehicle {
                seats: 2,
                ready: false,
            },
        );
        game.other.drivables.rides.occupied_seats.insert(VEHICLE, vec![1]);
        assert_eq!(
            game.run_console_line(r#"DrvRecordRoute "Tour""#, Default::default())
                .unwrap()
                .value
                .as_deref(),
            Some("1")
        );
        assert!(game.other.drivables.rides.sample_route([1.0, 2.0, 3.0]));
        numeric(game, r#"DrvMarkRoute "Bridge" -1"#, 1.0);
        numeric(game, "DrvRecordRoute", 2.0);
        numeric(game, r#"DrvStartRide StableProp StableNPC "Tour""#, 1.0);
        numeric(game, "DrvGetRideState StableProp", 1.0);
        assert_eq!(
            query(game, "DrvGetRideDriver StableProp"),
            XVal::Ref(DRIVER.0)
        );
        numeric(game, "DrvSetRideSpeed StableProp 12.5", 0.0);
        numeric(game, "DrvSeatPlayer 1 StableProp", 0.0);
        numeric(game, "StableProp.DrvSeatPlayer", 1.0);
        assert!(game.console_out.iter().all(|line| line != "Entered"));
        assert!(game.activate_drivable_ride(VEHICLE));
        assert_eq!(game.other.drivables.rides.rides[&VEHICLE].player_seat, Some(2));
        numeric(game, "DrvGetRideState StableProp", 2.0);
        numeric(game, "DrvSetRideSpeed StableProp 12.5", 1.0);
        numeric(game, "DrvSetRideAggression StableProp 1.5", 1.0);
        assert_eq!(game.other.drivables.rides.rides[&VEHICLE].speed, Some(12.5));
        assert_eq!(game.other.drivables.rides.rides[&VEHICLE].aggression, 1.5);
        assert!(game.reach_drivable_waypoint(VEHICLE, 0));
        assert!(game.reach_drivable_waypoint(VEHICLE, 1));
        assert!(!game.reach_drivable_waypoint(VEHICLE, 1));
        game.tick_drivable_waypoint_wait(VEHICLE, 3.0);
        numeric(game, "DrvContinueRide", 1.0);
        numeric(game, "DrvContinueRide StableProp", 0.0);
        assert!(game.finish_drivable_ride(VEHICLE, RideEnd::Arrived, false));
        assert_eq!(
            game.console_out,
            ["Entered", "Waypoint", "Arrived", "Exited", "Ended 0"]
        );
    });
}

#[test]
fn named_drivables_handlers_flush_but_pending_recording_and_ride_survive() {
    with_games(|old, fresh| {
        for event in EVENTS.into_iter().chain(["Fixture:Keep"]) {
            register_named(old, event);
            assert_eq!(old.dispatch_event(event, vec![], None), 1);
        }
        old.other.drivables.rides.vehicles.insert(
            VEHICLE,
            RideVehicle {
                seats: 1,
                ready: true,
            },
        );
        numeric(old, "DrvStartRide StableProp StableCreature", 1.0);
        numeric(old, "DrvGetRideState StableProp", 3.0);
        numeric(
            old,
            "DrvStartRideTo StableProp StableCreature StableNPC",
            1.0,
        );
        numeric(old, "DrvGetRideState StableProp", 4.0);
        numeric(
            old,
            "DrvStartChase StableProp StableCreature PlayerREF",
            1.0,
        );
        numeric(old, "DrvSeatPlayer 0 StableProp", 1.0);
        numeric(old, r#"DrvRecordRoute "AfterLoad""#, 1.0);
        assert!(old.other.drivables.rides.sample_route([4.0, 5.0, 6.0]));
        fresh.put_session(old.take_session());
        for event in EVENTS {
            assert_eq!(fresh.dispatch_event(event, vec![], None), 0, "{event}");
        }
        assert_eq!(fresh.dispatch_event("Fixture:Keep", vec![], None), 1);
        numeric(fresh, "DrvGetRideState StableProp", 5.0);
        assert_eq!(
            query(fresh, "DrvGetRideDriver StableProp"),
            XVal::Ref(CREATURE.0)
        );
        assert_eq!(
            query(fresh, "DrvGetRideTarget StableProp"),
            XVal::Ref(FormId::PLAYER_REF.0)
        );
        assert_eq!(fresh.other.drivables.rides.rides[&VEHICLE].player_seat, Some(1));
        numeric(fresh, "DrvRecordRoute", 1.0);
        assert_eq!(
            fresh.other.drivables.rides.routes["afterload"][0].position,
            [4.0, 5.0, 6.0]
        );
        numeric(fresh, "DrvStopRide StableProp 1", 1.0);
        assert!(fresh.other.drivables.rides.stopped_motion[&VEHICLE]);
        numeric(fresh, "DrvGetRideState StableProp", 0.0);
    });
}

#[test]
fn route_and_mark_operands_keep_bare_names_quoted_text_and_string_variables() {
    with_games(|game, _| {
        game.other.drivables.rides.vehicles.insert(VEHICLE, RideVehicle { seats: 1, ready: true });
        for (route, mark, key, label) in [
            ("X", "X", "x", "X"),
            ("StableNPC", "StableCreature", "stablenpc", "StableCreature"),
            (r#""Quoted Route""#, r#""Quoted Mark""#, "quoted route", "Quoted Mark"),
        ] {
            numeric(game, &format!("DrvRecordRoute {route}"), 1.0);
            numeric(game, &format!("DrvMarkRoute {mark} -1"), 1.0);
            numeric(game, "DrvRecordRoute", 1.0);
            assert_eq!(game.other.drivables.rides.routes[key][0].mark.as_ref().unwrap(), &(label.into(), -1.0));
            numeric(game, &format!("DrvStartRide StableProp StableNPC {route}"), 1.0);
            numeric(game, "DrvGetRideState StableProp", 2.0);
        }

        let source = r#"string_var routeName
string_var markName
Begin Function {}
let routeName := "Variable Route"
let markName := "Variable Mark"
DrvRecordRoute routeName
DrvMarkRoute markName 3
DrvRecordRoute
SetFunctionValue (DrvStartRide StableProp StableNPC routeName)
End"#;
        assert_eq!(game.run_query(source, Default::default()).unwrap(), XVal::Num(1.0));
        assert_eq!(
            game.other.drivables.rides.routes["variable route"][0].mark.as_ref().unwrap(),
            &("Variable Mark".into(), 3.0),
        );
    });
}

#[test]
fn older_save_releases_rides_whose_dynamic_references_are_missing() {
    for missing in ["vehicle", "driver", "target"] {
        with_games(|old, fresh| {
            let saved_world = old.world.snapshot();
            let dynamic = old.create_at(
                FormId(if missing == "vehicle" { 0x800 } else { 0x802 }),
                Some(FormId(0x200)), [0.0; 3], [0.0; 3],
            ).unwrap();
            assert!(dynamic.is_dynamic());
            let vehicle = if missing == "vehicle" { dynamic } else { VEHICLE };
            let driver = if missing == "driver" { dynamic } else { DRIVER };
            let target = if missing == "target" { dynamic } else { CREATURE };
            old.other.drivables.rides.vehicles.insert(vehicle, RideVehicle { seats: 1, ready: true });
            assert!(old.start_drivable_ride(vehicle, driver, RideGoal::Chase(target)));
            old.other.drivables.rides.rides.get_mut(&vehicle).unwrap().player_seat = Some(1);
            if missing == "vehicle" {
                old.other.drivables.rides.occupied_seats.insert(dynamic, vec![1]);
                old.other.drivables.rides.stopped_motion.insert(dynamic, true);
            }

            fresh.world = World::restore(fresh.world.forms, fresh.world.placed, &saved_world).unwrap();
            fresh.put_session(old.take_session());
            assert!(fresh.world.peek(dynamic).is_none());
            assert!(fresh.other.drivables.rides.rides.is_empty(), "stale {missing}");
            assert!(!fresh.other.drivables.rides.vehicles.contains_key(&dynamic));
            assert!(!fresh.other.drivables.rides.occupied_seats.contains_key(&dynamic));
            assert!(!fresh.other.drivables.rides.stopped_motion.contains_key(&dynamic));

            fresh.other.drivables.rides.vehicles.insert(VEHICLE, RideVehicle { seats: 1, ready: true });
            numeric(fresh, "DrvStartRide StableProp StableCreature", 1.0);
            numeric(fresh, "DrvSeatPlayer 1 StableProp", 1.0);
        });
    }
}

#[test]
fn npc_rides_and_player_seating_share_game_other_drivables_with_status_queries() {
    with_games(|game, _| {
        game.other.drivables.rides.vehicles.insert(
            VEHICLE,
            RideVehicle {
                seats: 2,
                ready: true,
            },
        );
        // Seat 1 is already occupied in the shared VehicleState::passengers map.
        game.other
            .drivables
            .references
            .entry(VEHICLE)
            .or_default()
            .passengers
            .insert(1, CREATURE);

        numeric(game, "DrvStartRide StableProp StableNPC", 1.0);
        assert_eq!(
            query(game, "StableProp.DrvGetVehicleDriver"),
            XVal::Ref(DRIVER.0)
        );
        numeric(game, "DrvSeatPlayer 1 StableProp", 0.0);
        numeric(game, "DrvSeatPlayer 0 StableProp", 1.0);
        assert_eq!(game.other.drivables.rides.rides[&VEHICLE].player_seat, Some(2));
        numeric(game, "StableProp.DrvGetPassengerCount", 2.0);
        assert_eq!(
            query(game, "StableProp.DrvGetPassenger 2"),
            XVal::Ref(FormId::PLAYER_REF.0)
        );
        numeric(game, "PlayerREF.IsPassenger", 1.0);
        assert_eq!(query(game, "DrvGetPlayerVehicle"), XVal::Ref(VEHICLE.0));
        numeric(game, "PlayerREF.IsInVehicle StableProp", 1.0);
        numeric(game, "StableProp.IsVehicleOccupied", 1.0);

        numeric(game, "DrvStopRide StableProp 0", 1.0);
        assert_eq!(query(game, "StableProp.DrvGetVehicleDriver"), XVal::Ref(0));
        numeric(game, "PlayerREF.IsPassenger", 0.0);
        assert_eq!(query(game, "DrvGetPlayerVehicle"), XVal::Ref(0));
    });
}
