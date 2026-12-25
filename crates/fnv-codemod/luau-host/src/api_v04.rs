// SPDX-License-Identifier: MIT OR Apache-2.0
//! Luau API 0.4 bindings (Cut 4A + Cut 4B + Cut 4C non-motion interfaces),
//! installed strictly when `codemod.api-version() == "0.4"`.

use crate::api_v02::{multi_err, multi_ok_unit};
use mlua::{Error, Lua, LuaString, MultiValue, Result, Table, Value};
use nvforever_codemod::types::{Error as HostError, Vec3};
use nvforever_codemod::v02::weather_sky::Rgb;
use nvforever_codemod::v031::BodyVisibility;
use nvforever_codemod::v04::{
    anim_ik_v04, camera_cinematic, combat_vats, dialogue_v04, events_v04, external_bridge,
    procedural_gfx, radio_audio, vfx_render_v04, world_builder_v04, world_destruct, ActorCue,
    BatchInstance, BlitOp, CameraKeyframe, CanvasOp, CellDefSpec, CircleOp, CutsceneSpec,
    CutsceneState, DebrisSpec, DestructTarget, DestructibleSpec, DialogueChoiceSpec,
    DialogueCloseReason, DialogueLayout, DialogueSceneSpec, DialogueStageSpec, EventV04,
    EventV04Kind, FractureStage, HeightfieldSpec, HttpHeader, HttpMethod, HttpRequestSpec,
    LightingVolumeShape, LightingVolumeSpec, LineOp, MusicStem, MusicStemsSpec, ProceduralMeshSpec,
    ProxyShape, RadioStationSpec, RadioTrack, RadioTransmitter, RectOp, ReflectionProbeSpec, Rgba8,
    RigProxySpec, StaticBatchSpec, StaticChunkSpec, SubtitleCue, TextOp, TextureBindTarget,
    VatsPartSpec, VatsTarget, Vec2, WorldspaceSpec, WsMessage,
};

fn ok_u64(_lua: &Lua, v: u64) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Number(v as f64)]))
}

fn text(t: &Table, key: &str) -> Result<String> {
    let s: LuaString = t
        .get(key)
        .map_err(|_| Error::runtime(format!("missing string field {key:?}")))?;
    Ok(s.to_str()?.to_owned())
}

fn opt_str(t: &Table, key: &str) -> Result<Option<String>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(s.to_str()?.to_owned())),
        _ => Err(Error::runtime(format!("{key:?} must be a string"))),
    }
}

fn opt_bool(t: &Table, key: &str) -> Result<Option<bool>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Boolean(b) => Ok(Some(b)),
        _ => Err(Error::runtime(format!("{key:?} must be a boolean"))),
    }
}

fn checked_f32(v: f64, label: &str) -> Result<f32> {
    if !v.is_finite() {
        return Err(Error::runtime(format!("{label} must be finite")));
    }
    Ok(v as f32)
}

fn checked_u32(v: f64, label: &str) -> Result<u32> {
    if !v.is_finite() || v < 0.0 || v > f64::from(u32::MAX) {
        return Err(Error::runtime(format!("{label} must be a u32")));
    }
    Ok(v as u32)
}

fn opt_f32(t: &Table, key: &str) -> Result<Option<f32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => Ok(Some(i as f32)),
        Value::Number(n) => Ok(Some(checked_f32(n, key)?)),
        _ => Err(Error::runtime(format!("{key:?} must be a number"))),
    }
}

fn opt_u32(t: &Table, key: &str) -> Result<Option<u32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Integer(i) if i >= 0 => Ok(Some(i as u32)),
        Value::Number(n) => Ok(Some(checked_u32(n, key)?)),
        _ => Err(Error::runtime(format!("{key:?} must be a u32"))),
    }
}

fn parse_vec3(t: &Table) -> Result<Vec3> {
    Ok(Vec3 {
        x: checked_f32(t.get::<f64>("x")?, "vec3.x")?,
        y: checked_f32(t.get::<f64>("y")?, "vec3.y")?,
        z: checked_f32(t.get::<f64>("z")?, "vec3.z")?,
    })
}

fn ok_bool(v: bool) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Boolean(v)]))
}

fn ok_f32(v: f32) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Number(f64::from(v))]))
}

fn err_str(lua: &Lua, msg: String) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([
        Value::Nil,
        Value::String(lua.create_string(&msg)?),
    ]))
}

fn map_u64(lua: &Lua, res: std::result::Result<u64, HostError>) -> Result<MultiValue> {
    match res {
        Ok(v) => ok_u64(lua, v),
        Err(e) => multi_err(lua, e),
    }
}

fn map_u64_str(lua: &Lua, res: std::result::Result<u64, String>) -> Result<MultiValue> {
    match res {
        Ok(v) => ok_u64(lua, v),
        Err(e) => err_str(lua, e),
    }
}

fn map_bool(lua: &Lua, res: std::result::Result<bool, HostError>) -> Result<MultiValue> {
    match res {
        Ok(v) => ok_bool(v),
        Err(e) => multi_err(lua, e),
    }
}

fn map_unit_str(lua: &Lua, res: std::result::Result<(), String>) -> Result<MultiValue> {
    match res {
        Ok(()) => multi_ok_unit(),
        Err(e) => err_str(lua, e),
    }
}

fn parse_u64_arg(v: f64, label: &str) -> Result<u64> {
    if !v.is_finite() || v < 0.0 || v > 9_007_199_254_740_991.0 {
        return Err(Error::runtime(format!("{label} must be a valid non-negative integer handle")));
    }
    Ok(v as u64)
}

fn parse_rgb(t: &Table) -> Result<Rgb> {
    Ok(Rgb {
        r: checked_f32(t.get::<f64>("r")?, "rgb.r")?,
        g: checked_f32(t.get::<f64>("g")?, "rgb.g")?,
        b: checked_f32(t.get::<f64>("b")?, "rgb.b")?,
    })
}

fn opt_rgb(t: &Table, key: &str) -> Result<Option<Rgb>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Table(sub) => Ok(Some(parse_rgb(&sub)?)),
        _ => Err(Error::runtime(format!("{key} must be an {{r,g,b}} table"))),
    }
}

fn parse_rgba8(t: &Table) -> Result<Rgba8> {
    let ch = |k: &str, default: u8| -> Result<u8> {
        match t.get::<Value>(k)? {
            Value::Nil => Ok(default),
            Value::Integer(i) => Ok(i.clamp(0, 255) as u8),
            Value::Number(n) => Ok(n.clamp(0.0, 255.0) as u8),
            _ => Err(Error::runtime(format!("rgba8.{k} must be a number"))),
        }
    };
    Ok(Rgba8 {
        r: ch("r", 0)?,
        g: ch("g", 0)?,
        b: ch("b", 0)?,
        a: ch("a", 255)?,
    })
}

fn parse_vec3_field(t: &Table, key: &str, default: Vec3) -> Result<Vec3> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(default),
        Value::Table(sub) => parse_vec3(&sub),
        _ => Err(Error::runtime(format!("{key} must be a {{x,y,z}} table"))),
    }
}

fn parse_str_list(t: &Table, key: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if let Value::Table(arr) = t.get::<Value>(key)? {
        for v in arr.sequence_values::<String>() {
            out.push(v?);
        }
    }
    Ok(out)
}

pub fn install(lua: &Lua) -> Result<()> {
    let globals = lua.globals();
    let nvf: Table = globals.get("nvf")?;

    install_radio_audio(lua, &nvf)?;
    install_combat_vats(lua, &nvf)?;
    install_camera_cinematic(lua, &nvf)?;
    install_world_destruct(lua, &nvf)?;
    install_procedural_gfx(lua, &nvf)?;
    install_external_bridge(lua, &nvf)?;
    install_world_builder_v04(lua, &nvf)?;
    install_vfx_render_v04(lua, &nvf)?;
    install_anim_ik_v04(lua, &nvf)?;
    install_dialogue_v04(lua, &nvf)?;
    install_events_v04(lua, &nvf)?;
    Ok(())
}

fn install_radio_audio(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "register_radio_station",
        lua.create_function(|lua, spec: Table| {
            let mut tracks = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("tracks")? {
                for tr in arr.sequence_values::<Table>() {
                    let tr = tr?;
                    tracks.push(RadioTrack {
                        id: text(&tr, "id")?,
                        asset: text(&tr, "asset")?,
                        title: text(&tr, "title")?,
                        artist: opt_str(&tr, "artist")?,
                        duration_secs: opt_f32(&tr, "duration_secs")?,
                    });
                }
            }
            let transmitter = match spec.get::<Value>("transmitter")? {
                Value::Table(tx) => Some(RadioTransmitter {
                    world_id: opt_u32(&tx, "world_id")?.unwrap_or(0),
                    position: parse_vec3_field(&tx, "position", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                    radius: opt_f32(&tx, "radius")?.unwrap_or(10_000.0),
                    static_falloff: opt_f32(&tx, "static_falloff")?.unwrap_or(2_000.0),
                }),
                _ => None,
            };
            let s = RadioStationSpec {
                key: text(&spec, "key")?,
                name: text(&spec, "name")?,
                transmitter,
                tracks,
                shuffle: opt_bool(&spec, "shuffle")?.unwrap_or(false),
                loop_playlist: opt_bool(&spec, "loop_playlist")?.unwrap_or(true),
                initial_enabled: opt_bool(&spec, "initial_enabled")?.unwrap_or(true),
            };
            map_u64(lua, radio_audio::register_radio_station(&s))
        })?,
    )?;
    m.set(
        "unregister_radio_station",
        lua.create_function(|lua, h: f64| {
            map_bool(lua, radio_audio::unregister_radio_station(parse_u64_arg(h, "handle")?))
        })?,
    )?;
    m.set(
        "queue_radio_dj_line",
        lua.create_function(
            |lua, (station, asset, subtitle, interrupt): (f64, String, Option<String>, Option<bool>)| {
                match radio_audio::queue_radio_dj_line(
                    parse_u64_arg(station, "station")?,
                    &asset,
                    subtitle.as_deref(),
                    interrupt.unwrap_or(false),
                ) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    m.set(
        "set_music_stems",
        lua.create_function(|lua, spec: Table| {
            let mut stems = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("stems")? {
                for st in arr.sequence_values::<Table>() {
                    let st = st?;
                    stems.push(MusicStem {
                        name: text(&st, "name")?,
                        asset: text(&st, "asset")?,
                        weight: opt_f32(&st, "weight")?.unwrap_or(1.0),
                    });
                }
            }
            let s = MusicStemsSpec {
                key: text(&spec, "key")?,
                stems,
                crossfade_ms: opt_u32(&spec, "crossfade_ms")?.unwrap_or(500),
                volume: opt_f32(&spec, "volume")?.unwrap_or(1.0),
            };
            map_u64(lua, radio_audio::set_music_stems(&s))
        })?,
    )?;
    m.set(
        "update_music_stem_weights",
        lua.create_function(|lua, (h, weights, crossfade_ms): (f64, Table, Option<u32>)| {
            let mut pairs = Vec::new();
            for pair in weights.pairs::<String, f64>() {
                let (k, v) = pair?;
                pairs.push((k, checked_f32(v, "weight")?));
            }
            match radio_audio::update_music_stem_weights(
                parse_u64_arg(h, "handle")?,
                &pairs,
                crossfade_ms.unwrap_or(500),
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    m.set(
        "clear_music_stems",
        lua.create_function(|lua, (h, fade_ms): (f64, Option<u32>)| {
            map_bool(
                lua,
                radio_audio::clear_music_stems(parse_u64_arg(h, "handle")?, fade_ms.unwrap_or(250)),
            )
        })?,
    )?;
    nvf.set("radio_audio", m)?;
    Ok(())
}

fn install_combat_vats(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "register_vats_part",
        lua.create_function(|lua, (target_kind, target_id, spec): (String, f64, Table)| {
            let target = match target_kind.as_str() {
                "actor_ref" | "actor" => VatsTarget::ActorRef(checked_u32(target_id, "actor_ref")?),
                "vehicle" => VatsTarget::Vehicle(parse_u64_arg(target_id, "vehicle")?),
                "rig" => VatsTarget::Rig(parse_u64_arg(target_id, "rig")?),
                other => return Err(Error::runtime(format!("unknown vats target kind {other:?}"))),
            };
            let s = VatsPartSpec {
                part_id: text(&spec, "part_id")?,
                display_name: text(&spec, "display_name")?,
                bone_or_node: text(&spec, "bone_or_node")?,
                local_offset: parse_vec3_field(&spec, "local_offset", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                hit_radius: opt_f32(&spec, "hit_radius")?.unwrap_or(16.0),
                hit_chance_mod: opt_f32(&spec, "hit_chance_mod")?.unwrap_or(0.0),
                damage_mult: opt_f32(&spec, "damage_mult")?.unwrap_or(1.0),
                max_hp: opt_f32(&spec, "max_hp")?.unwrap_or(100.0),
                destructible: opt_bool(&spec, "destructible")?.unwrap_or(true),
            };
            map_u64(lua, combat_vats::register_vats_part(target, &s))
        })?,
    )?;
    m.set(
        "unregister_vats_part",
        lua.create_function(|lua, h: f64| {
            map_bool(lua, combat_vats::unregister_vats_part(parse_u64_arg(h, "handle")?))
        })?,
    )?;
    m.set(
        "get_vats_part_hp",
        lua.create_function(|lua, h: f64| match combat_vats::get_vats_part_hp(parse_u64_arg(h, "handle")?) {
            Ok(hp) => ok_f32(hp),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    nvf.set("combat_vats", m)?;
    Ok(())
}

fn install_camera_cinematic(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "play_cutscene",
        lua.create_function(|lua, spec: Table| {
            let mut camera_track = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("camera_track")? {
                for kf in arr.sequence_values::<Table>() {
                    let kf = kf?;
                    camera_track.push(CameraKeyframe {
                        time_secs: opt_f32(&kf, "time_secs")?.unwrap_or(0.0),
                        position: parse_vec3_field(&kf, "position", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                        look_at: parse_vec3_field(&kf, "look_at", Vec3 { x: 0.0, y: 1.0, z: 0.0 })?,
                        fov_deg: opt_f32(&kf, "fov_deg")?.unwrap_or(75.0),
                        roll_deg: opt_f32(&kf, "roll_deg")?.unwrap_or(0.0),
                    });
                }
            }
            let mut actor_cues = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("actor_cues")? {
                for c in arr.sequence_values::<Table>() {
                    let c = c?;
                    let move_to = match c.get::<Value>("move_to")? {
                        Value::Table(v) => Some(parse_vec3(&v)?),
                        _ => None,
                    };
                    let look_at = match c.get::<Value>("look_at")? {
                        Value::Table(v) => Some(parse_vec3(&v)?),
                        _ => None,
                    };
                    actor_cues.push(ActorCue {
                        time_secs: opt_f32(&c, "time_secs")?.unwrap_or(0.0),
                        actor: opt_u32(&c, "actor")?.unwrap_or(0),
                        move_to,
                        anim_group: opt_str(&c, "anim_group")?,
                        look_at,
                    });
                }
            }
            let mut subtitles = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("subtitles")? {
                for s in arr.sequence_values::<Table>() {
                    let s = s?;
                    subtitles.push(SubtitleCue {
                        time_secs: opt_f32(&s, "time_secs")?.unwrap_or(0.0),
                        duration_secs: opt_f32(&s, "duration_secs")?.unwrap_or(3.0),
                        speaker: text(&s, "speaker")?,
                        text: text(&s, "text")?,
                        voice_asset: opt_str(&s, "voice_asset")?,
                    });
                }
            }
            let body_visibility = match opt_str(&spec, "body_visibility")?.as_deref() {
                Some("hide_third_person" | "hide-third-person") => BodyVisibility::HideThirdPerson,
                Some("hide_all" | "hide-all" | "hide") => BodyVisibility::HideAll,
                _ => BodyVisibility::Inherit,
            };
            let s = CutsceneSpec {
                key: text(&spec, "key")?,
                duration_secs: opt_f32(&spec, "duration_secs")?.unwrap_or(5.0),
                camera_track,
                actor_cues,
                subtitles,
                letterbox: opt_bool(&spec, "letterbox")?.unwrap_or(true),
                body_visibility,
                skippable: opt_bool(&spec, "skippable")?.unwrap_or(true),
                lock_movement: opt_bool(&spec, "lock_movement")?.unwrap_or(true),
                priority: spec.get::<Option<i32>>("priority")?.unwrap_or(0),
            };
            map_u64(lua, camera_cinematic::play_cutscene(&s))
        })?,
    )?;
    m.set(
        "stop_cutscene",
        lua.create_function(|lua, h: f64| {
            map_bool(lua, camera_cinematic::stop_cutscene(parse_u64_arg(h, "handle")?))
        })?,
    )?;
    m.set(
        "cutscene_status",
        lua.create_function(|lua, h: f64| match camera_cinematic::cutscene_status(parse_u64_arg(h, "handle")?) {
            Ok(st) => {
                let s = match st {
                    CutsceneState::Playing => "playing",
                    CutsceneState::Completed => "completed",
                    CutsceneState::Skipped => "skipped",
                    CutsceneState::Cancelled => "cancelled",
                };
                Ok(MultiValue::from_iter([Value::String(lua.create_string(s)?)]))
            }
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    nvf.set("camera_cinematic", m)?;
    Ok(())
}

fn install_world_destruct(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "register_destructible",
        lua.create_function(|lua, (target_kind, target_id, spec): (String, f64, Table)| {
            let target = match target_kind.as_str() {
                "world_ref" => DestructTarget::WorldRef(checked_u32(target_id, "world_ref")?),
                "prop_handle" | "prop" => {
                    DestructTarget::PropHandle(parse_u64_arg(target_id, "prop_handle")?)
                }
                other => return Err(Error::runtime(format!("unknown destruct target {other:?}"))),
            };
            let mut stages = Vec::new();
            if let Value::Table(arr) = spec.get::<Value>("stages")? {
                for st in arr.sequence_values::<Table>() {
                    let st = st?;
                    stages.push(FractureStage {
                        hp_threshold: opt_f32(&st, "hp_threshold")?.unwrap_or(0.5),
                        replacement_asset: opt_str(&st, "replacement_asset")?,
                        sound_asset: opt_str(&st, "sound_asset")?,
                        vfx_id: opt_str(&st, "vfx_id")?,
                    });
                }
            }
            let debris = match spec.get::<Value>("debris")? {
                Value::Table(d) => Some(DebrisSpec {
                    chunk_count: opt_u32(&d, "chunk_count")?.unwrap_or(4),
                    chunk_asset: opt_str(&d, "chunk_asset")?,
                    impulse_scale: opt_f32(&d, "impulse_scale")?.unwrap_or(1.0),
                    lifetime_secs: opt_f32(&d, "lifetime_secs")?.unwrap_or(6.0),
                }),
                _ => None,
            };
            let s = DestructibleSpec {
                max_hp: opt_f32(&spec, "max_hp")?.unwrap_or(100.0),
                stages,
                debris,
                invalidate_navmesh: opt_bool(&spec, "invalidate_navmesh")?.unwrap_or(false),
                disable_collision_on_breach: opt_bool(&spec, "disable_collision_on_breach")?
                    .unwrap_or(true),
            };
            map_u64(lua, world_destruct::register_destructible(target, &s))
        })?,
    )?;
    m.set(
        "unregister_destructible",
        lua.create_function(|lua, h: f64| {
            map_bool(lua, world_destruct::unregister_destructible(parse_u64_arg(h, "handle")?))
        })?,
    )?;
    m.set(
        "fracture_prop",
        lua.create_function(|lua, (h, impact, impulse, damage): (f64, Table, Table, f64)| {
            map_bool(
                lua,
                world_destruct::fracture_prop(
                    parse_u64_arg(h, "handle")?,
                    parse_vec3(&impact)?,
                    parse_vec3(&impulse)?,
                    checked_f32(damage, "damage")?,
                ),
            )
        })?,
    )?;
    m.set(
        "get_destructible_hp",
        lua.create_function(|lua, h: f64| {
            match world_destruct::get_destructible_hp(parse_u64_arg(h, "handle")?) {
                Ok(hp) => ok_f32(hp),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    nvf.set("world_destruct", m)?;
    Ok(())
}

fn install_procedural_gfx(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "create_dynamic_texture",
        lua.create_function(|lua, (w, h): (u32, u32)| {
            map_u64_str(lua, procedural_gfx::create_dynamic_texture(w, h))
        })?,
    )?;
    m.set(
        "draw_canvas_ops",
        lua.create_function(|lua, (tex, ops_tbl): (f64, Table)| {
            let mut ops = Vec::new();
            for item in ops_tbl.sequence_values::<Table>() {
                let item = item?;
                let kind = text(&item, "op")?;
                let op = match kind.as_str() {
                    "clear" => CanvasOp::Clear(parse_rgba8(&item.get::<Table>("color")?)?),
                    "fill_rect" => CanvasOp::FillRect(RectOp {
                        x: item.get("x")?,
                        y: item.get("y")?,
                        width: item.get("width")?,
                        height: item.get("height")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        stroke_width: item.get::<Option<u32>>("stroke_width")?.unwrap_or(0),
                    }),
                    "stroke_rect" => CanvasOp::StrokeRect(RectOp {
                        x: item.get("x")?,
                        y: item.get("y")?,
                        width: item.get("width")?,
                        height: item.get("height")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        stroke_width: item.get::<Option<u32>>("stroke_width")?.unwrap_or(1),
                    }),
                    "line" => CanvasOp::Line(LineOp {
                        x0: item.get("x0")?,
                        y0: item.get("y0")?,
                        x1: item.get("x1")?,
                        y1: item.get("y1")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        thickness: item.get::<Option<u32>>("thickness")?.unwrap_or(1),
                    }),
                    "fill_circle" => CanvasOp::FillCircle(CircleOp {
                        cx: item.get("cx")?,
                        cy: item.get("cy")?,
                        radius: item.get("radius")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        stroke_width: item.get::<Option<u32>>("stroke_width")?.unwrap_or(0),
                    }),
                    "stroke_circle" => CanvasOp::StrokeCircle(CircleOp {
                        cx: item.get("cx")?,
                        cy: item.get("cy")?,
                        radius: item.get("radius")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        stroke_width: item.get::<Option<u32>>("stroke_width")?.unwrap_or(1),
                    }),
                    "blit" => CanvasOp::Blit(BlitOp {
                        dst_x: item.get("dst_x")?,
                        dst_y: item.get("dst_y")?,
                        src_width: item.get("src_width")?,
                        src_height: item.get("src_height")?,
                        pixels: item.get::<LuaString>("pixels")?.as_bytes().to_vec(),
                    }),
                    "bitmap_text" => CanvasOp::BitmapText(TextOp {
                        x: item.get("x")?,
                        y: item.get("y")?,
                        text: text(&item, "text")?,
                        color: parse_rgba8(&item.get::<Table>("color")?)?,
                        scale: item.get::<Option<u32>>("scale")?.unwrap_or(1),
                    }),
                    other => return Err(Error::runtime(format!("unknown canvas op {other:?}"))),
                };
                ops.push(op);
            }
            map_unit_str(
                lua,
                procedural_gfx::draw_canvas_ops(parse_u64_arg(tex, "tex")?, &ops),
            )
        })?,
    )?;
    m.set(
        "bind_dynamic_texture",
        lua.create_function(|lua, (target_kind, target_h, tex): (String, f64, f64)| {
            let h = parse_u64_arg(target_h, "target")?;
            let target = match target_kind.as_str() {
                "prop_handle" | "prop" => TextureBindTarget::PropHandle(h),
                "procedural_mesh" | "mesh" => TextureBindTarget::ProceduralMesh(h),
                "hud_element" | "hud" => TextureBindTarget::HudElement(h),
                other => return Err(Error::runtime(format!("unknown bind target {other:?}"))),
            };
            map_unit_str(
                lua,
                procedural_gfx::bind_dynamic_texture(target, parse_u64_arg(tex, "tex")?),
            )
        })?,
    )?;
    let parse_mesh_spec = |spec: Table| -> Result<ProceduralMeshSpec> {
        let mut positions = Vec::new();
        for p in spec.get::<Table>("positions")?.sequence_values::<Table>() {
            positions.push(parse_vec3(&p?)?);
        }
        let mut normals = Vec::new();
        if let Value::Table(arr) = spec.get::<Value>("normals")? {
            for n in arr.sequence_values::<Table>() {
                normals.push(parse_vec3(&n?)?);
            }
        }
        let mut uvs = Vec::new();
        if let Value::Table(arr) = spec.get::<Value>("uvs")? {
            for uv in arr.sequence_values::<Table>() {
                let uv = uv?;
                uvs.push(Vec2 {
                    x: checked_f32(uv.get::<f64>("x")?, "uv.x")?,
                    y: checked_f32(uv.get::<f64>("y")?, "uv.y")?,
                });
            }
        }
        let mut indices = Vec::new();
        for idx in spec.get::<Table>("indices")?.sequence_values::<u32>() {
            indices.push(idx?);
        }
        let world_pos = match spec.get::<Value>("world_pos")? {
            Value::Table(v) => Some(parse_vec3(&v)?),
            _ => None,
        };
        Ok(ProceduralMeshSpec {
            positions,
            normals,
            uvs,
            indices,
            world_pos,
            double_sided: opt_bool(&spec, "double_sided")?.unwrap_or(false),
        })
    };
    m.set(
        "create_procedural_mesh",
        lua.create_function(move |lua, spec: Table| {
            let s = parse_mesh_spec(spec)?;
            map_u64_str(lua, procedural_gfx::create_procedural_mesh(&s))
        })?,
    )?;
    m.set(
        "update_procedural_mesh",
        lua.create_function(move |lua, (mesh, spec): (f64, Table)| {
            let s = parse_mesh_spec(spec)?;
            map_unit_str(
                lua,
                procedural_gfx::update_procedural_mesh(parse_u64_arg(mesh, "mesh")?, &s),
            )
        })?,
    )?;
    m.set(
        "destroy_dynamic_texture",
        lua.create_function(|lua, tex: f64| {
            map_unit_str(
                lua,
                procedural_gfx::destroy_dynamic_texture(parse_u64_arg(tex, "tex")?),
            )
        })?,
    )?;
    m.set(
        "destroy_procedural_mesh",
        lua.create_function(|lua, mesh: f64| {
            map_unit_str(
                lua,
                procedural_gfx::destroy_procedural_mesh(parse_u64_arg(mesh, "mesh")?),
            )
        })?,
    )?;
    nvf.set("procedural_gfx", m)?;
    Ok(())
}

fn install_external_bridge(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "http_request",
        lua.create_function(|lua, req: Table| {
            let method = match opt_str(&req, "method")?.as_deref().unwrap_or("GET") {
                "GET" | "get" => HttpMethod::Get,
                "POST" | "post" => HttpMethod::Post,
                "PUT" | "put" => HttpMethod::Put,
                "PATCH" | "patch" => HttpMethod::Patch,
                "DELETE" | "delete" => HttpMethod::Delete,
                "HEAD" | "head" => HttpMethod::Head,
                other => return Err(Error::runtime(format!("unknown HTTP method {other:?}"))),
            };
            let mut headers = Vec::new();
            if let Value::Table(hdrs) = req.get::<Value>("headers")? {
                for pair in hdrs.pairs::<String, String>() {
                    let (name, value) = pair?;
                    headers.push(HttpHeader { name, value });
                }
            }
            let body = match req.get::<Value>("body")? {
                Value::String(s) => s.as_bytes().to_vec(),
                _ => Vec::new(),
            };
            let spec = HttpRequestSpec {
                method,
                url: text(&req, "url")?,
                headers,
                body,
                timeout_ms: opt_u32(&req, "timeout_ms")?.unwrap_or(5_000),
            };
            map_u64_str(lua, external_bridge::http_request(&spec))
        })?,
    )?;
    m.set(
        "ws_connect",
        lua.create_function(|lua, url: String| map_u64_str(lua, external_bridge::ws_connect(&url)))?,
    )?;
    m.set(
        "ws_send",
        lua.create_function(|lua, (ws, payload, is_binary): (f64, LuaString, Option<bool>)| {
            let msg = if is_binary.unwrap_or(false) {
                WsMessage::Binary(payload.as_bytes().to_vec())
            } else {
                WsMessage::Text(payload.to_str()?.to_owned())
            };
            map_unit_str(lua, external_bridge::ws_send(parse_u64_arg(ws, "ws")?, &msg))
        })?,
    )?;
    m.set(
        "ws_close",
        lua.create_function(|lua, ws: f64| {
            map_unit_str(lua, external_bridge::ws_close(parse_u64_arg(ws, "ws")?))
        })?,
    )?;
    m.set(
        "telemetry_broadcast",
        lua.create_function(|lua, (channel, payload): (String, LuaString)| {
            map_unit_str(
                lua,
                external_bridge::telemetry_broadcast(&channel, &payload.as_bytes()),
            )
        })?,
    )?;
    nvf.set("external_bridge", m)?;
    Ok(())
}

fn install_world_builder_v04(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "define_worldspace",
        lua.create_function(|lua, spec: Table| {
            let s = WorldspaceSpec {
                key: text(&spec, "key")?,
                name: text(&spec, "name")?,
                parent_world_key: opt_str(&spec, "parent_world_key")?,
                climate: opt_str(&spec, "climate")?,
                default_cell_key: opt_str(&spec, "default_cell_key")?,
            };
            map_u64(lua, world_builder_v04::define_worldspace(&s))
        })?,
    )?;
    m.set(
        "define_cell",
        lua.create_function(|lua, spec: Table| {
            let s = CellDefSpec {
                world_key: text(&spec, "world_key")?,
                key: text(&spec, "key")?,
                aliases: parse_str_list(&spec, "aliases")?,
                name: text(&spec, "name")?,
                grid_x: spec.get::<Option<i32>>("grid_x")?.unwrap_or(0),
                grid_y: spec.get::<Option<i32>>("grid_y")?.unwrap_or(0),
                is_interior: opt_bool(&spec, "is_interior")?.unwrap_or(false),
                spawn_pos: parse_vec3_field(&spec, "spawn_pos", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                spawn_yaw_deg: opt_f32(&spec, "spawn_yaw_deg")?.unwrap_or(0.0),
            };
            map_u64(lua, world_builder_v04::define_cell(&s))
        })?,
    )?;
    m.set(
        "register_static_chunk",
        lua.create_function(|lua, spec: Table| {
            let s = StaticChunkSpec {
                world_key: text(&spec, "world_key")?,
                cell_key: text(&spec, "cell_key")?,
                chunk_key: text(&spec, "chunk_key")?,
                placement_key: text(&spec, "placement_key")?,
                visual_asset: text(&spec, "visual_asset")?,
                collision_asset: opt_str(&spec, "collision_asset")?,
                position: parse_vec3_field(&spec, "position", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                rotation_deg: parse_vec3_field(
                    &spec,
                    "rotation_deg",
                    Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                )?,
                scale: opt_f32(&spec, "scale")?.unwrap_or(1.0),
                stream_radius: opt_f32(&spec, "stream_radius")?.unwrap_or(8192.0),
            };
            map_u64(lua, world_builder_v04::register_static_chunk(&s))
        })?,
    )?;
    m.set(
        "register_heightfield",
        lua.create_function(|lua, spec: Table| {
            let mut heights = Vec::new();
            for h in spec.get::<Table>("heights")?.sequence_values::<f64>() {
                heights.push(checked_f32(h?, "height")?);
            }
            let s = HeightfieldSpec {
                world_key: text(&spec, "world_key")?,
                cell_key: text(&spec, "cell_key")?,
                chunk_key: text(&spec, "chunk_key")?,
                tile_x: spec.get::<Option<i32>>("tile_x")?.unwrap_or(0),
                tile_y: spec.get::<Option<i32>>("tile_y")?.unwrap_or(0),
                cols: spec.get("cols")?,
                rows: spec.get("rows")?,
                cell_size: opt_f32(&spec, "cell_size")?.unwrap_or(128.0),
                origin: parse_vec3_field(&spec, "origin", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                heights,
                register_collision: opt_bool(&spec, "register_collision")?.unwrap_or(true),
            };
            map_u64(lua, world_builder_v04::register_heightfield(&s))
        })?,
    )?;
    m.set(
        "register_lighting_volume",
        lua.create_function(|lua, spec: Table| {
            let shape = match opt_str(&spec, "shape")?.as_deref() {
                Some("sphere" | "sphere_volume") => LightingVolumeShape::SphereVolume,
                _ => LightingVolumeShape::BoxVolume,
            };
            let s = LightingVolumeSpec {
                key: text(&spec, "key")?,
                shape,
                center: parse_vec3_field(&spec, "center", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                half_extents: parse_vec3_field(
                    &spec,
                    "half_extents",
                    Vec3 { x: 256.0, y: 256.0, z: 256.0 },
                )?,
                radius: opt_f32(&spec, "radius")?.unwrap_or(256.0),
                priority: spec.get::<Option<i32>>("priority")?.unwrap_or(0),
                feather: opt_f32(&spec, "feather")?.unwrap_or(32.0),
                ambient_color: opt_rgb(&spec, "ambient_color")?,
                ambient_intensity: opt_f32(&spec, "ambient_intensity")?,
                fog_color: opt_rgb(&spec, "fog_color")?,
                fog_near: opt_f32(&spec, "fog_near")?,
                fog_far: opt_f32(&spec, "fog_far")?,
                probe_tint: opt_rgb(&spec, "probe_tint")?,
                probe_intensity: opt_f32(&spec, "probe_intensity")?,
            };
            map_u64(lua, world_builder_v04::register_lighting_volume(&s))
        })?,
    )?;
    m.set(
        "current_place",
        lua.create_function(|lua, ()| {
            let p = world_builder_v04::current_place();
            let t = lua.create_table()?;
            t.set("mod_id", p.mod_id)?;
            t.set("world_key", p.world_key)?;
            t.set("cell_key", p.cell_key)?;
            if let Some(c) = p.chunk_key {
                t.set("chunk_key", c)?;
            }
            Ok(t)
        })?,
    )?;
    nvf.set("world_builder_v04", m)?;
    Ok(())
}

fn install_vfx_render_v04(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "spawn_static_batch",
        lua.create_function(|lua, spec: Table| {
            let mut instances = Vec::new();
            for inst in spec.get::<Table>("instances")?.sequence_values::<Table>() {
                let inst = inst?;
                instances.push(BatchInstance {
                    position: parse_vec3_field(
                        &inst,
                        "position",
                        Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                    )?,
                    rotation_deg: parse_vec3_field(
                        &inst,
                        "rotation_deg",
                        Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                    )?,
                    scale: opt_f32(&inst, "scale")?.unwrap_or(1.0),
                });
            }
            let s = StaticBatchSpec {
                key: text(&spec, "key")?,
                asset: text(&spec, "asset")?,
                instances,
                cast_shadows: opt_bool(&spec, "cast_shadows")?.unwrap_or(true),
                max_draw_distance: opt_f32(&spec, "max_draw_distance")?.unwrap_or(16_384.0),
            };
            map_u64(lua, vfx_render_v04::spawn_static_batch(&s))
        })?,
    )?;
    m.set(
        "register_reflection_probe",
        lua.create_function(|lua, spec: Table| {
            let s = ReflectionProbeSpec {
                key: text(&spec, "key")?,
                center: parse_vec3_field(&spec, "center", Vec3 { x: 0.0, y: 0.0, z: 0.0 })?,
                half_extents: parse_vec3_field(
                    &spec,
                    "half_extents",
                    Vec3 { x: 256.0, y: 256.0, z: 256.0 },
                )?,
                priority: spec.get::<Option<i32>>("priority")?.unwrap_or(0),
                feather: opt_f32(&spec, "feather")?.unwrap_or(32.0),
                sky_tint: opt_rgb(&spec, "sky_tint")?.unwrap_or(Rgb { r: 1.0, g: 1.0, b: 1.0 }),
                ground_tint: opt_rgb(&spec, "ground_tint")?
                    .unwrap_or(Rgb { r: 1.0, g: 1.0, b: 1.0 }),
                intensity: opt_f32(&spec, "intensity")?.unwrap_or(1.0),
            };
            map_u64(lua, vfx_render_v04::register_reflection_probe(&s))
        })?,
    )?;
    m.set(
        "texture_capabilities",
        lua.create_function(|lua, ()| {
            let caps = vfx_render_v04::texture_capabilities();
            let t = lua.create_table()?;
            t.set("bc7", caps.bc7)?;
            t.set("astc", caps.astc)?;
            t.set("etc2", caps.etc2)?;
            t.set("ktx2", caps.ktx2)?;
            t.set("dds", caps.dds)?;
            t.set("max_texture_dim", caps.max_texture_dim)?;
            Ok(t)
        })?,
    )?;
    nvf.set("vfx_render_v04", m)?;
    Ok(())
}

fn install_anim_ik_v04(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "move_rig_to_navmesh",
        lua.create_function(
            |lua, (rig, goal, speed, max_replans): (f64, Table, f64, Option<u32>)| {
                map_bool(
                    lua,
                    anim_ik_v04::move_rig_to_navmesh(
                        parse_u64_arg(rig, "rig")?,
                        parse_vec3(&goal)?,
                        checked_f32(speed, "speed")?,
                        max_replans.unwrap_or(4),
                    ),
                )
            },
        )?,
    )?;
    m.set(
        "stop_rig_locomotion",
        lua.create_function(|lua, rig: f64| {
            map_bool(lua, anim_ik_v04::stop_rig_locomotion(parse_u64_arg(rig, "rig")?))
        })?,
    )?;
    m.set(
        "attach_rig_proxy",
        lua.create_function(|lua, (rig, spec): (f64, Table)| {
            let shape = match opt_str(&spec, "shape")?.as_deref() {
                Some("capsule" | "capsule_shape") => ProxyShape::CapsuleShape,
                _ => ProxyShape::BoxShape,
            };
            let s = RigProxySpec {
                part_id: text(&spec, "part_id")?,
                display_name: text(&spec, "display_name")?,
                joint: text(&spec, "joint")?,
                shape,
                local_offset: parse_vec3_field(
                    &spec,
                    "local_offset",
                    Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                )?,
                half_extents: parse_vec3_field(
                    &spec,
                    "half_extents",
                    Vec3 { x: 16.0, y: 16.0, z: 16.0 },
                )?,
                radius: opt_f32(&spec, "radius")?.unwrap_or(16.0),
                half_height: opt_f32(&spec, "half_height")?.unwrap_or(16.0),
                damage_mult: opt_f32(&spec, "damage_mult")?.unwrap_or(1.0),
                hit_chance_mod: opt_f32(&spec, "hit_chance_mod")?.unwrap_or(0.0),
                max_hp: opt_f32(&spec, "max_hp")?.unwrap_or(100.0),
                vats_part: opt_bool(&spec, "vats_part")?.unwrap_or(false),
            };
            map_u64(lua, anim_ik_v04::attach_rig_proxy(parse_u64_arg(rig, "rig")?, &s))
        })?,
    )?;
    nvf.set("anim_ik_v04", m)?;
    Ok(())
}

fn parse_dialogue_stage(stage: &Table) -> Result<DialogueStageSpec> {
    let layout = match opt_str(stage, "layout")?.as_deref() {
        Some("wheel") => DialogueLayout::WheelLayout,
        _ => DialogueLayout::ListLayout,
    };
    let mut choices = Vec::new();
    if let Value::Table(arr) = stage.get::<Value>("choices")? {
        for c in arr.sequence_values::<Table>() {
            let c = c?;
            choices.push(DialogueChoiceSpec {
                id: text(&c, "id")?,
                label: text(&c, "label")?,
                enabled: opt_bool(&c, "enabled")?.unwrap_or(true),
                closes_scene: opt_bool(&c, "closes_scene")?.unwrap_or(false),
            });
        }
    }
    Ok(DialogueStageSpec {
        speaker: text(stage, "speaker")?,
        lines: parse_str_list(stage, "lines")?,
        layout,
        choices,
        voice_asset: opt_str(stage, "voice_asset")?,
        voice_actor: opt_u32(stage, "voice_actor")?,
        voice_duration_secs: opt_f32(stage, "voice_duration_secs")?,
    })
}

fn install_dialogue_v04(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "open_dialogue_scene",
        lua.create_function(|lua, spec: Table| {
            let stage_tbl: Table = spec.get("stage")?;
            let s = DialogueSceneSpec {
                key: text(&spec, "key")?,
                stage: parse_dialogue_stage(&stage_tbl)?,
                modal_input: opt_bool(&spec, "modal_input")?.unwrap_or(true),
                allow_escape: opt_bool(&spec, "allow_escape")?.unwrap_or(true),
            };
            map_u64(lua, dialogue_v04::open_dialogue_scene(&s))
        })?,
    )?;
    m.set(
        "set_dialogue_stage",
        lua.create_function(|lua, (scene, stage): (f64, Table)| {
            let st = parse_dialogue_stage(&stage)?;
            map_bool(
                lua,
                dialogue_v04::set_dialogue_stage(parse_u64_arg(scene, "scene")?, &st),
            )
        })?,
    )?;
    m.set(
        "close_dialogue_scene",
        lua.create_function(|lua, scene: f64| {
            map_bool(
                lua,
                dialogue_v04::close_dialogue_scene(parse_u64_arg(scene, "scene")?),
            )
        })?,
    )?;
    nvf.set("dialogue_v04", m)?;
    Ok(())
}

fn parse_event_v04_kind(name: &str) -> Result<EventV04Kind> {
    match name {
        "radio_track_finished" | "radio-track-finished" => Ok(EventV04Kind::RadioTrackFinished),
        "radio_quest_news" | "radio-quest-news" => Ok(EventV04Kind::RadioQuestNews),
        "vats_part_hit" | "vats-part-hit" => Ok(EventV04Kind::VatsPartHit),
        "vats_part_destroyed" | "vats-part-destroyed" => Ok(EventV04Kind::VatsPartDestroyed),
        "cutscene_finished" | "cutscene-finished" => Ok(EventV04Kind::CutsceneFinished),
        "prop_stage_changed" | "prop-stage-changed" => Ok(EventV04Kind::PropStageChanged),
        "prop_fractured" | "prop-fractured" => Ok(EventV04Kind::PropFractured),
        "net_http_response" | "net-http-response" => Ok(EventV04Kind::NetHttpResponse),
        "net_ws_message" | "net-ws-message" => Ok(EventV04Kind::NetWsMessage),
        "net_ws_closed" | "net-ws-closed" => Ok(EventV04Kind::NetWsClosed),
        "dialogue_choice" | "dialogue-choice" => Ok(EventV04Kind::DialogueChoice),
        "dialogue_closed" | "dialogue-closed" => Ok(EventV04Kind::DialogueClosed),
        other => Err(Error::runtime(format!("unknown events_v04 kind {other:?}"))),
    }
}

fn install_events_v04(lua: &Lua, nvf: &Table) -> Result<()> {
    let m = lua.create_table()?;
    m.set(
        "subscribe",
        lua.create_function(|_, kind: String| {
            events_v04::subscribe_v04(parse_event_v04_kind(&kind)?);
            Ok(())
        })?,
    )?;
    m.set(
        "unsubscribe",
        lua.create_function(|_, kind: String| {
            events_v04::unsubscribe_v04(parse_event_v04_kind(&kind)?);
            Ok(())
        })?,
    )?;
    nvf.set("events_v04", m)?;
    Ok(())
}

pub fn event_v04_to_lua(lua: &Lua, event: EventV04) -> Result<Table> {
    let t = lua.create_table()?;
    match event {
        EventV04::RadioTrackFinished(e) => {
            t.set("kind", "radio_track_finished")?;
            t.set("station", e.station as f64)?;
            t.set("station_key", e.station_key)?;
            t.set("track_id", e.track_id)?;
        }
        EventV04::RadioQuestNews(e) => {
            t.set("kind", "radio_quest_news")?;
            t.set("station", e.station as f64)?;
            t.set("station_key", e.station_key)?;
            t.set("quest", e.quest)?;
            t.set("stage", e.stage)?;
        }
        EventV04::VatsPartHit(e) => {
            t.set("kind", "vats_part_hit")?;
            t.set("part", e.part as f64)?;
            t.set("part_id", e.part_id)?;
            t.set("damage", e.damage)?;
            t.set("remaining_hp", e.remaining_hp)?;
            t.set("destroyed", e.destroyed)?;
        }
        EventV04::VatsPartDestroyed(e) => {
            t.set("kind", "vats_part_destroyed")?;
            t.set("part", e.part as f64)?;
            t.set("part_id", e.part_id)?;
            t.set("damage", e.damage)?;
            t.set("remaining_hp", e.remaining_hp)?;
            t.set("destroyed", e.destroyed)?;
        }
        EventV04::CutsceneFinished(e) => {
            t.set("kind", "cutscene_finished")?;
            t.set("cutscene", e.cutscene as f64)?;
            t.set("key", e.key)?;
            t.set(
                "state",
                match e.state {
                    CutsceneState::Playing => "playing",
                    CutsceneState::Completed => "completed",
                    CutsceneState::Skipped => "skipped",
                    CutsceneState::Cancelled => "cancelled",
                },
            )?;
        }
        EventV04::PropStageChanged(e) => {
            t.set("kind", "prop_stage_changed")?;
            t.set("handle", e.handle as f64)?;
            t.set("stage_index", e.stage_index)?;
            t.set("remaining_hp", e.remaining_hp)?;
            t.set("breached", e.breached)?;
        }
        EventV04::PropFractured(e) => {
            t.set("kind", "prop_fractured")?;
            t.set("handle", e.handle as f64)?;
            t.set("stage_index", e.stage_index)?;
            t.set("remaining_hp", e.remaining_hp)?;
            t.set("breached", e.breached)?;
        }
        EventV04::NetHttpResponse(e) => {
            t.set("kind", "net_http_response")?;
            t.set("ticket", e.ticket as f64)?;
            t.set("status", e.status)?;
            t.set("body", lua.create_string(&e.body)?)?;
            if let Some(err) = e.error {
                t.set("error", err)?;
            }
        }
        EventV04::NetWsMessage(e) => {
            t.set("kind", "net_ws_message")?;
            t.set("handle", e.handle as f64)?;
            match e.payload {
                events_v04::NetWsPayload::Text(s) => {
                    t.set("payload", s)?;
                    t.set("binary", false)?;
                }
                events_v04::NetWsPayload::Binary(b) => {
                    t.set("payload", lua.create_string(&b)?)?;
                    t.set("binary", true)?;
                }
            }
        }
        EventV04::NetWsClosed(e) => {
            t.set("kind", "net_ws_closed")?;
            t.set("handle", e.handle as f64)?;
            t.set("code", e.code)?;
            t.set("reason", e.reason)?;
        }
        EventV04::DialogueChoice(e) => {
            t.set("kind", "dialogue_choice")?;
            t.set("scene", e.scene as f64)?;
            t.set("choice_id", e.choice_id)?;
        }
        EventV04::DialogueClosed(e) => {
            t.set("kind", "dialogue_closed")?;
            t.set("scene", e.scene as f64)?;
            t.set(
                "reason",
                match e.reason {
                    DialogueCloseReason::ChoiceClosed => "choice_closed",
                    DialogueCloseReason::ModClosed => "mod_closed",
                    DialogueCloseReason::Escaped => "escaped",
                    DialogueCloseReason::OwnerRetired => "owner_retired",
                    DialogueCloseReason::Interrupted => "interrupted",
                },
            )?;
        }
    }
    Ok(t)
}
