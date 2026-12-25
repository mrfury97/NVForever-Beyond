// SPDX-License-Identifier: MIT OR Apache-2.0
//! Luau API 0.3.1 extensions (`camera.set_layer_with_body`, `assets`,
//! `world_builder` environment + travel tickets, `events_v031`), installed
//! strictly when `codemod.api-version() == "0.3.1"`.

use crate::api_v02::{
    handle, multi_err, multi_ok_unit, opt_bool, opt_f32, opt_str, opt_u32, parse_camera_patch,
    parse_layer_spec, parse_vec3_value, text, wrap_handle,
};
use crate::api_v03::{
    checked_f32, checked_i32, checked_u32, extract_world_handle, opt_checked_f32,
    parse_reverb_preset, parse_reverb_zone_shape, parse_vec3, vec3_table, wrap_world_handle,
};
use mlua::{
    AnyUserData, Error, Lua, LuaString, MetaMethod, MultiValue, RegistryKey, Result, Table,
    UserData, UserDataMethods, Value,
};
use nvforever_codemod::v02::{audio_3d, SoundSource};
use nvforever_codemod::v03::{world_sim, ReverbZoneShape, ReverbZoneSpec};
use nvforever_codemod::v031::{
    anim_ik_ext, assets, audio_3d_ext, audio_live, events_v031, input_camera_ext,
    spatial_query_ext, world_builder_ext, world_sim_ext, Arrival, AssetBudgetSnapshot, AssetKind,
    AssetRequest, AssetState, AssetTicket, AudioDecision, BodyVisibility, CategoryAudioRule,
    CustomReverbZoneSpec, EnvironmentKind, EnvironmentSpec, ExtensionEvent, ExtensionEventKind,
    FailureReason, InitialAudioDecision, ListenerInfo, PlaySoundOptions, Ray, RayFilter,
    ReverbPresetChoice, ReverbPresetParams, SoundInfo, SoundSourceEx, SoundStartItem, TravelState,
    TravelTicket,
};
use std::cell::RefCell;
use std::collections::BTreeMap;

const MAX_CACHED_TICKETS: usize = 4096;

#[derive(Clone, Copy)]
struct AssetTicketHandle(AssetTicket);

impl UserData for AssetTicketHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: AnyUserData| {
            Ok(other
                .borrow::<Self>()
                .is_ok_and(|rhs| this.0.token == rhs.0.token))
        });
    }
}

#[derive(Clone, Copy)]
struct TravelTicketHandle(TravelTicket);

impl UserData for TravelTicketHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: AnyUserData| {
            Ok(other
                .borrow::<Self>()
                .is_ok_and(|rhs| this.0.token == rhs.0.token))
        });
    }
}

thread_local! {
    static ASSET_TICKET_CACHE: RefCell<BTreeMap<u64, RegistryKey>> = const { RefCell::new(BTreeMap::new()) };
    static TRAVEL_TICKET_CACHE: RefCell<BTreeMap<u64, RegistryKey>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn clear_ticket_caches(lua: Option<&Lua>) {
    ASSET_TICKET_CACHE.with_borrow_mut(|cache| {
        if let Some(lua) = lua {
            for (_, key) in std::mem::take(cache) {
                let _ = lua.remove_registry_value(key);
            }
        } else {
            cache.clear();
        }
    });
    TRAVEL_TICKET_CACHE.with_borrow_mut(|cache| {
        if let Some(lua) = lua {
            for (_, key) in std::mem::take(cache) {
                let _ = lua.remove_registry_value(key);
            }
        } else {
            cache.clear();
        }
    });
}

fn cache_asset_ticket_value(lua: &Lua, ticket: AssetTicket) -> Result<Value> {
    if let Some(val) = ASSET_TICKET_CACHE.with_borrow(|cache| {
        cache
            .get(&ticket.token)
            .and_then(|key| lua.registry_value::<AnyUserData>(key).ok())
            .map(Value::UserData)
    }) {
        return Ok(val);
    }
    let ud = lua.create_userdata(AssetTicketHandle(ticket))?;
    let key = lua.create_registry_value(ud.clone())?;
    ASSET_TICKET_CACHE.with_borrow_mut(|cache| {
        if cache.len() >= MAX_CACHED_TICKETS {
            if let Some(oldest) = cache.keys().next().copied() {
                if let Some(old_key) = cache.remove(&oldest) {
                    let _ = lua.remove_registry_value(old_key);
                }
            }
        }
        cache.insert(ticket.token, key);
    });
    Ok(Value::UserData(ud))
}

fn cache_travel_ticket_value(lua: &Lua, ticket: TravelTicket) -> Result<Value> {
    if let Some(val) = TRAVEL_TICKET_CACHE.with_borrow(|cache| {
        cache
            .get(&ticket.token)
            .and_then(|key| lua.registry_value::<AnyUserData>(key).ok())
            .map(Value::UserData)
    }) {
        return Ok(val);
    }
    let ud = lua.create_userdata(TravelTicketHandle(ticket))?;
    let key = lua.create_registry_value(ud.clone())?;
    TRAVEL_TICKET_CACHE.with_borrow_mut(|cache| {
        if cache.len() >= MAX_CACHED_TICKETS {
            if let Some(oldest) = cache.keys().next().copied() {
                if let Some(old_key) = cache.remove(&oldest) {
                    let _ = lua.remove_registry_value(old_key);
                }
            }
        }
        cache.insert(ticket.token, key);
    });
    Ok(Value::UserData(ud))
}

fn extract_asset_ticket(value: &Value) -> Result<AssetTicket> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<AssetTicketHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected an assets ticket handle")),
        _ => Err(Error::runtime("expected an assets ticket handle")),
    }
}

fn extract_travel_ticket(value: &Value) -> Result<TravelTicket> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<TravelTicketHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a world_builder travel ticket handle")),
        _ => Err(Error::runtime("expected a world_builder travel ticket handle")),
    }
}

fn parse_body_visibility(name: &str) -> Result<BodyVisibility> {
    match name {
        "inherit" => Ok(BodyVisibility::Inherit),
        "hide-third-person" => Ok(BodyVisibility::HideThirdPerson),
        "hide-all" => Ok(BodyVisibility::HideAll),
        _ => Err(Error::runtime(format!("unknown body visibility {name:?}"))),
    }
}

fn parse_asset_kind(name: &str) -> Result<AssetKind> {
    match name {
        "static-gltf" => Ok(AssetKind::StaticGltf),
        "skinned-gltf" => Ok(AssetKind::SkinnedGltf),
        "pcm-voice" => Ok(AssetKind::PcmVoice),
        "lip" => Ok(AssetKind::Lip),
        _ => Err(Error::runtime(format!("unknown asset kind {name:?}"))),
    }
}

fn parse_environment_kind(name: &str) -> Result<EnvironmentKind> {
    match name {
        "interior" => Ok(EnvironmentKind::Interior),
        "exterior" => Ok(EnvironmentKind::Exterior),
        "sheltered-exterior" => Ok(EnvironmentKind::ShelteredExterior),
        _ => Err(Error::runtime(format!("unknown environment kind {name:?}"))),
    }
}

fn parse_event_kind_v031(name: &str) -> Result<ExtensionEventKind> {
    match name {
        "travel-finished" => Ok(ExtensionEventKind::TravelFinished),
        "interactable-activated" => Ok(ExtensionEventKind::InteractableActivated),
        "asset-finished" => Ok(ExtensionEventKind::AssetFinished),
        _ => Err(Error::runtime(format!("unknown 0.3.1 event kind {name:?}"))),
    }
}

fn failure_reason_str(reason: FailureReason) -> &'static str {
    match reason {
        FailureReason::InvalidAsset => "invalid-asset",
        FailureReason::UnsupportedFormat => "unsupported-format",
        FailureReason::Budget => "budget",
        FailureReason::Timeout => "timeout",
        FailureReason::NoSupport => "no-support",
        FailureReason::NoPath => "no-path",
        FailureReason::Retired => "retired",
        FailureReason::Internal => "internal",
    }
}

fn asset_state_table(lua: &Lua, state: AssetState) -> Result<Table> {
    let t = lua.create_table()?;
    match state {
        AssetState::Queued => t.set("state", "queued")?,
        AssetState::Preparing => t.set("state", "preparing")?,
        AssetState::Uploading => t.set("state", "uploading")?,
        AssetState::Ready => t.set("state", "ready")?,
        AssetState::Cancelled => t.set("state", "cancelled")?,
        AssetState::Failed(reason) => {
            t.set("state", "failed")?;
            t.set("reason", failure_reason_str(reason))?;
        }
    }
    Ok(t)
}

fn arrival_table(lua: &Lua, arrival: Arrival) -> Result<Table> {
    let t = lua.create_table()?;
    let cell_mv = wrap_world_handle(lua, arrival.cell)?;
    let cell_val = cell_mv.into_iter().next().unwrap_or(Value::Nil);
    t.set("cell", cell_val)?;
    t.set("feet", vec3_table(lua, arrival.feet)?)?;
    t.set("heading_deg", f64::from(arrival.heading_deg))?;
    Ok(t)
}

fn travel_state_table(lua: &Lua, state: TravelState) -> Result<Table> {
    let t = lua.create_table()?;
    match state {
        TravelState::Pending => t.set("state", "pending")?,
        TravelState::Committed(arrival) => {
            t.set("state", "committed")?;
            t.set("arrival", arrival_table(lua, arrival)?)?;
        }
        TravelState::Cancelled => t.set("state", "cancelled")?,
        TravelState::Superseded => t.set("state", "superseded")?,
        TravelState::Failed(reason) => {
            t.set("state", "failed")?;
            t.set("reason", failure_reason_str(reason))?;
        }
    }
    Ok(t)
}

fn budget_snapshot_table(lua: &Lua, snap: AssetBudgetSnapshot) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("cpu_staging_bytes", snap.cpu_staging_bytes as f64)?;
    t.set("gpu_resident_bytes", snap.gpu_resident_bytes as f64)?;
    t.set("cpu_staging_cap_bytes", snap.cpu_staging_cap_bytes as f64)?;
    t.set("gpu_resident_cap_bytes", snap.gpu_resident_cap_bytes as f64)?;
    t.set("pending_jobs", snap.pending_jobs)?;
    t.set("pending_job_cap", snap.pending_job_cap)?;
    t.set("cache_hits", snap.cache_hits as f64)?;
    t.set("budget_denials", snap.budget_denials as f64)?;
    Ok(t)
}

pub fn event_v031_args(lua: &Lua, event: ExtensionEvent) -> Result<MultiValue> {
    match event {
        ExtensionEvent::InteractableActivated(a) => {
            let data = lua.create_table()?;
            data.set("handle", a.handle)?;
            data.set("key", a.key)?;
            data.set("player", a.player)?;
            data.set("position", vec3_table(lua, a.position)?)?;
            Ok(MultiValue::from_iter([
                Value::String(lua.create_string("interactable-activated")?),
                Value::Table(data),
            ]))
        }
        ExtensionEvent::TravelFinished((ticket, state)) => {
            let data = travel_state_table(lua, state)?;
            data.set("ticket", cache_travel_ticket_value(lua, ticket)?)?;
            Ok(MultiValue::from_iter([
                Value::String(lua.create_string("travel-finished")?),
                Value::Table(data),
            ]))
        }
        ExtensionEvent::AssetFinished((ticket, state)) => {
            let data = asset_state_table(lua, state)?;
            data.set("ticket", cache_asset_ticket_value(lua, ticket)?)?;
            Ok(MultiValue::from_iter([
                Value::String(lua.create_string("asset-finished")?),
                Value::Table(data),
            ]))
        }
    }
}

pub fn install(lua: &Lua) -> Result<()> {
    clear_ticket_caches(Some(lua));
    let globals = lua.globals();

    use nvforever_codemod::v031::render_ext;
    use nvforever_codemod::v031::actor_query;
    use crate::api_v02::{parse_transform, parse_hud_icon_spec, opt_rgba, opt_i32, req_f32};
    use crate::api_v03::extract_render_fx_handle;
    let actors: Table = globals.get("actors")?;
    actors.set("get_position", lua.create_function(|lua, actor: u32| {
        match actor_query::get_position(actor) {
            Ok(p) => Ok(MultiValue::from_vec(vec![Value::Table(vec3_table(lua, p)?)])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    actors.set("get_heading", lua.create_function(|lua, actor: u32| {
        match actor_query::get_heading(actor) {
            Ok(h) => Ok(MultiValue::from_vec(vec![Value::Number(h.into())])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    actors.set("get_equipped_weapon", lua.create_function(|lua, actor: u32| {
        match actor_query::get_equipped_weapon(actor) {
            Ok(w) => Ok(MultiValue::from_vec(vec![w.map_or(Value::Nil, |id| Value::Number(id.into()))])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    let input: Table = globals.get("input")?;
    input.set("set_input_consumed", lua.create_function(|lua, (name, value): (String, Value)| {
        let Value::Boolean(consumed) = value else { return Err(Error::runtime("expected boolean")) };
        match render_ext::set_input_consumed(&name, consumed) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    let anim: Table = globals.get("anim")?;
    anim.set("attach_prop_to_bone", lua.create_function(|lua, (r, bone, asset, tf, first): (u32, String, String, Table, Option<bool>)| {
        match render_ext::attach_prop_to_bone(r, &bone, &asset, parse_transform(&tf)?, first.unwrap_or(false)) {
            Ok(h) => wrap_handle(lua, h),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    let hud: Table = globals.get("hud_overlay")?;
    hud.set("set_vanilla_hud_hidden", lua.create_function(|lua, (name, value): (String, Value)| {
        use render_ext::HudElement as H;
        let element = match name.as_str() {
            "crosshair" => H::Crosshair, "compass" => H::Compass, "hp" => H::Hp,
            "ap" => H::Ap, "ammo" => H::Ammo, "sneak" => H::Sneak,
            _ => return Err(Error::runtime("unknown HUD element")),
        };
        let Value::Boolean(hidden) = value else { return Err(Error::runtime("expected boolean")) };
        match render_ext::set_vanilla_hud_hidden(element, hidden) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    hud.set("draw_image", lua.create_function(|lua, t: Table| {
        match render_ext::draw_image(&parse_hud_icon_spec(&t)?) {
            Ok(h) => wrap_handle(lua, h),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    fn stroke(t: &Table) -> Result<render_ext::Stroke> {
        Ok(render_ext::Stroke {
            x: req_f32(t, "x")?, y: req_f32(t, "y")?,
            width: opt_checked_f32(t, "width")?.unwrap_or(2.0),
            color: opt_rgba(t, "color")?.ok_or_else(|| Error::runtime("color required"))?,
            z_order: opt_i32(t, "z_order")?.unwrap_or(0),
            ttl_secs: opt_checked_f32(t, "ttl_secs")?,
        })
    }
    hud.set("draw_line", lua.create_function(|lua, t: Table| {
        match render_ext::draw_line(stroke(&t)?, req_f32(&t, "x2")?, req_f32(&t, "y2")?) {
            Ok(h) => wrap_handle(lua, h),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    hud.set("draw_circle", lua.create_function(|lua, t: Table| {
        match render_ext::draw_circle(stroke(&t)?, req_f32(&t, "radius")?) {
            Ok(h) => wrap_handle(lua, h),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    input.set("set_bind_consumed", input.get::<mlua::Function>("set_input_consumed")?)?;
    globals.set("animations", anim)?;
    let pipboy = lua.create_table()?;
    pipboy.set("capture_input", lua.create_function(|lua, value: Value| {
        let Value::Boolean(captured) = value else { return Err(Error::runtime("expected boolean")) };
        match render_ext::capture_pipboy_input(captured) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    globals.set("pipboy", pipboy)?;
    let spatial: Table = globals.get("spatial")?;
    spatial.set("aim_target", lua.create_function(|lua, ()| {
        match render_ext::player_view() {
            Ok(Some(v)) if v.crosshair_ref.is_some() => {
                let t = lua.create_table()?;
                t.set("crosshair_ref", v.crosshair_ref)?;
                t.set("crosshair_dist", v.crosshair_dist)?;
                if let Some(p) = v.crosshair_point { t.set("crosshair_point", vec3_table(lua, p)?)?; }
                Ok(MultiValue::from_vec(vec![Value::Table(t)]))
            }
            Ok(_) => Ok(MultiValue::from_vec(vec![Value::Nil])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    let fx: Table = globals.get("render_fx")?;
    fx.set("set_camera_post_shader", lua.create_function(|lua, (cam, shader): (Value, Value)| {
        match render_ext::set_camera_post_shader(extract_render_fx_handle(&cam)?, extract_render_fx_handle(&shader)?) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    fx.set("bind_render_camera_to_pipboy", lua.create_function(|lua, camera: Value| {
        let camera = crate::api_v03::extract_render_fx_handle(&camera)?;
        match render_ext::bind_render_camera_to_pipboy(camera) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        }
    })?)?;
    fx.set("unbind_pipboy_camera", lua.create_function(|lua, ()| {
        match render_ext::unbind_pipboy_camera() {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        }
    })?)?;
    fx.set("set_suppress_vanilla_scope", lua.create_function(|lua, value: Value| {
        let Value::Boolean(suppress) = value else {
            return Err(Error::runtime("suppress must be a boolean"));
        };
        match render_ext::set_suppress_vanilla_scope(suppress) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        }
    })?)?;
    let vfx: Table = globals.get("vfx")?;
    vfx.set("update_dynamic_light", vfx.get::<mlua::Function>("update_light")?)?;
    vfx.set("update_decal", lua.create_function(|lua, (h, t): (Value, Table)| {
        let patch = render_ext::DecalPatch {
            alpha: opt_checked_f32(&t, "alpha")?,
            scale: opt_checked_f32(&t, "scale")?,
            position: t.get::<Option<Value>>("position")?.map(|p| parse_vec3(&p, "position")).transpose()?,
            rotation: opt_checked_f32(&t, "rotation")?,
        };
        match render_ext::update_decal(handle(&h)?, patch) {
            Ok(()) => multi_ok_unit(),
            Err(error) => multi_err(lua, error),
        }
    })?)?;

    let cam: Table = globals.get("camera")?;
    cam.set(
        "set_viewmodel_offset_layer",
        lua.create_function(|lua, (key, t): (String, Table)| {
            let spec = render_ext::ViewmodelOffset {
                offset: parse_vec3(&t.get::<Value>("offset")?, "offset")?,
                rotation_deg: t.get::<Option<Value>>("rotation_deg")?
                    .map(|v| parse_vec3(&v, "rotation_deg")).transpose()?,
                blend: opt_checked_f32(&t, "blend")?,
            };
            match render_ext::set_viewmodel_offset_layer(&key, spec) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    cam.set(
        "clear_viewmodel_offset_layer",
        lua.create_function(|lua, key: String| {
            match render_ext::clear_viewmodel_offset_layer(&key) {
                Ok(removed) => Ok(MultiValue::from_vec(vec![Value::Boolean(removed)])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    cam.set("add_camera_trauma", lua.create_function(|lua, (intensity, duration): (f32, f32)| {
        match render_ext::add_camera_trauma(intensity, duration) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    cam.set("set_time_scale_layer", lua.create_function(|lua, (key, scale, blend): (String, f32, f32)| {
        match render_ext::set_time_scale_layer(&key, scale, blend) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    globals.set("input_camera", cam.clone())?;
    cam.set("player_view", lua.create_function(|lua, ()| {
        let v = match render_ext::player_view() {
            Ok(Some(v)) => v,
            Ok(None) => return Ok(MultiValue::from_vec(vec![Value::Nil])),
            Err(error) => return multi_err(lua, error),
        };
        let t = lua.create_table()?;
        t.set("eye", vec3_table(lua, v.eye)?)?;
        t.set("forward", vec3_table(lua, v.forward)?)?;
        t.set("right", vec3_table(lua, v.right)?)?;
        t.set("up", vec3_table(lua, v.up)?)?;
        t.set("fov_deg", v.fov_deg)?;
        t.set("is_aiming", v.is_aiming)?;
        t.set("aim_blend", v.aim_blend)?;
        t.set("weapon_drawn", v.weapon_drawn)?;
        t.set("weapon_form", v.weapon_form)?;
        t.set("weapon_editor_id", v.weapon_editor_id)?;
        t.set("crosshair_ref", v.crosshair_ref)?;
        t.set("crosshair_dist", v.crosshair_dist)?;
        if let Some(point) = v.crosshair_point {
            t.set("crosshair_point", vec3_table(lua, point)?)?;
        }
        t.set("has_scope", v.has_scope)?;
        t.set("scope_fov_deg", v.scope_fov_deg)?;
        if let Some(n) = v.sighting_node {
            let pose = lua.create_table()?;
            pose.set("pos", vec3_table(lua, n.pos)?)?;
            pose.set("forward", vec3_table(lua, n.forward)?)?;
            pose.set("right", vec3_table(lua, n.right)?)?;
            pose.set("up", vec3_table(lua, n.up)?)?;
            t.set("sighting_node", pose)?;
        }
        Ok(MultiValue::from_vec(vec![Value::Table(t)]))
    })?)?;
    cam.set(
        "set_layer_with_body",
        lua.create_function(
            |lua, (spec_tbl, patch_tbl, vis_s): (Table, Table, String)| {
                let spec = parse_layer_spec(&spec_tbl)?;
                let patch = parse_camera_patch(&patch_tbl)?;
                let vis = parse_body_visibility(&vis_s)?;
                match input_camera_ext::set_camera_layer_with_body(&spec, patch, vis) {
                    Ok(()) => multi_ok_unit(),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;

    let wb: Table = globals.get("world_builder")?;
    use crate::api_v03::extract_anim_ik_handle as rig;
    wb.set(
        "register_interactable",
        lua.create_function(|lua, t: Table| {
            let spec = world_builder_ext::Interactable {
                key: t.get("key")?,
                label: t.get("label")?,
                action: t.get("action")?,
                world: t.get("world")?,
                interior: t.get("interior")?,
                rig: t
                    .get::<Option<Value>>("rig")?
                    .as_ref()
                    .map(rig)
                    .transpose()?,
                position: parse_vec3(&t.get("position")?, "position")?,
                radius: t.get("radius")?,
            };
            match world_builder_ext::register_interactable(&spec) {
                Ok(id) => Ok(MultiValue::from_iter([Value::Number(id.into())])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    wb.set(
        "unregister_interactable",
        lua.create_function(
            |lua, id: u32| match world_builder_ext::unregister_interactable(id) {
                Ok(b) => Ok(MultiValue::from_iter([Value::Boolean(b)])),
                Err(e) => multi_err(lua, e),
            },
        )?,
    )?;
    let anim: Table = globals.get("anim_ik")?;
    anim.set(
        "move_rig_to",
        lua.create_function(
            |lua, (h, p, speed, ground): (Value, Value, f32, Option<bool>)| {
                match anim_ik_ext::move_rig_to(
                    rig(&h)?,
                    parse_vec3(&p, "destination")?,
                    speed,
                    ground.unwrap_or(false),
                ) {
                    Ok(id) => Ok(MultiValue::from_iter([Value::Number(id.into())])),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    anim.set(
        "motion_status",
        lua.create_function(|lua, id: u32| match anim_ik_ext::motion_status(id) {
            Ok(s) => Ok(MultiValue::from_iter([Value::String(lua.create_string(
                match s {
                    anim_ik_ext::MotionState::Moving => "moving",
                    anim_ik_ext::MotionState::Arrived => "arrived",
                    anim_ik_ext::MotionState::Cancelled => "cancelled",
                    anim_ik_ext::MotionState::Blocked => "blocked",
                    anim_ik_ext::MotionState::NoSupport => "no-support",
                },
            )?)])),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    anim.set(
        "cancel_motion",
        lua.create_function(|lua, id: u32| match anim_ik_ext::cancel_motion(id) {
            Ok(b) => Ok(MultiValue::from_iter([Value::Boolean(b)])),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    anim.set(
        "set_rig_morph",
        lua.create_function(|lua, (h, name, w): (Value, String, f32)| {
            match anim_ik_ext::set_rig_morph(rig(&h)?, &name, w) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    anim.set(
        "clear_rig_morph",
        lua.create_function(
            |lua, (h, name): (Value, String)| match anim_ik_ext::clear_rig_morph(rig(&h)?, &name) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            },
        )?,
    )?;
    let audio: Table = globals.get("audio")?;
    audio.set(
        "play_voice_with_lip",
        lua.create_function(|lua, (h, t): (Value, Table)| {
            let channels = t
                .get::<Option<BTreeMap<String, String>>>("channels")?
                .unwrap_or_default()
                .into_iter()
                .collect();
            let spec = anim_ik_ext::Voice {
                audio: t.get("audio")?,
                lip: t.get("lip")?,
                jaw: t.get("jaw")?,
                channels,
                fade_ms: t.get::<Option<u32>>("fade_ms")?.unwrap_or(0),
            };
            match anim_ik_ext::play_voice_with_lip(rig(&h)?, &spec) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    wb.set(
        "set_cell_environment",
        lua.create_function(|lua, (cell_val, spec_tbl): (Value, Table)| {
            let cell = extract_world_handle(&cell_val)?;
            let kind_str: String = spec_tbl.get("kind")?;
            let kind = parse_environment_kind(&kind_str)?;
            let climate = match spec_tbl.get::<Value>("climate")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "climate")?),
            };
            match world_builder_ext::set_cell_environment(cell, EnvironmentSpec { kind, climate })
            {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    wb.set(
        "request_travel",
        lua.create_function(
            |lua, (cell_val, feet_val, heading_val): (Value, Option<Value>, Option<Value>)| {
                let cell = extract_world_handle(&cell_val)?;
                let feet = match feet_val {
                    None | Some(Value::Nil) => None,
                    Some(v) => Some(parse_vec3(&v, "feet")?),
                };
                let heading_deg = match heading_val {
                    None | Some(Value::Nil) => None,
                    Some(v) => Some(checked_f32(&v, "heading_deg")?),
                };
                match world_builder_ext::request_travel(cell, feet, heading_deg) {
                    Ok(ticket) => Ok(MultiValue::from_iter([cache_travel_ticket_value(
                        lua, ticket,
                    )?])),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    wb.set(
        "travel_status",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_travel_ticket(&ticket_val)?;
            match world_builder_ext::travel_status(ticket) {
                Ok(state) => Ok(MultiValue::from_iter([Value::Table(travel_state_table(
                    lua, state,
                )?)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    wb.set(
        "cancel_travel",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_travel_ticket(&ticket_val)?;
            match world_builder_ext::cancel_travel(ticket) {
                Ok(cancelled) => Ok(MultiValue::from_iter([Value::Boolean(cancelled)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    wb.set(
        "release_travel",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_travel_ticket(&ticket_val)?;
            match world_builder_ext::release_travel(ticket) {
                Ok(()) => {
                    TRAVEL_TICKET_CACHE.with_borrow_mut(|cache| {
                        if let Some(key) = cache.remove(&ticket.token) {
                            let _ = lua.remove_registry_value(key);
                        }
                    });
                    multi_ok_unit()
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;

    let assets_tbl = lua.create_table()?;
    assets_tbl.set(
        "preload",
        lua.create_function(|lua, req_tbl: Table| {
            let path: String = req_tbl.get("path")?;
            let kind_str: String = req_tbl.get("kind")?;
            let kind = parse_asset_kind(&kind_str)?;
            match assets::preload(&AssetRequest { path, kind }) {
                Ok(ticket) => {
                    Ok(MultiValue::from_iter([cache_asset_ticket_value(lua, ticket)?]))
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    assets_tbl.set(
        "get_status",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_asset_ticket(&ticket_val)?;
            match assets::get_status(ticket) {
                Ok(state) => Ok(MultiValue::from_iter([Value::Table(asset_state_table(
                    lua, state,
                )?)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    assets_tbl.set(
        "cancel",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_asset_ticket(&ticket_val)?;
            match assets::cancel(ticket) {
                Ok(cancelled) => Ok(MultiValue::from_iter([Value::Boolean(cancelled)])),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    assets_tbl.set(
        "release",
        lua.create_function(|lua, ticket_val: Value| {
            let ticket = extract_asset_ticket(&ticket_val)?;
            match assets::release(ticket) {
                Ok(()) => {
                    ASSET_TICKET_CACHE.with_borrow_mut(|cache| {
                        if let Some(key) = cache.remove(&ticket.token) {
                            let _ = lua.remove_registry_value(key);
                        }
                    });
                    multi_ok_unit()
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    assets_tbl.set(
        "budget_snapshot",
        lua.create_function(|lua, ()| match assets::budget_snapshot() {
            Ok(snap) => Ok(MultiValue::from_iter([Value::Table(budget_snapshot_table(
                lua, snap,
            )?)])),
            Err(error) => multi_err(lua, error),
        })?,
    )?;
    globals.set("assets", assets_tbl)?;

    let ev31 = lua.create_table()?;
    ev31.set(
        "subscribe_v031",
        lua.create_function(|_, kind_str: String| {
            let k = parse_event_kind_v031(&kind_str)?;
            events_v031::subscribe_v031(k);
            Ok(())
        })?,
    )?;
    ev31.set(
        "unsubscribe_v031",
        lua.create_function(|_, kind_str: String| {
            let k = parse_event_kind_v031(&kind_str)?;
            events_v031::unsubscribe_v031(k);
            Ok(())
        })?,
    )?;
    globals.set("events_v031", ev31)?;

    install_audio_v031(lua, &globals)?;
    install_spatial_v031(lua, &globals)?;
    install_world_sim_v031(lua, &globals)?;
    install_audio_live_v031(lua, &globals)?;

    Ok(())
}

fn checked_u64(v: &Value, field: &str) -> Result<u64> {
    match v {
        Value::Integer(n) => u64::try_from(*n)
            .map_err(|_| Error::runtime(format!("{field} must be a non-negative integer"))),
        Value::Number(n) => {
            if !n.is_finite() || n.fract() != 0.0 || *n < 0.0 || *n > 9_007_199_254_740_991.0 {
                return Err(Error::runtime(format!(
                    "{field} must be a non-negative safe integer"
                )));
            }
            Ok(*n as u64)
        }
        _ => Err(Error::runtime(format!("expected integer for {field}"))),
    }
}

fn opt_checked_i32(t: &Table, key: &str) -> Result<Option<i32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(checked_i32(&v, key)?)),
    }
}

fn parse_sound_source_ex(v: &Value) -> Result<SoundSourceEx> {
    match v {
        Value::String(s) => Ok(SoundSourceEx::Asset(text(s)?)),
        Value::Integer(n) if *n >= 0 => {
            let id = u32::try_from(*n).map_err(|_| Error::runtime("sound form-id out of range"))?;
            Ok(SoundSourceEx::Form(id))
        }
        Value::Number(n)
            if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n <= f64::from(u32::MAX) =>
        {
            Ok(SoundSourceEx::Form(*n as u32))
        }
        Value::Table(t) => {
            if let Some(vfs_path) = opt_str(t, "vfs_path")? {
                Ok(SoundSourceEx::VfsPath(vfs_path))
            } else if let Some(asset) = opt_str(t, "asset")? {
                Ok(SoundSourceEx::Asset(asset))
            } else if let Some(form) = opt_u32(t, "form")? {
                Ok(SoundSourceEx::Form(form))
            } else {
                Err(Error::runtime(
                    "sound source table needs 'asset', 'form', or 'vfs_path'",
                ))
            }
        }
        _ => Err(Error::runtime(
            "expected sound source string, form id, or { asset | form | vfs_path } table",
        )),
    }
}

fn parse_play_sound_options(v: Option<Value>) -> Result<Option<PlaySoundOptions>> {
    let Some(v) = v else {
        return Ok(None);
    };
    if v.is_nil() {
        return Ok(None);
    }
    let Value::Table(t) = v else {
        return Err(Error::runtime("expected table or nil for play sound options"));
    };
    let category = opt_str(&t, "category")?;
    let initial_decision = match t.get::<Value>("initial_decision")? {
        Value::Nil => None,
        Value::Table(d) => Some(InitialAudioDecision {
            send: opt_f32(&d, "send")?,
            no_reverb: opt_bool(&d, "no_reverb")?.unwrap_or(false),
            level_db: opt_f32(&d, "level_db")?,
            muffle: opt_f32(&d, "muffle")?,
            lowpass_hz: opt_f32(&d, "lowpass_hz")?,
        }),
        _ => return Err(Error::runtime("expected table for initial_decision")),
    };
    Ok(Some(PlaySoundOptions {
        category,
        initial_decision,
    }))
}

fn parse_ray_filter(v: Option<Value>) -> Result<RayFilter> {
    match v {
        None | Some(Value::Nil) => Ok(RayFilter::Sight),
        Some(Value::String(s)) => match text(&s)?.as_str() {
            "sound" => Ok(RayFilter::Sound),
            "sight" => Ok(RayFilter::Sight),
            "static-only" | "static_only" => Ok(RayFilter::StaticOnly),
            other => Err(Error::runtime(format!("unknown ray filter {other:?}"))),
        },
        _ => Err(Error::runtime(
            "expected ray filter string ('sound', 'sight', or 'static-only')",
        )),
    }
}

fn parse_reverb_preset_params(t: &Table) -> Result<ReverbPresetParams> {
    Ok(ReverbPresetParams {
        room: opt_checked_i32(t, "room")?.unwrap_or(-1000),
        room_hf: opt_checked_i32(t, "room_hf")?.unwrap_or(-100),
        room_rolloff: opt_checked_f32(t, "room_rolloff")?.unwrap_or(0.0),
        decay_time: opt_checked_f32(t, "decay_time")?.unwrap_or(1.49),
        decay_hf_ratio: opt_checked_f32(t, "decay_hf_ratio")?.unwrap_or(0.83),
        reflections: opt_checked_i32(t, "reflections")?.unwrap_or(-2602),
        reflections_delay: opt_checked_f32(t, "reflections_delay")?.unwrap_or(0.007),
        reverb: opt_checked_i32(t, "reverb")?.unwrap_or(200),
        reverb_delay: opt_checked_f32(t, "reverb_delay")?.unwrap_or(0.011),
        diffusion: opt_checked_f32(t, "diffusion")?.unwrap_or(100.0),
        density: opt_checked_f32(t, "density")?.unwrap_or(100.0),
        hf_reference: opt_checked_f32(t, "hf_reference")?.unwrap_or(5000.0),
    })
}

fn reverb_preset_params_table(lua: &Lua, p: &ReverbPresetParams) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("room", p.room)?;
    t.set("room_hf", p.room_hf)?;
    t.set("room_rolloff", f64::from(p.room_rolloff))?;
    t.set("decay_time", f64::from(p.decay_time))?;
    t.set("decay_hf_ratio", f64::from(p.decay_hf_ratio))?;
    t.set("reflections", p.reflections)?;
    t.set("reflections_delay", f64::from(p.reflections_delay))?;
    t.set("reverb", p.reverb)?;
    t.set("reverb_delay", f64::from(p.reverb_delay))?;
    t.set("diffusion", f64::from(p.diffusion))?;
    t.set("density", f64::from(p.density))?;
    t.set("hf_reference", f64::from(p.hf_reference))?;
    Ok(t)
}

fn sound_info_table(lua: &Lua, info: &SoundInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("id", info.id as f64)?;
    if let Some(f) = info.form {
        t.set("form", f)?;
    }
    t.set("path", info.path.as_str())?;
    t.set("category", info.category.as_str())?;
    if let Some(s) = info.source {
        t.set("source", s)?;
    }
    if let Some(p) = info.position {
        t.set("position", vec3_table(lua, p)?)?;
    }
    t.set("looping", info.looping)?;
    t.set("reverb_control", info.reverb_control)?;
    t.set("min_distance", f64::from(info.min_distance))?;
    t.set("max_distance", f64::from(info.max_distance))?;
    t.set("distance_gain", f64::from(info.distance_gain))?;
    Ok(t)
}

fn listener_info_table(lua: &Lua, l: &ListenerInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("position", vec3_table(lua, l.position)?)?;
    t.set("forward", vec3_table(lua, l.forward)?)?;
    t.set("up", vec3_table(lua, l.up)?)?;
    if let Some(cell) = l.cell {
        t.set("cell", cell)?;
    }
    t.set("interior", l.interior)?;
    Ok(t)
}

fn audio_decision_table(lua: &Lua, d: &AudioDecision) -> Result<Table> {
    let t = lua.create_table()?;
    if let Some(v) = d.send {
        t.set("send", f64::from(v))?;
    }
    if let Some(p) = &d.preset {
        t.set("preset", reverb_preset_params_table(lua, p)?)?;
    }
    t.set("no_reverb", d.no_reverb)?;
    if let Some(v) = d.level_db {
        t.set("level_db", f64::from(v))?;
    }
    if let Some(v) = d.lift {
        t.set("lift", f64::from(v))?;
    }
    if let Some(v) = d.muffle {
        t.set("muffle", f64::from(v))?;
    }
    if let Some(v) = d.lowpass_hz {
        t.set("lowpass_hz", f64::from(v))?;
    }
    Ok(t)
}

fn parse_audio_decision(v: &Value, default: AudioDecision) -> Result<AudioDecision> {
    match v {
        Value::Nil => Ok(default),
        Value::Table(t) => {
            let preset = match t.get::<Value>("preset")? {
                Value::Nil => default.preset,
                Value::Table(pt) => Some(parse_reverb_preset_params(&pt)?),
                _ => return Err(Error::runtime("expected reverb preset table for preset")),
            };
            let no_reverb = match t.get::<Value>("no_reverb")? {
                Value::Nil => default.no_reverb,
                Value::Boolean(b) => b,
                _ => return Err(Error::runtime("expected boolean for no_reverb")),
            };
            Ok(AudioDecision {
                send: match t.get::<Value>("send")? {
                    Value::Nil => default.send,
                    sv => Some(checked_f32(&sv, "send")?),
                },
                preset,
                no_reverb,
                level_db: match t.get::<Value>("level_db")? {
                    Value::Nil => default.level_db,
                    lv => Some(checked_f32(&lv, "level_db")?),
                },
                lift: match t.get::<Value>("lift")? {
                    Value::Nil => default.lift,
                    lv => Some(checked_f32(&lv, "lift")?),
                },
                muffle: match t.get::<Value>("muffle")? {
                    Value::Nil => default.muffle,
                    mv => Some(checked_f32(&mv, "muffle")?),
                },
                lowpass_hz: match t.get::<Value>("lowpass_hz")? {
                    Value::Nil => default.lowpass_hz,
                    hv => Some(checked_f32(&hv, "lowpass_hz")?),
                },
            })
        }
        _ => Err(Error::runtime("expected table or nil for audio decision")),
    }
}

pub fn invoke_on_sounds_start(
    lua: &Lua,
    items: &[SoundStartItem],
) -> std::result::Result<Vec<AudioDecision>, String> {
    let handler = lua
        .globals()
        .get::<Value>("on_sounds_start")
        .map_err(|e| e.to_string())?;
    let Value::Function(func) = handler else {
        return Ok(items.iter().map(|i| i.built_in).collect());
    };
    let arr = lua.create_table().map_err(|e| e.to_string())?;
    for (idx, item) in items.iter().enumerate() {
        let entry = lua.create_table().map_err(|e| e.to_string())?;
        entry
            .set("info", sound_info_table(lua, &item.info).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        entry
            .set(
                "built_in",
                audio_decision_table(lua, &item.built_in).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        arr.set(idx + 1, entry).map_err(|e| e.to_string())?;
    }
    let ret: Value = func.call(arr).map_err(|e| e.to_string())?;
    let Value::Table(ret_tbl) = ret else {
        return Ok(items.iter().map(|i| i.built_in).collect());
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let v: Value = ret_tbl.get(idx + 1).map_err(|e| e.to_string())?;
        out.push(parse_audio_decision(&v, item.built_in).map_err(|e| e.to_string())?);
    }
    Ok(out)
}

fn install_audio_v031(lua: &Lua, globals: &Table) -> Result<()> {
    let lib: Table = globals.get("audio")?;
    lib.set(
        "play_sound_2d",
        lua.create_function(
            |lua, (source_v, volume, pitch, opts_v): (Value, Option<f32>, Option<f32>, Option<Value>)| {
                let source = parse_sound_source_ex(&source_v)?;
                let opts = parse_play_sound_options(opts_v)?;
                let vol = volume.unwrap_or(1.0);
                let pit = pitch.unwrap_or(1.0);
                let res = match (&source, opts) {
                    (SoundSourceEx::Asset(a), None) => {
                        audio_3d::play_sound_2d(&SoundSource::Asset(a.clone()), vol, pit)
                    }
                    (SoundSourceEx::Form(f), None) => {
                        audio_3d::play_sound_2d(&SoundSource::Form(*f), vol, pit)
                    }
                    (_, opts) => audio_3d_ext::play_sound_2d_ex(
                        &source,
                        vol,
                        pit,
                        &opts.unwrap_or(PlaySoundOptions {
                            category: None,
                            initial_decision: None,
                        }),
                    ),
                };
                match res {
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
             (source_v, pos_v, volume, pitch, min_dist, max_dist, opts_v): (
                Value,
                Value,
                f32,
                f32,
                f32,
                f32,
                Option<Value>,
            )| {
                let source = parse_sound_source_ex(&source_v)?;
                let pos = parse_vec3_value(&pos_v, "pos")?;
                let opts = parse_play_sound_options(opts_v)?;
                let res = match (&source, opts) {
                    (SoundSourceEx::Asset(a), None) => audio_3d::play_sound_3d(
                        &SoundSource::Asset(a.clone()),
                        pos,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                    ),
                    (SoundSourceEx::Form(f), None) => audio_3d::play_sound_3d(
                        &SoundSource::Form(*f),
                        pos,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                    ),
                    (_, opts) => audio_3d_ext::play_sound_3d_ex(
                        &source,
                        pos,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                        &opts.unwrap_or(PlaySoundOptions {
                            category: None,
                            initial_decision: None,
                        }),
                    ),
                };
                match res {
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
             (source_v, target, volume, pitch, min_dist, max_dist, loop_audio, opts_v): (
                Value,
                u32,
                f32,
                f32,
                f32,
                f32,
                bool,
                Option<Value>,
            )| {
                let source = parse_sound_source_ex(&source_v)?;
                let opts = parse_play_sound_options(opts_v)?;
                let res = match (&source, opts) {
                    (SoundSourceEx::Asset(a), None) => audio_3d::attach_sound_to_ref(
                        &SoundSource::Asset(a.clone()),
                        target,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                        loop_audio,
                    ),
                    (SoundSourceEx::Form(f), None) => audio_3d::attach_sound_to_ref(
                        &SoundSource::Form(*f),
                        target,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                        loop_audio,
                    ),
                    (_, opts) => audio_3d_ext::attach_sound_to_ref_ex(
                        &source,
                        target,
                        volume,
                        pitch,
                        min_dist,
                        max_dist,
                        loop_audio,
                        &opts.unwrap_or(PlaySoundOptions {
                            category: None,
                            initial_decision: None,
                        }),
                    ),
                };
                match res {
                    Ok(h) => wrap_handle(lua, h),
                    Err(error) => multi_err(lua, error),
                }
            },
        )?,
    )?;
    lib.set(
        "is_playing",
        lua.create_function(|_, h_val: Value| Ok(audio_3d_ext::is_playing(handle(&h_val)?)))?,
    )?;
    lib.set(
        "stop_sound_fade",
        lua.create_function(|lua, (h_val, fade_ms): (Value, u32)| {
            match audio_3d_ext::stop_sound_fade(handle(&h_val)?, fade_ms) {
                Ok(()) => multi_ok_unit(),
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    Ok(())
}

fn install_spatial_v031(lua: &Lua, globals: &Table) -> Result<()> {
    let lib: Table = globals.get("spatial")?;
    lib.set(
        "raycast_batch",
        lua.create_function(|lua, (rays_tbl, filter_v): (Table, Option<Value>)| {
            let filter = parse_ray_filter(filter_v)?;
            let mut rays = Vec::new();
            for item in rays_tbl.sequence_values::<Table>() {
                let rt = item?;
                let from = parse_vec3_value(&rt.get::<Value>("from")?, "from")?;
                let to = parse_vec3_value(&rt.get::<Value>("to")?, "to")?;
                rays.push(Ray { from, to });
            }
            match spatial_query_ext::raycast_batch(&rays, filter) {
                Ok(hits) => {
                    let out = lua.create_table()?;
                    for (i, hit) in hits.into_iter().enumerate() {
                        if let Some(h) = hit {
                            let row = lua.create_table()?;
                            row.set("point", vec3_table(lua, h.point)?)?;
                            row.set("normal", vec3_table(lua, h.normal)?)?;
                            row.set("distance", h.distance)?;
                            if let Some(id) = h.hit_ref {
                                row.set("hit_ref", id)?;
                            }
                            if let Some(mat) = h.material {
                                row.set("material", mat)?;
                            }
                            out.set(i + 1, row)?;
                        } else {
                            out.set(i + 1, Value::Nil)?;
                        }
                    }
                    Ok(MultiValue::from_iter([Value::Table(out)]))
                }
                Err(error) => multi_err(lua, error),
            }
        })?,
    )?;
    Ok(())
}

fn install_world_sim_v031(lua: &Lua, globals: &Table) -> Result<()> {
    let wsim: Table = globals.get("world_sim")?;
    wsim.set(
        "set_reverb_zone",
        lua.create_function(|lua, (layer, spec): (LuaString, Table)| {
            let world_id = match spec.get::<Value>("world_id")? {
                Value::Nil => 0,
                v => checked_u32(&v, "world_id")?,
            };
            let cell_id = match spec.get::<Value>("cell_id")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "cell_id")?),
            };
            let center = parse_vec3(&spec.get::<Value>("center")?, "center")?;
            let half_extents = parse_vec3(&spec.get::<Value>("half_extents")?, "half_extents")?;
            let shape = match spec.get::<Value>("shape")? {
                Value::Nil => ReverbZoneShape::Box,
                Value::String(s) => parse_reverb_zone_shape(&s.to_str()?)?,
                _ => return Err(Error::runtime("expected string for shape")),
            };
            let preset_val = spec.get::<Value>("preset")?;
            let wet_scale = match spec.get::<Value>("wet_scale")? {
                Value::Nil => 1.0,
                v => checked_f32(&v, "wet_scale")?,
            };
            let occlusion_boost = match spec.get::<Value>("occlusion_boost")? {
                Value::Nil => 0.0,
                v => checked_f32(&v, "occlusion_boost")?,
            };
            let priority = match spec.get::<Value>("priority")? {
                Value::Nil => 0,
                v => checked_i32(&v, "priority")?,
            };
            let fade_distance = match spec.get::<Value>("fade_distance")? {
                Value::Nil => 128.0,
                v => checked_f32(&v, "fade_distance")?,
            };
            let res = match preset_val {
                Value::String(s) => {
                    let preset = parse_reverb_preset(&s.to_str()?)?;
                    world_sim::set_reverb_zone(
                        &layer.to_str()?,
                        ReverbZoneSpec {
                            world_id,
                            cell_id,
                            center,
                            half_extents,
                            shape,
                            preset,
                            wet_scale,
                            occlusion_boost,
                            priority,
                            fade_distance,
                        },
                    )
                }
                Value::Table(pt) => {
                    let params = parse_reverb_preset_params(&pt)?;
                    world_sim_ext::set_custom_reverb_zone(
                        &layer.to_str()?,
                        CustomReverbZoneSpec {
                            world_id,
                            cell_id,
                            center,
                            half_extents,
                            shape,
                            preset: ReverbPresetChoice::Custom(params),
                            wet_scale,
                            occlusion_boost,
                            priority,
                            fade_distance,
                        },
                    )
                }
                _ => {
                    return Err(Error::runtime(
                        "expected reverb preset string or 12-field custom table for preset",
                    ));
                }
            };
            match res {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    wsim.set(
        "set_listener_override",
        lua.create_function(|lua, (preset_v, fade_ms): (Value, Option<u32>)| {
            let preset = match preset_v {
                Value::Nil => None,
                Value::Table(pt) => Some(parse_reverb_preset_params(&pt)?),
                _ => {
                    return Err(Error::runtime(
                        "expected custom reverb preset table or nil for set_listener_override",
                    ));
                }
            };
            match world_sim_ext::set_listener_override(preset, fade_ms.unwrap_or(0)) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    wsim.set(
        "preset_at",
        lua.create_function(|lua, pos_v: Value| {
            let pos = parse_vec3(&pos_v, "pos")?;
            match world_sim_ext::preset_at(pos) {
                Some(params) => Ok(Value::Table(reverb_preset_params_table(lua, &params)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    Ok(())
}

fn install_audio_live_v031(lua: &Lua, globals: &Table) -> Result<()> {
    let alive = lua.create_table()?;
    alive.set(
        "set_category_rule",
        lua.create_function(|lua, (category, rule_tbl): (LuaString, Table)| {
            let no_reverb = match rule_tbl.get::<Value>("no_reverb")? {
                Value::Nil => None,
                Value::Boolean(b) => Some(b),
                _ => return Err(Error::runtime("expected boolean or nil for no_reverb")),
            };
            let rule = CategoryAudioRule {
                send_scale: opt_checked_f32(&rule_tbl, "send_scale")?,
                muffle_scale: opt_checked_f32(&rule_tbl, "muffle_scale")?,
                level_db: opt_checked_f32(&rule_tbl, "level_db")?,
                lowpass_hz: opt_checked_f32(&rule_tbl, "lowpass_hz")?,
                no_reverb,
            };
            match audio_live::set_category_rule(&category.to_str()?, rule) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "clear_category_rule",
        lua.create_function(|lua, category: LuaString| {
            match audio_live::clear_category_rule(&category.to_str()?) {
                Ok(removed) => Ok(MultiValue::from_iter([Value::Boolean(removed)])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "register_sound_hook",
        lua.create_function(|lua, cats_tbl: Table| {
            let mut cats = Vec::new();
            for item in cats_tbl.sequence_values::<LuaString>() {
                cats.push(item?.to_str()?.to_owned());
            }
            match audio_live::register_sound_hook(&cats) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "active_sounds",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            for (i, info) in audio_live::active_sounds().iter().enumerate() {
                out.set(i + 1, sound_info_table(lua, info)?)?;
            }
            Ok(out)
        })?,
    )?;
    alive.set(
        "listener",
        lua.create_function(|lua, ()| {
            let info = audio_live::listener();
            listener_info_table(lua, &info)
        })?,
    )?;
    alive.set(
        "set_muffle",
        lua.create_function(|lua, (id_v, k, ease_ms): (Value, f32, Option<u32>)| {
            let id = checked_u64(&id_v, "id")?;
            match audio_live::set_muffle(id, k, ease_ms.unwrap_or(0)) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "set_send",
        lua.create_function(|lua, (id_v, send, ease_ms): (Value, f32, Option<u32>)| {
            let id = checked_u64(&id_v, "id")?;
            match audio_live::set_send(id, send, ease_ms.unwrap_or(0)) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "set_gain",
        lua.create_function(|lua, (id_v, db, ease_ms): (Value, f32, Option<u32>)| {
            let id = checked_u64(&id_v, "id")?;
            match audio_live::set_gain(id, db, ease_ms.unwrap_or(0)) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "set_lowpass",
        lua.create_function(|lua, (id_v, hz, ease_ms): (Value, f32, Option<u32>)| {
            let id = checked_u64(&id_v, "id")?;
            match audio_live::set_lowpass(id, hz, ease_ms.unwrap_or(0)) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    alive.set(
        "clear",
        lua.create_function(|lua, id_v: Value| {
            let id = checked_u64(&id_v, "id")?;
            match audio_live::clear(id) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    globals.set("audio_live", alive)?;
    Ok(())
}
