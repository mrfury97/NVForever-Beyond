// SPDX-License-Identifier: MIT OR Apache-2.0
//! Luau API 0.2 modules (`mod_scope`, `weather`, `vfx`, `audio`), installed only
//! when `codemod.api-version() == "0.2"`.
//!
//! Host errors return `nil, { code = "...", message = "..." }` with the WIT
//! error-code spelling. Wrong Luau argument types raise a Luau error.
use mlua::{AnyUserData, Error, Lua, LuaString, MultiValue, Result, Table, UserData, Value};
use nvforever_codemod::types::{Error as HostError, ErrorCode, Quat, Transform, Vec3};
use nvforever_codemod::v02::{
    ai_patrols, animations, audio_3d, combat_pipeline, content, dialogue_audio, events_v02,
    hud_overlay, input_camera, mod_scope, physics_movement, quests_world, rpg_economy,
    spatial_query, status_effects, vehicles, vfx_render, weather_sky,
    ActivatorTarget, AmmoDef, ArmorDef, AxisKind, BeamAnchor, BeamSpec, BlendMode,
    CameraLayerPatch, ConsumableDef, DamageDecision, DamageKind, DecalSpec, DialogueCheck,
    DialogueChoice, DialogueChoiceEvent, DialogueResponse, DialogueTarget, EncounterSpawnerSpec,
    EventKindV02, EventV02, FactionDef, FactionDisposition, FactionRelation, FalloffMode,
    FormLayerPatch, HandleKind, HudBarSpec, HudIconSpec, HudRectSpec, HudTextSpec, LayerSpec,
    LightKind, LightSpec, MeshInstanceSpec, MiscDef, MoveSpeed, MusicLayerSpec, NpcDef,
    NpcFactionRank, NpcItem, OwnedHandle, ParticleEmitterSpec, PerkDef, PostProcessPatch,
    PreDamageEvent, PrecipitationKind, PrecipitationSpec, ProjectileSpec, ProjectileVisual,
    RadialEntry, RadialMenuSpec, Rgb, Rgba, SoundSource, SpawnRefSpec, SwingMode, TextAlign,
    VfxAnchor, WeaponDef, WeatherLayerPatch, WorldObjectDef, WorldObjectKind,
};

/// Opaque handle userdata. Scripts can only pass it back to host APIs.
#[derive(Clone, Copy)]
struct Handle(OwnedHandle);

impl UserData for Handle {}

fn code(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotFound => "not-found",
        ErrorCode::WrongType => "wrong-type",
        ErrorCode::NotLoaded => "not-loaded",
        ErrorCode::InvalidArg => "invalid-arg",
        ErrorCode::Denied => "denied",
        ErrorCode::WrongStage => "wrong-stage",
        ErrorCode::Failed => "failed",
    }
}

fn error_table(lua: &Lua, error: HostError) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("code", code(error.code))?;
    table.set("message", error.message)?;
    Ok(table)
}

pub(crate) fn text(value: &LuaString) -> Result<String> {
    let bytes = value.as_bytes();
    let s = std::str::from_utf8(bytes.as_ref()).map_err(Error::external)?;
    Ok(s.to_owned())
}

pub(crate) fn handle(value: &Value) -> Result<OwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<Handle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a mod_scope handle")),
        _ => Err(Error::runtime("expected a mod_scope handle")),
    }
}

pub(crate) fn wrap_handle(lua: &Lua, h: OwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(Handle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

pub(crate) fn multi_err(lua: &Lua, error: HostError) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([
        Value::Nil,
        Value::Table(error_table(lua, error)?),
    ]))
}

pub(crate) fn multi_ok_unit() -> Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Boolean(true)]))
}

fn num(v: &Value, field: &str) -> Result<f32> {
    match v {
        Value::Number(n) => Ok(*n as f32),
        Value::Integer(n) => Ok(*n as f32),
        _ => Err(Error::runtime(format!("expected number for {field}"))),
    }
}

pub(crate) fn opt_f32(t: &Table, key: &str) -> Result<Option<f32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(num(&v, key)?)),
    }
}

pub(crate) fn req_f32(t: &Table, key: &str) -> Result<f32> {
    let v = t.get::<Value>(key)?;
    num(&v, key)
}

pub(crate) fn opt_u32(t: &Table, key: &str) -> Result<Option<u32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Integer(n) if n >= 0 => u32::try_from(n)
            .map(Some)
            .map_err(|_| Error::runtime(format!("{key} out of u32 range"))),
        Value::Number(n) if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 => {
            Ok(Some(n as u32))
        }
        _ => Err(Error::runtime(format!("expected non-negative integer for {key}"))),
    }
}

fn req_u32(t: &Table, key: &str) -> Result<u32> {
    opt_u32(t, key)?.ok_or_else(|| Error::runtime(format!("missing integer {key}")))
}

pub(crate) fn opt_i32(t: &Table, key: &str) -> Result<Option<i32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Integer(n) => Ok(Some(n)),
        Value::Number(n)
            if n.is_finite()
                && n.fract() == 0.0
                && n >= i32::MIN as f64
                && n <= i32::MAX as f64 =>
        {
            Ok(Some(n as i32))
        }
        _ => Err(Error::runtime(format!("expected integer for {key}"))),
    }
}

pub(crate) fn opt_bool(t: &Table, key: &str) -> Result<Option<bool>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Boolean(b) => Ok(Some(b)),
        _ => Err(Error::runtime(format!("expected boolean for {key}"))),
    }
}

pub(crate) fn opt_str(t: &Table, key: &str) -> Result<Option<String>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(text(&s)?)),
        _ => Err(Error::runtime(format!("expected string for {key}"))),
    }
}

fn req_str(t: &Table, key: &str) -> Result<String> {
    opt_str(t, key)?.ok_or_else(|| Error::runtime(format!("missing string {key}")))
}

fn parse_rgb_value(v: &Value, field: &str) -> Result<Rgb> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected rgb table for {field}")));
    };
    let r = match t.get::<Value>("r")? {
        Value::Nil => num(&t.get::<Value>(1)?, field)?,
        val => num(&val, field)?,
    };
    let g = match t.get::<Value>("g")? {
        Value::Nil => num(&t.get::<Value>(2)?, field)?,
        val => num(&val, field)?,
    };
    let b = match t.get::<Value>("b")? {
        Value::Nil => num(&t.get::<Value>(3)?, field)?,
        val => num(&val, field)?,
    };
    Ok(Rgb { r, g, b })
}

fn opt_rgb(t: &Table, key: &str) -> Result<Option<Rgb>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(parse_rgb_value(&v, key)?)),
    }
}

pub(crate) fn parse_vec3_value(v: &Value, field: &str) -> Result<Vec3> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected vec3 table for {field}")));
    };
    let x = match t.get::<Value>("x")? {
        Value::Nil => num(&t.get::<Value>(1)?, field)?,
        val => num(&val, field)?,
    };
    let y = match t.get::<Value>("y")? {
        Value::Nil => num(&t.get::<Value>(2)?, field)?,
        val => num(&val, field)?,
    };
    let z = match t.get::<Value>("z")? {
        Value::Nil => num(&t.get::<Value>(3)?, field)?,
        val => num(&val, field)?,
    };
    Ok(Vec3 { x, y, z })
}

fn opt_vec3(t: &Table, key: &str) -> Result<Option<Vec3>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(parse_vec3_value(&v, key)?)),
    }
}

fn parse_quat_value(v: &Value, field: &str) -> Result<Quat> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected quat table for {field}")));
    };
    Ok(Quat {
        x: req_f32(t, "x")?,
        y: req_f32(t, "y")?,
        z: req_f32(t, "z")?,
        w: req_f32(t, "w")?,
    })
}

pub(crate) fn parse_transform(t: &Table) -> Result<Transform> {
    let translation = parse_vec3_value(&t.get::<Value>("translation")?, "translation")?;
    let rotation = match t.get::<Value>("rotation")? {
        Value::Nil => Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
        v => parse_quat_value(&v, "rotation")?,
    };
    let scale = opt_f32(t, "scale")?.unwrap_or(1.0);
    Ok(Transform {
        translation,
        rotation,
        scale,
    })
}

pub(crate) fn parse_layer_spec(t: &Table) -> Result<LayerSpec> {
    let name = req_str(t, "name")?;
    let priority = opt_i32(t, "priority")?.unwrap_or(0);
    let weight = opt_f32(t, "weight")?.unwrap_or(1.0);
    let mode = match opt_str(t, "mode")? {
        None => BlendMode::Override,
        Some(m) => BlendMode::from_name(&m)
            .ok_or_else(|| Error::runtime(format!("unknown blend mode {m:?}")))?,
    };
    Ok(LayerSpec {
        name,
        priority,
        weight,
        mode,
    })
}

fn parse_precip(v: &Value) -> Result<PrecipitationSpec> {
    let Value::Table(t) = v else {
        return Err(Error::runtime("expected precipitation table"));
    };
    let kind_name = req_str(t, "kind")?;
    let kind = PrecipitationKind::from_name(&kind_name)
        .ok_or_else(|| Error::runtime(format!("unknown precipitation kind {kind_name:?}")))?;
    let density = opt_f32(t, "density")?.unwrap_or(0.5);
    let speed = opt_f32(t, "speed")?.unwrap_or(1.0);
    let tint = opt_rgb(t, "tint")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0));
    Ok(PrecipitationSpec {
        kind,
        density,
        speed,
        tint,
    })
}

fn parse_weather_patch(t: &Table) -> Result<WeatherLayerPatch> {
    let precipitation = match t.get::<Value>("precipitation")? {
        Value::Nil => None,
        v => Some(parse_precip(&v)?),
    };
    Ok(WeatherLayerPatch {
        sky_zenith: opt_rgb(t, "sky_zenith")?,
        sky_horizon: opt_rgb(t, "sky_horizon")?,
        sky_lower: opt_rgb(t, "sky_lower")?,
        sun_color: opt_rgb(t, "sun_color")?,
        sun_direction: opt_vec3(t, "sun_direction")?,
        ambient_color: opt_rgb(t, "ambient_color")?,
        ambient_intensity: opt_f32(t, "ambient_intensity")?,
        directional_color: opt_rgb(t, "directional_color")?,
        directional_intensity: opt_f32(t, "directional_intensity")?,
        rtgi_tint: opt_rgb(t, "rtgi_tint")?,
        rtgi_bounce_multiplier: opt_f32(t, "rtgi_bounce_multiplier")?,
        fog_start: opt_f32(t, "fog_start")?,
        fog_end: opt_f32(t, "fog_end")?,
        fog_density: opt_f32(t, "fog_density")?,
        fog_color: opt_rgb(t, "fog_color")?,
        cloud_speed: opt_f32(t, "cloud_speed")?,
        cloud_coverage: opt_f32(t, "cloud_coverage")?,
        cloud_opacity: opt_f32(t, "cloud_opacity")?,
        cloud_tint: opt_rgb(t, "cloud_tint")?,
        wind_vector: opt_vec3(t, "wind_vector")?,
        wind_turbulence: opt_f32(t, "wind_turbulence")?,
        precipitation,
    })
}

fn parse_beam_anchor(v: &Value, field: &str) -> Result<BeamAnchor> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected beam anchor table for {field}")));
    };
    if let Some(bone) = opt_str(t, "bone")? {
        let actor = req_u32(t, "actor")?;
        return Ok(BeamAnchor::Bone((actor, bone)));
    }
    if let Value::Table(world) = t.get::<Value>("world")? {
        return Ok(BeamAnchor::World(parse_vec3_value(
            &Value::Table(world),
            field,
        )?));
    }
    Ok(BeamAnchor::World(parse_vec3_value(v, field)?))
}

fn parse_beam_spec(t: &Table) -> Result<BeamSpec> {
    let start = parse_beam_anchor(&t.get::<Value>("start")?, "start")?;
    let end = parse_beam_anchor(&t.get::<Value>("end")?, "end")?;
    let width = req_f32(t, "width")?;
    let color = opt_rgb(t, "color")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0));
    let alpha = opt_f32(t, "alpha")?.unwrap_or(1.0);
    let sag = opt_f32(t, "sag")?.unwrap_or(0.0);
    let seg_u32 = opt_u32(t, "segments")?.unwrap_or(1);
    let segments = u16::try_from(seg_u32).unwrap_or(u16::MAX);
    let emissive = opt_bool(t, "emissive")?.unwrap_or(true);
    Ok(BeamSpec {
        start,
        end,
        width,
        color,
        alpha,
        sag,
        segments,
        emissive,
    })
}

fn parse_vfx_anchor(t: &Table) -> Result<VfxAnchor> {
    let v = match t.get::<Value>("anchor")? {
        Value::Nil => t.get::<Value>("position")?,
        anchor_v => anchor_v,
    };
    let Value::Table(a) = &v else {
        return Err(Error::runtime("expected anchor or position table"));
    };
    if let Some(bone) = opt_str(a, "bone")? {
        let actor = req_u32(a, "actor")?;
        let local_offset = opt_vec3(a, "local_offset")?.unwrap_or(Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        return Ok(VfxAnchor::Bone((actor, bone, local_offset)));
    }
    if let Value::Table(world) = a.get::<Value>("world")? {
        return Ok(VfxAnchor::World(parse_vec3_value(
            &Value::Table(world),
            "anchor.world",
        )?));
    }
    Ok(VfxAnchor::World(parse_vec3_value(&v, "anchor")?))
}

fn parse_light_spec(t: &Table) -> Result<LightSpec> {
    let kind = match opt_str(t, "kind")? {
        None => LightKind::Point,
        Some(k) => LightKind::from_name(&k)
            .ok_or_else(|| Error::runtime(format!("unknown light kind {k:?}")))?,
    };
    Ok(LightSpec {
        kind,
        anchor: parse_vfx_anchor(t)?,
        direction: opt_vec3(t, "direction")?,
        color: opt_rgb(t, "color")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0)),
        intensity: req_f32(t, "intensity")?,
        radius: req_f32(t, "radius")?,
        inner_angle: opt_f32(t, "inner_angle")?.unwrap_or(0.0),
        outer_angle: opt_f32(t, "outer_angle")?.unwrap_or(0.6),
        casts_shadows: opt_bool(t, "cast_shadows")?.or(opt_bool(t, "casts_shadows")?).unwrap_or(false),
        flicker_amplitude: opt_f32(t, "flicker_amplitude")?.unwrap_or(0.0),
        flicker_hz: opt_f32(t, "flicker_hz")?.unwrap_or(0.0),
    })
}

fn parse_particle_spec(t: &Table) -> Result<ParticleEmitterSpec> {
    Ok(ParticleEmitterSpec {
        anchor: parse_vfx_anchor(t)?,
        velocity: opt_vec3(t, "velocity")?.unwrap_or(Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }),
        spread_angle: opt_f32(t, "spread_angle")?.unwrap_or(0.35),
        rate: opt_f32(t, "rate")?.unwrap_or(10.0),
        lifetime: req_f32(t, "lifetime")?,
        size_start: opt_f32(t, "size_start")?.unwrap_or(4.0),
        size_end: opt_f32(t, "size_end")?.unwrap_or(1.0),
        color_start: opt_rgb(t, "color_start")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0)),
        color_end: opt_rgb(t, "color_end")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0)),
        alpha: opt_f32(t, "alpha")?.unwrap_or(1.0),
        gravity: opt_f32(t, "gravity")?.unwrap_or(0.0),
        texture: opt_str(t, "texture")?,
        burst_count: opt_u32(t, "burst_count")?.unwrap_or(0),
        additive: opt_bool(t, "additive")?.unwrap_or(false),
        emit_radius: opt_f32(t, "emit_radius")?.unwrap_or(0.0),
    })
}

fn parse_decal_spec(t: &Table) -> Result<DecalSpec> {
    Ok(DecalSpec {
        position: parse_vec3_value(&t.get::<Value>("position")?, "position")?,
        normal: parse_vec3_value(&t.get::<Value>("normal")?, "normal")?,
        size: req_f32(t, "size")?,
        rotation: opt_f32(t, "rotation")?.unwrap_or(0.0),
        color: opt_rgb(t, "color")?.unwrap_or(Rgb::new(1.0, 1.0, 1.0)),
        alpha: opt_f32(t, "alpha")?.unwrap_or(1.0),
        texture: req_str(t, "texture")?,
        lifetime_secs: opt_f32(t, "lifetime_secs")?.unwrap_or(10.0),
    })
}

fn parse_post_patch(t: &Table) -> Result<PostProcessPatch> {
    Ok(PostProcessPatch {
        vignette_intensity: opt_f32(t, "vignette_intensity")?,
        chromatic_aberration: opt_f32(t, "chromatic_aberration")?,
        radial_blur_intensity: opt_f32(t, "radial_blur_intensity")?,
        grade_tint: opt_rgb(t, "grade_tint")?,
        saturation: opt_f32(t, "saturation")?,
        contrast: opt_f32(t, "contrast")?,
        night_vision_intensity: opt_f32(t, "night_vision_intensity")?,
    })
}

fn parse_mesh_spec(t: &Table) -> Result<MeshInstanceSpec> {
    let transform_table = t.get::<Table>("transform")?;
    Ok(MeshInstanceSpec {
        asset: req_str(t, "asset")?,
        transform: parse_transform(&transform_table)?,
        tint: opt_rgb(t, "tint")?,
        visible: opt_bool(t, "visible")?.unwrap_or(true),
    })
}

fn parse_sound_source(v: &Value) -> Result<SoundSource> {
    match v {
        Value::String(s) => Ok(SoundSource::Asset(text(s)?)),
        Value::Integer(n) if *n >= 0 => {
            let id = u32::try_from(*n).map_err(|_| Error::runtime("sound form-id out of range"))?;
            Ok(SoundSource::Form(id))
        }
        Value::Number(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n <= u32::MAX as f64 => {
            Ok(SoundSource::Form(*n as u32))
        }
        Value::Table(t) => {
            if let Some(asset) = opt_str(t, "asset")? {
                Ok(SoundSource::Asset(asset))
            } else if let Some(form) = opt_u32(t, "form")? {
                Ok(SoundSource::Form(form))
            } else {
                Err(Error::runtime("sound source table needs 'asset' or 'form'"))
            }
        }
        _ => Err(Error::runtime(
            "expected sound source string, form id, or { asset | form } table",
        )),
    }
}

fn parse_music_spec(t: &Table) -> Result<MusicLayerSpec> {
    Ok(MusicLayerSpec {
        name: req_str(t, "name")?,
        source: parse_sound_source(&t.get::<Value>("source")?)?,
        priority: opt_i32(t, "priority")?.unwrap_or(0),
        fade_secs: opt_f32(t, "fade_secs")?.unwrap_or(1.5),
        loop_audio: opt_bool(t, "loop_audio")?.unwrap_or(true),
        volume: opt_f32(t, "volume")?.unwrap_or(1.0),
    })
}

pub fn install(lua: &Lua) -> Result<()> {
    install_mod_scope(lua)?;
    install_weather(lua)?;
    install_vfx(lua)?;
    install_audio(lua)?;
    install_physics(lua)?;
    install_input(lua)?;
    install_camera(lua)?;
    install_anim(lua)?;
    install_spatial(lua)?;
    install_events_v02(lua)?;
    install_hud_overlay(lua)?;
    install_combat_pipeline(lua)?;
    install_content(lua)?;
    install_ai_patrols(lua)?;
    install_dialogue_audio(lua)?;
    install_quests_world(lua)?;
    install_rpg_economy(lua)?;
    install_status_effects(lua)?;
    install_vehicles(lua)?;
    Ok(())
}

fn install_mod_scope(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "clear_layer",
        lua.create_function(|lua, name: LuaString| match mod_scope::clear_layer(&text(&name)?) {
            Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "release_handle",
        lua.create_function(|lua, value: Value| match mod_scope::release_handle(handle(&value)?) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "handle",
        lua.create_function(|lua, (token, kind): (f64, LuaString)| {
            if !token.is_finite()
                || token.fract() != 0.0
                || token < 1.0
                || token > 9_007_199_254_740_991.0
            {
                return Err(Error::runtime("handle tokens are positive integers"));
            }
            let token = token as u64;
            let kind = HandleKind::from_name(&text(&kind)?)
                .ok_or_else(|| Error::runtime("unknown handle kind"))?;
            let ud: AnyUserData = lua.create_userdata(Handle(OwnedHandle { token, kind }))?;
            Ok(ud)
        })?,
    )?;
    lib.set(
        "token",
        lua.create_function(|_, value: Value| {
            let token = handle(&value)?.token;
            if token > 9_007_199_254_740_991 {
                return Err(Error::runtime(
                    "handle token exceeds the Luau exact integer range",
                ));
            }
            Ok(token as f64)
        })?,
    )?;
    lib.set(
        "kind",
        lua.create_function(|_, value: Value| Ok(handle(&value)?.kind.name()))?,
    )?;
    lua.globals().set("mod_scope", lib)?;
    Ok(())
}

fn install_weather(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "set_layer",
        lua.create_function(|lua, (spec_tbl, patch_tbl): (Table, Table)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            let patch = parse_weather_patch(&patch_tbl)?;
            match weather_sky::set_weather_layer(&spec, patch) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "clear_layer",
        lua.create_function(|lua, name: LuaString| {
            match weather_sky::clear_weather_layer(&text(&name)?) {
                Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "get_state",
        lua.create_function(|lua, ()| match weather_sky::get_weather_state() {
            Ok(state) => {
                let out = lua.create_table()?;
                if let Some(id) = state.current_weather_id {
                    out.set("current_weather_id", id)?;
                }
                if let Some(id) = state.outgoing_weather_id {
                    out.set("outgoing_weather_id", id)?;
                }
                out.set("transition", state.transition)?;
                let wind = lua.create_table()?;
                wind.set("x", state.effective_wind.x)?;
                wind.set("y", state.effective_wind.y)?;
                wind.set("z", state.effective_wind.z)?;
                out.set("effective_wind", wind)?;
                out.set("effective_fog_start", state.effective_fog_start)?;
                out.set("effective_fog_end", state.effective_fog_end)?;
                out.set("effective_fog_density", state.effective_fog_density)?;
                out.set("effective_cloud_coverage", state.effective_cloud_coverage)?;
                out.set(
                    "effective_precipitation",
                    state.effective_precipitation.name(),
                )?;
                out.set("is_interior", state.is_interior)?;
                out.set("is_underwater", state.is_underwater)?;
                Ok(MultiValue::from_iter([Value::Table(out)]))
            }
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "trigger_lightning",
        lua.create_function(|lua, (pos_v, intensity, color_v): (Value, f32, Value)| {
            let pos = parse_vec3_value(&pos_v, "pos")?;
            let color = parse_rgb_value(&color_v, "color")?;
            match weather_sky::trigger_lightning(pos, intensity, color) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("weather", lib)?;
    Ok(())
}

fn install_vfx(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "draw_beam",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_beam_spec(&spec_tbl)?;
            match vfx_render::draw_beam(&spec) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_rope",
        lua.create_function(|lua, (existing, spec_tbl): (Value, Table)| {
            let existing = match existing {
                Value::Nil => None,
                v => Some(handle(&v)?),
            };
            let spec = parse_beam_spec(&spec_tbl)?;
            match vfx_render::set_rope(existing, &spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "spawn_dynamic_light",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_light_spec(&spec_tbl)?;
            match vfx_render::spawn_dynamic_light(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "update_light",
        lua.create_function(|lua, (h_val, spec_tbl): (Value, Table)| {
            let h = handle(&h_val)?;
            let spec = parse_light_spec(&spec_tbl)?;
            match vfx_render::update_light(h, &spec) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "spawn_particle_emitter",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_particle_spec(&spec_tbl)?;
            match vfx_render::spawn_particle_emitter(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "update_particle_emitter",
        lua.create_function(|lua, (h_val, spec_tbl): (Value, Table)| {
            let h = handle(&h_val)?;
            let spec = parse_particle_spec(&spec_tbl)?;
            match vfx_render::update_particle_emitter(h, &spec) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "burst_particles",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_particle_spec(&spec_tbl)?;
            match vfx_render::burst_particles(&spec) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "spawn_decal",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_decal_spec(&spec_tbl)?;
            match vfx_render::spawn_decal(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_post_process_layer",
        lua.create_function(|lua, (spec_tbl, patch_tbl): (Table, Table)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            let patch = parse_post_patch(&patch_tbl)?;
            match vfx_render::set_post_process_layer(&spec, patch) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "clear_post_process_layer",
        lua.create_function(|lua, name: LuaString| {
            match vfx_render::clear_post_process_layer(&text(&name)?) {
                Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "spawn_mesh_instance",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_mesh_spec(&spec_tbl)?;
            match vfx_render::spawn_mesh_instance(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "update_mesh_instance",
        lua.create_function(|lua, (h_val, tf_tbl, visible): (Value, Table, bool)| {
            let h = handle(&h_val)?;
            let tf = parse_transform(&tf_tbl)?;
            match vfx_render::update_mesh_instance(h, tf, visible) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("vfx", lib)?;
    Ok(())
}

fn install_audio(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "play_sound_2d",
        lua.create_function(
            |lua, (source_v, volume, pitch): (Value, Option<f32>, Option<f32>)| {
                let source = parse_sound_source(&source_v)?;
                match audio_3d::play_sound_2d(&source, volume.unwrap_or(1.0), pitch.unwrap_or(1.0))
                {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "play_sound_3d",
        lua.create_function(
            |lua,
             (source_v, pos_v, volume, pitch, min_dist, max_dist): (
                Value,
                Value,
                f32,
                f32,
                f32,
                f32,
            )| {
                let source = parse_sound_source(&source_v)?;
                let pos = parse_vec3_value(&pos_v, "pos")?;
                match audio_3d::play_sound_3d(&source, pos, volume, pitch, min_dist, max_dist) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "attach_sound_to_ref",
        lua.create_function(
            |lua,
             (source_v, target, volume, pitch, min_dist, max_dist, loop_audio): (
                Value,
                u32,
                f32,
                f32,
                f32,
                f32,
                bool,
            )| {
                let source = parse_sound_source(&source_v)?;
                match audio_3d::attach_sound_to_ref(
                    &source, target, volume, pitch, min_dist, max_dist, loop_audio,
                ) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "update_sound",
        lua.create_function(
            |lua, (h_val, volume, pitch, pos_v): (Value, f32, f32, Option<Value>)| {
                let h = handle(&h_val)?;
                let pos = match pos_v {
                    None | Some(Value::Nil) => None,
                    Some(v) => Some(parse_vec3_value(&v, "pos")?),
                };
                match audio_3d::update_sound(h, volume, pitch, pos) {
                    Ok(()) => multi_ok_unit(),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "set_music_layer",
        lua.create_function(|lua, spec_tbl: Table| {
            let spec = parse_music_spec(&spec_tbl)?;
            match audio_3d::set_music_layer(&spec) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "clear_music_layer",
        lua.create_function(|lua, name: LuaString| {
            match audio_3d::clear_music_layer(&text(&name)?) {
                Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "stop_sound",
        lua.create_function(|lua, h_val: Value| match audio_3d::stop_sound(handle(&h_val)?) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lua.globals().set("audio", lib)?;
    Ok(())
}

fn vec3_table(lua: &Lua, v: Vec3) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("x", v.x)?;
    t.set("y", v.y)?;
    t.set("z", v.z)?;
    Ok(t)
}

pub(crate) fn parse_camera_patch(t: &Table) -> Result<CameraLayerPatch> {
    Ok(CameraLayerPatch {
        local_offset: opt_vec3(t, "local_offset")?,
        world_target: opt_vec3(t, "world_target")?,
        override_pos: opt_vec3(t, "override_pos")?,
        look_at: opt_vec3(t, "look_at")?,
        lock_player_movement: opt_bool(t, "lock_player_movement")?,
        fov_offset: opt_f32(t, "fov_offset")?,
        fov_multiplier: opt_f32(t, "fov_multiplier")?,
        roll_deg: opt_f32(t, "roll_deg")?,
        trauma_shake: opt_f32(t, "trauma_shake")?,
        orbit_distance: opt_f32(t, "orbit_distance")?,
        pitch_min_deg: opt_f32(t, "pitch_min_deg")?,
        pitch_max_deg: opt_f32(t, "pitch_max_deg")?,
    })
}

fn install_physics(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "get_velocity",
        lua.create_function(|lua, r: u32| match physics_movement::get_velocity(r) {
            Ok(v) => Ok(MultiValue::from_iter([Value::Table(vec3_table(lua, v)?)])),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "set_velocity",
        lua.create_function(|lua, (r, v): (u32, Value)| {
            let vel = parse_vec3_value(&v, "vel")?;
            match physics_movement::set_velocity(r, vel) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "add_impulse",
        lua.create_function(|lua, (r, v): (u32, Value)| {
            let imp = parse_vec3_value(&v, "impulse")?;
            match physics_movement::add_impulse(r, imp) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_gravity_scale",
        lua.create_function(|lua, (spec_tbl, r, scale): (Table, u32, f32)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            match physics_movement::set_gravity_scale(&spec, r, scale) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_air_control",
        lua.create_function(|lua, (spec_tbl, scale): (Table, f32)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            match physics_movement::set_air_control(&spec, scale) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_speed_multiplier",
        lua.create_function(|lua, (spec_tbl, r, scale): (Table, u32, f32)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            match physics_movement::set_speed_multiplier(&spec, r, scale) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_friction_scale",
        lua.create_function(|lua, (spec_tbl, r, scale): (Table, u32, f32)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            match physics_movement::set_friction_scale(&spec, r, scale) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "set_air_drag",
        lua.create_function(
            |lua, (spec_tbl, r, drag, glide_lift): (Table, u32, f32, f32)| {
                let spec = parse_layer_spec(&spec_tbl)?;
                match physics_movement::set_air_drag(&spec, r, drag, glide_lift) {
                    Ok(()) => multi_ok_unit(),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "set_time_scale",
        lua.create_function(
            |lua, (spec_tbl, world_scale, player_scale): (Table, f32, f32)| {
                let spec = parse_layer_spec(&spec_tbl)?;
                match physics_movement::set_time_scale(&spec, world_scale, player_scale) {
                    Ok(()) => multi_ok_unit(),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "sweep_capsule",
        lua.create_function(
            |lua, (from_v, to_v, radius, height): (Value, Value, f32, f32)| {
                let from = parse_vec3_value(&from_v, "from")?;
                let to = parse_vec3_value(&to_v, "to")?;
                match physics_movement::sweep_capsule(from, to, radius, height) {
                    Ok(None) => Ok(MultiValue::from_iter([Value::Nil])),
                    Ok(Some(h)) => {
                        let out = lua.create_table()?;
                        out.set("point", vec3_table(lua, h.point)?)?;
                        out.set("normal", vec3_table(lua, h.normal)?)?;
                        out.set("distance", h.distance)?;
                        if let Some(id) = h.hit_ref {
                            out.set("hit_ref", id)?;
                        }
                        if let Some(mat) = h.material {
                            out.set("material", mat)?;
                        }
                        Ok(MultiValue::from_iter([Value::Table(out)]))
                    }
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "find_ledge",
        lua.create_function(
            |lua, (origin_v, fwd_v, max_height, max_reach): (Value, Value, f32, f32)| {
                let origin = parse_vec3_value(&origin_v, "origin")?;
                let forward = parse_vec3_value(&fwd_v, "forward")?;
                match physics_movement::find_ledge(origin, forward, max_height, max_reach) {
                    Ok(None) => Ok(MultiValue::from_iter([Value::Nil])),
                    Ok(Some(h)) => {
                        let out = lua.create_table()?;
                        out.set("target_point", vec3_table(lua, h.target_point)?)?;
                        out.set("surface_normal", vec3_table(lua, h.surface_normal)?)?;
                        out.set("ledge_height", h.ledge_height)?;
                        Ok(MultiValue::from_iter([Value::Table(out)]))
                    }
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "ground_info",
        lua.create_function(|lua, r: u32| match physics_movement::ground_info(r) {
            Ok(info) => {
                let out = lua.create_table()?;
                out.set("grounded", info.grounded)?;
                out.set("slope_angle_deg", info.slope_angle_deg)?;
                out.set("ground_distance", info.ground_distance)?;
                if let Some(mat) = info.surface_material {
                    out.set("surface_material", mat)?;
                }
                if let Some(wn) = info.wall_contact_normal {
                    out.set("wall_contact_normal", vec3_table(lua, wn)?)?;
                }
                Ok(MultiValue::from_iter([Value::Table(out)]))
            }
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "attach_tether",
        lua.create_function(
            |lua,
             (r, anchor_v, rest_length, stiffness, damping, mode_s): (
                u32,
                Value,
                f32,
                f32,
                f32,
                Option<LuaString>,
            )| {
                let anchor = parse_vec3_value(&anchor_v, "anchor_pos")?;
                let mode = match mode_s {
                    None => SwingMode::Pendulum,
                    Some(s) => {
                        let m = text(&s)?;
                        SwingMode::from_name(&m)
                            .ok_or_else(|| Error::runtime(format!("unknown swing mode {m:?}")))?
                    }
                };
                match physics_movement::attach_tether(
                    r,
                    anchor,
                    rest_length,
                    stiffness,
                    damping,
                    mode,
                ) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "update_tether",
        lua.create_function(|lua, (h_val, anchor_v, rest_length): (Value, Value, f32)| {
            let h = handle(&h_val)?;
            let anchor = parse_vec3_value(&anchor_v, "anchor_pos")?;
            match physics_movement::update_tether(h, anchor, rest_length) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "detach_tether",
        lua.create_function(|lua, h_val: Value| match physics_movement::detach_tether(handle(&h_val)?) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    lib.set(
        "apply_radial_impulse",
        lua.create_function(
            |lua,
             (origin_v, radius, force, falloff_s, upward_lift, affect_actors): (
                Value,
                f32,
                f32,
                Option<LuaString>,
                Option<f32>,
                Option<bool>,
            )| {
                let origin = parse_vec3_value(&origin_v, "origin")?;
                let falloff = match falloff_s {
                    None => FalloffMode::Linear,
                    Some(s) => {
                        let m = text(&s)?;
                        FalloffMode::from_name(&m)
                            .ok_or_else(|| Error::runtime(format!("unknown falloff mode {m:?}")))?
                    }
                };
                match physics_movement::apply_radial_impulse(
                    origin,
                    radius,
                    force,
                    falloff,
                    upward_lift.unwrap_or(0.0),
                    affect_actors.unwrap_or(false),
                ) {
                    Ok(count) => Ok(MultiValue::from_iter([Value::Integer(count as i32)])),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "set_ragdoll",
        lua.create_function(|lua, (r, enabled): (u32, bool)| {
            match physics_movement::set_ragdoll(r, enabled) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "grab_ref",
        lua.create_function(
            |lua, (r, hold_v, stiffness, damping): (u32, Value, f32, f32)| {
                let hold = parse_vec3_value(&hold_v, "hold_point")?;
                match physics_movement::grab_ref(r, hold, stiffness, damping) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "update_grab",
        lua.create_function(|lua, (h_val, hold_v): (Value, Value)| {
            let h = handle(&h_val)?;
            let hold = parse_vec3_value(&hold_v, "hold_point")?;
            match physics_movement::update_grab(h, hold) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "release_grab",
        lua.create_function(|lua, (h_val, throw_v): (Value, Value)| {
            let h = handle(&h_val)?;
            let throw = match throw_v {
                Value::Nil => None,
                v => Some(parse_vec3_value(&v, "throw_impulse")?),
            };
            match physics_movement::release_grab(h, throw) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("physics", lib)?;
    Ok(())
}

fn install_input(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "register_action",
        lua.create_function(|lua, (name, bind): (LuaString, LuaString)| {
            match input_camera::register_action(&text(&name)?, &text(&bind)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "is_pressed",
        lua.create_function(|_, name: LuaString| Ok(input_camera::is_pressed(&text(&name)?)))?,
    )?;
    lib.set(
        "just_pressed",
        lua.create_function(|_, name: LuaString| Ok(input_camera::just_pressed(&text(&name)?)))?,
    )?;
    lib.set(
        "just_released",
        lua.create_function(|_, name: LuaString| Ok(input_camera::just_released(&text(&name)?)))?,
    )?;
    lib.set(
        "axis",
        lua.create_function(|_, kind_s: LuaString| {
            let k = text(&kind_s)?;
            let kind = AxisKind::from_name(&k)
                .ok_or_else(|| Error::runtime(format!("unknown axis kind {k:?}")))?;
            Ok(input_camera::axis(kind))
        })?,
    )?;
    lib.set(
        "consume_control",
        lua.create_function(|lua, name: LuaString| {
            match input_camera::consume_control(&text(&name)?) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("input", lib)?;
    Ok(())
}

fn install_camera(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "set_layer",
        lua.create_function(|lua, (spec_tbl, patch_tbl): (Table, Table)| {
            let spec = parse_layer_spec(&spec_tbl)?;
            let patch = parse_camera_patch(&patch_tbl)?;
            match input_camera::set_camera_layer(&spec, patch) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "clear_layer",
        lua.create_function(|lua, name: LuaString| {
            match input_camera::clear_camera_layer(&text(&name)?) {
                Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("camera", lib)?;
    Ok(())
}

fn install_anim(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "play",
        lua.create_function(
            |lua,
             (r, asset, layer, blend_in, speed, loop_anim): (
                u32,
                LuaString,
                Option<u8>,
                Option<f32>,
                Option<f32>,
                Option<bool>,
            )| {
                match animations::play_anim(
                    r,
                    &text(&asset)?,
                    layer.unwrap_or(0),
                    blend_in.unwrap_or(0.15),
                    speed.unwrap_or(1.0),
                    loop_anim.unwrap_or(false),
                ) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "stop",
        lua.create_function(|lua, (h_val, blend_out): (Value, Option<f32>)| {
            let h = handle(&h_val)?;
            match animations::stop_anim(h, blend_out.unwrap_or(0.15)) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "attach_prop_to_bone",
        lua.create_function(
            |lua, (r, bone, mesh_asset, tf_tbl): (u32, LuaString, LuaString, Table)| {
                let tf = parse_transform(&tf_tbl)?;
                match animations::attach_prop_to_bone(r, &text(&bone)?, &text(&mesh_asset)?, tf) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lua.globals().set("anim", lib)?;
    Ok(())
}

fn install_spatial(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "actors_in_radius",
        lua.create_function(|lua, (pos_v, radius, max_count): (Value, f32, Option<u32>)| {
            let pos = parse_vec3_value(&pos_v, "pos")?;
            match spatial_query::actors_in_radius(pos, radius, max_count.unwrap_or(64)) {
                Ok(ids) => {
                    let out = lua.create_table()?;
                    for (i, id) in ids.into_iter().enumerate() {
                        out.set(i + 1, id)?;
                    }
                    Ok(MultiValue::from_iter([Value::Table(out)]))
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "refs_in_radius",
        lua.create_function(
            |lua, (pos_v, radius, types_v, max_count): (Value, f32, Value, Option<u32>)| {
                let pos = parse_vec3_value(&pos_v, "pos")?;
                let mut form_types = Vec::new();
                if let Value::Table(tbl) = types_v {
                    for pair in tbl.sequence_values::<LuaString>() {
                        form_types.push(text(&pair?)?);
                    }
                } else if !types_v.is_nil() {
                    return Err(Error::runtime("expected table of form type strings or nil"));
                }
                match spatial_query::refs_in_radius(
                    pos,
                    radius,
                    &form_types,
                    max_count.unwrap_or(64),
                ) {
                    Ok(ids) => {
                        let out = lua.create_table()?;
                        for (i, id) in ids.into_iter().enumerate() {
                            out.set(i + 1, id)?;
                        }
                        Ok(MultiValue::from_iter([Value::Table(out)]))
                    }
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "find_navmesh_path",
        lua.create_function(|lua, (from_v, to_v): (Value, Value)| {
            let from = parse_vec3_value(&from_v, "from")?;
            let to = parse_vec3_value(&to_v, "to")?;
            match spatial_query::find_navmesh_path(from, to) {
                Ok(pts) => {
                    let out = lua.create_table()?;
                    for (i, pt) in pts.into_iter().enumerate() {
                        out.set(i + 1, vec3_table(lua, pt)?)?;
                    }
                    Ok(MultiValue::from_iter([Value::Table(out)]))
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "sample_terrain_height",
        lua.create_function(|_, (x, y): (f32, f32)| Ok(spatial_query::sample_terrain_height(x, y)))?,
    )?;
    lib.set(
        "get_biome",
        lua.create_function(|_, pos_v: Value| {
            let pos = parse_vec3_value(&pos_v, "pos")?;
            Ok(spatial_query::get_biome(pos))
        })?,
    )?;
    lib.set(
        "raycast",
        lua.create_function(|lua, (from_v, to_v): (Value, Value)| {
            let from = parse_vec3_value(&from_v, "from")?;
            let to = parse_vec3_value(&to_v, "to")?;
            match spatial_query::raycast(from, to) {
                Ok(None) => Ok(MultiValue::from_iter([Value::Nil])),
                Ok(Some(h)) => {
                    let out = lua.create_table()?;
                    out.set("point", vec3_table(lua, h.point)?)?;
                    out.set("normal", vec3_table(lua, h.normal)?)?;
                    out.set("distance", h.distance)?;
                    if let Some(id) = h.hit_ref {
                        out.set("hit_ref", id)?;
                    }
                    if let Some(mat) = h.material {
                        out.set("material", mat)?;
                    }
                    Ok(MultiValue::from_iter([Value::Table(out)]))
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("spatial", lib)?;
    Ok(())
}

fn install_events_v02(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "subscribe",
        lua.create_function(|lua, kind_s: LuaString| {
            let k = text(&kind_s)?;
            let kind = EventKindV02::from_name(&k)
                .ok_or_else(|| Error::runtime(format!("unknown events_v02 kind {k:?}")))?;
            match events_v02::subscribe(kind) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lib.set(
        "unsubscribe",
        lua.create_function(|lua, kind_s: LuaString| {
            let k = text(&kind_s)?;
            let kind = EventKindV02::from_name(&k)
                .ok_or_else(|| Error::runtime(format!("unknown events_v02 kind {k:?}")))?;
            match events_v02::unsubscribe(kind) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    lua.globals().set("events_v02", lib)?;
    Ok(())
}

pub fn event_v02_args(lua: &Lua, event: EventV02) -> Result<MultiValue> {
    let data = lua.create_table()?;
    let kind_name = match event {
        EventV02::WeaponFire(i) => {
            data.set("shooter", i.shooter)?;
            data.set("weapon", i.weapon)?;
            data.set("projectile", i.projectile)?;
            data.set("mods", i.mods)?;
            if let Some(o) = i.origin {
                data.set("origin", vec3_table(lua, o)?)?;
            }
            if let Some(d) = i.dir {
                data.set("dir", vec3_table(lua, d)?)?;
            }
            "weapon-fire"
        }
        EventV02::ProjectileHit(i) => {
            data.set("shooter", i.shooter)?;
            data.set("weapon", i.weapon)?;
            if let Some(p) = i.projectile {
                data.set("projectile", p)?;
            }
            if let Some(a) = i.hit_actor {
                data.set("hit_actor", a)?;
            }
            if let Some(o) = i.hit_object {
                data.set("hit_object", o)?;
            }
            data.set("point", vec3_table(lua, i.point)?)?;
            data.set("normal", vec3_table(lua, i.normal)?)?;
            if let Some(m) = i.material {
                data.set("material", m)?;
            }
            data.set("melee_ray", i.melee_ray)?;
            "projectile-hit"
        }
        EventV02::Jump(i) => {
            data.set("actor", i.actor)?;
            data.set("feet", vec3_table(lua, i.feet)?)?;
            "jump"
        }
        EventV02::Reload(i) => {
            data.set("actor", i.actor)?;
            data.set("weapon", i.weapon)?;
            data.set("is_jam", i.is_jam)?;
            "reload"
        }
        EventV02::Footstep(i) => {
            data.set("actor", i.actor)?;
            data.set("feet", vec3_table(lua, i.feet)?)?;
            data.set("left", i.left)?;
            if let Some(m) = i.surface_material {
                data.set("surface_material", m)?;
            }
            data.set("running", i.running)?;
            "footstep"
        }
        EventV02::Craft(i) => {
            data.set("recipe", i.recipe)?;
            let outs = lua.create_table()?;
            for (idx, o) in i.outputs.into_iter().enumerate() {
                let row = lua.create_table()?;
                row.set("item", o.item)?;
                row.set("count", o.count)?;
                outs.set(idx + 1, row)?;
            }
            data.set("outputs", outs)?;
            data.set("times", i.times)?;
            "craft"
        }
        EventV02::Lockpick(i) => {
            data.set("target", i.target)?;
            if let Some(o) = i.owner {
                data.set("owner", o)?;
            }
            data.set("forced", i.forced)?;
            data.set("success", i.success)?;
            data.set("pin_broke", i.pin_broke)?;
            "lockpick"
        }
        EventV02::Hack(i) => {
            data.set("target", i.target)?;
            data.set("granted", i.granted)?;
            data.set("locked_out", i.locked_out)?;
            data.set("guesses", i.guesses)?;
            "hack"
        }
        EventV02::CrosshairTarget(i) => {
            if let Some(p) = i.previous {
                data.set("previous", p)?;
            }
            if let Some(c) = i.current {
                data.set("current", c)?;
            }
            "crosshair-target"
        }
        EventV02::WeatherTick(i) => {
            data.set("worldspace", i.worldspace)?;
            data.set("weather", i.weather)?;
            if let Some(o) = i.outgoing_weather {
                data.set("outgoing_weather", o)?;
            }
            data.set("fade", i.fade)?;
            data.set("game_hour", i.game_hour)?;
            data.set("quantized_step", i.quantized_step as f64)?;
            "weather-tick"
        }
        EventV02::MovementTick(i) => {
            data.set("actor", i.actor)?;
            data.set("dt", i.dt)?;
            data.set("feet", vec3_table(lua, i.feet)?)?;
            data.set("velocity", vec3_table(lua, i.velocity)?)?;
            data.set("grounded", i.grounded)?;
            data.set("swimming", i.swimming)?;
            data.set("sliding", i.sliding)?;
            if let Some(wn) = i.wall_normal {
                data.set("wall_normal", vec3_table(lua, wn)?)?;
            }
            "movement-tick"
        }
        EventV02::InputAction(i) => {
            data.set("name", i.name)?;
            data.set("pressed", i.pressed)?;
            "input-action"
        }
        EventV02::RadialSelect(i) => {
            data.set("handle", i.handle as f64)?;
            data.set("entry_id", i.entry_id)?;
            "radial-select"
        }
        EventV02::CustomActivate(i) => {
            data.set("target", i.target)?;
            data.set("actor", i.actor)?;
            "custom-activate"
        }
        EventV02::TerminalChoice(i) => {
            data.set("terminal", i.terminal as f64)?;
            data.set("page_id", i.page_id)?;
            data.set("choice_id", i.choice_id)?;
            "terminal-choice"
        }
        EventV02::EffectTick(i) => {
            data.set("actor", i.actor)?;
            data.set("effect_key", i.effect_key)?;
            data.set("magnitude", i.magnitude)?;
            data.set("remaining_secs", i.remaining_secs)?;
            "effect-tick"
        }
        EventV02::EffectEnd(i) => {
            data.set("actor", i.actor)?;
            data.set("effect_key", i.effect_key)?;
            let reason = match i.reason {
                events_v02::EffectEndReason::Expired => "expired",
                events_v02::EffectEndReason::Cleared => "cleared",
                events_v02::EffectEndReason::Retired => "retired",
            };
            data.set("reason", reason)?;
            "effect-end"
        }
        EventV02::VehicleImpact(i) => {
            data.set("handle_token", i.handle_token as f64)?;
            if let Some(hr) = i.hit_ref {
                data.set("hit_ref", hr)?;
            }
            data.set("impulse", i.impulse)?;
            data.set("point", vec3_table(lua, i.point)?)?;
            data.set("normal", vec3_table(lua, i.normal)?)?;
            "vehicle-impact"
        }
        EventV02::VehicleAiArrived(i) => {
            data.set("handle_token", i.handle_token as f64)?;
            data.set("waypoint_index", i.waypoint_index)?;
            data.set("completed", i.completed)?;
            "vehicle-ai-arrived"
        }
        EventV02::VehicleJointBroken(i) => {
            data.set("handle_token", i.handle_token as f64)?;
            data.set("vehicle_a_token", i.vehicle_a_token as f64)?;
            data.set("reason", i.reason)?;
            "vehicle-joint-broken"
        }
    };
    Ok(MultiValue::from_iter([
        Value::String(lua.create_string(kind_name)?),
        Value::Table(data),
    ]))
}

fn parse_rgba_value(v: &Value, field: &str) -> Result<Rgba> {
    let t = match v {
        Value::Table(t) => t,
        _ => return Err(Error::runtime(format!("{field} must be an rgba table"))),
    };
    let r = if let Ok(v) = t.get::<Value>("r") {
        if !v.is_nil() {
            num(&v, "r")?
        } else {
            num(&t.get::<Value>(1)?, "r")?
        }
    } else {
        num(&t.get::<Value>(1)?, "r")?
    };
    let g = if let Ok(v) = t.get::<Value>("g") {
        if !v.is_nil() {
            num(&v, "g")?
        } else {
            num(&t.get::<Value>(2)?, "g")?
        }
    } else {
        num(&t.get::<Value>(2)?, "g")?
    };
    let b = if let Ok(v) = t.get::<Value>("b") {
        if !v.is_nil() {
            num(&v, "b")?
        } else {
            num(&t.get::<Value>(3)?, "b")?
        }
    } else {
        num(&t.get::<Value>(3)?, "b")?
    };
    let a = if let Ok(v) = t.get::<Value>("a") {
        if !v.is_nil() {
            num(&v, "a")?
        } else if let Ok(v4) = t.get::<Value>(4) {
            if !v4.is_nil() {
                num(&v4, "a")?
            } else {
                1.0
            }
        } else {
            1.0
        }
    } else {
        1.0
    };
    Ok(Rgba { r, g, b, a })
}

pub(crate) fn opt_rgba(t: &Table, key: &str) -> Result<Option<Rgba>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(parse_rgba_value(&v, key)?)),
    }
}

fn parse_text_align(s: Option<String>) -> Result<TextAlign> {
    match s.as_deref().unwrap_or("left") {
        "left" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" => Ok(TextAlign::Right),
        other => Err(Error::runtime(format!("unknown text align {other:?}"))),
    }
}

fn parse_hud_rect_spec(t: &Table) -> Result<HudRectSpec> {
    Ok(HudRectSpec {
        x: req_f32(t, "x")?,
        y: req_f32(t, "y")?,
        w: req_f32(t, "w")?,
        h: req_f32(t, "h")?,
        fill: opt_rgba(t, "fill")?.unwrap_or(Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.6,
        }),
        border_width: opt_f32(t, "border_width")?.unwrap_or(0.0),
        border_color: opt_rgba(t, "border_color")?.unwrap_or(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.0,
        }),
        z_order: opt_i32(t, "z_order")?.unwrap_or(0),
        ttl_secs: opt_f32(t, "ttl_secs")?,
    })
}

fn parse_hud_bar_spec(t: &Table) -> Result<HudBarSpec> {
    Ok(HudBarSpec {
        x: req_f32(t, "x")?,
        y: req_f32(t, "y")?,
        w: req_f32(t, "w")?,
        h: req_f32(t, "h")?,
        value: req_f32(t, "value")?,
        fill: opt_rgba(t, "fill")?.unwrap_or(Rgba {
            r: 0.2,
            g: 0.85,
            b: 0.35,
            a: 1.0,
        }),
        bg: opt_rgba(t, "bg")?.unwrap_or(Rgba {
            r: 0.05,
            g: 0.05,
            b: 0.05,
            a: 0.75,
        }),
        border_color: opt_rgba(t, "border_color")?.unwrap_or(Rgba {
            r: 1.0,
            g: 0.8,
            b: 0.3,
            a: 0.9,
        }),
        label: opt_str(t, "label")?,
        z_order: opt_i32(t, "z_order")?.unwrap_or(0),
        ttl_secs: opt_f32(t, "ttl_secs")?,
    })
}

fn parse_hud_text_spec(t: &Table) -> Result<HudTextSpec> {
    Ok(HudTextSpec {
        x: req_f32(t, "x")?,
        y: req_f32(t, "y")?,
        text: req_str(t, "text")?,
        font_size: opt_f32(t, "font_size")?.unwrap_or(18.0),
        color: opt_rgba(t, "color")?.unwrap_or(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }),
        align: parse_text_align(opt_str(t, "align")?)?,
        shadow: opt_bool(t, "shadow")?.unwrap_or(true),
        z_order: opt_i32(t, "z_order")?.unwrap_or(0),
        ttl_secs: opt_f32(t, "ttl_secs")?,
    })
}

pub(crate) fn parse_hud_icon_spec(t: &Table) -> Result<HudIconSpec> {
    Ok(HudIconSpec {
        asset: req_str(t, "asset")?,
        x: req_f32(t, "x")?,
        y: req_f32(t, "y")?,
        w: req_f32(t, "w")?,
        h: req_f32(t, "h")?,
        tint: opt_rgba(t, "tint")?.unwrap_or(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }),
        z_order: opt_i32(t, "z_order")?.unwrap_or(0),
        ttl_secs: opt_f32(t, "ttl_secs")?,
    })
}

fn parse_radial_menu_spec(t: &Table) -> Result<RadialMenuSpec> {
    let entries_tbl: Table = t.get("entries")?;
    let mut entries = Vec::new();
    for pair in entries_tbl.sequence_values::<Table>() {
        let et = pair?;
        entries.push(RadialEntry {
            id: req_str(&et, "id")?,
            label: req_str(&et, "label")?,
            icon: opt_str(&et, "icon")?,
            color: opt_rgba(&et, "color")?.unwrap_or(Rgba {
                r: 0.15,
                g: 0.2,
                b: 0.28,
                a: 0.85,
            }),
        });
    }
    Ok(RadialMenuSpec {
        center_x: opt_f32(t, "center_x")?.unwrap_or(0.5),
        center_y: opt_f32(t, "center_y")?.unwrap_or(0.5),
        inner_radius: opt_f32(t, "inner_radius")?.unwrap_or(0.06),
        outer_radius: opt_f32(t, "outer_radius")?.unwrap_or(0.22),
        entries,
        z_order: opt_i32(t, "z_order")?.unwrap_or(10),
    })
}

fn parse_projectile_spec(t: &Table) -> Result<ProjectileSpec> {
    let visual = match t.get::<Value>("visual")? {
        Value::Integer(id) if id > 0 => ProjectileVisual::Form(id as u32),
        Value::Number(id) if id.is_finite() && id >= 1.0 && id <= u32::MAX as f64 => {
            ProjectileVisual::Form(id as u32)
        }
        Value::String(s) => ProjectileVisual::Asset(text(&s)?),
        Value::Table(vt) => {
            if let Some(asset) = opt_str(&vt, "asset")? {
                ProjectileVisual::Asset(asset)
            } else if let Some(form) = opt_u32(&vt, "form")? {
                ProjectileVisual::Form(form)
            } else {
                return Err(Error::runtime("visual table must specify asset or form"));
            }
        }
        _ => return Err(Error::runtime("visual must be a form id, asset string, or table")),
    };
    Ok(ProjectileSpec {
        visual,
        origin: parse_vec3_value(&t.get::<Value>("origin")?, "origin")?,
        direction: parse_vec3_value(&t.get::<Value>("direction")?, "direction")?,
        speed: opt_f32(t, "speed")?.unwrap_or(1200.0),
        gravity_scale: opt_f32(t, "gravity_scale")?.unwrap_or(0.0),
        homing_target: opt_u32(t, "homing_target")?,
        homing_turn_rate: opt_f32(t, "homing_turn_rate")?.unwrap_or(0.0),
        max_bounces: opt_u32(t, "max_bounces")?.unwrap_or(0).min(u8::MAX as u32) as u8,
        damage: opt_f32(t, "damage")?.unwrap_or(25.0),
        shooter: opt_u32(t, "shooter")?,
        impact_radius: opt_f32(t, "impact_radius")?.unwrap_or(0.0),
        impact_color: opt_rgba(t, "impact_color")?.unwrap_or(Rgba {
            r: 1.0,
            g: 0.65,
            b: 0.15,
            a: 1.0,
        }),
        lifetime_secs: opt_f32(t, "lifetime_secs")?.unwrap_or(5.0),
    })
}

fn ensure_nvf_table(lua: &Lua) -> Result<Table> {
    let globals = lua.globals();
    if let Ok(Value::Table(t)) = globals.get::<Value>("nvf") {
        return Ok(t);
    }
    let t = lua.create_table()?;
    globals.set("nvf", t.clone())?;
    Ok(t)
}

fn install_hud_overlay(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "world_to_screen",
        lua.create_function(|lua, pos: Value| {
            let p = parse_vec3_value(&pos, "pos")?;
            match hud_overlay::world_to_screen(p) {
                Some(sp) => {
                    let t = lua.create_table()?;
                    t.set("x", sp.x)?;
                    t.set("y", sp.y)?;
                    t.set("depth", sp.depth)?;
                    t.set("on_screen", sp.on_screen)?;
                    Ok(Value::Table(t))
                }
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    lib.set(
        "draw_rect",
        lua.create_function(|lua, spec: Table| {
            match hud_overlay::draw_rect(parse_hud_rect_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "update_rect",
        lua.create_function(|lua, (h, spec): (Value, Table)| {
            match hud_overlay::update_rect(handle(&h)?, parse_hud_rect_spec(&spec)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "draw_bar",
        lua.create_function(|lua, spec: Table| {
            match hud_overlay::draw_bar(&parse_hud_bar_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "update_bar",
        lua.create_function(|lua, (h, spec): (Value, Table)| {
            match hud_overlay::update_bar(handle(&h)?, &parse_hud_bar_spec(&spec)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "draw_text",
        lua.create_function(|lua, spec: Table| {
            match hud_overlay::draw_text(&parse_hud_text_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "update_text",
        lua.create_function(|lua, (h, spec): (Value, Table)| {
            match hud_overlay::update_text(handle(&h)?, &parse_hud_text_spec(&spec)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "draw_icon",
        lua.create_function(|lua, spec: Table| {
            match hud_overlay::draw_icon(&parse_hud_icon_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "draw_radial_menu",
        lua.create_function(|lua, spec: Table| {
            match hud_overlay::draw_radial_menu(&parse_radial_menu_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("hud_overlay", lib.clone())?;
    ensure_nvf_table(lua)?.set("hud_overlay", lib)?;
    Ok(())
}

fn install_combat_pipeline(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "subscribe_pre_damage",
        lua.create_function(|lua, ()| match combat_pipeline::subscribe_pre_damage() {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "unsubscribe_pre_damage",
        lua.create_function(|lua, ()| match combat_pipeline::unsubscribe_pre_damage() {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "on_pre_damage",
        lua.create_function(|lua, func: mlua::Function| {
            match combat_pipeline::subscribe_pre_damage() {
                Ok(()) => {
                    lua.set_named_registry_value("__nvf_pre_damage_cb", func)?;
                    multi_ok_unit()
                }
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "spawn_projectile",
        lua.create_function(|lua, spec: Table| {
            match combat_pipeline::spawn_projectile(&parse_projectile_spec(&spec)?) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("combat", lib.clone())?;
    ensure_nvf_table(lua)?.set("combat", lib)?;
    Ok(())
}

pub fn invoke_pre_damage(lua: &Lua, event: PreDamageEvent) -> std::result::Result<DamageDecision, String> {
    let func: Option<mlua::Function> = lua
        .named_registry_value::<mlua::Function>("__nvf_pre_damage_cb")
        .ok()
        .or_else(|| {
            lua.globals()
                .get::<Value>("on_pre_damage")
                .ok()
                .and_then(|v| match v {
                    Value::Function(f) => Some(f),
                    _ => None,
                })
        });
    let Some(func) = func else {
        return Ok(DamageDecision {
            scale: 1.0,
            flat_delta: 0.0,
            cancel: false,
            reflect_to_attacker: 0.0,
        });
    };
    let ev = lua.create_table().map_err(|e| e.to_string())?;
    if let Some(a) = event.attacker {
        ev.set("attacker", a).map_err(|e| e.to_string())?;
    }
    ev.set("target", event.target).map_err(|e| e.to_string())?;
    ev.set("base_damage", event.base_damage)
        .map_err(|e| e.to_string())?;
    if let Some(w) = event.weapon {
        ev.set("weapon", w).map_err(|e| e.to_string())?;
    }
    let kind_s = match event.damage_kind {
        DamageKind::Ballistic => "ballistic",
        DamageKind::Melee => "melee",
        DamageKind::Explosion => "explosion",
        DamageKind::Projectile => "projectile",
        DamageKind::Fall => "fall",
        DamageKind::Trap => "trap",
        DamageKind::Other => "other",
    };
    ev.set("damage_kind", kind_s).map_err(|e| e.to_string())?;
    ev.set("is_critical", event.is_critical)
        .map_err(|e| e.to_string())?;
    ev.set("is_headshot", event.is_headshot)
        .map_err(|e| e.to_string())?;
    if let Some(p) = event.hit_pos {
        ev.set("hit_pos", vec3_table(lua, p).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    let res: Value = func.call(ev).map_err(|e| e.to_string())?;
    let Value::Table(t) = res else {
        return Ok(DamageDecision {
            scale: 1.0,
            flat_delta: 0.0,
            cancel: false,
            reflect_to_attacker: 0.0,
        });
    };
    Ok(DamageDecision {
        scale: opt_f32(&t, "scale").map_err(|e| e.to_string())?.unwrap_or(1.0),
        flat_delta: opt_f32(&t, "flat_delta")
            .map_err(|e| e.to_string())?
            .unwrap_or(0.0),
        cancel: opt_bool(&t, "cancel")
            .map_err(|e| e.to_string())?
            .unwrap_or(false),
        reflect_to_attacker: opt_f32(&t, "reflect_to_attacker")
            .map_err(|e| e.to_string())?
            .unwrap_or(0.0),
    })
}

// ---------------------------------------------------------------------------
// Phase 2C: `content`, `ai_patrols`, and `dialogue_audio`
// ---------------------------------------------------------------------------

fn parse_vec3(v: &Value, field: &str) -> Result<Vec3> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected table for {field}")));
    };
    let x = match t.get::<Value>("x")? {
        Value::Nil => num(&t.get::<Value>(1)?, field)?,
        val => num(&val, field)?,
    };
    let y = match t.get::<Value>("y")? {
        Value::Nil => num(&t.get::<Value>(2)?, field)?,
        val => num(&val, field)?,
    };
    let z = match t.get::<Value>("z")? {
        Value::Nil => num(&t.get::<Value>(3)?, field)?,
        val => num(&val, field)?,
    };
    Ok(Vec3 { x, y, z })
}

fn opt_u16(t: &Table, k: &str) -> Result<Option<u16>> {
    match t.get::<Value>(k)? {
        Value::Nil => Ok(None),
        v => {
            let n = num(&v, k)?;
            if !n.is_finite() || n.fract() != 0.0 || n < 0.0 || n > f32::from(u16::MAX) {
                return Err(Error::RuntimeError(format!("{k} out of u16 range")));
            }
            Ok(Some(n as u16))
        }
    }
}

fn opt_u8(t: &Table, k: &str) -> Result<Option<u8>> {
    match t.get::<Value>(k)? {
        Value::Nil => Ok(None),
        v => {
            let n = num(&v, k)?;
            if !n.is_finite() || n.fract() != 0.0 || n < 0.0 || n > f32::from(u8::MAX) {
                return Err(Error::RuntimeError(format!("{k} out of u8 range")));
            }
            Ok(Some(n as u8))
        }
    }
}

fn opt_i8(t: &Table, k: &str) -> Result<Option<i8>> {
    match t.get::<Value>(k)? {
        Value::Nil => Ok(None),
        v => {
            let n = num(&v, k)?;
            if !n.is_finite() || n.fract() != 0.0 || n < f32::from(i8::MIN) || n > f32::from(i8::MAX) {
                return Err(Error::RuntimeError(format!("{k} out of i8 range")));
            }
            Ok(Some(n as i8))
        }
    }
}

fn wrap_runtime_form(lua: &Lua, res: nvforever_codemod::v02::RuntimeFormResult) -> Result<MultiValue> {
    let tbl = lua.create_table()?;
    let ud: AnyUserData = lua.create_userdata(Handle(res.handle))?;
    tbl.set("handle", ud)?;
    tbl.set("form_id", res.form_id)?;
    Ok(MultiValue::from_iter([Value::Table(tbl)]))
}

fn wrap_spawned_ref(lua: &Lua, res: nvforever_codemod::v02::SpawnedRefResult) -> Result<MultiValue> {
    let tbl = lua.create_table()?;
    let ud: AnyUserData = lua.create_userdata(Handle(res.handle))?;
    tbl.set("handle", ud)?;
    tbl.set("ref_id", res.ref_id)?;
    Ok(MultiValue::from_iter([Value::Table(tbl)]))
}

fn parse_move_speed(s: Option<String>) -> Result<MoveSpeed> {
    match s.as_deref().unwrap_or("walk") {
        "walk" => Ok(MoveSpeed::Walk),
        "jog" => Ok(MoveSpeed::Jog),
        "run" => Ok(MoveSpeed::Run),
        other => Err(Error::runtime(format!("unknown move speed {other:?}"))),
    }
}

fn parse_dialogue_check(v: Value) -> Result<Option<DialogueCheck>> {
    let Value::Table(t) = v else {
        return Ok(None);
    };
    let kind = req_str(&t, "kind")?;
    match kind.as_str() {
        "skill" => {
            let av = opt_u16(&t, "av")?.ok_or_else(|| Error::runtime("skill check requires av"))?;
            let threshold = opt_u32(&t, "threshold")?
                .ok_or_else(|| Error::runtime("skill check requires threshold"))?;
            Ok(Some(DialogueCheck::Skill((av, threshold))))
        }
        "special" => {
            let av =
                opt_u16(&t, "av")?.ok_or_else(|| Error::runtime("special check requires av"))?;
            let threshold = opt_u32(&t, "threshold")?
                .ok_or_else(|| Error::runtime("special check requires threshold"))?;
            Ok(Some(DialogueCheck::Special((av, threshold))))
        }
        "caps" => {
            let amount = opt_u32(&t, "amount")?
                .or(opt_u32(&t, "threshold")?)
                .ok_or_else(|| Error::runtime("caps check requires amount"))?;
            Ok(Some(DialogueCheck::Caps(amount)))
        }
        other => Err(Error::runtime(format!("unknown dialogue check kind {other:?}"))),
    }
}

fn parse_dialogue_choices(tbl: &Table) -> Result<Vec<DialogueChoice>> {
    let mut out = Vec::new();
    for entry in tbl.sequence_values::<Table>() {
        let ct = entry?;
        out.push(DialogueChoice {
            id: req_str(&ct, "id")?,
            text: req_str(&ct, "text")?,
            check: parse_dialogue_check(ct.get::<Value>("check")?)?,
            goodbye: opt_bool(&ct, "goodbye")?.unwrap_or(false),
        });
    }
    Ok(out)
}

fn install_content(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "define_weapon",
        lua.create_function(|lua, t: Table| {
            let spec = WeaponDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                model: opt_str(&t, "model")?,
                damage: opt_f32(&t, "damage")?,
                fire_rate: opt_f32(&t, "fire_rate")?,
                spread: opt_f32(&t, "spread")?,
                clip_size: opt_u16(&t, "clip_size")?,
                ammo: opt_u32(&t, "ammo")?,
                value: opt_u32(&t, "value")?,
                weight: opt_f32(&t, "weight")?,
            };
            match content::define_weapon(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_ammo",
        lua.create_function(|lua, t: Table| {
            let spec = AmmoDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                short_name: opt_str(&t, "short_name")?,
                value: opt_u32(&t, "value")?,
                weight: opt_f32(&t, "weight")?,
                speed: opt_f32(&t, "speed")?,
            };
            match content::define_ammo(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_armor",
        lua.create_function(|lua, t: Table| {
            let spec = ArmorDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                model: opt_str(&t, "model")?,
                dt: opt_f32(&t, "dt")?,
                dr: opt_f32(&t, "dr")?,
                value: opt_u32(&t, "value")?,
                weight: opt_f32(&t, "weight")?,
            };
            match content::define_armor(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_consumable",
        lua.create_function(|lua, t: Table| {
            let spec = ConsumableDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                model: opt_str(&t, "model")?,
                heal_hp: opt_f32(&t, "heal_hp")?,
                value: opt_u32(&t, "value")?,
                weight: opt_f32(&t, "weight")?,
            };
            match content::define_consumable(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_misc",
        lua.create_function(|lua, t: Table| {
            let spec = MiscDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                model: opt_str(&t, "model")?,
                value: opt_u32(&t, "value")?,
                weight: opt_f32(&t, "weight")?,
            };
            match content::define_misc(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_perk",
        lua.create_function(|lua, t: Table| {
            let spec = PerkDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                description: opt_str(&t, "description")?.unwrap_or_default(),
                min_level: opt_u8(&t, "min_level")?.unwrap_or(1),
                ranks: opt_u8(&t, "ranks")?.unwrap_or(1),
                playable: opt_bool(&t, "playable")?.unwrap_or(true),
            };
            match content::define_perk(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_faction",
        lua.create_function(|lua, t: Table| {
            let mut relations = Vec::new();
            if let Ok(rt) = t.get::<Table>("relations") {
                for pair in rt.sequence_values::<Table>() {
                    let r = pair?;
                    let disp = match opt_str(&r, "disposition")?.as_deref().unwrap_or("neutral") {
                        "neutral" => FactionDisposition::Neutral,
                        "ally" => FactionDisposition::Ally,
                        "friend" => FactionDisposition::Friend,
                        "enemy" => FactionDisposition::Enemy,
                        other => return Err(Error::runtime(format!("unknown disposition {other:?}"))),
                    };
                    relations.push(FactionRelation {
                        other: opt_u32(&r, "other")?.unwrap_or(0),
                        disposition: disp,
                    });
                }
            }
            let spec = FactionDef {
                key: req_str(&t, "key")?,
                name: req_str(&t, "name")?,
                hidden: opt_bool(&t, "hidden")?.unwrap_or(false),
                relations,
            };
            match content::define_faction(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_npc",
        lua.create_function(|lua, t: Table| {
            let mut factions = Vec::new();
            if let Ok(ft) = t.get::<Table>("factions") {
                for pair in ft.sequence_values::<Table>() {
                    let f = pair?;
                    factions.push(NpcFactionRank {
                        faction: opt_u32(&f, "faction")?.unwrap_or(0),
                        rank: opt_i8(&f, "rank")?.unwrap_or(0),
                    });
                }
            }
            let mut inventory = Vec::new();
            if let Ok(it) = t.get::<Table>("inventory") {
                for pair in it.sequence_values::<Table>() {
                    let i = pair?;
                    inventory.push(NpcItem {
                        item: opt_u32(&i, "item")?.unwrap_or(0),
                        count: opt_u32(&i, "count")?.unwrap_or(1),
                        equip: opt_bool(&i, "equip")?.unwrap_or(false),
                    });
                }
            }
            let spec = NpcDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                name: req_str(&t, "name")?,
                race: opt_u32(&t, "race")?,
                female: opt_bool(&t, "female")?.unwrap_or(false),
                level: opt_u16(&t, "level")?.unwrap_or(1),
                health: opt_f32(&t, "health")?,
                factions,
                inventory,
            };
            match content::define_npc(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "define_world_object",
        lua.create_function(|lua, t: Table| {
            let kind = match opt_str(&t, "kind")?.as_deref().unwrap_or("static") {
                "static" => WorldObjectKind::Static,
                "activator" => WorldObjectKind::Activator,
                "container" => WorldObjectKind::Container,
                "light" => WorldObjectKind::Light,
                other => return Err(Error::runtime(format!("unknown world object kind {other:?}"))),
            };
            let spec = WorldObjectDef {
                key: req_str(&t, "key")?,
                clone_from: opt_u32(&t, "clone_from")?,
                kind,
                name: req_str(&t, "name")?,
                model: opt_str(&t, "model")?,
                light_radius: opt_f32(&t, "light_radius")?,
                light_color: opt_u32(&t, "light_color")?,
            };
            match content::define_world_object(&spec) {
                Ok(res) => wrap_runtime_form(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "resolve_runtime_form",
        lua.create_function(|_, key: LuaString| Ok(content::resolve_runtime_form(&text(&key)?)))?,
    )?;
    lib.set(
        "spawn_world_ref",
        lua.create_function(|lua, t: Table| {
            let spec = SpawnRefSpec {
                base: opt_u32(&t, "base")?.ok_or_else(|| Error::runtime("spawn_world_ref requires base"))?,
                cell: opt_u32(&t, "cell")?,
                position: parse_vec3(&t.get::<Value>("position")?, "position")?,
                rotation: match t.get::<Value>("rotation")? {
                    Value::Nil => Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                    v => parse_vec3(&v, "rotation")?,
                },
                scale: opt_f32(&t, "scale")?.unwrap_or(1.0),
            };
            match content::spawn_world_ref(spec) {
                Ok(res) => wrap_spawned_ref(lua, res),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "inject_leveled_item",
        lua.create_function(|lua, (list_id, item, level, count): (u32, u32, u16, u16)| {
            match content::inject_leveled_item(list_id, item, level, count) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "inject_leveled_actor",
        lua.create_function(|lua, (list_id, actor_base, level, count): (u32, u32, u16, u16)| {
            match content::inject_leveled_actor(list_id, actor_base, level, count) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "patch_form_layer",
        lua.create_function(|lua, (form, spec_t, patch_t): (u32, Table, Table)| {
            let spec = parse_layer_spec(&spec_t)?;
            let patch = FormLayerPatch {
                name: opt_str(&patch_t, "name")?,
                damage: opt_f32(&patch_t, "damage")?,
                fire_rate: opt_f32(&patch_t, "fire_rate")?,
                spread: opt_f32(&patch_t, "spread")?,
                dt: opt_f32(&patch_t, "dt")?,
                dr: opt_f32(&patch_t, "dr")?,
                value: opt_u32(&patch_t, "value")?,
                weight: opt_f32(&patch_t, "weight")?,
                npc_health: opt_f32(&patch_t, "npc_health")?,
                npc_level: opt_u16(&patch_t, "npc_level")?,
                npc_outfit: opt_u32(&patch_t, "npc_outfit")?,
                model: opt_str(&patch_t, "model")?,
            };
            match content::patch_form_layer(form, &spec, &patch) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "clear_form_layer",
        lua.create_function(|lua, name: LuaString| {
            match content::clear_form_layer(&text(&name)?) {
                Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("content", lib)?;
    Ok(())
}

fn install_ai_patrols(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "order_follow",
        lua.create_function(|lua, (actor, target, distance): (u32, u32, f32)| {
            match ai_patrols::order_follow(actor, target, distance) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "order_patrol",
        lua.create_function(
            |lua, (actor, wp_tbl, loop_route, speed_s, wait_secs): (u32, Table, bool, Option<LuaString>, f32)| {
                let mut waypoints = Vec::new();
                for v in wp_tbl.sequence_values::<Value>() {
                    waypoints.push(parse_vec3(&v?, "waypoint")?);
                }
                let speed = parse_move_speed(speed_s.as_ref().map(text).transpose()?)?;
                match ai_patrols::order_patrol(actor, &waypoints, loop_route, speed, wait_secs) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "order_guard",
        lua.create_function(|lua, (actor, pos, radius): (u32, Value, f32)| {
            let p = parse_vec3(&pos, "pos")?;
            match ai_patrols::order_guard(actor, p, radius) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "order_move_to",
        lua.create_function(|lua, (actor, pos, speed_s): (u32, Value, Option<LuaString>)| {
            let p = parse_vec3(&pos, "pos")?;
            let speed = parse_move_speed(speed_s.as_ref().map(text).transpose()?)?;
            match ai_patrols::order_move_to(actor, p, speed) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "order_sandbox",
        lua.create_function(|lua, (actor, pos, radius): (u32, Value, f32)| {
            let p = parse_vec3(&pos, "pos")?;
            match ai_patrols::order_sandbox(actor, p, radius) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "order_attack",
        lua.create_function(|lua, (actor, target): (u32, u32)| {
            match ai_patrols::order_attack(actor, target) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "clear_orders",
        lua.create_function(|lua, actor: u32| match ai_patrols::clear_orders(actor) {
            Ok(changed) => Ok(MultiValue::from_iter([Value::Boolean(changed)])),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "set_companion",
        lua.create_function(|lua, (actor, enabled): (u32, bool)| {
            match ai_patrols::set_companion(actor, enabled) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_aggression",
        lua.create_function(|lua, (spec_t, actor, value): (Table, u32, u8)| {
            let spec = parse_layer_spec(&spec_t)?;
            match ai_patrols::set_aggression(&spec, actor, value) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_confidence",
        lua.create_function(|lua, (spec_t, actor, value): (Table, u32, u8)| {
            let spec = parse_layer_spec(&spec_t)?;
            match ai_patrols::set_confidence(&spec, actor, value) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "register_encounter_spawner",
        lua.create_function(|lua, t: Table| {
            let mut actor_bases = Vec::new();
            let bt: Table = t.get("actor_bases")?;
            for b in bt.sequence_values::<u32>() {
                actor_bases.push(b?);
            }
            let spec = EncounterSpawnerSpec {
                name: req_str(&t, "name")?,
                center: parse_vec3(&t.get::<Value>("center")?, "center")?,
                radius: req_f32(&t, "radius")?,
                actor_bases,
                max_alive: opt_u16(&t, "max_alive")?.unwrap_or(1),
                respawn_secs: opt_f32(&t, "respawn_secs")?.unwrap_or(60.0),
            };
            match ai_patrols::register_encounter_spawner(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("ai_patrols", lib.clone())?;
    lua.globals().set("ai", lib)?;
    Ok(())
}

fn install_dialogue_audio(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "register_dialogue_root",
        lua.create_function(
            |lua, (target_t, node_id, greeting, choices_t): (Table, LuaString, LuaString, Table)| {
                let target = if let Some(r) = opt_u32(&target_t, "actor_ref")? {
                    DialogueTarget::ActorRef(r)
                } else if let Some(b) = opt_u32(&target_t, "actor_base")? {
                    DialogueTarget::ActorBase(b)
                } else {
                    return Err(Error::runtime(
                        "dialogue target requires actor_ref or actor_base",
                    ));
                };
                let choices = parse_dialogue_choices(&choices_t)?;
                match dialogue_audio::register_dialogue_root(
                    target,
                    &text(&node_id)?,
                    &text(&greeting)?,
                    &choices,
                ) {
                    Ok(h) => wrap_handle(lua, h),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "open_dialogue",
        lua.create_function(|lua, (npc, node_id): (u32, LuaString)| {
            match dialogue_audio::open_dialogue(npc, &text(&node_id)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "register_activator_prompt",
        lua.create_function(|lua, (target_t, prompt_text, verb): (Table, LuaString, LuaString)| {
            let target = if let Some(r) = opt_u32(&target_t, "world_ref")? {
                ActivatorTarget::WorldRef(r)
            } else if let Some(b) = opt_u32(&target_t, "base_form")? {
                ActivatorTarget::BaseForm(b)
            } else {
                return Err(Error::runtime(
                    "activator target requires world_ref or base_form",
                ));
            };
            match dialogue_audio::register_activator_prompt(
                target,
                &text(&prompt_text)?,
                &text(&verb)?,
            ) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "say_line",
        lua.create_function(
            |lua, (actor, line_text, audio_asset, duration_secs): (u32, LuaString, Option<LuaString>, f32)| {
                let audio = audio_asset.as_ref().map(text).transpose()?;
                match dialogue_audio::say_line(actor, &text(&line_text)?, audio.as_deref(), duration_secs) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lua.globals().set("dialogue_audio", lib.clone())?;
    lua.globals().set("dialogue", lib)?;
    Ok(())
}

pub fn invoke_dialogue_choice(
    lua: &Lua,
    event: DialogueChoiceEvent,
) -> std::result::Result<DialogueResponse, String> {
    let close = DialogueResponse {
        next_node_id: String::new(),
        text: String::new(),
        choices: Vec::new(),
        close: true,
        audio_asset: None,
        duration_secs: 0.0,
    };
    let func = lua
        .globals()
        .get::<Value>("on_dialogue_choice")
        .ok()
        .and_then(|v| match v {
            Value::Function(f) => Some(f),
            _ => None,
        });
    let Some(func) = func else {
        return Ok(close);
    };
    let ev = lua.create_table().map_err(|e| e.to_string())?;
    ev.set("npc", event.npc).map_err(|e| e.to_string())?;
    ev.set("node_id", event.node_id)
        .map_err(|e| e.to_string())?;
    ev.set("choice_id", event.choice_id)
        .map_err(|e| e.to_string())?;
    ev.set("check_passed", event.check_passed)
        .map_err(|e| e.to_string())?;
    let res: Value = func.call(ev).map_err(|e| e.to_string())?;
    let Value::Table(t) = res else {
        return Ok(close);
    };
    let choices = match t.get::<Value>("choices").map_err(|e| e.to_string())? {
        Value::Table(ct) => parse_dialogue_choices(&ct).map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    Ok(DialogueResponse {
        next_node_id: opt_str(&t, "next_node_id")
            .map_err(|e| e.to_string())?
            .unwrap_or_default(),
        text: opt_str(&t, "text")
            .map_err(|e| e.to_string())?
            .unwrap_or_default(),
        choices,
        close: opt_bool(&t, "close")
            .map_err(|e| e.to_string())?
            .unwrap_or(false),
        audio_asset: opt_str(&t, "audio_asset").map_err(|e| e.to_string())?,
        duration_secs: opt_f32(&t, "duration_secs")
            .map_err(|e| e.to_string())?
            .unwrap_or(0.0),
    })
}

// ============================================================================
// Phase 2C.1: `quests_world`, `rpg_economy`, and `status_effects`
// ============================================================================

fn install_quests_world(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "register_quest",
        lua.create_function(|lua, t: Table| {
            let spec = quests_world::QuestSpec {
                quest_key: req_str(&t, "quest_key")?,
                title: req_str(&t, "title")?,
                description: opt_str(&t, "description")?.unwrap_or_default(),
                priority: u8::try_from(opt_u32(&t, "priority")?.unwrap_or(50))
                    .map_err(|_| Error::runtime("priority must be in 0..=255"))?,
                active: opt_bool(&t, "active")?.unwrap_or(false),
            };
            match quests_world::register_quest(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_quest_stage",
        lua.create_function(
            |lua, (quest_key, stage, log_entry): (LuaString, u32, Option<LuaString>)| {
                let stage = u16::try_from(stage)
                    .map_err(|_| Error::runtime("stage must be in 0..=65535"))?;
                let log = log_entry.as_ref().map(text).transpose()?;
                match quests_world::set_quest_stage(&text(&quest_key)?, stage, log.as_deref()) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "set_quest_objective",
        lua.create_function(
            |lua, (quest_key, obj_id, obj_text, target_val, state_str): (LuaString, u32, LuaString, Value, LuaString)| {
                let target = match target_val {
                    Value::Nil => quests_world::ObjectiveTarget::None,
                    Value::Integer(n) => quests_world::ObjectiveTarget::RefTarget(
                        u32::try_from(n).map_err(|_| Error::runtime("ref target out of u32 range"))?,
                    ),
                    Value::Number(n) => {
                        if !n.is_finite() || n < 0.0 || n > u32::MAX as f64 || n.fract() != 0.0 {
                            return Err(Error::runtime("ref target must be a finite integer in 0..=4294967295"));
                        }
                        quests_world::ObjectiveTarget::RefTarget(n as u32)
                    }
                    Value::Table(t) => {
                        if let Some(r) = opt_u32(&t, "ref")? {
                            quests_world::ObjectiveTarget::RefTarget(r)
                        } else {
                            let ws = req_u32(&t, "worldspace")?;
                            let pos = parse_vec3_value(&t.get::<Value>("position")?, "position")?;
                            quests_world::ObjectiveTarget::WorldPos((ws, pos))
                        }
                    }
                    _ => return Err(Error::runtime("target must be nil, ref-id, or {worldspace, position}")),
                };
                let state = match text(&state_str)?.as_str() {
                    "active" => quests_world::ObjectiveState::Active,
                    "completed" => quests_world::ObjectiveState::Completed,
                    "failed" => quests_world::ObjectiveState::Failed,
                    other => return Err(Error::runtime(format!("unknown objective state {other:?}"))),
                };
                match quests_world::set_quest_objective(
                    &text(&quest_key)?,
                    obj_id,
                    &text(&obj_text)?,
                    target,
                    state,
                ) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "register_map_marker",
        lua.create_function(|lua, t: Table| {
            let spec = quests_world::MapMarkerSpec {
                marker_key: req_str(&t, "marker_key")?,
                worldspace: req_u32(&t, "worldspace")?,
                position: parse_vec3_value(&t.get::<Value>("position")?, "position")?,
                name: req_str(&t, "name")?,
                icon_kind: u8::try_from(opt_u32(&t, "icon_kind")?.unwrap_or(4))
                    .map_err(|_| Error::runtime("icon_kind must be in 0..=255"))?,
                discovered: opt_bool(&t, "discovered")?.unwrap_or(false),
                fast_travel_enabled: opt_bool(&t, "fast_travel_enabled")?.unwrap_or(true),
            };
            match quests_world::register_map_marker(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("quests_world", lib)?;
    Ok(())
}

fn install_rpg_economy(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "define_recipe",
        lua.create_function(|lua, t: Table| {
            let station = match opt_str(&t, "station")?.as_deref().unwrap_or("workbench") {
                "workbench" => rpg_economy::CraftingStation::Workbench,
                "campfire" => rpg_economy::CraftingStation::Campfire,
                "reloading-bench" | "reloading_bench" => rpg_economy::CraftingStation::ReloadingBench,
                other => return Err(Error::runtime(format!("unknown crafting station {other:?}"))),
            };
            let mut ingredients = Vec::new();
            let ing_tbl: Table = t.get("ingredients")?;
            for pair in ing_tbl.sequence_values::<Table>() {
                let row = pair?;
                ingredients.push(rpg_economy::RecipeItem {
                    item: req_u32(&row, "item")?,
                    count: opt_u32(&row, "count")?.unwrap_or(1),
                });
            }
            let out_tbl: Table = t.get("output")?;
            let output = rpg_economy::RecipeItem {
                item: req_u32(&out_tbl, "item")?,
                count: opt_u32(&out_tbl, "count")?.unwrap_or(1),
            };
            let required_skill = match t.get::<Value>("required_skill")? {
                Value::Table(st) => Some((
                    u16::try_from(req_u32(&st, "av")?)
                        .map_err(|_| Error::runtime("required_skill.av out of u16 range"))?,
                    req_u32(&st, "level")?,
                )),
                _ => None,
            };
            let spec = rpg_economy::RecipeSpec {
                recipe_key: req_str(&t, "recipe_key")?,
                name: req_str(&t, "name")?,
                station,
                ingredients,
                output,
                required_skill,
                required_perk: opt_u32(&t, "required_perk")?,
            };
            match rpg_economy::define_recipe(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "register_vendor",
        lua.create_function(|lua, t: Table| {
            let mut stock = Vec::new();
            if let Value::Table(st) = t.get::<Value>("stock")? {
                for pair in st.sequence_values::<Table>() {
                    let row = pair?;
                    stock.push(rpg_economy::VendorItem {
                        item: req_u32(&row, "item")?,
                        count: opt_u32(&row, "count")?.unwrap_or(1),
                    });
                }
            }
            let spec = rpg_economy::VendorSpec {
                npc: req_u32(&t, "npc")?,
                stock,
                caps: opt_u32(&t, "caps")?.unwrap_or(500),
                restock_hours: opt_f32(&t, "restock_hours")?.unwrap_or(72.0),
            };
            match rpg_economy::register_vendor(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "open_barter",
        lua.create_function(|lua, npc: u32| match rpg_economy::open_barter(npc) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "define_note",
        lua.create_function(|lua, t: Table| {
            let spec = rpg_economy::NoteSpec {
                note_key: req_str(&t, "note_key")?,
                title: req_str(&t, "title")?,
                text: opt_str(&t, "text")?.unwrap_or_default(),
                audio_asset: opt_str(&t, "audio_asset")?,
            };
            match rpg_economy::define_note(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "open_terminal",
        lua.create_function(|lua, t: Table| {
            let mut entries = Vec::new();
            if let Value::Table(et) = t.get::<Value>("entries")? {
                for pair in et.sequence_values::<Table>() {
                    let row = pair?;
                    entries.push(rpg_economy::TerminalEntry {
                        id: req_str(&row, "id")?,
                        label: req_str(&row, "label")?,
                        locked_label: opt_str(&row, "locked_label")?,
                        enabled: opt_bool(&row, "enabled")?.unwrap_or(true),
                    });
                }
            }
            let spec = rpg_economy::TerminalSpec {
                page_id: req_str(&t, "page_id")?,
                title: req_str(&t, "title")?,
                header: opt_str(&t, "header")?.unwrap_or_default(),
                body: opt_str(&t, "body")?.unwrap_or_default(),
                entries,
            };
            match rpg_economy::open_terminal(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "close_terminal",
        lua.create_function(|lua, val: Value| {
            let h = handle(&val)?;
            match rpg_economy::close_terminal(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("rpg_economy", lib)?;
    Ok(())
}

fn install_status_effects(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "define_effect",
        lua.create_function(|lua, t: Table| {
            let category = match opt_str(&t, "category")?.as_deref().unwrap_or("buff") {
                "buff" => status_effects::EffectCategory::Buff,
                "debuff" => status_effects::EffectCategory::Debuff,
                "chem" => status_effects::EffectCategory::Chem,
                "disease" => status_effects::EffectCategory::Disease,
                other => return Err(Error::runtime(format!("unknown effect category {other:?}"))),
            };
            let mut modifiers = Vec::new();
            if let Value::Table(mt) = t.get::<Value>("modifiers")? {
                for pair in mt.sequence_values::<Table>() {
                    let row = pair?;
                    let av = u16::try_from(req_u32(&row, "av")?)
                        .map_err(|_| Error::runtime("modifier.av out of u16 range"))?;
                    let delta = opt_f32(&row, "delta")?.unwrap_or(0.0);
                    modifiers.push(status_effects::EffectAvMod { av, delta });
                }
            }
            let spec = status_effects::StatusEffectSpec {
                effect_key: req_str(&t, "effect_key")?,
                name: req_str(&t, "name")?,
                category,
                icon: opt_str(&t, "icon")?,
                tint: opt_u32(&t, "tint")?,
                modifiers,
                tick_interval_secs: opt_f32(&t, "tick_interval_secs")?,
            };
            match status_effects::define_effect(&spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "apply_effect",
        lua.create_function(
            |lua, (actor, effect_key, duration_secs, magnitude): (u32, LuaString, f32, Option<f32>)| {
                match status_effects::apply_effect(
                    actor,
                    &text(&effect_key)?,
                    duration_secs,
                    magnitude.unwrap_or(1.0),
                ) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "clear_effect",
        lua.create_function(|lua, (actor, effect_key): (u32, LuaString)| {
            match status_effects::clear_effect(actor, &text(&effect_key)?) {
                Ok(cleared) => Ok(MultiValue::from_iter([Value::Boolean(cleared)])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("status_effects", lib)?;
    Ok(())
}

fn parse_quat_luau(v: &Value, field: &str) -> Result<vehicles::Quat> {
    if v.is_nil() {
        return Ok(vehicles::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 });
    }
    let t = match v {
        Value::Table(t) => t,
        _ => return Err(Error::runtime(format!("{field} must be a quaternion table"))),
    };
    let read_c = |k: &str, idx: i64| -> Result<f32> {
        if let Ok(val) = t.get::<Value>(k) {
            if !val.is_nil() {
                return match val {
                    Value::Number(n) => Ok(n as f32),
                    Value::Integer(n) => Ok(n as f32),
                    _ => Err(Error::runtime(format!("{field}.{k} must be a number"))),
                };
            }
        }
        match t.get::<Value>(idx)? {
            Value::Number(n) => Ok(n as f32),
            Value::Integer(n) => Ok(n as f32),
            _ => Err(Error::runtime(format!("{field}[{idx}] must be a number"))),
        }
    };
    Ok(vehicles::Quat {
        x: read_c("x", 1)?,
        y: read_c("y", 2)?,
        z: read_c("z", 3)?,
        w: read_c("w", 4)?,
    })
}

fn quat_to_table(lua: &Lua, q: vehicles::Quat) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("x", q.x)?;
    t.set("y", q.y)?;
    t.set("z", q.z)?;
    t.set("w", q.w)?;
    Ok(t)
}

fn install_vehicles(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "define_vehicle",
        lua.create_function(|lua, t: Table| {
            let drive_kind = match opt_str(&t, "drive_kind")?.as_deref().unwrap_or("wheeled") {
                "wheeled" => vehicles::DriveKind::Wheeled,
                "bike" => vehicles::DriveKind::Bike,
                "hover-boat" | "hover_boat" => vehicles::DriveKind::HoverBoat,
                "vtol-aircraft" | "vtol_aircraft" => vehicles::DriveKind::VtolAircraft,
                other => return Err(Error::runtime(format!("unknown drive_kind {other:?}"))),
            };
            let mut wheels = Vec::new();
            if let Value::Table(wt) = t.get::<Value>("wheels")? {
                for pair in wt.sequence_values::<Table>() {
                    let w = pair?;
                    wheels.push(vehicles::WheelSpec {
                        mount: parse_vec3_value(&w.get::<Value>("mount")?, "wheel.mount")?,
                        radius: opt_f32(&w, "radius")?.unwrap_or(20.0),
                        travel: opt_f32(&w, "travel")?.unwrap_or(20.0),
                        stiffness: opt_f32(&w, "stiffness")?.unwrap_or(20_000.0),
                        damping: opt_f32(&w, "damping")?.unwrap_or(3_000.0),
                        steerable: opt_bool(&w, "steerable")?.unwrap_or(false),
                        driven: opt_bool(&w, "driven")?.unwrap_or(false),
                        max_steer_rad: opt_f32(&w, "max_steer_rad")?.unwrap_or(0.55),
                        grip: opt_f32(&w, "grip")?.unwrap_or(1.5),
                    });
                }
            }
            let mut seats = Vec::new();
            if let Value::Table(st) = t.get::<Value>("seats")? {
                for pair in st.sequence_values::<Table>() {
                    let s = pair?;
                    let role = match opt_str(&s, "role")?.as_deref().unwrap_or("driver") {
                        "driver" => vehicles::SeatRole::Driver,
                        "passenger" => vehicles::SeatRole::Passenger,
                        "gunner" => vehicles::SeatRole::Gunner,
                        other => return Err(Error::runtime(format!("unknown seat role {other:?}"))),
                    };
                    seats.push(vehicles::SeatSpec {
                        role,
                        local_pos: parse_vec3_value(&s.get::<Value>("local_pos")?, "seat.local_pos")?,
                        exit_offset: parse_vec3_value(&s.get::<Value>("exit_offset")?, "seat.exit_offset")?,
                    });
                }
            }
            let tuning = match t.get::<Value>("tuning")? {
                Value::Table(tt) => Some(vehicles::VehicleTuning {
                    engine_force: opt_f32(&tt, "engine_force")?.unwrap_or(14_000.0),
                    brake_force: opt_f32(&tt, "brake_force")?.unwrap_or(22_000.0),
                    max_speed_units: opt_f32(&tt, "max_speed_units")?.unwrap_or(1400.0),
                    anti_roll: opt_f32(&tt, "anti_roll")?.unwrap_or(4_000.0),
                    bike_lean_max_rad: opt_f32(&tt, "bike_lean_max_rad")?.unwrap_or(0.45),
                    hover_height: opt_f32(&tt, "hover_height")?.unwrap_or(28.0),
                    buoyancy_strength: opt_f32(&tt, "buoyancy_strength")?.unwrap_or(1.8),
                    vtol_lift_force: opt_f32(&tt, "vtol_lift_force")?.unwrap_or(22_000.0),
                    vtol_torque: opt_f32(&tt, "vtol_torque")?.unwrap_or(5_000.0),
                    linear_drag: opt_f32(&tt, "linear_drag")?.unwrap_or(0.18),
                    angular_drag: opt_f32(&tt, "angular_drag")?.unwrap_or(1.6),
                }),
                _ => None,
            };
            let com_val = t.get::<Value>("com_offset")?;
            let com_offset = if com_val.is_nil() {
                Vec3 { x: 0.0, y: 0.0, z: 0.0 }
            } else {
                parse_vec3_value(&com_val, "com_offset")?
            };
            let spec = vehicles::VehicleSpec {
                vehicle_key: req_str(&t, "vehicle_key")?,
                name: req_str(&t, "name")?,
                asset: req_str(&t, "asset")?,
                drive_kind,
                mass: opt_f32(&t, "mass")?.unwrap_or(900.0),
                half_extents: parse_vec3_value(&t.get::<Value>("half_extents")?, "half_extents")?,
                com_offset,
                wheels,
                seats,
                trunk_capacity: opt_f32(&t, "trunk_capacity")?,
                tuning,
            };
            match vehicles::define_vehicle(&spec) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "spawn_vehicle",
        lua.create_function(|lua, (key, pos, rot): (LuaString, Value, Value)| {
            let p = parse_vec3_value(&pos, "pos")?;
            let r = parse_quat_luau(&rot, "rot")?;
            match vehicles::spawn_vehicle(&text(&key)?, p, r) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_controls",
        lua.create_function(|lua, (hval, t): (Value, Table)| {
            let h = handle(&hval)?;
            let controls = vehicles::VehicleControls {
                throttle: opt_f32(&t, "throttle")?.unwrap_or(0.0),
                steer: opt_f32(&t, "steer")?.unwrap_or(0.0),
                brake: opt_f32(&t, "brake")?.unwrap_or(0.0),
                handbrake: opt_bool(&t, "handbrake")?.unwrap_or(false),
                pitch: opt_f32(&t, "pitch")?.unwrap_or(0.0),
                roll: opt_f32(&t, "roll")?.unwrap_or(0.0),
                lift: opt_f32(&t, "lift")?.unwrap_or(0.0),
            };
            match vehicles::set_controls(h, controls) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "apply_force",
        lua.create_function(|lua, (hval, force, local_pt): (Value, Value, Value)| {
            let h = handle(&hval)?;
            let f = parse_vec3_value(&force, "force")?;
            let lp = if local_pt.is_nil() {
                Vec3 { x: 0.0, y: 0.0, z: 0.0 }
            } else {
                parse_vec3_value(&local_pt, "local_point")?
            };
            match vehicles::apply_force(h, f, lp) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "apply_torque",
        lua.create_function(|lua, (hval, torque): (Value, Value)| {
            let h = handle(&hval)?;
            let t = parse_vec3_value(&torque, "torque")?;
            match vehicles::apply_torque(h, t) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_part_transform",
        lua.create_function(
            |lua, (hval, part, pos, rot, scale): (Value, LuaString, Value, Value, Value)| {
                let h = handle(&hval)?;
                let p = if pos.is_nil() {
                    Vec3 { x: 0.0, y: 0.0, z: 0.0 }
                } else {
                    parse_vec3_value(&pos, "local_pos")?
                };
                let r = parse_quat_luau(&rot, "local_rot")?;
                let s = if scale.is_nil() {
                    Vec3 { x: 1.0, y: 1.0, z: 1.0 }
                } else {
                    parse_vec3_value(&scale, "local_scale")?
                };
                match vehicles::set_part_transform(h, &text(&part)?, p, r, s) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    lib.set(
        "mount_actor",
        lua.create_function(|lua, (hval, seat_idx, actor): (Value, u32, u32)| {
            let h = handle(&hval)?;
            match vehicles::mount_actor(h, seat_idx, actor) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "dismount_actor",
        lua.create_function(|lua, (hval, actor): (Value, u32)| {
            let h = handle(&hval)?;
            match vehicles::dismount_actor(h, actor) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "open_vehicle_trunk",
        lua.create_function(|lua, hval: Value| {
            let h = handle(&hval)?;
            match vehicles::open_vehicle_trunk(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "get_vehicle_state",
        lua.create_function(|lua, hval: Value| {
            let h = handle(&hval)?;
            match vehicles::get_vehicle_state(h) {
                Ok(st) => {
                    let out = lua.create_table()?;
                    out.set("pos", vec3_table(lua, st.pos)?)?;
                    out.set("rot", quat_to_table(lua, st.rot)?)?;
                    out.set("linear_vel", vec3_table(lua, st.linear_vel)?)?;
                    out.set("angular_vel", vec3_table(lua, st.angular_vel)?)?;
                    out.set("speed_kmh", st.speed_kmh)?;
                    out.set("rpm", st.rpm)?;
                    out.set("altitude", st.altitude)?;
                    out.set("submerged", st.submerged)?;
                    let wt = lua.create_table()?;
                    for (idx, w) in st.wheels.into_iter().enumerate() {
                        let row = lua.create_table()?;
                        row.set("grounded", w.grounded)?;
                        row.set("slip", w.slip)?;
                        row.set("travel", w.travel)?;
                        row.set("contact_pos", vec3_table(lua, w.contact_pos)?)?;
                        row.set("spin_rad", w.spin_rad)?;
                        wt.set(idx + 1, row)?;
                    }
                    out.set("wheels", wt)?;
                    Ok(MultiValue::from_iter([Value::Table(out)]))
                }
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "ai_drive_to",
        lua.create_function(|lua, (hval, t): (Value, Table)| {
            let h = handle(&hval)?;
            let mut waypoints = Vec::new();
            let wp_val = t.get::<Value>("waypoints")?;
            let Value::Table(wt) = wp_val else {
                return Err(Error::runtime("ai_drive_to: waypoints must be a list of vec3"));
            };
            for pair in wt.sequence_values::<Value>() {
                waypoints.push(parse_vec3_value(&pair?, "waypoint")?);
            }
            let spec = vehicles::AiDriveSpec {
                waypoints,
                max_speed: opt_f32(&t, "max_speed")?.unwrap_or(40.0),
                loop_route: opt_bool(&t, "loop_route")?.unwrap_or(false),
                arrival_radius: opt_f32(&t, "arrival_radius")?.unwrap_or(96.0),
                cruise_altitude: opt_f32(&t, "cruise_altitude")?,
            };
            match vehicles::ai_drive_to(h, &spec) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "clear_ai_drive",
        lua.create_function(|lua, hval: Value| {
            let h = handle(&hval)?;
            match vehicles::clear_ai_drive(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "attach_vehicle_joint",
        lua.create_function(|lua, t: Table| {
            let kind = match opt_str(&t, "kind")?.as_deref().unwrap_or("hitch") {
                "hitch" => vehicles::VehicleJointKind::Hitch,
                "tow-chain" | "tow_chain" => vehicles::VehicleJointKind::TowChain,
                "winch" => vehicles::VehicleJointKind::Winch,
                other => return Err(Error::runtime(format!("unknown vehicle joint kind {other:?}"))),
            };
            let vehicle_a = handle(&t.get::<Value>("vehicle_a")?)?;
            let target = {
                let vb_val = t.get::<Value>("vehicle_b")?;
                let wr_opt = opt_u32(&t, "world_ref")?;
                if !vb_val.is_nil() && wr_opt.is_some() {
                    return Err(Error::runtime(
                        "attach_vehicle_joint cannot specify both vehicle_b and world_ref",
                    ));
                }
                if !vb_val.is_nil() {
                    vehicles::VehicleJointTarget::Vehicle(handle(&vb_val)?)
                } else if let Some(wr) = wr_opt {
                    vehicles::VehicleJointTarget::WorldRef(wr)
                } else {
                    return Err(Error::runtime(
                        "attach_vehicle_joint requires either vehicle_b or world_ref",
                    ));
                }
            };
            let aa_val = t.get::<Value>("anchor_a")?;
            let anchor_a = if aa_val.is_nil() {
                Vec3 { x: 0.0, y: 0.0, z: 0.0 }
            } else {
                parse_vec3_value(&aa_val, "anchor_a")?
            };
            let ab_val = t.get::<Value>("anchor_b")?;
            let anchor_b = if ab_val.is_nil() {
                Vec3 { x: 0.0, y: 0.0, z: 0.0 }
            } else {
                parse_vec3_value(&ab_val, "anchor_b")?
            };
            let default_rest = if matches!(kind, vehicles::VehicleJointKind::Hitch) {
                0.0
            } else {
                128.0
            };
            let default_winch_speed = if matches!(kind, vehicles::VehicleJointKind::Winch) {
                64.0
            } else {
                0.0
            };
            let spec = vehicles::VehicleJointSpec {
                kind,
                vehicle_a,
                target,
                anchor_a,
                anchor_b,
                rest_length: opt_f32(&t, "rest_length")?.unwrap_or(default_rest),
                break_force: opt_f32(&t, "break_force")?.unwrap_or(0.0),
                winch_speed: opt_f32(&t, "winch_speed")?.unwrap_or(default_winch_speed),
            };
            match vehicles::attach_vehicle_joint(spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "detach_vehicle_joint",
        lua.create_function(|lua, hval: Value| {
            let h = handle(&hval)?;
            match vehicles::detach_vehicle_joint(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_winch_length",
        lua.create_function(|lua, (hval, rest_len): (Value, Value)| {
            let h = handle(&hval)?;
            let len = num(&rest_len, "rest_length")?;
            match vehicles::set_winch_length(h, len) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lua.globals().set("vehicles", lib)?;
    Ok(())
}
