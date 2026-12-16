// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::{
    events_v02, vehicles, AiDriveSpec, CodeModV02, DriveKind, EventKindV02, EventV02, OwnedHandle,
    Quat, SeatRole, SeatSpec, VehicleControls, VehicleJointKind, VehicleJointSpec,
    VehicleJointTarget, VehicleSpec, WheelSpec,
};
use nvforever_codemod::export_codemod_v02;
use std::cell::RefCell;

thread_local! {
    static VEHICLE: RefCell<Option<OwnedHandle>> = const { RefCell::new(None) };
}

struct P2dFixture;

impl CodeModV02 for P2dFixture {
    fn init() -> Result<(), String> {
        let _ = events_v02::subscribe(EventKindV02::VehicleImpact);
        let _ = events_v02::subscribe(EventKindV02::VehicleAiArrived);
        let _ = events_v02::subscribe(EventKindV02::VehicleJointBroken);
        let wheel = |x: f32, y: f32, steerable: bool, driven: bool| WheelSpec {
            mount: Vec3 { x, y, z: -20.0 },
            radius: 22.0,
            travel: 24.0,
            stiffness: 24_000.0,
            damping: 3_200.0,
            steerable,
            driven,
            max_steer_rad: 0.55,
            grip: 1.6,
        };
        let spec = VehicleSpec {
            vehicle_key: "desert-buggy".into(),
            name: "Mojave Buggy".into(),
            asset: "assets/buggy.glb".into(),
            drive_kind: DriveKind::Wheeled,
            mass: 900.0,
            half_extents: Vec3 { x: 52.0, y: 96.0, z: 28.0 },
            com_offset: Vec3 { x: 0.0, y: 0.0, z: -8.0 },
            wheels: vec![
                wheel(-46.0, 72.0, true, false),
                wheel(46.0, 72.0, true, false),
                wheel(-46.0, -68.0, false, true),
                wheel(46.0, -68.0, false, true),
            ],
            seats: vec![
                SeatSpec {
                    role: SeatRole::Driver,
                    local_pos: Vec3 { x: -16.0, y: -4.0, z: 18.0 },
                    exit_offset: Vec3 { x: -96.0, y: 0.0, z: 24.0 },
                },
                SeatSpec {
                    role: SeatRole::Passenger,
                    local_pos: Vec3 { x: 16.0, y: -4.0, z: 18.0 },
                    exit_offset: Vec3 { x: 96.0, y: 0.0, z: 24.0 },
                },
            ],
            trunk_capacity: Some(250.0),
            tuning: None,
        };
        vehicles::define_vehicle(&spec).expect("define_vehicle");
        let h = vehicles::spawn_vehicle(
            "desert-buggy",
            Vec3 { x: 100.0, y: 200.0, z: 50.0 },
            Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 },
        )
        .expect("spawn_vehicle");
        let trailer = vehicles::spawn_vehicle(
            "desert-buggy",
            Vec3 { x: 100.0, y: 0.0, z: 50.0 },
            Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 },
        )
        .expect("spawn_trailer");
        vehicles::set_controls(
            h,
            VehicleControls {
                throttle: 0.8,
                steer: -0.25,
                brake: 0.0,
                handbrake: false,
                pitch: 0.0,
                roll: 0.0,
                lift: 0.0,
            },
        )
        .expect("set_controls");
        vehicles::apply_force(
            h,
            Vec3 { x: 0.0, y: 5000.0, z: 0.0 },
            Vec3 { x: 0.0, y: 0.0, z: 0.0 },
        )
        .expect("apply_force");
        vehicles::apply_torque(h, Vec3 { x: 0.0, y: 0.0, z: 200.0 }).expect("apply_torque");
        vehicles::set_part_transform(
            h,
            "wheel_fl",
            Vec3 { x: 0.0, y: 0.0, z: 2.0 },
            Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 },
            Vec3 { x: 1.0, y: 1.0, z: 1.0 },
        )
        .expect("set_part_transform");
        vehicles::mount_actor(h, 0, 0x14).expect("mount_actor");
        vehicles::open_vehicle_trunk(h).expect("open_vehicle_trunk");
        let st = vehicles::get_vehicle_state(h).expect("get_vehicle_state");
        assert!(st.rpm >= 0.0);
        vehicles::dismount_actor(h, 0x14).expect("dismount_actor");

        // Phase 2D.1: AI driving + hitch/winch joints.
        vehicles::ai_drive_to(
            h,
            &AiDriveSpec {
                waypoints: vec![
                    Vec3 { x: 100.0, y: 500.0, z: 50.0 },
                    Vec3 { x: 300.0, y: 800.0, z: 50.0 },
                ],
                max_speed: 36.0,
                loop_route: false,
                arrival_radius: 90.0,
                cruise_altitude: None,
            },
        )
        .expect("ai_drive_to");
        let joint = vehicles::attach_vehicle_joint(VehicleJointSpec {
            kind: VehicleJointKind::Winch,
            vehicle_a: h,
            target: VehicleJointTarget::Vehicle(trailer),
            anchor_a: Vec3 { x: 0.0, y: -96.0, z: 0.0 },
            anchor_b: Vec3 { x: 0.0, y: 96.0, z: 0.0 },
            rest_length: 140.0,
            break_force: 45_000.0,
            winch_speed: 64.0,
        })
        .expect("attach_vehicle_joint");
        // Verify handle subkind isolation synchronously.
        assert!(vehicles::set_controls(
            joint,
            VehicleControls {
                throttle: 0.1,
                steer: 0.0,
                brake: 0.0,
                handbrake: false,
                pitch: 0.0,
                roll: 0.0,
                lift: 0.0,
            },
        )
        .is_err());
        assert!(vehicles::set_winch_length(h, 80.0).is_err());
        assert!(vehicles::detach_vehicle_joint(h).is_err());
        vehicles::set_winch_length(joint, 80.0).expect("set_winch_length");
        vehicles::detach_vehicle_joint(joint).expect("detach_vehicle_joint");
        vehicles::clear_ai_drive(h).expect("clear_ai_drive");

        VEHICLE.with(|v| *v.borrow_mut() = Some(h));
        Ok(())
    }

    fn on_event_v02(event: EventV02) {
        match event {
            EventV02::VehicleImpact(_info) => {
                VEHICLE.with(|v| {
                    if let Some(h) = *v.borrow() {
                        let _ = vehicles::set_controls(
                            h,
                            VehicleControls {
                                throttle: 0.0,
                                steer: 0.0,
                                brake: 1.0,
                                handbrake: true,
                                pitch: 0.0,
                                roll: 0.0,
                                lift: 0.0,
                            },
                        );
                    }
                });
            }
            EventV02::VehicleAiArrived(info) => {
                if info.completed {
                    VEHICLE.with(|v| {
                        if let Some(h) = *v.borrow() {
                            let _ = vehicles::clear_ai_drive(h);
                        }
                    });
                }
            }
            EventV02::VehicleJointBroken(_info) => {
                VEHICLE.with(|v| {
                    if let Some(h) = *v.borrow() {
                        let _ = vehicles::set_controls(
                            h,
                            VehicleControls {
                                throttle: 0.0,
                                steer: 0.0,
                                brake: 0.5,
                                handbrake: false,
                                pitch: 0.0,
                                roll: 0.0,
                                lift: 0.0,
                            },
                        );
                    }
                });
            }
            _ => {}
        }
    }
}

export_codemod_v02!(P2dFixture);
