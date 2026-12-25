fn encounter_quest_script() -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z("EncounterVars"))];
    fields.extend(unit(
        1,
        &script(&[(0, None, Vec::new())]),
        &[(1, "MemberCount", 0)],
        &[],
    ));
    record(b"SCPT", 0, 0x881, &fields)
}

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
        placed(b"ACHR", NPC_HORSE, 0x811, "StableNPC"),
        placed(b"ACRE", CREATURE_HORSE, 0x812, "StableCreature"),
        placed(b"REFR", PROP, 0x800, "StableProp"),
        placed(b"REFR", FormId(0x306), 0x800, "SecondCar"),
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
            b"SCPT",
            &[named_handler_record(), encounter_quest_script()].concat(),
        ),
        top(
            b"QUST",
            &record(
                b"QUST",
                0,
                QUEST.0,
                &[
                    sub(b"EDID", z("TestEncounter")),
                    sub(b"SCRI", u32s(&[0x881])),
                    sub(b"DATA", vec![0, 50, 0, 0]),
                ],
            ),
        ),
        top(
            b"FLST",
            &record(
                b"FLST",
                0,
                0x890,
                &[
                    sub(b"EDID", z("OpponentCars")),
                    sub(b"LNAM", u32s(&[0x800])),
                ],
            ),
        ),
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
    let plugins = [Plugin::parse(&bytes, "drivables_encounters.esm".into()).unwrap()];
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
const COMMANDS: [(&str, u16, bool); 5] = [
    ("DrvAddDriver", 0x42EF, true),
    ("DrvStartEncounter", 0x42F0, true),
    ("DrvGetEncounterAlive", 0x42F1, true),
    ("DrvStartRace", 0x42F6, true),
    ("DrvEndRace", 0x42F7, false),
];

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    drivables::VehicleDefinition,
    drivables_encounters::{EncounterSpec, RaceSetup, RaceState},
    Game, GameConfig, GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

const NPC_HORSE: FormId = FormId(0x303);
const CREATURE_HORSE: FormId = FormId(0x304);
const PROP: FormId = FormId(0x305);
const QUEST: FormId = FormId(0x810);
const VEHICLE_BASE: FormId = FormId(0x800);
const ACTOR_BASE: FormId = FormId(0x802);
const EVENTS: [&str; 2] = ["Drv:OnEncounterSpawn", "Drv:OnEncounterEnd"];

fn register_vehicle(game: &mut Game<'_>) {
    game.other.drivables.definitions.insert(
        VEHICLE_BASE,
        VehicleDefinition {
            pack: "test".into(),
            id: "test_car".into(),
            template: None,
            living_mount: false,
        },
    );
}

fn configure(game: &mut Game<'_>) {
    register_vehicle(game);
    let state = &mut game.other.drivables.encounters;
    state.traffic_driver_pool = vec![ACTOR_BASE];
    state.encounter_specs.insert(
        QUEST,
        EncounterSpec {
            anchor: PROP,
            actor_bases: vec![ACTOR_BASE, ACTOR_BASE],
            required_variables: vec!["MemberCount".into()],
        },
    );
}

#[test]
fn encounter_driver_spawn_and_race_requests_use_fixture_state() {
    with_games(|game, _| {
        configure(game);
        numeric(game, "DrvGetEncounterAlive TestEncounter", 0.0);
        assert_eq!(query(game, "DrvStartEncounter TestEncounter"), XVal::Ref(0));
        assert!(game.start_quest(QUEST));
        assert_eq!(
            query(game, "StableProp.DrvAddDriver StableNPC"),
            XVal::Ref(0)
        );
        let XVal::Ref(driver) = query(game, "StableProp.DrvAddDriver") else {
            panic!("expected driver reference")
        };
        assert!(FormId(driver).is_dynamic());
        assert_eq!(game.other.drivables.encounters.wandering[&PROP], FormId(driver));
        assert_eq!(game.world.peek(FormId(driver)).unwrap().base, ACTOR_BASE);
        assert_eq!(query(game, "StableProp.DrvAddDriver"), XVal::Ref(0));
        let XVal::Ref(driver) = query(game, "SecondCar.DrvAddDriver CreatureBase") else {
            panic!("expected driver reference")
        };
        assert!(FormId(driver).is_dynamic());
        assert_eq!(
            game.other.drivables.encounters.wandering[&FormId(0x306)],
            FormId(driver)
        );
        let console = game
            .run_console_line("DrvGetEncounterAlive TestEncounter", Default::default())
            .unwrap();
        assert_eq!(console.value.as_deref(), Some("0"));

        for (event, parameters, text) in [
            (EVENTS[0], "ref quest, ref leader", "Spawn"),
            (EVENTS[1], "ref quest", "End"),
        ] {
            numeric(
                game,
                &format!(
                    r#"SetEventHandler "{event}" (Begin Function {{{parameters}}}
PrintC "{text}"
End)"#
                ),
                1.0,
            );
        }
        game.other
            .drivables
            .encounters
            .encounter_specs
            .get_mut(&QUEST)
            .unwrap()
            .required_variables = vec!["MissingVar".into()];
        assert_eq!(query(game, "DrvStartEncounter TestEncounter"), XVal::Ref(0));
        configure(game);
        let XVal::Ref(leader) = query(game, "DrvStartEncounter TestEncounter") else {
            panic!("expected encounter leader")
        };
        assert!(FormId(leader).is_dynamic());
        assert_eq!(
            game.other.drivables.encounters.encounters[&QUEST].leader,
            FormId(leader)
        );
        numeric(game, "DrvGetEncounterAlive TestEncounter", 2.0);
        game.world.set_deleted(FormId(leader), true).unwrap();
        numeric(game, "DrvGetEncounterAlive TestEncounter", 1.0);
        assert!(game.finish_drivable_encounter(QUEST));
        assert!(!game.finish_drivable_encounter(QUEST));
        numeric(game, "DrvGetEncounterAlive TestEncounter", 0.0);
        assert_eq!(game.console_out, ["Spawn", "End"]);

        numeric(game, "DrvEndRace", 0.0);
        numeric(game, "DrvStartRace 0", 0.0);
        numeric(game, "DrvStartRace 2 TestStatic StableProp", 0.0);
        game.form_lists
            .insert(FormId(0x890), vec![VEHICLE_BASE; 16]);
        numeric(game, "DrvStartRace 2 TestStatic OpponentCars", 0.0);
        game.form_lists.remove(&FormId(0x890));
        numeric(game, "DrvStartRace 2 TestStatic OpponentCars", 1.0);
        assert_eq!(
            game.other.drivables.encounters.race,
            RaceState::SetupQueued(RaceSetup {
                laps: 2,
                player_vehicle: Some(VEHICLE_BASE),
                opponents: vec![VEHICLE_BASE],
            })
        );
        assert!(game.other.drivables.encounters.race_started());
        numeric(game, "DrvStartRace", 0.0);
        numeric(game, "DrvEndRace", 1.0);
        numeric(game, "DrvEndRace", 0.0);
        assert!(game.other.drivables.encounters.race_ended());
        numeric(game, "DrvStartRace", 1.0);
        assert!(matches!(
            game.other.drivables.encounters.race,
            RaceState::SetupQueued(RaceSetup { laps: 3, .. })
        ));
    });
}

#[test]
fn named_handlers_flush_and_encounter_and_race_survive_fresh_game() {
    with_games(|old, fresh| {
        configure(old);
        assert!(old.start_quest(QUEST));
        for event in EVENTS.into_iter().chain(["Fixture:Keep"]) {
            register_named(old, event);
            assert_eq!(old.dispatch_event(event, vec![], None), 1);
        }
        let XVal::Ref(driver) = query(old, "StableProp.DrvAddDriver") else {
            panic!("expected driver reference")
        };
        let driver = FormId(driver);
        assert!(driver.is_dynamic());
        let leader = query(old, "DrvStartEncounter TestEncounter");
        assert!(matches!(leader, XVal::Ref(id) if FormId(id).is_dynamic()));
        numeric(old, "DrvStartRace 5", 1.0);
        fresh.world =
            World::restore(fresh.world.forms, fresh.world.placed, &old.world.snapshot()).unwrap();
        fresh.put_session(old.take_session());
        for event in EVENTS {
            assert_eq!(fresh.dispatch_event(event, vec![], None), 0, "{event}");
        }
        assert_eq!(fresh.dispatch_event("Fixture:Keep", vec![], None), 1);
        assert_eq!(
            leader,
            XVal::Ref(fresh.other.drivables.encounters.encounters[&QUEST].leader.0)
        );
        numeric(fresh, "DrvGetEncounterAlive TestEncounter", 2.0);
        assert_eq!(fresh.other.drivables.encounters.wandering[&PROP], driver);
        assert_eq!(fresh.world.peek(driver).unwrap().base, ACTOR_BASE);
        assert_eq!(query(fresh, "StableProp.DrvAddDriver"), XVal::Ref(0));
        assert!(fresh.start_quest(QUEST));
        assert_eq!(query(fresh, "DrvStartEncounter TestEncounter"), XVal::Ref(0));
        assert!(matches!(
            fresh.other.drivables.encounters.race,
            RaceState::SetupQueued(RaceSetup { laps: 5, .. })
        ));
        numeric(fresh, "DrvEndRace", 1.0);
        assert!(fresh.finish_drivable_encounter(QUEST));
        assert_eq!(fresh.console_out, ["Named handler"]);
    });
}

#[test]
fn loading_before_spawn_releases_stale_ids_and_allows_new_spawns() {
    with_games(|old, fresh| {
        configure(old);
        assert!(old.start_quest(QUEST));
        let snapshot = old.snapshot();
        let XVal::Ref(driver) = query(old, "StableProp.DrvAddDriver") else {
            panic!("expected driver reference")
        };
        let XVal::Ref(leader) = query(old, "DrvStartEncounter TestEncounter") else {
            panic!("expected leader reference")
        };
        assert!(FormId(driver).is_dynamic());
        assert!(FormId(leader).is_dynamic());

        let world = World::restore(fresh.world.forms, fresh.world.placed, &snapshot.sim).unwrap();
        *fresh = fnv_extender::restore(fresh.data, world, fresh.cfg, &snapshot).unwrap();
        register_vehicle(fresh);
        fresh.put_session(old.take_session());
        assert!(fresh.world.peek(FormId(driver)).is_none());
        assert!(fresh.world.peek(FormId(leader)).is_none());
        assert!(fresh.other.drivables.encounters.wandering.is_empty());
        assert!(fresh.other.drivables.encounters.encounters.is_empty());
        numeric(fresh, "DrvGetEncounterAlive TestEncounter", 0.0);

        assert!(matches!(query(fresh, "StableProp.DrvAddDriver"), XVal::Ref(id) if FormId(id).is_dynamic()));
        assert!(matches!(query(fresh, "DrvStartEncounter TestEncounter"), XVal::Ref(id) if FormId(id).is_dynamic()));
        numeric(fresh, "DrvGetEncounterAlive TestEncounter", 2.0);
    });
}
