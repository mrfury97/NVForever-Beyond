//! Code-mod API 0.2 Phase 2D 2-way parity tests (`Rust == Luau`):
//! `vehicles` (`vehicles.control`), `events-v02::vehicle-impact`, permission
//! denials, and owner retirement on unload.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2b::EventV02;
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost, VehicleState};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

const P2D_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2d/p2d_fixture.wasm");
const P2D_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2d/p2d.luau");
const ID: &str = "p2d-parity";

#[derive(Default)]
struct RecordingPhase2dHost {
    actions: Mutex<Vec<Phase2dAction>>,
}

impl RecordingPhase2dHost {
    fn snapshot(&self) -> Vec<Phase2dAction> {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Phase2dHost for RecordingPhase2dHost {
    fn apply_actions(&self, actions: &[Phase2dAction]) {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(actions.iter().cloned());
    }

    fn get_vehicle_state(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<VehicleState, String> {
        Ok(VehicleState {
            pos: [100.0, 200.0, 50.0],
            rpm: 1200.0,
            speed_kmh: 18.0,
            ..VehicleState::default()
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2d_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2D_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2D_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2D parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2D 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2d_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn normalize_commands(actions: &[Phase2dAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase2dAction::Command { command, .. } => Some(match command {
                Phase2dCommand::DefineVehicle { spec } => {
                    format!(
                        "define:{}:{}:{:?}:{}:{}",
                        spec.vehicle_key,
                        spec.asset,
                        spec.drive_kind,
                        spec.wheels.len(),
                        spec.seats.len()
                    )
                }
                Phase2dCommand::SpawnVehicle { vehicle_key, pos, .. } => {
                    format!("spawn:{}:{:.0},{:.0},{:.0}", vehicle_key, pos[0], pos[1], pos[2])
                }
                Phase2dCommand::SetControls { controls, .. } => {
                    format!(
                        "controls:{:.2},{:.2},{:.2},{}",
                        controls.throttle, controls.steer, controls.brake, controls.handbrake
                    )
                }
                Phase2dCommand::ApplyForce { force, .. } => {
                    format!("force:{:.0},{:.0},{:.0}", force[0], force[1], force[2])
                }
                Phase2dCommand::ApplyTorque { torque, .. } => {
                    format!("torque:{:.0},{:.0},{:.0}", torque[0], torque[1], torque[2])
                }
                Phase2dCommand::SetPartTransform { part_name, local_pos, .. } => {
                    format!("part:{}:{:.0},{:.0},{:.0}", part_name, local_pos[0], local_pos[1], local_pos[2])
                }
                Phase2dCommand::MountActor { seat_index, actor, .. } => {
                    format!("mount:{seat_index}:{actor}")
                }
                Phase2dCommand::DismountActor { actor, .. } => {
                    format!("dismount:{actor}")
                }
                Phase2dCommand::OpenVehicleTrunk { .. } => "trunk".to_owned(),
                Phase2dCommand::AiDriveTo { spec, .. } => {
                    format!(
                        "ai-drive:{}:{:.0}:{}:{:.0}",
                        spec.waypoints.len(),
                        spec.max_speed,
                        spec.loop_route,
                        spec.arrival_radius
                    )
                }
                Phase2dCommand::ClearAiDrive { .. } => "clear-ai-drive".to_owned(),
                Phase2dCommand::AttachVehicleJoint { spec, .. } => {
                    format!(
                        "attach-joint:{:?}:{:.0}:{:.0}:{:.0}",
                        spec.kind, spec.rest_length, spec.break_force, spec.winch_speed
                    )
                }
                Phase2dCommand::DetachVehicleJoint { .. } => "detach-joint".to_owned(),
                Phase2dCommand::SetWinchLength { rest_length, .. } => {
                    format!("winch-len:{:.0}", rest_length)
                }
            }),
            Phase2dAction::Scope(ScopeEvent::OwnerRetired { .. }) => Some("owner-retired".to_owned()),
            _ => None,
        })
        .collect()
}

fn run_guest(guest: Guest) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2d_package(dir.path(), ID, guest, r#""vehicles.control", "events""#);
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(Arc::clone(&rec) as Arc<dyn Phase2dHost>).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleImpact {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 1,
            hit_ref: Some(99),
            impulse: 640.0,
            point: [10.0, 20.0, 30.0],
            normal: [0.0, -1.0, 0.0],
        },
    );
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleAiArrived {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 1,
            waypoint_index: 1,
            completed: true,
        },
    );
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleJointBroken {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 3,
            vehicle_a_token: 1,
            reason: "overstressed".to_owned(),
        },
    );
    let _ = h.unload_in_game(ID, &mut game);
    normalize_commands(&rec.snapshot())
}

#[test]
fn phase2d_two_way_rust_luau_parity() {
    let rust = run_guest(Guest::Rust);
    let luau = run_guest(Guest::Luau);
    assert_eq!(rust, luau, "Rust vs Luau Phase 2D traces diverged");
    assert_eq!(
        rust,
        vec![
            "define:desert-buggy:assets/buggy.glb:Wheeled:4:2",
            "spawn:desert-buggy:100,200,50",
            "spawn:desert-buggy:100,0,50",
            "controls:0.80,-0.25,0.00,false",
            "force:0,5000,0",
            "torque:0,0,200",
            "part:wheel_fl:0,0,2",
            "mount:0:20",
            "trunk",
            "dismount:20",
            "ai-drive:2:36:false:90",
            "attach-joint:Winch:140:45000:64",
            "winch-len:80",
            "detach-joint",
            "clear-ai-drive",
            "controls:0.00,0.00,1.00,true",
            "clear-ai-drive",
            "controls:0.00,0.00,0.50,false",
            "owner-retired",
        ]
    );
}

#[test]
fn phase2d1_validation_rejects_bad_ai_drive_and_joint_specs() {
    use crate::phase2d::{
        validate_ai_drive_spec, validate_vehicle_joint_spec, validate_winch_length, AiDriveSpec,
        VehicleJointKind, VehicleJointSpec, VehicleJointTarget,
    };
    let a = HandleToken::new(1).unwrap();
    let b = HandleToken::new(2).unwrap();
    // Empty waypoints rejected.
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![],
        max_speed: 30.0,
        loop_route: false,
        arrival_radius: 80.0,
        cruise_altitude: None,
    })
    .is_err());
    // Non-positive speed or arrival_radius rejected.
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![[0.0, 100.0, 0.0]],
        max_speed: 0.0,
        loop_route: false,
        arrival_radius: 80.0,
        cruise_altitude: None,
    })
    .is_err());
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![[0.0, 100.0, 0.0]],
        max_speed: 30.0,
        loop_route: false,
        arrival_radius: -5.0,
        cruise_altitude: None,
    })
    .is_err());
    // Self-attachment rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::Hitch,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(a),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    // Zero world_ref rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::TowChain,
        vehicle_a: a,
        target: VehicleJointTarget::WorldRef(0),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 100.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    // Negative break_force & non-positive tow-chain rest_length rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::TowChain,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(b),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::Hitch,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(b),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: -10.0,
        winch_speed: 0.0,
    })
    .is_err());
    assert!(validate_winch_length(-1.0).is_err());
    assert!(validate_winch_length(f32::NAN).is_err());
    assert!(validate_winch_length(50.0).is_ok());
}

#[test]
fn phase2d_permission_denied_without_vehicles_control() {
    // Declared-need admission boundary: the valid Phase 2D Luau fixture
    // declares `vehicles.control` but the grant list omits it, so load must
    // fail at prepare with the named denial before `on_init` can execute.
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.luau"), P2D_LUAU).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-perm-deny"
name = "Phase 2D permission denial"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Phase 2D vehicles.control denial"
permissions = ["events"]
script-permissions = ["vehicles.control"]
function-prefix = "P2d_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    let mut game = world.game();
    let err = h
        .load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("script declaration requires permission vehicles.control"),
        "expected vehicles.control declaration denial, got: {err:#}"
    );
    assert!(
        rec.snapshot().is_empty(),
        "denied load must not execute the fixture"
    );
    assert!(!h.gameplay_active("p2d-perm-deny"));
}

#[test]
fn phase2d_api_01_non_leak_luau() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        "function on_init()\n  assert(vehicles == nil, 'vehicles leaked into api 0.1')\nend\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-v01-nonleak"
name = "Phase 2D v0.1 non-leak"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Ensures vehicles API is absent under api = 0.1"
permissions = []
function-prefix = "P2d_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("api 0.1 luau non-leak failed: {e:#}"));
}

#[test]
fn phase2d_teardown_calls_succeed_during_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"local vh = nil
local vh2 = nil
local jh = nil
function on_init()
  vehicles.define_vehicle({
    vehicle_key = "shutdown-buggy",
    name = "Shutdown Buggy",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 900.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    com_offset = { x = 0.0, y = 0.0, z = -8.0 },
    wheels = {},
    seats = {
      { role = "driver", local_pos = { x = 0.0, y = 0.0, z = 10.0 }, exit_offset = { x = -80.0, y = 0.0, z = 20.0 } }
    }
  })
  vh = assert(vehicles.spawn_vehicle("shutdown-buggy", { x = 0.0, y = 200.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  vh2 = assert(vehicles.spawn_vehicle("shutdown-buggy", { x = 0.0, y = 0.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  assert(vehicles.mount_actor(vh, 0, 20))
  assert(vehicles.ai_drive_to(vh, {
    waypoints = { { x = 0.0, y = 500.0, z = 40.0 } },
    max_speed = 30.0,
    loop_route = false,
    arrival_radius = 60.0
  }))
  jh = assert(vehicles.attach_vehicle_joint({ kind = "hitch", vehicle_a = vh, vehicle_b = vh2 }))
end
function on_shutdown()
  if vh ~= nil then
    assert(vehicles.dismount_actor(vh, 20))
    assert(vehicles.clear_ai_drive(vh))
  end
  if jh ~= nil then
    assert(vehicles.detach_vehicle_joint(jh))
  end
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-shutdown-teardown"
name = "Phase 2D Shutdown Teardown"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies vehicle teardown host calls succeed during on-shutdown"
permissions = ["vehicles.control"]
function-prefix = "P2dSd_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(Arc::clone(&rec) as Arc<dyn Phase2dHost>).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .expect("load shutdown teardown fixture");
    h.unload_in_game("p2d-shutdown-teardown", &mut game)
        .expect("unload with teardown calls in on_shutdown must succeed");
    let trace = normalize_commands(&rec.snapshot());
    assert!(
        trace.iter().any(|e| e == "dismount:20"),
        "expected dismount:20 recorded during on_shutdown, got {trace:?}"
    );
    assert!(
        trace.iter().any(|e| e == "clear-ai-drive"),
        "expected clear-ai-drive recorded during on_shutdown, got {trace:?}"
    );
    assert!(
        trace.iter().any(|e| e == "detach-joint"),
        "expected detach-joint recorded during on_shutdown, got {trace:?}"
    );
}

#[test]
fn phase2d1_same_turn_winch_subkind_and_ambiguous_target_rejected() {
    let luau_src = r#"
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    local a = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
    local b = assert(vehicles.spawn_vehicle("b", { x = 0, y = 0, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))

    -- Same-turn Hitch and TowChain must synchronously reject set_winch_length.
    local hitch = assert(vehicles.attach_vehicle_joint({ kind = "hitch", vehicle_a = a, vehicle_b = b }))
    local ok_h, err_h = vehicles.set_winch_length(hitch, 50)
    assert(ok_h == nil and err_h ~= nil, "Hitch must reject set_winch_length in same turn")
    assert(vehicles.detach_vehicle_joint(hitch))

    local chain = assert(vehicles.attach_vehicle_joint({ kind = "tow-chain", vehicle_a = a, vehicle_b = b, rest_length = 120 }))
    local ok_c, err_c = vehicles.set_winch_length(chain, 50)
    assert(ok_c == nil and err_c ~= nil, "TowChain must reject set_winch_length in same turn")
    assert(vehicles.detach_vehicle_joint(chain))

    -- Ambiguous target (both vehicle_b and world_ref) must error.
    local ok_amb = pcall(function()
        vehicles.attach_vehicle_joint({ kind = "tow-chain", vehicle_a = a, vehicle_b = b, world_ref = 0x1234, rest_length = 120 })
    end)
    assert(not ok_amb, "ambiguous vehicle_b + world_ref must be rejected")

    -- Winch with omitted winch_speed defaults to 64.0 and accepts set_winch_length in same turn.
    local winch = assert(vehicles.attach_vehicle_joint({ kind = "winch", vehicle_a = a, vehicle_b = b, rest_length = 120 }))
    assert(vehicles.set_winch_length(winch, 60))
    assert(vehicles.detach_vehicle_joint(winch))
end
"#;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.luau"), luau_src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d1-subkind-luau"
name = "Phase 2D.1 subkind check"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies same-turn winch subkind & ambiguous target rejection"
permissions = ["vehicles.control"]
function-prefix = "P2d1_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("same-turn subkind/ambiguous test failed for luau: {e:#}"));
    let cmds = normalize_commands(&rec.snapshot());
    assert!(
        cmds.iter().any(|c| c == "attach-joint:Winch:120:0:64"),
        "expected omitted winch_speed to default to 64 for luau, got {cmds:?}"
    );
}
