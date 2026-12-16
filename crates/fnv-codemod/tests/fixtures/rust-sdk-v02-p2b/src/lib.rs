// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.2 Phase 2B Rust guest for 2-way parity tests (`Rust == Luau`).
use nvforever_codemod::v02::{
    self, animations, events_v02, input_camera, physics_movement, spatial_query, AxisKind,
    BlendMode, CameraLayerPatch, CodeModV02, EventKindV02, EventV02, FalloffMode, LayerSpec,
    OwnedHandle, SwingMode,
};
use nvforever_codemod::{codemod, export_codemod_v02, script, storage, types, CallCtx, Value};
use std::cell::Cell;

struct Phase2bFixture;

thread_local! {
    static IDS: Cell<[u32; 5]> = const { Cell::new([0; 5]) };
    static TETHER: Cell<Option<OwnedHandle>> = const { Cell::new(None) };
    static GRAB: Cell<Option<OwnedHandle>> = const { Cell::new(None) };
    static ANIM: Cell<Option<OwnedHandle>> = const { Cell::new(None) };
}

fn code(code: types::ErrorCode) -> &'static str {
    use types::ErrorCode::*;
    match code {
        NotFound => "not-found",
        WrongType => "wrong-type",
        NotLoaded => "not-loaded",
        InvalidArg => "invalid-arg",
        Denied => "denied",
        WrongStage => "wrong-stage",
        Failed => "failed",
    }
}

fn err_code<T>(result: Result<T, types::Error>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(e) => format!("err:{}", code(e.code)),
    }
}

fn param(name: &str, kind: script::ParamType) -> script::Param {
    script::Param {
        name: name.into(),
        kind,
        optional: false,
    }
}

fn v3(x: f32, y: f32, z: f32) -> types::Vec3 {
    types::Vec3 { x, y, z }
}

fn ident_tf(x: f32, y: f32, z: f32) -> types::Transform {
    types::Transform {
        translation: v3(x, y, z),
        rotation: types::Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
        scale: 1.0,
    }
}

fn layer(name: &str) -> LayerSpec {
    LayerSpec::new(name, 10, 1.0, BlendMode::Override)
}

impl CodeModV02 for Phase2bFixture {
    fn init() -> Result<(), String> {
        if codemod::api_version() != v02::API_VERSION {
            return Err("expected api 0.2".into());
        }
        let text = script::ParamType::Text;
        let run_all = script::register("P2b_RunAll", &[], text).map_err(|e| e.message)?;
        let bad = script::register("P2b_BadInputs", &[], text).map_err(|e| e.message)?;
        let clear = script::register("P2b_ClearAndReset", &[], text).map_err(|e| e.message)?;
        let trap = script::register("P2b_TrapAfterAlloc", &[], script::ParamType::Int)
            .map_err(|e| e.message)?;
        let perm = script::register("P2b_ProbePerm", &[param("which", text)], text)
            .map_err(|e| e.message)?;
        IDS.set([run_all, bad, clear, trap, perm]);
        Ok(())
    }

    fn call_function(id: u32, args: &[Value], _: &CallCtx) -> Result<Value, String> {
        let [run_all, bad, clear, trap, perm] = IDS.get();
        if id == run_all {
            let vel = physics_movement::get_velocity(0x14).map_err(|e| e.message)?;
            physics_movement::set_velocity(0x14, v3(120.0, 0.0, 240.0)).map_err(|e| e.message)?;
            physics_movement::add_impulse(0x14, v3(0.0, 50.0, 100.0)).map_err(|e| e.message)?;
            physics_movement::set_gravity_scale(&layer("low-grav"), 0x14, 0.5)
                .map_err(|e| e.message)?;
            physics_movement::set_air_control(&layer("air-ctrl"), 2.0).map_err(|e| e.message)?;
            physics_movement::set_speed_multiplier(&layer("sprint"), 0x14, 1.5)
                .map_err(|e| e.message)?;
            physics_movement::set_friction_scale(&layer("ice"), 0x14, 0.2)
                .map_err(|e| e.message)?;
            physics_movement::set_air_drag(&layer("glide"), 0x14, 0.4, 0.8)
                .map_err(|e| e.message)?;
            physics_movement::set_time_scale(&layer("sandy"), 0.25, 0.9)
                .map_err(|e| e.message)?;

            let sweep = physics_movement::sweep_capsule(
                v3(0.0, 0.0, 64.0),
                v3(0.0, 200.0, 64.0),
                16.0,
                128.0,
            )
            .map_err(|e| e.message)?;
            let ledge = physics_movement::find_ledge(
                v3(0.0, 0.0, 0.0),
                v3(0.0, 1.0, 0.0),
                120.0,
                80.0,
            )
            .map_err(|e| e.message)?;
            let ginfo = physics_movement::ground_info(0x14).map_err(|e| e.message)?;

            let tether = physics_movement::attach_tether(
                0x14,
                v3(100.0, 200.0, 600.0),
                400.0,
                60.0,
                4.0,
                SwingMode::Pendulum,
            )
            .map_err(|e| e.message)?;
            physics_movement::update_tether(tether, v3(110.0, 210.0, 620.0), 380.0)
                .map_err(|e| e.message)?;
            TETHER.set(Some(tether));

            let rad_count = physics_movement::apply_radial_impulse(
                v3(10.0, 20.0, 30.0),
                500.0,
                800.0,
                FalloffMode::Quadratic,
                200.0,
                true,
            )
            .map_err(|e| e.message)?;
            physics_movement::set_ragdoll(0x1234, true).map_err(|e| e.message)?;

            let grab = physics_movement::grab_ref(0x5678, v3(0.0, 100.0, 80.0), 50.0, 8.0)
                .map_err(|e| e.message)?;
            physics_movement::update_grab(grab, v3(10.0, 120.0, 90.0)).map_err(|e| e.message)?;
            GRAB.set(Some(grab));

            let _act =
                input_camera::register_action("grapple_swing", "KeyE").map_err(|e| e.message)?;
            let pressed = input_camera::is_pressed("grapple_swing");
            let jpress = input_camera::just_pressed("grapple_swing");
            let jrel = input_camera::just_released("grapple_swing");
            let ax = input_camera::axis(AxisKind::MoveY);
            input_camera::consume_control("jump").map_err(|e| e.message)?;

            let cam_patch = CameraLayerPatch {
                fov_offset: Some(12.0),
                roll_deg: Some(8.0),
                local_offset: Some(v3(0.0, -30.0, 10.0)),
                lock_player_movement: Some(false),
                ..CameraLayerPatch::default()
            };
            input_camera::set_camera_layer(&layer("swing"), cam_patch).map_err(|e| e.message)?;

            let anim_h = animations::play_anim(
                0x14,
                "assets/anims/swing.kf",
                1,
                0.2,
                1.0,
                true,
            )
            .map_err(|e| e.message)?;
            ANIM.set(Some(anim_h));
            let _prop_h = animations::attach_prop_to_bone(
                0x14,
                "Bip01 R Hand",
                "procedural:box",
                ident_tf(0.0, 2.0, 0.0),
            )
            .map_err(|e| e.message)?;

            let actors = spatial_query::actors_in_radius(v3(0.0, 0.0, 0.0), 1000.0, 16)
                .map_err(|e| e.message)?;
            let refs = spatial_query::refs_in_radius(
                v3(0.0, 0.0, 0.0),
                1000.0,
                &["WEAP".into()],
                16,
            )
            .map_err(|e| e.message)?;
            let path = spatial_query::find_navmesh_path(v3(0.0, 0.0, 0.0), v3(100.0, 0.0, 0.0))
                .map_err(|e| e.message)?;
            let terrain_z = spatial_query::sample_terrain_height(10.0, 20.0).unwrap_or(-1.0);
            let biome = spatial_query::get_biome(v3(10.0, 20.0, 30.0)).unwrap_or_default();
            let ray = spatial_query::raycast(v3(0.0, 0.0, 100.0), v3(0.0, 500.0, 400.0))
                .map_err(|e| e.message)?;

            events_v02::subscribe(EventKindV02::Jump).map_err(|e| e.message)?;
            events_v02::subscribe(EventKindV02::InputAction).map_err(|e| e.message)?;

            return Ok(Value::from(format!(
                "vel={:.0},{:.0},{:.0};sweep={};ledge={};ground={};rad={};in={},{},{},{:.1};sp={},{},{},{:.0},{},{}",
                vel.x,
                vel.y,
                vel.z,
                sweep.is_some(),
                ledge.is_some(),
                ginfo.grounded,
                rad_count,
                pressed,
                jpress,
                jrel,
                ax,
                actors.len(),
                refs.len(),
                path.len(),
                terrain_z,
                biome,
                ray.is_some()
            )));
        }
        if id == bad {
            let mut parts = Vec::new();
            parts.push(err_code(physics_movement::set_velocity(
                0x14,
                v3(6000.0, 0.0, 0.0),
            )));
            parts.push(err_code(physics_movement::set_time_scale(
                &layer("t"),
                0.01,
                1.0,
            )));
            parts.push(err_code(physics_movement::sweep_capsule(
                v3(0.0, 0.0, 0.0),
                v3(0.0, 100.0, 0.0),
                600.0,
                128.0,
            )));
            parts.push(err_code(physics_movement::find_ledge(
                v3(0.0, 0.0, 0.0),
                v3(0.0, 1.0, 0.0),
                1500.0,
                80.0,
            )));
            parts.push(err_code(input_camera::set_camera_layer(
                &layer("c"),
                CameraLayerPatch {
                    fov_offset: Some(90.0),
                    ..CameraLayerPatch::default()
                },
            )));
            parts.push(err_code(animations::play_anim(
                0x14,
                "../escape.kf",
                0,
                0.1,
                1.0,
                false,
            )));
            parts.push(err_code(spatial_query::refs_in_radius(
                v3(0.0, 0.0, 0.0),
                100.0,
                &["TOOLONG".into()],
                10,
            )));
            return Ok(Value::from(parts.join("|")));
        }
        if id == clear {
            let cleared = input_camera::clear_camera_layer("swing").map_err(|e| e.message)?;
            input_camera::set_camera_layer(
                &layer("swing"),
                CameraLayerPatch {
                    fov_offset: Some(6.0),
                    ..CameraLayerPatch::default()
                },
            )
            .map_err(|e| e.message)?;
            if let Some(t) = TETHER.take() {
                physics_movement::detach_tether(t).map_err(|e| e.message)?;
            }
            if let Some(g) = GRAB.take() {
                physics_movement::release_grab(g, Some(v3(0.0, 300.0, 100.0)))
                    .map_err(|e| e.message)?;
            }
            if let Some(a) = ANIM.take() {
                animations::stop_anim(a, 0.25).map_err(|e| e.message)?;
            }
            events_v02::unsubscribe(EventKindV02::Jump).map_err(|e| e.message)?;
            return Ok(Value::from(format!("cleared={cleared}")));
        }
        if id == trap {
            let _ = physics_movement::attach_tether(
                0x14,
                v3(0.0, 0.0, 500.0),
                300.0,
                50.0,
                4.0,
                SwingMode::Spring,
            );
            let _ = input_camera::set_camera_layer(
                &layer("trap-cam"),
                CameraLayerPatch {
                    roll_deg: Some(15.0),
                    ..CameraLayerPatch::default()
                },
            );
            panic!("intentional Phase 2B rollback trap");
        }
        if id == perm {
            let which = args.first().and_then(Value::as_text).unwrap_or("");
            let res = match which {
                "physics" => err_code(physics_movement::set_velocity(0x14, v3(1.0, 0.0, 0.0))),
                "input" => err_code(input_camera::consume_control("jump")),
                "anim" => err_code(animations::play_anim(
                    0x14,
                    "assets/anims/a.kf",
                    0,
                    0.1,
                    1.0,
                    false,
                )),
                "spatial" => err_code(spatial_query::actors_in_radius(
                    v3(0.0, 0.0, 0.0),
                    100.0,
                    4,
                )),
                "events" => err_code(events_v02::subscribe(EventKindV02::Jump)),
                _ => "unknown".into(),
            };
            return Ok(Value::from(res));
        }
        Ok(Value::None)
    }

    fn on_event_v02(event: EventV02) {
        let summary = match event {
            EventV02::Jump(i) => format!("jump:{}:{:.0}", i.actor, i.feet.z),
            EventV02::InputAction(i) => format!("input:{}:{}", i.name, i.pressed),
            _ => "other".into(),
        };
        let _ = storage::set("event_v02", summary.as_bytes());
    }

    fn on_shutdown() {
        let guard = err_code(input_camera::set_camera_layer(
            &layer("shutdown-cam"),
            CameraLayerPatch {
                fov_offset: Some(5.0),
                ..CameraLayerPatch::default()
            },
        ));
        let _ = storage::set("shutdown_guard", guard.as_bytes());
    }
}

export_codemod_v02!(Phase2bFixture);
