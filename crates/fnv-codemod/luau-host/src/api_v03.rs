// SPDX-License-Identifier: MIT OR Apache-2.0
//! Luau API 0.3 modules, installed for manifests targeting API 0.3 or 0.3.1.
//!
//! Host errors return `nil, { code = "...", message = "..." }` with the WIT
//! error-code spelling. Wrong Luau argument types raise a Luau error.

use mlua::{AnyUserData, Error, Lua, LuaString, MultiValue, Result, Table, UserData, Value};
use nvforever_codemod::types::{Error as HostError, ErrorCode, Vec3};
use nvforever_codemod::v02::{Quat, Rgba, TextAlign};
use nvforever_codemod::v03::{
    anim_ik, coop_net, events_v03, mod_interop, render_fx, ui_menus, world_builder, world_sim,
    ActiveRagdollSpec, ActiveReverbInfo, AnimIkOwnedHandle, DoorPortalSpec, EventKindV03,
    EventV03, ExportedFnInfo, HudRttSpec, IkLimb, IkSolver, IkSubject, IkTargetSpec,
    InteriorCellSpec, LoadedModInfo, LobbyStatus, MaterialOverrideSpec, MaterialTarget,
    ModSyncEntry, NavmeshQuad, NavmeshRegionSpec, NetOwnedHandle, PeerInfo, PostShaderSpec,
    RagdollBoneGroup, RenderCameraSpec, RenderFxOwnedHandle, ReplicatedEntityKind,
    ReplicatedEntitySpec, ReplicatedEntityState, ReverbPreset, ReverbZoneShape, ReverbZoneSpec,
    SimAgentEvent, SimAgentKind, SimAgentSnapshot, SimAgentSpec, SimAgentState, SkinnedRigSpec,
    SpawnPoint, TerrainBrushKind, TerrainSculptSpec, UiButtonSpec, UiGridSlot,
    UiInventoryGridSpec, UiLabelSpec, UiLayoutMode, UiListItem, UiMenuEventKind,
    UiMenuOwnedHandle, UiPanelSpec, UiPreview3dSpec, UiPreviewAngles, UiScrollListSpec,
    UiSliderSpec, UiTabsSpec, UiTextInputSpec, UiToggleSpec, UiWidgetKind, UiWidgetSpec,
    UiWidgetValue, WorldOwnedHandle, WorldSimOwnedHandle,
};

#[derive(Clone, Copy)]
struct NetHandle(NetOwnedHandle);

impl UserData for NetHandle {}

#[derive(Clone, Copy)]
struct WorldHandle(WorldOwnedHandle);

impl UserData for WorldHandle {}

#[derive(Clone, Copy)]
struct RenderFxHandle(RenderFxOwnedHandle);

impl UserData for RenderFxHandle {}

#[derive(Clone, Copy)]
struct AnimIkHandle(AnimIkOwnedHandle);

impl UserData for AnimIkHandle {}

#[derive(Clone, Copy)]
struct UiMenuHandle(UiMenuOwnedHandle);

impl UserData for UiMenuHandle {}

#[derive(Clone, Copy)]
struct WorldSimHandle(WorldSimOwnedHandle);

impl UserData for WorldSimHandle {}

fn wrap_world_sim_handle(lua: &Lua, h: WorldSimOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(WorldSimHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

fn extract_world_sim_handle(value: &Value) -> Result<WorldSimOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<WorldSimHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a world_sim agent handle")),
        _ => Err(Error::runtime("expected a world_sim agent handle")),
    }
}

fn parse_sim_agent_kind(name: &str) -> Result<SimAgentKind> {
    match name {
        "caravan" => Ok(SimAgentKind::Caravan),
        "squad" => Ok(SimAgentKind::Squad),
        "creature" => Ok(SimAgentKind::Creature),
        "vehicle" => Ok(SimAgentKind::Vehicle),
        "economy-node" => Ok(SimAgentKind::EconomyNode),
        _ => Err(Error::runtime(format!("unknown sim agent kind {name:?}"))),
    }
}

fn sim_agent_kind_str(kind: SimAgentKind) -> &'static str {
    match kind {
        SimAgentKind::Caravan => "caravan",
        SimAgentKind::Squad => "squad",
        SimAgentKind::Creature => "creature",
        SimAgentKind::Vehicle => "vehicle",
        SimAgentKind::EconomyNode => "economy-node",
    }
}

fn sim_agent_state_str(state: SimAgentState) -> &'static str {
    match state {
        SimAgentState::VirtualOffscreen => "virtual-offscreen",
        SimAgentState::MaterializedOnline => "materialized-online",
    }
}

pub(crate) fn parse_reverb_zone_shape(name: &str) -> Result<ReverbZoneShape> {
    match name {
        "box" => Ok(ReverbZoneShape::Box),
        "sphere" => Ok(ReverbZoneShape::Sphere),
        _ => Err(Error::runtime(format!("unknown reverb zone shape {name:?}"))),
    }
}

pub(crate) fn parse_reverb_preset(name: &str) -> Result<ReverbPreset> {
    match name {
        "none" => Ok(ReverbPreset::None),
        "cave" => Ok(ReverbPreset::Cave),
        "canyon" => Ok(ReverbPreset::Canyon),
        "metal-vault" => Ok(ReverbPreset::MetalVault),
        "stone-corridor" => Ok(ReverbPreset::StoneCorridor),
        "sewer-pipe" => Ok(ReverbPreset::SewerPipe),
        "auditorium" => Ok(ReverbPreset::Auditorium),
        "hangar" => Ok(ReverbPreset::Hangar),
        "underwater" => Ok(ReverbPreset::Underwater),
        "mountains" => Ok(ReverbPreset::Mountains),
        "city" => Ok(ReverbPreset::City),
        "small-room" => Ok(ReverbPreset::SmallRoom),
        "large-room" => Ok(ReverbPreset::LargeRoom),
        _ => Err(Error::runtime(format!("unknown reverb preset {name:?}"))),
    }
}

fn reverb_preset_str(preset: ReverbPreset) -> &'static str {
    match preset {
        ReverbPreset::None => "none",
        ReverbPreset::Cave => "cave",
        ReverbPreset::Canyon => "canyon",
        ReverbPreset::MetalVault => "metal-vault",
        ReverbPreset::StoneCorridor => "stone-corridor",
        ReverbPreset::SewerPipe => "sewer-pipe",
        ReverbPreset::Auditorium => "auditorium",
        ReverbPreset::Hangar => "hangar",
        ReverbPreset::Underwater => "underwater",
        ReverbPreset::Mountains => "mountains",
        ReverbPreset::City => "city",
        ReverbPreset::SmallRoom => "small-room",
        ReverbPreset::LargeRoom => "large-room",
    }
}

fn parse_vec3_list(v: &Value, field: &str) -> Result<Vec<Vec3>> {
    match v {
        Value::Nil => Ok(Vec::new()),
        Value::Table(t) => {
            let mut out = Vec::new();
            for item in t.clone().sequence_values::<Value>() {
                out.push(parse_vec3(&item?, field)?);
            }
            Ok(out)
        }
        _ => Err(Error::runtime(format!("expected array table for {field}"))),
    }
}

fn sim_agent_snapshot_table(lua: &Lua, s: &SimAgentSnapshot) -> Result<Table> {
    let t = lua.create_table()?;
    let ud: AnyUserData = lua.create_userdata(WorldSimHandle(s.handle))?;
    t.set("handle", Value::UserData(ud))?;
    t.set("agent_key", s.agent_key.as_str())?;
    t.set("kind", sim_agent_kind_str(s.kind))?;
    t.set("state", sim_agent_state_str(s.state))?;
    t.set("world_id", s.world_id)?;
    t.set("pos", vec3_table(lua, s.pos)?)?;
    t.set("yaw", s.yaw)?;
    t.set("waypoint_index", s.waypoint_index)?;
    match s.materialized_ref {
        Some(r) => t.set("materialized_ref", r)?,
        None => t.set("materialized_ref", Value::Nil)?,
    }
    t.set("payload", lua.create_string(&s.payload)?)?;
    Ok(t)
}

fn fill_sim_agent_event_table(lua: &Lua, t: &Table, kind: &str, info: &SimAgentEvent) -> Result<()> {
    t.set("kind", kind)?;
    let ud: AnyUserData = lua.create_userdata(WorldSimHandle(info.handle))?;
    t.set("handle", Value::UserData(ud))?;
    t.set("agent_key", info.agent_key.as_str())?;
    t.set("agent_kind", sim_agent_kind_str(info.kind))?;
    t.set("state", sim_agent_state_str(info.state))?;
    t.set("pos", vec3_table(lua, info.pos)?)?;
    t.set("yaw", info.yaw)?;
    t.set("waypoint_index", info.waypoint_index)?;
    match info.materialized_ref {
        Some(r) => t.set("materialized_ref", r)?,
        None => t.set("materialized_ref", Value::Nil)?,
    }
    t.set("payload", lua.create_string(&info.payload)?)?;
    Ok(())
}

fn active_reverb_table(lua: &Lua, info: &ActiveReverbInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("mod_id", info.mod_id.as_str())?;
    t.set("layer", info.layer.as_str())?;
    t.set("preset", reverb_preset_str(info.preset))?;
    t.set("wet_scale", info.wet_scale)?;
    t.set("occlusion_boost", info.occlusion_boost)?;
    t.set("blend_factor", info.blend_factor)?;
    Ok(t)
}

fn wrap_ui_menu_handle(lua: &Lua, h: UiMenuOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(UiMenuHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

fn extract_ui_menu_handle(value: &Value) -> Result<UiMenuOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<UiMenuHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a ui_menus panel handle")),
        _ => Err(Error::runtime("expected a ui_menus panel handle")),
    }
}

fn ui_menu_event_kind_str(kind: UiMenuEventKind) -> &'static str {
    match kind {
        UiMenuEventKind::Clicked => "clicked",
        UiMenuEventKind::TabChanged => "tab-changed",
        UiMenuEventKind::SliderChanged => "slider-changed",
        UiMenuEventKind::ToggleChanged => "toggle-changed",
        UiMenuEventKind::TextChanged => "text-changed",
        UiMenuEventKind::TextSubmitted => "text-submitted",
        UiMenuEventKind::ListSelected => "list-selected",
        UiMenuEventKind::GridDropped => "grid-dropped",
        UiMenuEventKind::PanelClosed => "panel-closed",
    }
}

fn parse_ui_layout_mode(name: &str) -> Result<UiLayoutMode> {
    match name {
        "flex-column" => Ok(UiLayoutMode::FlexColumn),
        "flex-row" => Ok(UiLayoutMode::FlexRow),
        "grid" => Ok(UiLayoutMode::Grid),
        _ => Err(Error::runtime(format!("unknown ui layout mode {name:?}"))),
    }
}

fn parse_text_align(name: &str) -> Result<TextAlign> {
    match name {
        "left" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" => Ok(TextAlign::Right),
        _ => Err(Error::runtime(format!("unknown text align {name:?}"))),
    }
}

fn checked_bool(v: &Value, field: &str) -> Result<bool> {
    match v {
        Value::Boolean(b) => Ok(*b),
        _ => Err(Error::runtime(format!("expected boolean for {field}"))),
    }
}

fn opt_checked_bool(t: &Table, key: &str, default: bool) -> Result<bool> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(default),
        v => checked_bool(&v, key),
    }
}

pub(crate) fn req_string(t: &Table, key: &str) -> Result<String> {
    match t.get::<Value>(key)? {
        Value::String(s) => Ok(s.to_str()?.to_owned()),
        _ => Err(Error::runtime(format!("expected string for {key}"))),
    }
}

fn parse_ui_grid_slots(v: &Value, field: &str) -> Result<Vec<UiGridSlot>> {
    match v {
        Value::Nil => Ok(Vec::new()),
        Value::Table(t) => {
            let mut out = Vec::new();
            for item in t.clone().sequence_values::<Value>() {
                let Value::Table(st) = item? else {
                    return Err(Error::runtime(format!("expected table element in {field}")));
                };
                let index = checked_u32(&st.get::<Value>("index")?, "slot.index")?;
                let item_id = req_string(&st, "item_id")?;
                let label = opt_string(&st, "label")?.unwrap_or_default();
                let count = match st.get::<Value>("count")? {
                    Value::Nil => 1,
                    v => checked_u32(&v, "slot.count")?,
                };
                let icon_path = opt_string(&st, "icon_path")?;
                let tint = match st.get::<Value>("tint")? {
                    Value::Nil => None,
                    v => Some(parse_rgba(&v, "slot.tint")?),
                };
                out.push(UiGridSlot {
                    index,
                    item_id,
                    label,
                    count,
                    icon_path,
                    tint,
                });
            }
            Ok(out)
        }
        _ => Err(Error::runtime(format!("expected array table for {field}"))),
    }
}

fn wrap_anim_ik_handle(lua: &Lua, h: AnimIkOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(AnimIkHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

pub(crate) fn extract_anim_ik_handle(value: &Value) -> Result<AnimIkOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<AnimIkHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected an anim_ik handle")),
        _ => Err(Error::runtime("expected an anim_ik handle")),
    }
}

fn parse_ik_solver(name: &str) -> Result<IkSolver> {
    match name {
        "two-bone" => Ok(IkSolver::TwoBone),
        "fabrik" => Ok(IkSolver::Fabrik),
        _ => Err(Error::runtime(format!("unknown ik solver {name:?}"))),
    }
}

fn parse_ik_limb(name: &str) -> Result<IkLimb> {
    match name {
        "left-arm" => Ok(IkLimb::LeftArm),
        "right-arm" => Ok(IkLimb::RightArm),
        "left-leg" => Ok(IkLimb::LeftLeg),
        "right-leg" => Ok(IkLimb::RightLeg),
        "head-look" => Ok(IkLimb::HeadLook),
        "custom-chain" => Ok(IkLimb::CustomChain),
        _ => Err(Error::runtime(format!("unknown ik limb {name:?}"))),
    }
}

fn parse_ragdoll_bone_group(name: &str) -> Result<RagdollBoneGroup> {
    match name {
        "upper-body" => Ok(RagdollBoneGroup::UpperBody),
        "head" => Ok(RagdollBoneGroup::Head),
        "left-arm" => Ok(RagdollBoneGroup::LeftArm),
        "right-arm" => Ok(RagdollBoneGroup::RightArm),
        "torso" => Ok(RagdollBoneGroup::Torso),
        "full-body" => Ok(RagdollBoneGroup::FullBody),
        _ => Err(Error::runtime(format!("unknown ragdoll bone group {name:?}"))),
    }
}

fn parse_string_list(v: &Value, field: &str) -> Result<Vec<String>> {
    match v {
        Value::Nil => Ok(Vec::new()),
        Value::Table(t) => {
            let mut out = Vec::new();
            for item in t.clone().sequence_values::<Value>() {
                match item? {
                    Value::String(s) => out.push(s.to_str()?.to_owned()),
                    _ => return Err(Error::runtime(format!("expected string element in {field}"))),
                }
            }
            Ok(out)
        }
        _ => Err(Error::runtime(format!("expected array table for {field}"))),
    }
}

fn wrap_render_fx_handle(lua: &Lua, h: RenderFxOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(RenderFxHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

pub(crate) fn extract_render_fx_handle(value: &Value) -> Result<RenderFxOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<RenderFxHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a render_fx handle")),
        _ => Err(Error::runtime("expected a render_fx handle")),
    }
}

pub(crate) fn checked_i32(v: &Value, field: &str) -> Result<i32> {
    match v {
        // Luau integer values already have the WIT s32 representation.
        Value::Integer(n) => Ok(*n),
        Value::Number(n) => {
            if !n.is_finite() || n.fract() != 0.0 || *n < f64::from(i32::MIN) || *n > f64::from(i32::MAX) {
                return Err(Error::runtime(format!("{field} must be an i32 integer")));
            }
            Ok(*n as i32)
        }
        _ => Err(Error::runtime(format!("expected integer for {field}"))),
    }
}

fn parse_f32_list(v: &Value, field: &str) -> Result<Vec<f32>> {
    match v {
        Value::Nil => Ok(Vec::new()),
        Value::Table(t) => {
            let mut out = Vec::new();
            for item in t.clone().sequence_values::<Value>() {
                let val = item?;
                out.push(checked_f32(&val, field)?);
            }
            Ok(out)
        }
        _ => Err(Error::runtime(format!("expected array table for {field}"))),
    }
}

pub(crate) fn opt_checked_f32(t: &Table, key: &str) -> Result<Option<f32>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        v => Ok(Some(checked_f32(&v, key)?)),
    }
}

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

pub(crate) fn multi_err(lua: &Lua, error: HostError) -> Result<MultiValue> {
    Ok(MultiValue::from_iter([
        Value::Nil,
        Value::Table(error_table(lua, error)?),
    ]))
}

pub(crate) fn multi_ok_unit() -> Result<MultiValue> {
    Ok(MultiValue::from_iter([Value::Boolean(true)]))
}

fn wrap_handle(lua: &Lua, h: NetOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(NetHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

fn extract_handle(value: &Value) -> Result<NetOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<NetHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a coop_net replicated-entity handle")),
        _ => Err(Error::runtime("expected a coop_net replicated-entity handle")),
    }
}

pub(crate) fn checked_u32(v: &Value, field: &str) -> Result<u32> {
    match v {
        Value::Integer(n) => u32::try_from(*n)
            .map_err(|_| Error::runtime(format!("{field} must be a non-negative u32 integer"))),
        Value::Number(n) => {
            if !n.is_finite() || n.fract() != 0.0 || *n < 0.0 || *n > f64::from(u32::MAX) {
                return Err(Error::runtime(format!(
                    "{field} must be a non-negative u32 integer"
                )));
            }
            Ok(*n as u32)
        }
        _ => Err(Error::runtime(format!("expected integer for {field}"))),
    }
}

pub(crate) fn checked_f32(v: &Value, field: &str) -> Result<f32> {
    match v {
        Value::Number(n) => {
            if !n.is_finite() || *n < f64::from(f32::MIN) || *n > f64::from(f32::MAX) {
                return Err(Error::runtime(format!("{field} must be a finite f32")));
            }
            Ok(*n as f32)
        }
        Value::Integer(n) => Ok(*n as f32),
        _ => Err(Error::runtime(format!("expected number for {field}"))),
    }
}

fn parse_bytes(v: &Value, field: &str) -> Result<Vec<u8>> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        Value::Table(t) => {
            let mut out = Vec::new();
            for item in t.sequence_values::<Value>() {
                let b = checked_u32(&item?, field)?;
                let byte = u8::try_from(b)
                    .map_err(|_| Error::runtime(format!("{field} byte out of 0..=255 range")))?;
                out.push(byte);
            }
            Ok(out)
        }
        _ => Err(Error::runtime(format!(
            "expected string or byte array for {field}"
        ))),
    }
}

pub(crate) fn parse_vec3(v: &Value, field: &str) -> Result<Vec3> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected vec3 table for {field}")));
    };
    let x = checked_f32(&t.get::<Value>("x")?, "x")?;
    let y = checked_f32(&t.get::<Value>("y")?, "y")?;
    let z = checked_f32(&t.get::<Value>("z")?, "z")?;
    Ok(Vec3 { x, y, z })
}

fn parse_quat(v: &Value, field: &str) -> Result<Quat> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected quat table for {field}")));
    };
    let x = checked_f32(&t.get::<Value>("x")?, "x")?;
    let y = checked_f32(&t.get::<Value>("y")?, "y")?;
    let z = checked_f32(&t.get::<Value>("z")?, "z")?;
    let w = checked_f32(&t.get::<Value>("w")?, "w")?;
    Ok(Quat { x, y, z, w })
}

pub(crate) fn vec3_table(lua: &Lua, v: Vec3) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("x", f64::from(v.x))?;
    t.set("y", f64::from(v.y))?;
    t.set("z", f64::from(v.z))?;
    Ok(t)
}

fn quat_table(lua: &Lua, q: Quat) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("x", f64::from(q.x))?;
    t.set("y", f64::from(q.y))?;
    t.set("z", f64::from(q.z))?;
    t.set("w", f64::from(q.w))?;
    Ok(t)
}

fn peer_table(lua: &Lua, p: &PeerInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("peer_id", p.peer_id)?;
    t.set("name", p.name.as_str())?;
    t.set("is_host", p.is_host)?;
    t.set("ping_ms", p.ping_ms)?;
    Ok(t)
}

fn mod_sync_table(lua: &Lua, e: &ModSyncEntry) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("peer_id", e.peer_id)?;
    t.set("mod_id", e.mod_id.as_str())?;
    t.set("version", e.version.as_str())?;
    t.set("sha256", e.sha256.as_str())?;
    t.set("status", e.status.name())?;
    Ok(t)
}

fn lobby_status_table(lua: &Lua, s: &LobbyStatus) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("connected", s.connected)?;
    t.set("is_host", s.is_host)?;
    t.set("local_peer_id", s.local_peer_id)?;
    let peers = lua.create_table()?;
    for (i, p) in s.peers.iter().enumerate() {
        peers.set(i + 1, peer_table(lua, p)?)?;
    }
    t.set("peers", peers)?;
    let sync = lua.create_table()?;
    for (i, e) in s.mod_sync.iter().enumerate() {
        sync.set(i + 1, mod_sync_table(lua, e)?)?;
    }
    t.set("mod_sync", sync)?;
    Ok(t)
}

fn entity_state_table(lua: &Lua, s: &ReplicatedEntityState) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("entity_key", s.entity_key.as_str())?;
    t.set("owner_mod", s.owner_mod.as_str())?;
    t.set("kind", s.kind.name())?;
    t.set("pos", vec3_table(lua, s.pos)?)?;
    t.set("rot", quat_table(lua, s.rot)?)?;
    t.set("vel", vec3_table(lua, s.vel)?)?;
    t.set("meta", lua.create_string(&s.meta)?)?;
    t.set("seq", s.seq)?;
    Ok(t)
}

pub(crate) fn wrap_world_handle(lua: &Lua, h: WorldOwnedHandle) -> Result<MultiValue> {
    let ud: AnyUserData = lua.create_userdata(WorldHandle(h))?;
    Ok(MultiValue::from_iter([Value::UserData(ud)]))
}

pub(crate) fn extract_world_handle(value: &Value) -> Result<WorldOwnedHandle> {
    match value {
        Value::UserData(ud) => ud
            .borrow::<WorldHandle>()
            .map(|h| h.0)
            .map_err(|_| Error::runtime("expected a world_builder handle")),
        _ => Err(Error::runtime("expected a world_builder handle")),
    }
}

fn parse_rgba(v: &Value, field: &str) -> Result<Rgba> {
    let Value::Table(t) = v else {
        return Err(Error::runtime(format!("expected rgba table for {field}")));
    };
    let r = checked_f32(&t.get::<Value>("r")?, "r")?;
    let g = checked_f32(&t.get::<Value>("g")?, "g")?;
    let b = checked_f32(&t.get::<Value>("b")?, "b")?;
    let a = match t.get::<Value>("a")? {
        Value::Nil => 1.0,
        av => checked_f32(&av, "a")?,
    };
    Ok(Rgba { r, g, b, a })
}

fn opt_string(t: &Table, key: &str) -> Result<Option<String>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(s.to_str()?.to_owned())),
        _ => Err(Error::runtime(format!("expected string or nil for {key}"))),
    }
}

fn parse_event_kind_v03(name: &str) -> Result<EventKindV03> {
    match name {
        "net-message" => Ok(EventKindV03::NetMessage),
        "replicated-state-changed" => Ok(EventKindV03::ReplicatedStateChanged),
        "replicated-entity-updated" => Ok(EventKindV03::ReplicatedEntityUpdated),
        "peer-joined" => Ok(EventKindV03::PeerJoined),
        "peer-left" => Ok(EventKindV03::PeerLeft),
        "portal-traversed" => Ok(EventKindV03::PortalTraversed),
        "interop-topic" => Ok(EventKindV03::InteropTopic),
        "ui-menu" => Ok(EventKindV03::UiMenu),
        "sim-agent-tick" => Ok(EventKindV03::SimAgentTick),
        "sim-agent-materialized" => Ok(EventKindV03::SimAgentMaterialized),
        "sim-agent-dematerialized" => Ok(EventKindV03::SimAgentDematerialized),
        _ => Err(Error::runtime(format!("unknown events_v03 kind {name:?}"))),
    }
}

pub fn event_v03_args(lua: &Lua, event: EventV03) -> Result<MultiValue> {
    let t = lua.create_table()?;
    match event {
        EventV03::NetMessage(info) => {
            t.set("kind", "net-message")?;
            t.set("sender_peer", info.sender_peer)?;
            t.set("channel", info.channel)?;
            t.set("payload", lua.create_string(&info.payload)?)?;
            t.set("reliable", info.reliable)?;
        }
        EventV03::ReplicatedStateChanged(info) => {
            t.set("kind", "replicated-state-changed")?;
            t.set("table_key", info.table_key)?;
            t.set("entry_key", info.entry_key)?;
            match info.value {
                Some(v) => t.set("value", lua.create_string(&v)?)?,
                None => t.set("value", Value::Nil)?,
            }
        }
        EventV03::ReplicatedEntityUpdated(info) => {
            t.set("kind", "replicated-entity-updated")?;
            t.set("entity_key", info.entity_key)?;
            t.set("removed", info.removed)?;
            match info.state {
                Some(s) => t.set("state", entity_state_table(lua, &s)?)?,
                None => t.set("state", Value::Nil)?,
            }
        }
        EventV03::PeerJoined(info) => {
            t.set("kind", "peer-joined")?;
            t.set("peer", peer_table(lua, &info.peer)?)?;
        }
        EventV03::PeerLeft(info) => {
            t.set("kind", "peer-left")?;
            t.set("peer_id", info.peer_id)?;
        }
        EventV03::PortalTraversed(info) => {
            t.set("kind", "portal-traversed")?;
            t.set("portal_handle", info.portal_handle)?;
            t.set("actor", info.actor)?;
            match info.dst_cell {
                Some(c) => t.set("dst_cell", c)?,
                None => t.set("dst_cell", Value::Nil)?,
            }
        }
        EventV03::InteropTopic(info) => {
            t.set("kind", "interop-topic")?;
            t.set("publisher_mod_id", info.publisher_mod_id)?;
            t.set("topic", info.topic)?;
            t.set("payload", lua.create_string(&info.payload)?)?;
        }
        EventV03::UiMenu(info) => {
            t.set("kind", "ui-menu")?;
            let ud: AnyUserData = lua.create_userdata(UiMenuHandle(info.panel))?;
            t.set("panel", Value::UserData(ud))?;
            t.set("panel_key", info.panel_key)?;
            t.set("widget_id", info.widget_id)?;
            t.set("event_kind", ui_menu_event_kind_str(info.kind))?;
            t.set("int_value", info.int_value)?;
            t.set("float_value", info.float_value)?;
            t.set("text_value", info.text_value)?;
            t.set("from_slot", info.from_slot)?;
            t.set("to_slot", info.to_slot)?;
        }
        EventV03::SimAgentTick(info) => {
            fill_sim_agent_event_table(lua, &t, "sim-agent-tick", &info)?;
        }
        EventV03::SimAgentMaterialized(info) => {
            fill_sim_agent_event_table(lua, &t, "sim-agent-materialized", &info)?;
        }
        EventV03::SimAgentDematerialized(info) => {
            fill_sim_agent_event_table(lua, &t, "sim-agent-dematerialized", &info)?;
        }
    }
    Ok(MultiValue::from_iter([Value::Table(t)]))
}

const INTEROP_HANDLER_KEY: &str = "__nvf_interop_call_handler";

pub fn invoke_interop_call(
    lua: &Lua,
    caller_mod_id: &str,
    fn_name: &str,
    payload: &[u8],
) -> std::result::Result<std::result::Result<Vec<u8>, HostError>, String> {
    let handler: Value = match lua.named_registry_value::<Value>(INTEROP_HANDLER_KEY) {
        Ok(Value::Function(f)) => Value::Function(f),
        _ => lua
            .globals()
            .get::<Value>("on_interop_call")
            .map_err(|e| e.to_string())?,
    };
    let Value::Function(func) = handler else {
        return Ok(Err(HostError {
            code: ErrorCode::NotFound,
            message: "on_interop_call handler is not registered".into(),
        }));
    };
    let caller_str = lua.create_string(caller_mod_id).map_err(|e| e.to_string())?;
    let fn_str = lua.create_string(fn_name).map_err(|e| e.to_string())?;
    let payload_str = lua.create_string(payload).map_err(|e| e.to_string())?;
    match func.call::<MultiValue>((caller_str, fn_str, payload_str)) {
        Ok(values) => {
            let first = values.front().cloned().unwrap_or(Value::Nil);
            if matches!(first, Value::Nil) {
                let err_msg = match values.get(1) {
                    Some(Value::String(s)) => s.to_string_lossy(),
                    Some(Value::Table(t)) => t
                        .get::<String>("message")
                        .unwrap_or_else(|_| "interop call failed".into()),
                    _ => "on_interop_call returned nil".into(),
                };
                return Ok(Err(HostError {
                    code: ErrorCode::Failed,
                    message: err_msg,
                }));
            }
            match parse_bytes(&first, "on_interop_call return") {
                Ok(bytes) => Ok(Ok(bytes)),
                Err(e) => Ok(Err(HostError {
                    code: ErrorCode::WrongType,
                    message: e.to_string(),
                })),
            }
        }
        Err(e) => Ok(Err(HostError {
            code: ErrorCode::Failed,
            message: e.to_string(),
        })),
    }
}

fn exported_fn_table(lua: &Lua, info: &ExportedFnInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("mod_id", info.mod_id.as_str())?;
    t.set("fn_name", info.fn_name.as_str())?;
    t.set("schema_hint", info.schema_hint.as_str())?;
    Ok(t)
}

fn loaded_mod_table(lua: &Lua, info: &LoadedModInfo) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("mod_id", info.mod_id.as_str())?;
    t.set("version", info.version.as_str())?;
    t.set("api", info.api.as_str())?;
    Ok(t)
}

pub fn install(lua: &Lua) -> Result<()> {
    let coop = lua.create_table()?;

    coop.set(
        "get_lobby_status",
        lua.create_function(|lua, ()| lobby_status_table(lua, &coop_net::get_lobby_status()))?,
    )?;

    coop.set(
        "send_to_peer",
        lua.create_function(
            |lua, (peer_id, channel, payload, reliable): (Value, LuaString, Value, bool)| {
                let peer_id = checked_u32(&peer_id, "peer_id")?;
                let channel = channel.to_str()?.to_owned();
                let payload = parse_bytes(&payload, "payload")?;
                match coop_net::send_to_peer(peer_id, &channel, &payload, reliable) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    coop.set(
        "send_to_host",
        lua.create_function(|lua, (channel, payload, reliable): (LuaString, Value, bool)| {
            let channel = channel.to_str()?.to_owned();
            let payload = parse_bytes(&payload, "payload")?;
            match coop_net::send_to_host(&channel, &payload, reliable) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "broadcast",
        lua.create_function(|lua, (channel, payload, reliable): (LuaString, Value, bool)| {
            let channel = channel.to_str()?.to_owned();
            let payload = parse_bytes(&payload, "payload")?;
            match coop_net::broadcast(&channel, &payload, reliable) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "set_replicated_state",
        lua.create_function(|lua, (table_key, entry_key, value): (LuaString, LuaString, Value)| {
            let table_key = table_key.to_str()?.to_owned();
            let entry_key = entry_key.to_str()?.to_owned();
            let value = parse_bytes(&value, "value")?;
            match coop_net::set_replicated_state(&table_key, &entry_key, &value) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "delete_replicated_state",
        lua.create_function(|lua, (table_key, entry_key): (LuaString, LuaString)| {
            let table_key = table_key.to_str()?.to_owned();
            let entry_key = entry_key.to_str()?.to_owned();
            match coop_net::delete_replicated_state(&table_key, &entry_key) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "get_replicated_state",
        lua.create_function(|lua, (table_key, entry_key): (LuaString, LuaString)| {
            let table_key = table_key.to_str()?.to_owned();
            let entry_key = entry_key.to_str()?.to_owned();
            match coop_net::get_replicated_state(&table_key, &entry_key) {
                Some(bytes) => Ok(Value::String(lua.create_string(&bytes)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    coop.set(
        "list_replicated_keys",
        lua.create_function(|lua, table_key: LuaString| {
            let keys = coop_net::list_replicated_keys(&table_key.to_str()?);
            let out = lua.create_table()?;
            for (i, k) in keys.into_iter().enumerate() {
                out.set(i + 1, k)?;
            }
            Ok(out)
        })?,
    )?;

    coop.set(
        "register_replicated_entity",
        lua.create_function(|lua, spec: Table| {
            let entity_key: String = spec.get("entity_key")?;
            let kind_str: String = spec.get("kind")?;
            let kind = ReplicatedEntityKind::from_name(&kind_str).ok_or_else(|| {
                Error::runtime(format!("unknown replicated entity kind {kind_str:?}"))
            })?;
            let pos = parse_vec3(&spec.get::<Value>("pos")?, "pos")?;
            let rot = parse_quat(&spec.get::<Value>("rot")?, "rot")?;
            let vel = match spec.get::<Value>("vel")? {
                Value::Nil => Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                v => parse_vec3(&v, "vel")?,
            };
            let meta = match spec.get::<Value>("meta")? {
                Value::Nil => Vec::new(),
                v => parse_bytes(&v, "meta")?,
            };
            match coop_net::register_replicated_entity(&ReplicatedEntitySpec {
                entity_key,
                kind,
                pos,
                rot,
                vel,
                meta,
            }) {
                Ok(h) => wrap_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "update_replicated_entity",
        lua.create_function(
            |lua, (handle_val, pos_v, rot_v, vel_v, meta_v): (Value, Value, Value, Value, Value)| {
                let h = extract_handle(&handle_val)?;
                let pos = parse_vec3(&pos_v, "pos")?;
                let rot = parse_quat(&rot_v, "rot")?;
                let vel = parse_vec3(&vel_v, "vel")?;
                let meta = match meta_v {
                    Value::Nil => None,
                    v => Some(parse_bytes(&v, "meta")?),
                };
                match coop_net::update_replicated_entity(h, pos, rot, vel, meta.as_deref()) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    coop.set(
        "remove_replicated_entity",
        lua.create_function(|lua, handle_val: Value| {
            let h = extract_handle(&handle_val)?;
            match coop_net::remove_replicated_entity(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    coop.set(
        "get_replicated_entity",
        lua.create_function(|lua, entity_key: LuaString| {
            match coop_net::get_replicated_entity(&entity_key.to_str()?) {
                Some(state) => Ok(Value::Table(entity_state_table(lua, &state)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    coop.set(
        "list_replicated_entities",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            for (i, state) in coop_net::list_replicated_entities().iter().enumerate() {
                out.set(i + 1, entity_state_table(lua, state)?)?;
            }
            Ok(out)
        })?,
    )?;

    let ev = lua.create_table()?;
    ev.set(
        "subscribe",
        lua.create_function(|_, kind: LuaString| {
            let k = parse_event_kind_v03(&kind.to_str()?)?;
            events_v03::subscribe_v03(k);
            Ok(())
        })?,
    )?;
    ev.set(
        "unsubscribe",
        lua.create_function(|_, kind: LuaString| {
            let k = parse_event_kind_v03(&kind.to_str()?)?;
            events_v03::unsubscribe_v03(k);
            Ok(())
        })?,
    )?;

    let wb = lua.create_table()?;

    wb.set(
        "define_interior_cell",
        lua.create_function(|lua, spec: Table| {
            let cell_key: String = spec.get("cell_key")?;
            let name: String = spec.get("name")?;
            let bounds_min = parse_vec3(&spec.get::<Value>("bounds_min")?, "bounds_min")?;
            let bounds_max = parse_vec3(&spec.get::<Value>("bounds_max")?, "bounds_max")?;
            let ambient_color = parse_rgba(&spec.get::<Value>("ambient_color")?, "ambient_color")?;
            let ambient_intensity =
                checked_f32(&spec.get::<Value>("ambient_intensity")?, "ambient_intensity")?;
            let fog_color = parse_rgba(&spec.get::<Value>("fog_color")?, "fog_color")?;
            let fog_near = checked_f32(&spec.get::<Value>("fog_near")?, "fog_near")?;
            let fog_far = checked_f32(&spec.get::<Value>("fog_far")?, "fog_far")?;
            let ambient_audio = opt_string(&spec, "ambient_audio")?;
            let spawn_tbl: Table = spec.get("default_spawn")?;
            let default_spawn = SpawnPoint {
                pos: parse_vec3(&spawn_tbl.get::<Value>("pos")?, "default_spawn.pos")?,
                yaw: checked_f32(&spawn_tbl.get::<Value>("yaw")?, "default_spawn.yaw")?,
            };
            let shell_asset = opt_string(&spec, "shell_asset")?;
            let allow_fast_travel = match spec.get::<Value>("allow_fast_travel")? {
                Value::Nil => false,
                Value::Boolean(b) => b,
                _ => return Err(Error::runtime("expected boolean for allow_fast_travel")),
            };
            match world_builder::define_interior_cell(&InteriorCellSpec {
                cell_key,
                name,
                bounds_min,
                bounds_max,
                ambient_color,
                ambient_intensity,
                fog_color,
                fog_near,
                fog_far,
                ambient_audio,
                default_spawn,
                shell_asset,
                allow_fast_travel,
            }) {
                Ok(h) => wrap_world_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wb.set(
        "register_door_portal",
        lua.create_function(|lua, spec: Table| {
            let portal_key: String = spec.get("portal_key")?;
            let src_cell = opt_string(&spec, "src_cell")?;
            let src_pos = parse_vec3(&spec.get::<Value>("src_pos")?, "src_pos")?;
            let src_radius = checked_f32(&spec.get::<Value>("src_radius")?, "src_radius")?;
            let src_ref = match spec.get::<Value>("src_ref")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "src_ref")?),
            };
            let dst_cell = opt_string(&spec, "dst_cell")?;
            let dst_pos = parse_vec3(&spec.get::<Value>("dst_pos")?, "dst_pos")?;
            let dst_yaw = checked_f32(&spec.get::<Value>("dst_yaw")?, "dst_yaw")?;
            let prompt_text: String = spec.get("prompt_text")?;
            let visual_asset = opt_string(&spec, "visual_asset")?;
            match world_builder::register_door_portal(&DoorPortalSpec {
                portal_key,
                src_cell,
                src_pos,
                src_radius,
                src_ref,
                dst_cell,
                dst_pos,
                dst_yaw,
                prompt_text,
                visual_asset,
            }) {
                Ok(h) => wrap_world_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wb.set(
        "teleport_to_interior",
        lua.create_function(
            |lua, (cell_key, pos_v, yaw_v): (LuaString, Value, Value)| {
                let pos = match pos_v {
                    Value::Nil => None,
                    v => Some(parse_vec3(&v, "pos")?),
                };
                let yaw = match yaw_v {
                    Value::Nil => None,
                    v => Some(checked_f32(&v, "yaw")?),
                };
                match world_builder::teleport_to_interior(&cell_key.to_str()?, pos, yaw) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    wb.set(
        "exit_interior",
        lua.create_function(|lua, ()| match world_builder::exit_interior() {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;

    wb.set(
        "bake_navmesh_region",
        lua.create_function(|lua, spec: Table| {
            let region_key: String = spec.get("region_key")?;
            let cell = opt_string(&spec, "cell")?;
            let bounds_min = parse_vec3(&spec.get::<Value>("bounds_min")?, "bounds_min")?;
            let bounds_max = parse_vec3(&spec.get::<Value>("bounds_max")?, "bounds_max")?;
            let mut surfaces = Vec::new();
            if let Value::Table(list) = spec.get::<Value>("surfaces")? {
                for item in list.sequence_values::<Table>() {
                    let q = item?;
                    surfaces.push(NavmeshQuad {
                        p0: parse_vec3(&q.get::<Value>("p0")?, "p0")?,
                        p1: parse_vec3(&q.get::<Value>("p1")?, "p1")?,
                        p2: parse_vec3(&q.get::<Value>("p2")?, "p2")?,
                        p3: parse_vec3(&q.get::<Value>("p3")?, "p3")?,
                    });
                }
            }
            match world_builder::bake_navmesh_region(&NavmeshRegionSpec {
                region_key,
                cell,
                bounds_min,
                bounds_max,
                surfaces,
            }) {
                Ok(h) => wrap_world_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wb.set(
        "clear_navmesh_region",
        lua.create_function(|lua, handle_val: Value| {
            let h = extract_world_handle(&handle_val)?;
            match world_builder::clear_navmesh_region(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wb.set(
        "set_terrain_sculpt_layer",
        lua.create_function(|lua, (layer, spec): (LuaString, Table)| {
            let brush_str: String = spec.get("brush")?;
            let brush = TerrainBrushKind::from_name(&brush_str)
                .ok_or_else(|| Error::runtime(format!("unknown terrain brush {brush_str:?}")))?;
            let center = parse_vec3(&spec.get::<Value>("center")?, "center")?;
            let radius = checked_f32(&spec.get::<Value>("radius")?, "radius")?;
            let delta_height = checked_f32(&spec.get::<Value>("delta_height")?, "delta_height")?;
            let falloff = checked_f32(&spec.get::<Value>("falloff")?, "falloff")?;
            let splat_color = match spec.get::<Value>("splat_color")? {
                Value::Nil => None,
                v => Some(parse_rgba(&v, "splat_color")?),
            };
            match world_builder::set_terrain_sculpt_layer(
                &layer.to_str()?,
                TerrainSculptSpec {
                    brush,
                    center,
                    radius,
                    delta_height,
                    falloff,
                    splat_color,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wb.set(
        "clear_terrain_sculpt_layer",
        lua.create_function(|lua, layer: LuaString| {
            match world_builder::clear_terrain_sculpt_layer(&layer.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    let rfx = lua.create_table()?;

    rfx.set(
        "register_post_shader",
        lua.create_function(|lua, spec: Table| {
            let shader_key: String = spec.get("shader_key")?;
            let wgsl_source: String = spec.get("wgsl_source")?;
            let priority = match spec.get::<Value>("priority")? {
                Value::Nil => 0,
                v => checked_i32(&v, "priority")?,
            };
            let params = parse_f32_list(&spec.get::<Value>("params")?, "params")?;
            match render_fx::register_post_shader(&PostShaderSpec {
                shader_key,
                wgsl_source,
                priority,
                params,
            }) {
                Ok(h) => wrap_render_fx_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "update_post_shader_uniforms",
        lua.create_function(|lua, (handle_val, params_val, enabled): (Value, Value, bool)| {
            let h = extract_render_fx_handle(&handle_val)?;
            let params = parse_f32_list(&params_val, "params")?;
            match render_fx::update_post_shader_uniforms(h, &params, enabled) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "remove_post_shader",
        lua.create_function(|lua, handle_val: Value| {
            let h = extract_render_fx_handle(&handle_val)?;
            match render_fx::remove_post_shader(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "create_render_camera",
        lua.create_function(|lua, spec: Table| {
            let camera_key: String = spec.get("camera_key")?;
            let pos = parse_vec3(&spec.get::<Value>("pos")?, "pos")?;
            let rot = parse_quat(&spec.get::<Value>("rot")?, "rot")?;
            let fov_deg = checked_f32(&spec.get::<Value>("fov_deg")?, "fov_deg")?;
            let width = checked_u32(&spec.get::<Value>("width")?, "width")?;
            let height = checked_u32(&spec.get::<Value>("height")?, "height")?;
            let update_hz = checked_f32(&spec.get::<Value>("update_hz")?, "update_hz")?;
            match render_fx::create_render_camera(&RenderCameraSpec {
                camera_key,
                pos,
                rot,
                fov_deg,
                width,
                height,
                update_hz,
            }) {
                Ok(h) => wrap_render_fx_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "update_render_camera",
        lua.create_function(
            |lua, (handle_val, pos_v, rot_v, fov_v, enabled): (Value, Value, Value, Value, bool)| {
                let h = extract_render_fx_handle(&handle_val)?;
                let pos = parse_vec3(&pos_v, "pos")?;
                let rot = parse_quat(&rot_v, "rot")?;
                let fov_deg = checked_f32(&fov_v, "fov_deg")?;
                match render_fx::update_render_camera(h, pos, rot, fov_deg, enabled) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    rfx.set(
        "bind_render_camera_to_hud",
        lua.create_function(|lua, (cam_val, rect): (Value, Table)| {
            let cam = extract_render_fx_handle(&cam_val)?;
            let x = checked_f32(&rect.get::<Value>("x")?, "x")?;
            let y = checked_f32(&rect.get::<Value>("y")?, "y")?;
            let w = checked_f32(&rect.get::<Value>("w")?, "w")?;
            let h = checked_f32(&rect.get::<Value>("h")?, "h")?;
            let border_color = match rect.get::<Value>("border_color")? {
                Value::Nil => None,
                v => Some(parse_rgba(&v, "border_color")?),
            };
            let border_width = match rect.get::<Value>("border_width")? {
                Value::Nil => 2.0,
                v => checked_f32(&v, "border_width")?,
            };
            let z_order = match rect.get::<Value>("z_order")? {
                Value::Nil => 0,
                v => checked_i32(&v, "z_order")?,
            };
            let label = match rect.get::<Value>("label")? {
                Value::Nil => None,
                Value::String(s) => Some(s.to_str()?.to_owned()),
                _ => return Err(Error::runtime("expected string or nil for label")),
            };
            match render_fx::bind_render_camera_to_hud(
                cam,
                &HudRttSpec {
                    x,
                    y,
                    w,
                    h,
                    border_color,
                    border_width,
                    z_order,
                    label,
                },
            ) {
                Ok(h) => wrap_render_fx_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "bind_render_camera_to_mesh",
        lua.create_function(
            |lua, (cam_val, mesh_val, part_val): (Value, Value, Value)| {
                let cam = extract_render_fx_handle(&cam_val)?;
                if crate::is_v031_or_newer() && matches!(&mesh_val, Value::String(s) if s.as_bytes().as_ref() == b"pipboy-screen") {
                    return match nvforever_codemod::v031::render_ext::bind_render_camera_to_pipboy(cam) {
                        Ok(()) => multi_ok_unit(),
                        Err(e) => multi_err(lua, e),
                    };
                }
                let mesh = crate::api_v02::handle(&mesh_val)?;
                let part_name = match part_val {
                    Value::Nil => None,
                    Value::String(s) => Some(s.to_str()?.to_owned()),
                    _ => return Err(Error::runtime("expected string or nil for part_name")),
                };
                match render_fx::bind_render_camera_to_mesh(cam, mesh, part_name.as_deref()) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    rfx.set(
        "destroy_render_camera",
        lua.create_function(|lua, handle_val: Value| {
            let h = extract_render_fx_handle(&handle_val)?;
            match render_fx::destroy_render_camera(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "set_material_override_layer",
        lua.create_function(|lua, (layer, spec): (LuaString, Table)| {
            let target_tbl: Table = spec.get("target")?;
            let kind: String = target_tbl.get("kind")?;
            let target = match kind.as_str() {
                "world-ref" => MaterialTarget::WorldRef(checked_u32(
                    &target_tbl.get::<Value>("id")?,
                    "target.id",
                )?),
                "mesh-handle" => MaterialTarget::MeshHandle(crate::api_v02::handle(
                    &target_tbl.get::<Value>("handle")?,
                )?),
                "form" => MaterialTarget::Form(checked_u32(
                    &target_tbl.get::<Value>("id")?,
                    "target.id",
                )?),
                "global-wetness" => MaterialTarget::GlobalWetness,
                _ => {
                    return Err(Error::runtime(format!(
                        "unknown material target kind {kind:?}"
                    )))
                }
            };
            let emissive_color = match spec.get::<Value>("emissive_color")? {
                Value::Nil => None,
                v => Some(parse_rgba(&v, "emissive_color")?),
            };
            match render_fx::set_material_override_layer(
                &layer.to_str()?,
                MaterialOverrideSpec {
                    target,
                    roughness_scale: opt_checked_f32(&spec, "roughness_scale")?,
                    metallic_override: opt_checked_f32(&spec, "metallic_override")?,
                    wetness: opt_checked_f32(&spec, "wetness")?,
                    snow_amount: opt_checked_f32(&spec, "snow_amount")?,
                    emissive_color,
                    emissive_pulse_hz: opt_checked_f32(&spec, "emissive_pulse_hz")?,
                    hologram_dissolve: opt_checked_f32(&spec, "hologram_dissolve")?,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    rfx.set(
        "clear_material_override_layer",
        lua.create_function(|lua, layer: LuaString| {
            match render_fx::clear_material_override_layer(&layer.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    let interop = lua.create_table()?;

    interop.set(
        "export_function",
        lua.create_function(|lua, (fn_name, schema_hint): (LuaString, Value)| {
            let fn_name = fn_name.to_str()?.to_owned();
            let hint = match schema_hint {
                Value::Nil => String::new(),
                Value::String(s) => s.to_str()?.to_owned(),
                _ => return Err(Error::runtime("expected string or nil for schema_hint")),
            };
            match mod_interop::export_function(&fn_name, &hint) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "unexport_function",
        lua.create_function(|lua, fn_name: LuaString| {
            match mod_interop::unexport_function(&fn_name.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "publish_topic",
        lua.create_function(|lua, (topic, payload): (LuaString, Value)| {
            let topic = topic.to_str()?.to_owned();
            let bytes = parse_bytes(&payload, "payload")?;
            match mod_interop::publish_topic(&topic, &bytes) {
                Ok(count) => Ok(MultiValue::from_iter([Value::Number(f64::from(count))])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "subscribe_topic",
        lua.create_function(|lua, (publisher_mod_id, topic): (LuaString, LuaString)| {
            match mod_interop::subscribe_topic(&publisher_mod_id.to_str()?, &topic.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "unsubscribe_topic",
        lua.create_function(|lua, (publisher_mod_id, topic): (LuaString, LuaString)| {
            match mod_interop::unsubscribe_topic(&publisher_mod_id.to_str()?, &topic.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "call_mod",
        lua.create_function(|lua, (target_mod_id, fn_name, payload): (LuaString, LuaString, Value)| {
            let target = target_mod_id.to_str()?.to_owned();
            let func = fn_name.to_str()?.to_owned();
            let bytes = parse_bytes(&payload, "payload")?;
            match mod_interop::call_mod(&target, &func, &bytes) {
                Ok(resp) => Ok(MultiValue::from_iter([Value::String(
                    lua.create_string(&resp)?,
                )])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    interop.set(
        "list_mod_exports",
        lua.create_function(|lua, target_mod_id: Value| {
            let filter = match target_mod_id {
                Value::Nil => None,
                Value::String(s) => Some(s.to_str()?.to_owned()),
                _ => return Err(Error::runtime("expected string or nil for target_mod_id")),
            };
            let list = mod_interop::list_mod_exports(filter.as_deref());
            let out = lua.create_table()?;
            for (i, item) in list.iter().enumerate() {
                out.set(i + 1, exported_fn_table(lua, item)?)?;
            }
            Ok(out)
        })?,
    )?;

    interop.set(
        "list_loaded_mods",
        lua.create_function(|lua, ()| {
            let list = mod_interop::list_loaded_mods();
            let out = lua.create_table()?;
            for (i, item) in list.iter().enumerate() {
                out.set(i + 1, loaded_mod_table(lua, item)?)?;
            }
            Ok(out)
        })?,
    )?;

    interop.set(
        "on_interop_call",
        lua.create_function(|lua, handler: Value| match handler {
            Value::Function(_) | Value::Nil => {
                lua.set_named_registry_value(INTEROP_HANDLER_KEY, handler)?;
                Ok(())
            }
            _ => Err(Error::runtime("on_interop_call expects a function or nil")),
        })?,
    )?;

    // --- Pillar 5: anim_ik ---
    let aik = lua.create_table()?;

    aik.set(
        "spawn_skinned_rig",
        lua.create_function(|lua, spec: Table| {
            let asset_path: String = spec.get("asset_path")?;
            let pos = parse_vec3(&spec.get::<Value>("pos")?, "pos")?;
            let rot = match spec.get::<Value>("rot")? {
                Value::Nil => Quat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 1.0,
                },
                v => parse_quat(&v, "rot")?,
            };
            let scale = match spec.get::<Value>("scale")? {
                Value::Nil => 1.0,
                v => checked_f32(&v, "scale")?,
            };
            let initial_clip = opt_string(&spec, "initial_clip")?;
            let looping = match spec.get::<Value>("looping")? {
                Value::Nil => true,
                Value::Boolean(b) => b,
                _ => return Err(Error::runtime("expected boolean for looping")),
            };
            let speed = match spec.get::<Value>("speed")? {
                Value::Nil => 1.0,
                v => checked_f32(&v, "speed")?,
            };
            match anim_ik::spawn_skinned_rig(&SkinnedRigSpec {
                asset_path,
                pos,
                rot,
                scale,
                initial_clip,
                looping,
                speed,
            }) {
                Ok(h) => wrap_anim_ik_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "set_rig_transform",
        lua.create_function(|lua, (handle, pos, rot, scale): (Value, Value, Value, Value)| {
            let h = extract_anim_ik_handle(&handle)?;
            let pos = parse_vec3(&pos, "pos")?;
            let rot = parse_quat(&rot, "rot")?;
            let scale = checked_f32(&scale, "scale")?;
            match anim_ik::set_rig_transform(h, pos, rot, scale) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "play_rig_clip",
        lua.create_function(
            |lua, (handle, clip_name, weight, speed, looping, blend_secs): (Value, LuaString, Value, Value, Value, Value)| {
                let h = extract_anim_ik_handle(&handle)?;
                let weight = checked_f32(&weight, "weight")?;
                let speed = checked_f32(&speed, "speed")?;
                let looping = match looping {
                    Value::Boolean(b) => b,
                    _ => return Err(Error::runtime("expected boolean for looping")),
                };
                let blend_secs = checked_f32(&blend_secs, "blend_secs")?;
                match anim_ik::play_rig_clip(h, &clip_name.to_str()?, weight, speed, looping, blend_secs) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    aik.set(
        "stop_rig_clip",
        lua.create_function(|lua, (handle, clip_name, blend_out_secs): (Value, LuaString, Value)| {
            let h = extract_anim_ik_handle(&handle)?;
            let blend_out_secs = checked_f32(&blend_out_secs, "blend_out_secs")?;
            match anim_ik::stop_rig_clip(h, &clip_name.to_str()?, blend_out_secs) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "set_rig_joint_override",
        lua.create_function(
            |lua, (handle, joint_name, rot_euler_deg, pos_offset, weight): (Value, LuaString, Value, Value, Value)| {
                let h = extract_anim_ik_handle(&handle)?;
                let rot_euler_deg = parse_vec3(&rot_euler_deg, "rot_euler_deg")?;
                let pos_offset = parse_vec3(&pos_offset, "pos_offset")?;
                let weight = checked_f32(&weight, "weight")?;
                match anim_ik::set_rig_joint_override(h, &joint_name.to_str()?, rot_euler_deg, pos_offset, weight) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    aik.set(
        "clear_rig_joint_override",
        lua.create_function(|lua, (handle, joint_name): (Value, LuaString)| {
            let h = extract_anim_ik_handle(&handle)?;
            match anim_ik::clear_rig_joint_override(h, &joint_name.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "destroy_skinned_rig",
        lua.create_function(|lua, handle: Value| {
            let h = extract_anim_ik_handle(&handle)?;
            match anim_ik::destroy_skinned_rig(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "set_ik_target",
        lua.create_function(|lua, (layer, spec): (LuaString, Table)| {
            let subj_tbl: Table = spec.get("subject")?;
            let kind: String = subj_tbl.get("kind")?;
            let subject = match kind.as_str() {
                "actor" => IkSubject::Actor(checked_u32(&subj_tbl.get::<Value>("id")?, "subject.id")?),
                "rig" => IkSubject::Rig(extract_anim_ik_handle(&subj_tbl.get::<Value>("handle")?)?),
                _ => return Err(Error::runtime(format!("unknown ik subject kind {kind:?}"))),
            };
            let solver_str: String = spec.get("solver")?;
            let solver = parse_ik_solver(&solver_str)?;
            let limb_str: String = spec.get("limb")?;
            let limb = parse_ik_limb(&limb_str)?;
            let chain_bones = parse_string_list(&spec.get::<Value>("chain_bones")?, "chain_bones")?;
            let target_pos = parse_vec3(&spec.get::<Value>("target_pos")?, "target_pos")?;
            let pole_vec = match spec.get::<Value>("pole_vec")? {
                Value::Nil => None,
                v => Some(parse_vec3(&v, "pole_vec")?),
            };
            let weight = match spec.get::<Value>("weight")? {
                Value::Nil => 1.0,
                v => checked_f32(&v, "weight")?,
            };
            let iterations = match spec.get::<Value>("iterations")? {
                Value::Nil => 6,
                v => checked_u32(&v, "iterations")?,
            };
            match anim_ik::set_ik_target(
                &layer.to_str()?,
                &IkTargetSpec {
                    subject,
                    solver,
                    limb,
                    chain_bones,
                    target_pos,
                    pole_vec,
                    weight,
                    iterations,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "clear_ik_target",
        lua.create_function(|lua, layer: LuaString| {
            match anim_ik::clear_ik_target(&layer.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "clear_all_ik_targets",
        lua.create_function(|lua, ()| match anim_ik::clear_all_ik_targets() {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;

    aik.set(
        "set_active_ragdoll",
        lua.create_function(|lua, (layer, spec): (LuaString, Table)| {
            let actor = checked_u32(&spec.get::<Value>("actor")?, "actor")?;
            let group_str: String = spec.get("bone_group")?;
            let bone_group = parse_ragdoll_bone_group(&group_str)?;
            let blend_weight = checked_f32(&spec.get::<Value>("blend_weight")?, "blend_weight")?;
            let stiffness = checked_f32(&spec.get::<Value>("stiffness")?, "stiffness")?;
            let damping = checked_f32(&spec.get::<Value>("damping")?, "damping")?;
            let max_angle_deg = checked_f32(&spec.get::<Value>("max_angle_deg")?, "max_angle_deg")?;
            match anim_ik::set_active_ragdoll(
                &layer.to_str()?,
                ActiveRagdollSpec {
                    actor,
                    bone_group,
                    blend_weight,
                    stiffness,
                    damping,
                    max_angle_deg,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    aik.set(
        "impulse_active_ragdoll",
        lua.create_function(
            |lua, (actor, bone_group, impulse, duration_secs): (Value, LuaString, Value, Value)| {
                let actor = checked_u32(&actor, "actor")?;
                let bone_group = parse_ragdoll_bone_group(&bone_group.to_str()?)?;
                let impulse = parse_vec3(&impulse, "impulse")?;
                let duration_secs = checked_f32(&duration_secs, "duration_secs")?;
                match anim_ik::impulse_active_ragdoll(actor, bone_group, impulse, duration_secs) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;

    aik.set(
        "clear_active_ragdoll",
        lua.create_function(|lua, layer: LuaString| {
            match anim_ik::clear_active_ragdoll(&layer.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    let uim = lua.create_table()?;

    uim.set(
        "create_panel",
        lua.create_function(|lua, spec: Table| {
            let panel_key = req_string(&spec, "panel_key")?;
            let title = opt_string(&spec, "title")?.unwrap_or_default();
            let x = checked_f32(&spec.get::<Value>("x")?, "x")?;
            let y = checked_f32(&spec.get::<Value>("y")?, "y")?;
            let w = checked_f32(&spec.get::<Value>("w")?, "w")?;
            let h = checked_f32(&spec.get::<Value>("h")?, "h")?;
            let modal = opt_checked_bool(&spec, "modal", true)?;
            let layout = match opt_string(&spec, "layout")? {
                Some(s) => parse_ui_layout_mode(&s)?,
                None => UiLayoutMode::FlexColumn,
            };
            let grid_columns = match spec.get::<Value>("grid_columns")? {
                Value::Nil => 2,
                v => checked_u32(&v, "grid_columns")?,
            };
            let bg_color = match spec.get::<Value>("bg_color")? {
                Value::Nil => Rgba { r: 0.06, g: 0.07, b: 0.09, a: 0.94 },
                v => parse_rgba(&v, "bg_color")?,
            };
            let border_color = match spec.get::<Value>("border_color")? {
                Value::Nil => Rgba { r: 0.95, g: 0.68, b: 0.22, a: 0.95 },
                v => parse_rgba(&v, "border_color")?,
            };
            let accent_color = match spec.get::<Value>("accent_color")? {
                Value::Nil => Rgba { r: 0.22, g: 0.85, b: 0.95, a: 1.0 },
                v => parse_rgba(&v, "accent_color")?,
            };
            let visible = opt_checked_bool(&spec, "visible", true)?;
            match ui_menus::create_panel(&UiPanelSpec {
                panel_key,
                title,
                x,
                y,
                w,
                h,
                modal,
                layout,
                grid_columns,
                bg_color,
                border_color,
                accent_color,
                visible,
            }) {
                Ok(h) => wrap_ui_menu_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    uim.set(
        "set_panel_visible",
        lua.create_function(|lua, (panel, visible): (Value, Value)| {
            let h = extract_ui_menu_handle(&panel)?;
            let visible = checked_bool(&visible, "visible")?;
            match ui_menus::set_panel_visible(h, visible) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    uim.set(
        "upsert_widget",
        lua.create_function(|lua, (panel, w): (Value, Table)| {
            let h = extract_ui_menu_handle(&panel)?;
            let widget_id = req_string(&w, "widget_id")?;
            let kind_str = req_string(&w, "kind")?;
            let parent_tab = match w.get::<Value>("parent_tab")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "parent_tab")?),
            };
            let order = match w.get::<Value>("order")? {
                Value::Nil => 0,
                v => checked_i32(&v, "order")?,
            };
            let grid_span = match w.get::<Value>("grid_span")? {
                Value::Nil => 1,
                v => checked_u32(&v, "grid_span")?,
            };
            let kind = match kind_str.as_str() {
                "label" => {
                    let text = req_string(&w, "text")?;
                    let font_size = match w.get::<Value>("font_size")? {
                        Value::Nil => 15.0,
                        v => checked_f32(&v, "font_size")?,
                    };
                    let color = match w.get::<Value>("color")? {
                        Value::Nil => Rgba { r: 0.95, g: 0.95, b: 0.92, a: 1.0 },
                        v => parse_rgba(&v, "color")?,
                    };
                    let align = match opt_string(&w, "align")? {
                        Some(a) => parse_text_align(&a)?,
                        None => TextAlign::Left,
                    };
                    UiWidgetKind::Label(UiLabelSpec { text, font_size, color, align })
                }
                "tabs" => {
                    let labels = parse_string_list(&w.get::<Value>("labels")?, "labels")?;
                    let active_index = match w.get::<Value>("active_index")? {
                        Value::Nil => 0,
                        v => checked_u32(&v, "active_index")?,
                    };
                    UiWidgetKind::Tabs(UiTabsSpec { labels, active_index })
                }
                "button" => {
                    let label = req_string(&w, "label")?;
                    let enabled = opt_checked_bool(&w, "enabled", true)?;
                    let accent = opt_checked_bool(&w, "accent", false)?;
                    UiWidgetKind::Button(UiButtonSpec { label, enabled, accent })
                }
                "slider" => {
                    let label = opt_string(&w, "label")?.unwrap_or_default();
                    let min = checked_f32(&w.get::<Value>("min")?, "min")?;
                    let max = checked_f32(&w.get::<Value>("max")?, "max")?;
                    let step = match w.get::<Value>("step")? {
                        Value::Nil => 1.0,
                        v => checked_f32(&v, "step")?,
                    };
                    let value = checked_f32(&w.get::<Value>("value")?, "value")?;
                    UiWidgetKind::Slider(UiSliderSpec { label, min, max, step, value })
                }
                "toggle" => {
                    let label = opt_string(&w, "label")?.unwrap_or_default();
                    let checked = checked_bool(&w.get::<Value>("checked")?, "checked")?;
                    UiWidgetKind::Toggle(UiToggleSpec { label, checked })
                }
                "text-input" => {
                    let label = opt_string(&w, "label")?.unwrap_or_default();
                    let placeholder = opt_string(&w, "placeholder")?.unwrap_or_default();
                    let text = opt_string(&w, "text")?.unwrap_or_default();
                    let max_len = match w.get::<Value>("max_len")? {
                        Value::Nil => 64,
                        v => checked_u32(&v, "max_len")?,
                    };
                    UiWidgetKind::TextInput(UiTextInputSpec { label, placeholder, text, max_len })
                }
                "scroll-list" => {
                    let items_val = w.get::<Value>("items")?;
                    let mut items = Vec::new();
                    if let Value::Table(tbl) = items_val {
                        for elem in tbl.sequence_values::<Value>() {
                            let Value::Table(it) = elem? else {
                                return Err(Error::runtime("expected table element in items"));
                            };
                            items.push(UiListItem {
                                id: req_string(&it, "id")?,
                                label: req_string(&it, "label")?,
                                sublabel: opt_string(&it, "sublabel")?,
                                badge: opt_string(&it, "badge")?,
                            });
                        }
                    } else if !matches!(items_val, Value::Nil) {
                        return Err(Error::runtime("expected array table for items"));
                    }
                    let selected_id = opt_string(&w, "selected_id")?;
                    let max_height_px = match w.get::<Value>("max_height_px")? {
                        Value::Nil => 180.0,
                        v => checked_f32(&v, "max_height_px")?,
                    };
                    UiWidgetKind::ScrollList(UiScrollListSpec { items, selected_id, max_height_px })
                }
                "inventory-grid" => {
                    let cols = checked_u32(&w.get::<Value>("cols")?, "cols")?;
                    let rows = checked_u32(&w.get::<Value>("rows")?, "rows")?;
                    let slots = parse_ui_grid_slots(&w.get::<Value>("slots")?, "slots")?;
                    UiWidgetKind::InventoryGrid(UiInventoryGridSpec { cols, rows, slots })
                }
                "preview-3d" | "preview3d" => {
                    let asset_path = req_string(&w, "asset_path")?;
                    let width_px = match w.get::<Value>("width_px")? {
                        Value::Nil => 256,
                        v => checked_u32(&v, "width_px")?,
                    };
                    let height_px = match w.get::<Value>("height_px")? {
                        Value::Nil => 256,
                        v => checked_u32(&v, "height_px")?,
                    };
                    let yaw_deg = match w.get::<Value>("yaw_deg")? {
                        Value::Nil => 25.0,
                        v => checked_f32(&v, "yaw_deg")?,
                    };
                    let pitch_deg = match w.get::<Value>("pitch_deg")? {
                        Value::Nil => 12.0,
                        v => checked_f32(&v, "pitch_deg")?,
                    };
                    let zoom = match w.get::<Value>("zoom")? {
                        Value::Nil => 1.0,
                        v => checked_f32(&v, "zoom")?,
                    };
                    let auto_spin_deg_per_sec = match w.get::<Value>("auto_spin_deg_per_sec")? {
                        Value::Nil => 35.0,
                        v => checked_f32(&v, "auto_spin_deg_per_sec")?,
                    };
                    let bg_color = match w.get::<Value>("bg_color")? {
                        Value::Nil => Rgba { r: 0.04, g: 0.06, b: 0.09, a: 1.0 },
                        v => parse_rgba(&v, "bg_color")?,
                    };
                    UiWidgetKind::Preview3d(UiPreview3dSpec {
                        asset_path,
                        width_px,
                        height_px,
                        yaw_deg,
                        pitch_deg,
                        zoom,
                        auto_spin_deg_per_sec,
                        bg_color,
                    })
                }
                other => return Err(Error::runtime(format!("unknown ui widget kind {other:?}"))),
            };
            match ui_menus::upsert_widget(
                h,
                &UiWidgetSpec {
                    widget_id,
                    kind,
                    parent_tab,
                    order,
                    grid_span,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    uim.set(
        "remove_widget",
        lua.create_function(|lua, (panel, widget_id): (Value, LuaString)| {
            let h = extract_ui_menu_handle(&panel)?;
            match ui_menus::remove_widget(h, &widget_id.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    uim.set(
        "set_widget_value",
        lua.create_function(|lua, (panel, widget_id, val): (Value, LuaString, Table)| {
            let h = extract_ui_menu_handle(&panel)?;
            let kind = req_string(&val, "kind")?;
            let wv = match kind.as_str() {
                "text" => UiWidgetValue::Text(req_string(&val, "value")?),
                "slider" => UiWidgetValue::Slider(checked_f32(&val.get::<Value>("value")?, "value")?),
                "toggle" => UiWidgetValue::Toggle(checked_bool(&val.get::<Value>("value")?, "value")?),
                "active-tab" => {
                    UiWidgetValue::ActiveTab(checked_u32(&val.get::<Value>("value")?, "value")?)
                }
                "list-selection" => UiWidgetValue::ListSelection(opt_string(&val, "value")?),
                "grid-slots" => {
                    UiWidgetValue::GridSlots(parse_ui_grid_slots(&val.get::<Value>("slots")?, "slots")?)
                }
                "preview-angles" => UiWidgetValue::PreviewAngles(UiPreviewAngles {
                    yaw_deg: checked_f32(&val.get::<Value>("yaw_deg")?, "yaw_deg")?,
                    pitch_deg: checked_f32(&val.get::<Value>("pitch_deg")?, "pitch_deg")?,
                    zoom: checked_f32(&val.get::<Value>("zoom")?, "zoom")?,
                }),
                other => return Err(Error::runtime(format!("unknown ui widget value kind {other:?}"))),
            };
            match ui_menus::set_widget_value(h, &widget_id.to_str()?, &wv) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    uim.set(
        "destroy_panel",
        lua.create_function(|lua, panel: Value| {
            let h = extract_ui_menu_handle(&panel)?;
            match ui_menus::destroy_panel(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    let wsim = lua.create_table()?;
    wsim.set(
        "register_sim_agent",
        lua.create_function(|lua, spec: Table| {
            let agent_key = req_string(&spec, "agent_key")?;
            let kind = parse_sim_agent_kind(&req_string(&spec, "kind")?)?;
            let world_id = match spec.get::<Value>("world_id")? {
                Value::Nil => 0,
                v => checked_u32(&v, "world_id")?,
            };
            let pos = parse_vec3(&spec.get::<Value>("pos")?, "pos")?;
            let route = parse_vec3_list(&spec.get::<Value>("route")?, "route")?;
            let speed = match spec.get::<Value>("speed")? {
                Value::Nil => 0.0,
                v => checked_f32(&v, "speed")?,
            };
            let stream_in_radius = match spec.get::<Value>("stream_in_radius")? {
                Value::Nil => 2048.0,
                v => checked_f32(&v, "stream_in_radius")?,
            };
            let stream_out_radius = match spec.get::<Value>("stream_out_radius")? {
                Value::Nil => stream_in_radius + 512.0,
                v => checked_f32(&v, "stream_out_radius")?,
            };
            let tick_interval_secs = match spec.get::<Value>("tick_interval_secs")? {
                Value::Nil => 1.0,
                v => checked_f32(&v, "tick_interval_secs")?,
            };
            let faction_id = match spec.get::<Value>("faction_id")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "faction_id")?),
            };
            let actor_form = match spec.get::<Value>("actor_form")? {
                Value::Nil => None,
                v => Some(checked_u32(&v, "actor_form")?),
            };
            let payload = match spec.get::<Value>("payload")? {
                Value::Nil => Vec::new(),
                Value::String(s) => s.as_bytes().to_vec(),
                _ => return Err(Error::runtime("expected string bytes for payload")),
            };
            match world_sim::register_sim_agent(&SimAgentSpec {
                agent_key,
                kind,
                world_id,
                pos,
                route,
                speed,
                stream_in_radius,
                stream_out_radius,
                tick_interval_secs,
                faction_id,
                actor_form,
                payload,
            }) {
                Ok(h) => wrap_world_sim_handle(lua, h),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wsim.set(
        "update_sim_agent",
        lua.create_function(|lua, (handle, patch): (Value, Table)| {
            let h = extract_world_sim_handle(&handle)?;
            let pos = match patch.get::<Value>("pos")? {
                Value::Nil => None,
                v => Some(parse_vec3(&v, "pos")?),
            };
            let route = match patch.get::<Value>("route")? {
                Value::Nil => None,
                v => Some(parse_vec3_list(&v, "route")?),
            };
            let speed = match patch.get::<Value>("speed")? {
                Value::Nil => None,
                v => Some(checked_f32(&v, "speed")?),
            };
            let payload = match patch.get::<Value>("payload")? {
                Value::Nil => None,
                Value::String(s) => Some(s.as_bytes().to_vec()),
                _ => return Err(Error::runtime("expected string bytes for payload")),
            };
            match world_sim::update_sim_agent(
                h,
                pos,
                route.as_deref(),
                speed,
                payload.as_deref(),
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wsim.set(
        "get_sim_agent",
        lua.create_function(|lua, handle: Value| {
            let h = extract_world_sim_handle(&handle)?;
            match world_sim::get_sim_agent(h) {
                Some(snap) => Ok(Value::Table(sim_agent_snapshot_table(lua, &snap)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    wsim.set(
        "list_sim_agents",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            for (i, snap) in world_sim::list_sim_agents().iter().enumerate() {
                out.set(i + 1, sim_agent_snapshot_table(lua, snap)?)?;
            }
            Ok(out)
        })?,
    )?;

    wsim.set(
        "unregister_sim_agent",
        lua.create_function(|lua, handle: Value| {
            let h = extract_world_sim_handle(&handle)?;
            match world_sim::unregister_sim_agent(h) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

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
            let preset = parse_reverb_preset(&req_string(&spec, "preset")?)?;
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
            match world_sim::set_reverb_zone(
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
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wsim.set(
        "clear_reverb_zone",
        lua.create_function(|lua, layer: LuaString| {
            match world_sim::clear_reverb_zone(&layer.to_str()?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;

    wsim.set(
        "clear_all_reverb_zones",
        lua.create_function(|lua, ()| match world_sim::clear_all_reverb_zones() {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;

    wsim.set(
        "get_active_reverb_zone",
        lua.create_function(|lua, ()| match world_sim::get_active_reverb_zone() {
            Some(info) => Ok(Value::Table(active_reverb_table(lua, &info)?)),
            None => Ok(Value::Nil),
        })?,
    )?;

    let globals = lua.globals();
    globals.set("coop_net", coop)?;
    globals.set("world_builder", wb)?;
    globals.set("render_fx", rfx)?;
    globals.set("mod_interop", interop)?;
    globals.set("anim_ik", aik)?;
    globals.set("ui_menus", uim)?;
    globals.set("world_sim", wsim)?;
    globals.set("events_v03", ev)?;
    Ok(())
}
