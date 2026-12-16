//! Code-mod API 0.3 Pillar 8 (Phase 3H) domain types, validation, budgets,
//! and host-bridge traits: Off-Screen World Simulation (`A-Life`) and Spatial
//! Acoustic Reverb/Occlusion Zones (`world-sim` / `world.sim`).

use crate::modifiers::{LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::phase2a::validate_vec3;
use crate::ScopeEvent;

/// Hard per-mod and global quotas for A-Life sim agents and reverb zones.
pub const MAX_SIM_AGENTS_PER_MOD: usize = 64;
pub const MAX_GLOBAL_SIM_AGENTS: usize = 256;
pub const MAX_REVERB_ZONES_PER_MOD: usize = 32;
pub const MAX_GLOBAL_REVERB_ZONES: usize = 64;

/// Validation bounds for `SimAgentSpec`.
pub const MAX_AGENT_KEY_BYTES: usize = 64;
pub const MAX_ROUTE_WAYPOINTS: usize = 32;
pub const MIN_AGENT_SPEED: f32 = 0.0;
pub const MAX_AGENT_SPEED: f32 = 2000.0;
pub const MIN_STREAM_IN_RADIUS: f32 = 256.0;
pub const MAX_STREAM_IN_RADIUS: f32 = 16384.0;
pub const MIN_STREAM_HYSTERESIS: f32 = 128.0;
pub const MAX_STREAM_OUT_RADIUS: f32 = 20480.0;
pub const MIN_TICK_INTERVAL_SECS: f32 = 0.1;
pub const MAX_TICK_INTERVAL_SECS: f32 = 60.0;
pub const MAX_SIM_PAYLOAD_BYTES: usize = 2048;

/// Validation bounds for `ReverbZoneSpec`.
pub const MIN_REVERB_HALF_EXTENT: f32 = 16.0;
pub const MAX_REVERB_HALF_EXTENT: f32 = 16384.0;
pub const MIN_REVERB_WET_SCALE: f32 = 0.0;
pub const MAX_REVERB_WET_SCALE: f32 = 2.0;
pub const MIN_REVERB_OCCLUSION_BOOST: f32 = 0.0;
pub const MAX_REVERB_OCCLUSION_BOOST: f32 = 1.0;
pub const MIN_REVERB_FADE_DISTANCE: f32 = 0.0;
pub const MAX_REVERB_FADE_DISTANCE: f32 = 1024.0;

/// Layer target prefix in `ScopeState` so clearing a reverb zone layer never
/// touches same-named layers in other subsystems.
pub const REVERB_LAYER_TARGET_PREFIX: &str = "world_sim.reverb";

/// Category of an off-screen A-Life simulation agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SimAgentKind {
    Caravan,
    Squad,
    Creature,
    Vehicle,
    EconomyNode,
}

impl SimAgentKind {
    pub const ALL: [Self; 5] = [
        Self::Caravan,
        Self::Squad,
        Self::Creature,
        Self::Vehicle,
        Self::EconomyNode,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Caravan => "caravan",
            Self::Squad => "squad",
            Self::Creature => "creature",
            Self::Vehicle => "vehicle",
            Self::EconomyNode => "economy-node",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Streaming lifecycle state of an A-Life simulation agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SimAgentState {
    VirtualOffscreen,
    MaterializedOnline,
}

impl SimAgentState {
    pub const fn name(self) -> &'static str {
        match self {
            Self::VirtualOffscreen => "virtual-offscreen",
            Self::MaterializedOnline => "materialized-online",
        }
    }
}

/// Specification for registering an off-screen A-Life simulation agent.
#[derive(Clone, Debug, PartialEq)]
pub struct SimAgentSpec {
    pub agent_key: String,
    pub kind: SimAgentKind,
    pub world_id: u32,
    pub pos: [f32; 3],
    pub route: Vec<[f32; 3]>,
    pub speed: f32,
    pub stream_in_radius: f32,
    pub stream_out_radius: f32,
    pub tick_interval_secs: f32,
    pub faction_id: Option<u32>,
    pub actor_form: Option<u32>,
    pub payload: Vec<u8>,
}

/// Live snapshot of a registered A-Life simulation agent.
#[derive(Clone, Debug, PartialEq)]
pub struct SimAgentSnapshot {
    pub token: HandleToken,
    pub agent_key: String,
    pub kind: SimAgentKind,
    pub state: SimAgentState,
    pub world_id: u32,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub waypoint_index: u32,
    pub materialized_ref: Option<u32>,
    pub payload: Vec<u8>,
}

/// Event kind for A-Life simulation agent notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SimAgentEventKind {
    Tick,
    Materialized,
    Dematerialized,
}

/// Event payload routed strictly to the owning mod via `events-v03`.
#[derive(Clone, Debug, PartialEq)]
pub struct SimAgentEvent {
    pub target_mod_id: String,
    pub event_kind: SimAgentEventKind,
    pub token: HandleToken,
    pub agent_key: String,
    pub kind: SimAgentKind,
    pub state: SimAgentState,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub waypoint_index: u32,
    pub materialized_ref: Option<u32>,
    pub payload: Vec<u8>,
}

/// Shape of a spatial acoustic reverb/occlusion zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReverbZoneShape {
    Box,
    Sphere,
}

impl ReverbZoneShape {
    pub const ALL: [Self; 2] = [Self::Box, Self::Sphere];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Sphere => "sphere",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// Acoustic reverb preset mapped onto `nvf_play::reverb::PRESETS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReverbPreset {
    None,
    Cave,
    Canyon,
    MetalVault,
    StoneCorridor,
    SewerPipe,
    Auditorium,
    Hangar,
    Underwater,
    Mountains,
    City,
    SmallRoom,
    LargeRoom,
}

impl ReverbPreset {
    pub const ALL: [Self; 13] = [
        Self::None,
        Self::Cave,
        Self::Canyon,
        Self::MetalVault,
        Self::StoneCorridor,
        Self::SewerPipe,
        Self::Auditorium,
        Self::Hangar,
        Self::Underwater,
        Self::Mountains,
        Self::City,
        Self::SmallRoom,
        Self::LargeRoom,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Cave => "cave",
            Self::Canyon => "canyon",
            Self::MetalVault => "metal-vault",
            Self::StoneCorridor => "stone-corridor",
            Self::SewerPipe => "sewer-pipe",
            Self::Auditorium => "auditorium",
            Self::Hangar => "hangar",
            Self::Underwater => "underwater",
            Self::Mountains => "mountains",
            Self::City => "city",
            Self::SmallRoom => "small-room",
            Self::LargeRoom => "large-room",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Corresponding I3DL2 preset name in `nvf_play::reverb::PRESETS` (`None` for dry).
    pub const fn aspc_preset_name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Cave => Some("Cave"),
            Self::Canyon => Some("Quarry"),
            Self::MetalVault => Some("Plate"),
            Self::StoneCorridor => Some("Stone Corridor"),
            Self::SewerPipe => Some("Sewerpipe"),
            Self::Auditorium => Some("Auditorium"),
            Self::Hangar => Some("Hangar"),
            Self::Underwater => Some("Underwater"),
            Self::Mountains => Some("Mountains"),
            Self::City => Some("City"),
            Self::SmallRoom => Some("Small Room"),
            Self::LargeRoom => Some("Large Room"),
        }
    }
}

/// Maximum `set-listener-override` fade time in ms.
pub const MAX_LISTENER_OVERRIDE_FADE_MS: u32 = 5_000;

/// Owned 12-field DirectSound I3DL2 reverb preset parameters (`world-sim` & `audio-live`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbPresetParams {
    pub room: i32,
    pub room_hf: i32,
    pub room_rolloff: f32,
    pub decay_time: f32,
    pub decay_hf_ratio: f32,
    pub reflections: i32,
    pub reflections_delay: f32,
    pub reverb: i32,
    pub reverb_delay: f32,
    pub diffusion: f32,
    pub density: f32,
    pub hf_reference: f32,
}

impl Default for ReverbPresetParams {
    fn default() -> Self {
        Self {
            room: -1000,
            room_hf: -100,
            room_rolloff: 0.0,
            decay_time: 1.49,
            decay_hf_ratio: 0.83,
            reflections: -2602,
            reflections_delay: 0.007,
            reverb: 200,
            reverb_delay: 0.011,
            diffusion: 100.0,
            density: 100.0,
            hf_reference: 5000.0,
        }
    }
}

impl ReverbPresetParams {
    /// Strictly clamp all 12 I3DL2 fields into DirectSound safe bounds (converting
    /// NaN/±Inf to safe defaults before clamping).
    pub fn clamped(self) -> Self {
        let cf = |v: f32, def: f32, min: f32, max: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                def
            }
        };
        Self {
            room: self.room.clamp(-10_000, 0),
            room_hf: self.room_hf.clamp(-10_000, 0),
            room_rolloff: cf(self.room_rolloff, 0.0, 0.0, 10.0),
            decay_time: cf(self.decay_time, 1.49, 0.1, 20.0),
            decay_hf_ratio: cf(self.decay_hf_ratio, 0.83, 0.1, 2.0),
            reflections: self.reflections.clamp(-10_000, 1_000),
            reflections_delay: cf(self.reflections_delay, 0.007, 0.0, 0.3),
            reverb: self.reverb.clamp(-10_000, 2_000),
            reverb_delay: cf(self.reverb_delay, 0.011, 0.0, 0.1),
            diffusion: cf(self.diffusion, 100.0, 0.0, 100.0),
            density: cf(self.density, 100.0, 0.0, 100.0),
            hf_reference: cf(self.hf_reference, 5000.0, 20.0, 20_000.0),
        }
    }
}

/// Named built-in preset or custom validated 12-field I3DL2 preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReverbPresetChoice {
    Named(ReverbPreset),
    Custom(ReverbPresetParams),
}

/// Specification for a spatial acoustic reverb & occlusion zone.
#[derive(Clone, Debug, PartialEq)]
pub struct ReverbZoneSpec {
    pub world_id: u32,
    pub cell_id: Option<u32>,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub shape: ReverbZoneShape,
    pub preset: ReverbPreset,
    /// Optional custom 12-field I3DL2 preset (takes precedence over `preset` when `Some`).
    pub custom_preset: Option<ReverbPresetParams>,
    pub wet_scale: f32,
    pub occlusion_boost: f32,
    pub priority: i32,
    pub fade_distance: f32,
}

/// Currently winning active mod reverb zone at the listener position.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveReverbInfo {
    pub mod_id: String,
    pub layer: String,
    pub preset: ReverbPreset,
    pub wet_scale: f32,
    pub occlusion_boost: f32,
    pub blend_factor: f32,
}

/// Committed Phase 3H command emitted by a guest call transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3hCommand {
    RegisterSimAgent {
        token: HandleToken,
        spec: SimAgentSpec,
    },
    UpdateSimAgent {
        token: HandleToken,
        pos: Option<[f32; 3]>,
        route: Option<Vec<[f32; 3]>>,
        speed: Option<f32>,
        payload: Option<Vec<u8>>,
    },
    UnregisterSimAgent {
        token: HandleToken,
    },
    SetReverbZone {
        layer: LayerName,
        spec: ReverbZoneSpec,
    },
    ClearReverbZone {
        layer: LayerName,
    },
    ClearAllReverbZones,
    SetListenerOverride {
        preset: Option<ReverbPresetParams>,
        fade_ms: u32,
    },
}

/// Action delivered to [`Phase3hHost`] in exact chronological order.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3hAction {
    Command {
        owner: OwnerScope,
        command: Phase3hCommand,
    },
    Scope(ScopeEvent),
}

/// Engine-side host trait for API 0.3 Pillar 8 (`world-sim`).
pub trait Phase3hHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase3hAction]);

    /// Read a single agent snapshot owned by `owner`.
    fn get_sim_agent(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<SimAgentSnapshot> {
        None
    }

    /// List all agents owned by `owner` in deterministic sorted order.
    fn list_sim_agents(&self, _owner: &OwnerScope) -> Vec<SimAgentSnapshot> {
        Vec::new()
    }

    /// Read the currently active mod reverb zone at the listener position.
    fn get_active_reverb_zone(&self) -> Option<ActiveReverbInfo> {
        None
    }

    /// Inspect the effective reverb preset at any world point `pos`.
    fn preset_at(&self, _pos: [f32; 3]) -> Option<ReverbPresetParams> {
        None
    }

    /// Clear any listener reverb override owned by `mod_id` (e.g., on audio fault/overrun).
    fn clear_listener_override_for_mod(&self, _mod_id: &str) {}

    /// Drain pending A-Life simulation events produced by the engine.
    fn drain_events(&self) -> Vec<SimAgentEvent> {
        Vec::new()
    }

    /// Drain handles finished/reclaimed on the engine side.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

/// No-op host used when the engine bridge is not attached (e.g. offline tests).
#[derive(Default)]
pub struct NullPhase3hHost;

impl Phase3hHost for NullPhase3hHost {
    fn apply_actions(&self, _actions: &[Phase3hAction]) {}
}

/// Validate an ASCII `agent-key` (`1..=64` printable non-whitespace ASCII bytes).
pub fn validate_agent_key(key: &str) -> Result<String, String> {
    if key.is_empty() || key.len() > MAX_AGENT_KEY_BYTES {
        return Err(format!(
            "agent-key length must be 1..={MAX_AGENT_KEY_BYTES} bytes, got {}",
            key.len()
        ));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b.is_ascii_whitespace())
    {
        return Err("agent-key must contain only printable non-whitespace ASCII".into());
    }
    Ok(key.to_string())
}

/// Validate a route list (`<= 32` finite vec3s).
pub fn validate_route(route: &[[f32; 3]]) -> Result<Vec<[f32; 3]>, String> {
    if route.len() > MAX_ROUTE_WAYPOINTS {
        return Err(format!(
            "route length {} exceeds limit of {MAX_ROUTE_WAYPOINTS} waypoints",
            route.len()
        ));
    }
    let mut out = Vec::with_capacity(route.len());
    for (idx, pt) in route.iter().enumerate() {
        validate_vec3(*pt, &format!("route[{idx}]"))?;
        out.push(*pt);
    }
    Ok(out)
}

/// Validate agent speed (`0.0..=2000.0`).
pub fn validate_speed(speed: f32) -> Result<f32, String> {
    if !speed.is_finite() || !(MIN_AGENT_SPEED..=MAX_AGENT_SPEED).contains(&speed) {
        return Err(format!(
            "speed must be finite in {MIN_AGENT_SPEED}..={MAX_AGENT_SPEED}, got {speed}"
        ));
    }
    Ok(speed)
}

/// Validate agent payload (`<= 2048` bytes).
pub fn validate_payload(payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.len() > MAX_SIM_PAYLOAD_BYTES {
        return Err(format!(
            "payload length {} exceeds limit of {MAX_SIM_PAYLOAD_BYTES} bytes",
            payload.len()
        ));
    }
    Ok(payload.to_vec())
}

/// Validate a complete [`SimAgentSpec`].
pub fn validate_sim_agent_spec(spec: &SimAgentSpec) -> Result<SimAgentSpec, String> {
    let agent_key = validate_agent_key(&spec.agent_key)?;
    validate_vec3(spec.pos, "pos")?;
    let pos = spec.pos;
    let route = validate_route(&spec.route)?;
    let speed = validate_speed(spec.speed)?;
    if !spec.stream_in_radius.is_finite()
        || !(MIN_STREAM_IN_RADIUS..=MAX_STREAM_IN_RADIUS).contains(&spec.stream_in_radius)
    {
        return Err(format!(
            "stream-in-radius must be finite in {MIN_STREAM_IN_RADIUS}..={MAX_STREAM_IN_RADIUS}, got {}",
            spec.stream_in_radius
        ));
    }
    let min_out = spec.stream_in_radius + MIN_STREAM_HYSTERESIS;
    if !spec.stream_out_radius.is_finite()
        || spec.stream_out_radius < min_out
        || spec.stream_out_radius > MAX_STREAM_OUT_RADIUS
    {
        return Err(format!(
            "stream-out-radius must be finite in {min_out}..={MAX_STREAM_OUT_RADIUS} (stream-in + {MIN_STREAM_HYSTERESIS} hysteresis), got {}",
            spec.stream_out_radius
        ));
    }
    if !spec.tick_interval_secs.is_finite()
        || !(MIN_TICK_INTERVAL_SECS..=MAX_TICK_INTERVAL_SECS).contains(&spec.tick_interval_secs)
    {
        return Err(format!(
            "tick-interval-secs must be finite in {MIN_TICK_INTERVAL_SECS}..={MAX_TICK_INTERVAL_SECS}, got {}",
            spec.tick_interval_secs
        ));
    }
    let payload = validate_payload(&spec.payload)?;
    Ok(SimAgentSpec {
        agent_key,
        kind: spec.kind,
        world_id: spec.world_id,
        pos,
        route,
        speed,
        stream_in_radius: spec.stream_in_radius,
        stream_out_radius: spec.stream_out_radius,
        tick_interval_secs: spec.tick_interval_secs,
        faction_id: spec.faction_id,
        actor_form: spec.actor_form,
        payload,
    })
}

/// Validate a complete [`ReverbZoneSpec`].
pub fn validate_reverb_zone_spec(spec: &ReverbZoneSpec) -> Result<ReverbZoneSpec, String> {
    validate_vec3(spec.center, "center")?;
    validate_vec3(spec.half_extents, "half-extents")?;
    let center = spec.center;
    let half_extents = spec.half_extents;
    for (axis, v) in ["x", "y", "z"].into_iter().zip(half_extents) {
        if !(MIN_REVERB_HALF_EXTENT..=MAX_REVERB_HALF_EXTENT).contains(&v) {
            return Err(format!(
                "half-extents.{axis} must be in {MIN_REVERB_HALF_EXTENT}..={MAX_REVERB_HALF_EXTENT}, got {v}"
            ));
        }
    }
    if !spec.wet_scale.is_finite()
        || !(MIN_REVERB_WET_SCALE..=MAX_REVERB_WET_SCALE).contains(&spec.wet_scale)
    {
        return Err(format!(
            "wet-scale must be finite in {MIN_REVERB_WET_SCALE}..={MAX_REVERB_WET_SCALE}, got {}",
            spec.wet_scale
        ));
    }
    if !spec.occlusion_boost.is_finite()
        || !(MIN_REVERB_OCCLUSION_BOOST..=MAX_REVERB_OCCLUSION_BOOST)
            .contains(&spec.occlusion_boost)
    {
        return Err(format!(
            "occlusion-boost must be finite in {MIN_REVERB_OCCLUSION_BOOST}..={MAX_REVERB_OCCLUSION_BOOST}, got {}",
            spec.occlusion_boost
        ));
    }
    if !spec.fade_distance.is_finite()
        || !(MIN_REVERB_FADE_DISTANCE..=MAX_REVERB_FADE_DISTANCE).contains(&spec.fade_distance)
    {
        return Err(format!(
            "fade-distance must be finite in {MIN_REVERB_FADE_DISTANCE}..={MAX_REVERB_FADE_DISTANCE}, got {}",
            spec.fade_distance
        ));
    }
    Ok(ReverbZoneSpec {
        world_id: spec.world_id,
        cell_id: spec.cell_id,
        center,
        half_extents,
        shape: spec.shape,
        preset: spec.preset,
        custom_preset: spec.custom_preset.map(ReverbPresetParams::clamped),
        wet_scale: spec.wet_scale,
        occlusion_boost: spec.occlusion_boost,
        priority: spec.priority,
        fade_distance: spec.fade_distance,
    })
}

/// Validate a custom 12-field [`ReverbPresetParams`] (rejects NaN/Inf, clamps to DirectSound bounds).
pub fn validate_reverb_preset_params(p: &ReverbPresetParams) -> Result<ReverbPresetParams, String> {
    let floats = [
        ("room-rolloff", p.room_rolloff),
        ("decay-time", p.decay_time),
        ("decay-hf-ratio", p.decay_hf_ratio),
        ("reflections-delay", p.reflections_delay),
        ("reverb-delay", p.reverb_delay),
        ("diffusion", p.diffusion),
        ("density", p.density),
        ("hf-reference", p.hf_reference),
    ];
    for (name, val) in floats {
        if !val.is_finite() {
            return Err(format!("reverb preset {name} must be finite, got {val}"));
        }
    }
    Ok(p.clamped())
}
