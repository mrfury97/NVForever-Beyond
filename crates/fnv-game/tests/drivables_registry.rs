//! Drivables registry, query compilation and live eligibility.
mod common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::cond;
use fnv_game::drivables::VehicleState;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::mod_files::{set_roots, Roots};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::path::{Path, PathBuf};

const PLAYER: FormId = FormId::PLAYER_REF;
const CAR_BASE: FormId = FormId(0x800);
const CAR: FormId = FormId(0x810);
const HORSE: FormId = FormId(0x811);
const ORDINARY: FormId = FormId(0x812);
const NPC: FormId = FormId(0x813);
const KEY: FormId = FormId(0x804);

struct TempData(PathBuf);

impl TempData {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let parent = std::env::temp_dir().canonicalize().unwrap();
        let root = parent.join(format!("nvf-drivables-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempData {
    fn drop(&mut self) {
        set_roots(Roots::default());
        if self
            .0
            .canonicalize()
            .as_ref()
            .is_ok_and(|path| path == &self.0)
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn pack(data: &Path, folder: &str, id: &str, required: &str, definitions: &str) {
    let folder = data.join("config/NewVegasDrivables/addons").join(folder);
    std::fs::create_dir_all(folder.join("vehicles")).unwrap();
    std::fs::write(
        folder.join("pack.ini"),
        format!("[Pack]\niFormatVersion=1\nsID={id}\nsName=Test fleet\nsRequiredPlugins={required}\n[Files]\nsVehicles=vehicles/fleet.ini\n"),
    ).unwrap();
    std::fs::write(folder.join("vehicles/fleet.ini"), definitions).unwrap();
}

fn query(g: &mut Game, expr: &str) -> XVal {
    g.run_query(
        &format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd\n"),
        RunCtx::default(),
    )
    .unwrap()
}

fn expect_code(g: &mut Game, vehicle: &str, actor: &str, code: u8) {
    assert_eq!(
        query(g, &format!("{vehicle}.DrvGetVehicleUseFailure {actor}")),
        XVal::Num(f64::from(code))
    );
    assert_eq!(
        query(g, &format!("{vehicle}.CanUseVehicle {actor}")),
        XVal::Num(f64::from(u8::from(code == 0)))
    );
}

fn check_use_failures(g: &mut Game) {
    expect_code(g, "TestCar", "PlayerREF", 0);
    expect_code(g, "OrdinaryBox", "PlayerREF", 1);
    g.world.set_enabled(CAR, false).unwrap();
    expect_code(g, "TestCar", "PlayerREF", 1);
    g.world.set_enabled(CAR, true).unwrap();
    expect_code(g, "TestCar", "TestCar", 2);
    expect_code(g, "TestCar", "OrdinaryBox", 2);
    g.world.set_enabled(NPC, false).unwrap();
    expect_code(g, "TestCar", "TestNPC", 2);
    g.world.set_enabled(NPC, true).unwrap();
    g.extra.entry(NPC).or_default().dead = true;
    expect_code(g, "TestCar", "TestNPC", 3);
    g.extra.entry(NPC).or_default().dead = false;
    g.extra.entry(HORSE).or_default().dead = true;
    expect_code(g, "TestHorse", "PlayerREF", 3);
    g.extra.entry(HORSE).or_default().dead = false;

    for (code, state) in [
        (
            3,
            VehicleState {
                wrecked: true,
                ..Default::default()
            },
        ),
        (
            4,
            VehicleState {
                driver: Some(NPC),
                ..Default::default()
            },
        ),
        (
            4,
            VehicleState {
                reserved_for: Some(NPC),
                ..Default::default()
            },
        ),
        (
            6,
            VehicleState {
                required_race: Some(FormId(0x9ff)),
                ..Default::default()
            },
        ),
        (
            7,
            VehicleState {
                fault: Some("Engine".into()),
                locked: true,
                ..Default::default()
            },
        ),
        (
            8,
            VehicleState {
                locked: true,
                player_key: Some(KEY),
                ..Default::default()
            },
        ),
        (
            9,
            VehicleState {
                player_key: Some(KEY),
                water_blocked: true,
                ..Default::default()
            },
        ),
        (
            10,
            VehicleState {
                water_blocked: true,
                ..Default::default()
            },
        ),
        (
            11,
            VehicleState {
                theft_confirmation_required: true,
                ..Default::default()
            },
        ),
        (
            13,
            VehicleState {
                not_ready: true,
                ..Default::default()
            },
        ),
    ] {
        g.other.drivables.references.insert(CAR, state);
        expect_code(g, "TestCar", "PlayerREF", code);
    }
    g.other.drivables.references.insert(
        CAR,
        VehicleState {
            player_key: Some(KEY),
            ..Default::default()
        },
    );
    g.world.add_item(PLAYER, KEY, 1).unwrap();
    expect_code(g, "TestCar", "PlayerREF", 0);
    g.other.drivables.references.remove(&CAR);
    g.other.drivables.references.insert(
        HORSE,
        VehicleState {
            passengers: [(1, PLAYER)].into(),
            ..Default::default()
        },
    );
    expect_code(g, "TestCar", "PlayerREF", 5);
    g.other.drivables.references.insert(
        HORSE,
        VehicleState {
            hostile: true,
            ..Default::default()
        },
    );
    expect_code(g, "TestHorse", "PlayerREF", 12);
    g.other.drivables.mounting.insert(PLAYER);
    expect_code(g, "TestCar", "PlayerREF", 5);
    g.other.drivables.mounting.clear();
    expect_code(g, "TestCar", "TestNPC", 14);
    g.other.drivables.references.insert(
        CAR,
        VehicleState {
            supports_npc_driver: true,
            ..Default::default()
        },
    );
    expect_code(g, "TestCar", "TestNPC", 0);
    for (reference, actor) in [(0x814, "LeveledNPC"), (0x815, "LeveledCreature")] {
        expect_code(g, "TestCar", actor, 0);
        g.world.set_enabled(FormId(reference), false).unwrap();
        expect_code(g, "TestCar", actor, 2);
        g.world.set_enabled(FormId(reference), true).unwrap();
    }
    for slot in 0..64 {
        g.other.drivables.references.insert(
            FormId(0xff00_0000 + slot),
            VehicleState {
                driver: Some(NPC),
                ..Default::default()
            },
        );
    }
    expect_code(g, "TestCar", "PlayerREF", 15);
    g.other.drivables.references.clear();
    for slot in 0..1024 {
        g.other
            .drivables
            .references
            .insert(FormId(0xff00_0000 + slot), VehicleState::default());
    }
    expect_code(g, "TestCar", "PlayerREF", 15);
}

#[test]
fn game_loads_opt_in_packs_and_reports_all_vehicle_use_failures() {
    let temp = TempData::new();
    set_roots(Roots {
        read: vec![temp.path().to_owned()],
        ..Default::default()
    });
    let record_named = |sig: &[u8; 4], id, name: &str| record(sig, 0, id, &[sub(b"EDID", z(name))]);
    let placed = |sig: &[u8; 4], id: FormId, base, name: &str| {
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
        record(sig, 0, id, &[
            sub(b"LVLD", vec![0]),
            sub(b"LVLF", vec![0]),
            sub(b"LVLO", u32s(&[1, base, 1])),
        ])
    };
    let refs = [
        placed(b"REFR", CAR, CAR_BASE.0, "TestCar"),
        placed(b"ACHR", HORSE, 0x801, "TestHorse"),
        placed(b"REFR", ORDINARY, 0x802, "OrdinaryBox"),
        placed(b"ACHR", NPC, 0x803, "TestNPC"),
        placed(b"ACHR", FormId(0x814), 0x806, "LeveledNPC"),
        placed(b"ACRE", FormId(0x815), 0x807, "LeveledCreature"),
    ]
    .concat();
    let cell = record(b"CELL", 0, 0x200, &[sub(b"DATA", vec![1])]);
    let children = group(
        0x200u32.to_le_bytes(),
        6,
        &group(0x200u32.to_le_bytes(), 9, &refs),
    );
    let cells = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    let bytes = [
        tes4(),
        top(
            b"CONT",
            &[
                record_named(b"CONT", CAR_BASE.0, "CarBase"),
                record_named(b"CONT", 0x802, "BoxBase"),
            ]
            .concat(),
        ),
        top(
            b"NPC_",
            &[
                record_named(b"NPC_", 7, "Player"),
                record_named(b"NPC_", 0x801, "HorseBase"),
                record_named(b"NPC_", 0x803, "DriverBase"),
            ]
            .concat(),
        ),
        top(b"CREA", &record_named(b"CREA", 0x805, "CreatureBase")),
        top(b"LVLN", &leveled(b"LVLN", 0x806, 0x803)),
        top(b"LVLC", &leveled(b"LVLC", 0x807, 0x805)),
        top(b"KEYM", &record_named(b"KEYM", KEY.0, "CarKey")),
        top(b"CELL", &cells),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "Vehicles.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    let open_game = || {
        fnv_extender::new_game(
            &data,
            World::new(&forms, &refs, SimConfig::default()),
            GameConfig::default(),
        )
    };
    let mut vanilla = open_game();
    assert!(vanilla.other.drivables.definitions.is_empty());
    assert!(vanilla.other.drivables.references.is_empty());
    assert_eq!(query(&mut vanilla, "TestCar.IsDrivable"), XVal::Num(0.0));
    let before = query(&mut vanilla, "OrdinaryBox.GetDisabled");

    pack(
        temp.path(),
        "00_missing",
        "missing",
        "Missing.esp",
        "[Vehicle bogus]\nsForm=Vehicles.esm|000802",
    );
    pack(temp.path(), "01_valid", "test.fleet", "VEHICLES.ESM", "[Vehicle coupe]\nsTemplate=drivables:road-car-v1\nsForm=Vehicles.esm|000800\n[Vehicle horse]\nsForm=Vehicles.esm|000801");
    pack(
        temp.path(),
        "02_duplicate",
        "duplicate",
        "Vehicles.esm",
        "[Vehicle box]\nsForm=Vehicles.esm|000802\n[Vehicle car]\nsForm=Vehicles.esm|000800",
    );
    pack(
        temp.path(),
        "03_duplicate_id",
        "TEST.FLEET",
        "Vehicles.esm",
        "[Vehicle box]\nsForm=Vehicles.esm|000802",
    );
    let mut g = open_game();
    assert_eq!(
        g.other
            .drivables
            .pack_names
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["test.fleet"]
    );
    assert_eq!(g.other.drivables.definitions.len(), 2);
    assert_eq!(g.other.drivables.definitions[&CAR_BASE].id, "coupe");
    assert_eq!(query(&mut g, "TestCar.IsDrivable"), XVal::Num(1.0));
    assert_eq!(query(&mut g, "TestHorse.IsDrivable"), XVal::Num(1.0));
    assert_eq!(query(&mut g, "OrdinaryBox.IsDrivable"), XVal::Num(0.0));
    assert_eq!(query(&mut g, "OrdinaryBox.GetDisabled"), before);

    let selected = RunCtx {
        self_ref: Some(CAR),
        ..Default::default()
    };
    for (expr, expected) in [
        ("IsDrivable", "1"),
        ("DrvGetVehicleUseFailure PlayerREF", "0"),
        ("CanUseVehicle PlayerREF", "1"),
    ] {
        assert_eq!(
            g.run_console_line(expr, selected).unwrap().value.as_deref(),
            Some(expected)
        );
    }
    for (name, opcode) in [("IsDrivable", 0x4300), ("CanUseVehicle", 0x430b), ("DrvGetVehicleUseFailure", 0x430c)] {
        assert_eq!(query(&mut g, &format!(r#"GetCommandOpcode "{name}""#)), XVal::Num(f64::from(opcode)));
    }
    for (function, actor, expected) in [
        (0x3300, 0, 1.0f32),
        (0x330c, PLAYER.0, 0.0),
        (0x330c, 0, 2.0),
        (0x330b, PLAYER.0, 1.0),
    ] {
        let decoded = serde_json::json!({
            "type": 0, "function": function, "comparison_value_raw": expected.to_bits(),
            "parameter1_raw": actor, "parameter2_raw": 0, "run_on": 0,
        });
        let condition = cond::parse(&decoded, &g.data.param_types, &Some).unwrap();
        assert_eq!(condition.opcode(), function as u16 + 0x1000);
        assert!(g.conditions_pass(&[condition], Some(CAR), None, "Drivables query"));
    }
    check_use_failures(&mut g);
}
