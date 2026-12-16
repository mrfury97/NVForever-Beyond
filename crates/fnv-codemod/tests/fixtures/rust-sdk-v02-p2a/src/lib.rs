// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.2 Phase 2A Rust guest for 2-way parity tests (`Rust == Luau`).
use nvforever_codemod::v02::{
    self, audio_3d, vfx_render, weather_sky, BeamAnchor, BeamSpec, BlendMode, CodeModV02,
    DecalSpec, LayerSpec, LightKind, LightSpec, MeshInstanceSpec, MusicLayerSpec, OwnedHandle,
    ParticleEmitterSpec, PostProcessPatch, PrecipitationKind, PrecipitationSpec, Rgb, SoundSource,
    VfxAnchor, WeatherLayerPatch,
};
use nvforever_codemod::{codemod, export_codemod_v02, script, storage, types, CallCtx, Value};
use std::cell::Cell;

struct Phase2aFixture;

thread_local! {
    static IDS: Cell<[u32; 5]> = const { Cell::new([0; 5]) };
    static LIGHT: Cell<Option<OwnedHandle>> = const { Cell::new(None) };
    static SOUND: Cell<Option<OwnedHandle>> = const { Cell::new(None) };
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

fn storm_spec(name: &str) -> LayerSpec {
    LayerSpec::new(name, 10, 0.75, BlendMode::Override)
}

fn sample_light(intensity: f32) -> LightSpec {
    LightSpec {
        kind: LightKind::Point,
        anchor: VfxAnchor::World(v3(10.0, 20.0, 30.0)),
        direction: None,
        color: Rgb::new(1.0, 0.8, 0.4),
        intensity,
        radius: 512.0,
        inner_angle: 0.0,
        outer_angle: 0.6,
        casts_shadows: false,
        flicker_amplitude: 0.1,
        flicker_hz: 4.0,
    }
}

fn sample_bone_light(intensity: f32) -> LightSpec {
    LightSpec {
        anchor: VfxAnchor::Bone((0x14, "Weapon".into(), v3(0.0, 0.0, 8.0))),
        ..sample_light(intensity)
    }
}

fn sample_beam(segments: u16) -> BeamSpec {
    BeamSpec {
        start: BeamAnchor::World(v3(0.0, 0.0, 10.0)),
        end: BeamAnchor::World(v3(100.0, 0.0, 10.0)),
        width: 2.0,
        color: Rgb::new(0.4, 0.9, 1.0),
        alpha: 0.9,
        sag: 4.0,
        segments,
        emissive: true,
    }
}

fn sample_particles(burst: u32) -> ParticleEmitterSpec {
    ParticleEmitterSpec {
        anchor: VfxAnchor::World(v3(1.0, 2.0, 3.0)),
        velocity: v3(0.0, 0.0, 16.0),
        spread_angle: 0.5,
        rate: 12.0,
        lifetime: 1.5,
        size_start: 4.0,
        size_end: 1.0,
        color_start: Rgb::new(0.9, 0.7, 0.3),
        color_end: Rgb::new(0.4, 0.3, 0.2),
        alpha: 0.8,
        gravity: -20.0,
        texture: None,
        burst_count: burst,
        additive: false,
        emit_radius: 0.0,
    }
}

fn sample_bone_additive_particles() -> ParticleEmitterSpec {
    ParticleEmitterSpec {
        anchor: VfxAnchor::Bone((0x14, "Weapon".into(), v3(0.0, 0.0, 4.0))),
        rate: 24.0,
        additive: true,
        emit_radius: 12.0,
        ..sample_particles(0)
    }
}

impl CodeModV02 for Phase2aFixture {
    fn init() -> Result<(), String> {
        if codemod::api_version() != v02::API_VERSION {
            return Err("expected api 0.2".into());
        }
        let text = script::ParamType::Text;
        let run_all = script::register("P2a_RunAll", &[], text).map_err(|e| e.message)?;
        let bad = script::register("P2a_BadInputs", &[], text).map_err(|e| e.message)?;
        let clear = script::register("P2a_Clear", &[], text).map_err(|e| e.message)?;
        let trap = script::register("P2a_TrapAfterAlloc", &[], script::ParamType::Int)
            .map_err(|e| e.message)?;
        let perm = script::register("P2a_ProbePerm", &[param("which", text)], text)
            .map_err(|e| e.message)?;
        IDS.set([run_all, bad, clear, trap, perm]);
        Ok(())
    }

    fn call_function(id: u32, args: &[Value], _: &CallCtx) -> Result<Value, String> {
        let [run_all, bad, clear, trap, perm] = IDS.get();
        if id == run_all {
            let patch = WeatherLayerPatch {
                fog_start: Some(250.0),
                fog_end: Some(2500.0),
                fog_color: Some(Rgb::new(0.8, 0.55, 0.3)),
                wind_vector: Some(v3(120.0, -40.0, 0.0)),
                precipitation: Some(PrecipitationSpec {
                    kind: PrecipitationKind::Sandstorm,
                    density: 0.8,
                    speed: 1.4,
                    tint: Rgb::new(0.85, 0.65, 0.4),
                }),
                ..WeatherLayerPatch::default()
            };
            weather_sky::set_weather_layer(&storm_spec("dust"), patch).map_err(|e| e.message)?;
            let state = weather_sky::get_weather_state().map_err(|e| e.message)?;
            weather_sky::trigger_lightning(v3(50.0, 60.0, 400.0), 1.5, Rgb::new(0.7, 1.0, 0.8))
                .map_err(|e| e.message)?;

            vfx_render::draw_beam(&sample_beam(4)).map_err(|e| e.message)?;
            let rope = vfx_render::set_rope(None, &sample_beam(6)).map_err(|e| e.message)?;
            let rope2 = vfx_render::set_rope(Some(rope), &sample_beam(8)).map_err(|e| e.message)?;
            if rope2.token != rope.token {
                return Err("rope token changed on update".into());
            }
            let light =
                vfx_render::spawn_dynamic_light(&sample_light(2500.0)).map_err(|e| e.message)?;
            vfx_render::update_light(light, &sample_bone_light(3200.0)).map_err(|e| e.message)?;
            LIGHT.set(Some(light));

            let emitter = vfx_render::spawn_particle_emitter(&sample_particles(0))
                .map_err(|e| e.message)?;
            vfx_render::update_particle_emitter(emitter, &sample_bone_additive_particles())
                .map_err(|e| e.message)?;
            vfx_render::burst_particles(&sample_particles(16)).map_err(|e| e.message)?;
            let _decal = vfx_render::spawn_decal(&DecalSpec {
                position: v3(0.0, 0.0, 0.0),
                normal: v3(0.0, 0.0, 1.0),
                size: 16.0,
                rotation: 0.25,
                color: Rgb::new(0.2, 0.8, 0.3),
                alpha: 0.75,
                texture: "assets/textures/scorch.dds".into(),
                lifetime_secs: 12.0,
            })
            .map_err(|e| e.message)?;
            vfx_render::set_post_process_layer(
                &storm_spec("dust-grade"),
                PostProcessPatch {
                    vignette_intensity: Some(0.35),
                    chromatic_aberration: Some(0.15),
                    saturation: Some(0.85),
                    ..PostProcessPatch::default()
                },
            )
            .map_err(|e| e.message)?;
            let mesh = vfx_render::spawn_mesh_instance(&MeshInstanceSpec {
                asset: "assets/meshes/beacon.glb".into(),
                transform: ident_tf(5.0, 6.0, 7.0),
                tint: Some(Rgb::new(0.6, 0.9, 0.6)),
                visible: true,
            })
            .map_err(|e| e.message)?;
            vfx_render::update_mesh_instance(mesh, ident_tf(8.0, 9.0, 10.0), false)
                .map_err(|e| e.message)?;

            let s2d = audio_3d::play_sound_2d(
                &SoundSource::Asset("assets/audio/rad_thunder.wav".into()),
                0.9,
                1.0,
            )
            .map_err(|e| e.message)?;
            audio_3d::update_sound(s2d, 0.75, 1.35, Some(v3(12.0, 24.0, 36.0)))
                .map_err(|e| e.message)?;
            SOUND.set(Some(s2d));
            let _s3d = audio_3d::play_sound_3d(
                &SoundSource::Form(0x1234),
                v3(10.0, 20.0, 30.0),
                0.8,
                1.0,
                64.0,
                1024.0,
            )
            .map_err(|e| e.message)?;
            let _att = audio_3d::attach_sound_to_ref(
                &SoundSource::Asset("assets/audio/dust_wind.wav".into()),
                0x14,
                0.6,
                1.0,
                32.0,
                512.0,
                true,
            )
            .map_err(|e| e.message)?;
            audio_3d::set_music_layer(&MusicLayerSpec {
                name: "storm-bed".into(),
                source: SoundSource::Asset("assets/audio/dust_wind.wav".into()),
                priority: 5,
                fade_secs: 2.0,
                loop_audio: true,
                volume: 0.7,
            })
            .map_err(|e| e.message)?;

            Ok(Value::Text(format!(
                "ok:wx={:?}:prec={}:r={}:l={}:s={}",
                state.current_weather_id,
                state.effective_precipitation.name(),
                rope.token,
                light.token,
                s2d.token,
            )))
        } else if id == bad {
            let e_path = err_code(audio_3d::play_sound_2d(
                &SoundSource::Asset("assets/../escape.wav".into()),
                1.0,
                1.0,
            ));
            let e_nan = err_code(weather_sky::trigger_lightning(
                v3(f32::NAN, 0.0, 0.0),
                1.0,
                Rgb::new(1.0, 1.0, 1.0),
            ));
            let e_seg = err_code(vfx_render::draw_beam(&sample_beam(0)));
            let e_kind = err_code(if let Some(l) = LIGHT.get() {
                audio_3d::stop_sound(l)
            } else {
                Err(types::Error {
                    code: types::ErrorCode::NotFound,
                    message: "missing".into(),
                })
            });
            let e_glb = err_code(vfx_render::spawn_mesh_instance(&MeshInstanceSpec {
                asset: "assets/../escape.glb".into(),
                transform: ident_tf(0.0, 0.0, 0.0),
                tint: None,
                visible: true,
            }));
            let e_rad = err_code(vfx_render::spawn_particle_emitter(&ParticleEmitterSpec {
                emit_radius: -5.0,
                ..sample_particles(0)
            }));
            Ok(Value::Text(format!(
                "{e_path}|{e_nan}|{e_seg}|{e_kind}|{e_glb}|{e_rad}"
            )))
        } else if id == clear {
            let w1 = weather_sky::clear_weather_layer("dust").map_err(|e| e.message)?;
            let w2 = weather_sky::clear_weather_layer("dust").map_err(|e| e.message)?;
            let p1 = vfx_render::clear_post_process_layer("dust-grade").map_err(|e| e.message)?;
            let m1 = audio_3d::clear_music_layer("storm-bed").map_err(|e| e.message)?;
            let s_stop = if let Some(s) = SOUND.get() {
                audio_3d::stop_sound(s).map_err(|e| e.message)?;
                err_code(audio_3d::stop_sound(s))
            } else {
                "none".into()
            };
            Ok(Value::Text(format!("{w1}:{w2}:{p1}:{m1}:{s_stop}")))
        } else if id == trap {
            let _ = weather_sky::set_weather_layer(
                &storm_spec("transient-trap"),
                WeatherLayerPatch {
                    fog_density: Some(0.9),
                    ..WeatherLayerPatch::default()
                },
            );
            let _ = vfx_render::spawn_dynamic_light(&sample_light(1000.0));
            let _ = audio_3d::play_sound_2d(
                &SoundSource::Asset("assets/audio/rad_thunder.wav".into()),
                1.0,
                1.0,
            );
            std::process::abort()
        } else if id == perm {
            let which = match args {
                [Value::Text(w)] => w.as_str(),
                _ => return Err("expected text arg".into()),
            };
            let res = match which {
                "weather" => err_code(weather_sky::get_weather_state()),
                "vfx" => err_code(vfx_render::draw_beam(&sample_beam(2))),
                "audio" => err_code(audio_3d::play_sound_2d(
                    &SoundSource::Asset("assets/audio/rad_thunder.wav".into()),
                    1.0,
                    1.0,
                )),
                _ => return Err("unknown probe".into()),
            };
            Ok(Value::Text(res))
        } else {
            Err("unknown function".into())
        }
    }

    fn on_shutdown() {
        let w = err_code(weather_sky::set_weather_layer(
            &storm_spec("during-shutdown"),
            WeatherLayerPatch::default(),
        ));
        let l = err_code(vfx_render::spawn_dynamic_light(&sample_light(500.0)));
        let _ = storage::set("shutdown_guard", format!("{w}|{l}").as_bytes());
    }
}

export_codemod_v02!(Phase2aFixture);
