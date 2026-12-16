//! Code Mods 0.3 Pillar 8 (`world-sim` / `world.sim`) engine bridge (`nvf-play`).
//!
//! Thread-safe `Arc<Mutex<Inner>>` bridge between `fnv-codemod`'s `Phase3hHost`
//! and `engine/nvforever`'s `CodemodWorldSimPlugin`:
//! - Runs deterministic off-screen A-Life simulation stepping along waypoint routes
//!   even in unloaded exterior cells miles away from the player.
//! - Enforces streaming hysteresis (`stream-in-radius` / `stream-out-radius`) and
//!   per-frame / per-mod tick event budgets.
//! - Evaluates spatial acoustic reverb/occlusion zones (box & sphere containment,
//!   smooth `fade-distance` blending, deterministic `(priority DESC, mod_id ASC, layer ASC)`
//!   tie-breaking) and feeds `RoomReverb` + `SoundCover`.
//! - Retires every agent and reverb zone cleanly on `HandlesReleased`, `LayersCleared`,
//!   and `OwnerRetired`.

use bevy::prelude::Resource;
pub use fnv_codemod;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase3h::{
    ActiveReverbInfo, Phase3hAction, Phase3hCommand, Phase3hHost, ReverbPreset,
    ReverbPresetParams, ReverbZoneShape, ReverbZoneSpec, SimAgentEvent, SimAgentEventKind,
    SimAgentSnapshot, SimAgentSpec, SimAgentState, REVERB_LAYER_TARGET_PREFIX,
};
use fnv_codemod::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Maximum dt per simulation step (clamped to prevent huge jumps after stalls).
pub const MAX_SIM_STEP_DT: f32 = 0.25;
/// Per-mod tick event budget per frame so 64 agents cannot flood a single frame.
pub const MAX_SIM_TICK_EVENTS_PER_MOD_PER_FRAME: usize = 16;
/// Global tick event budget per frame across all mods.
pub const MAX_SIM_TICK_EVENTS_GLOBAL_PER_FRAME: usize = 64;

/// Engine-side visual/world operation drained each frame by `codemod_world_sim.rs`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3hEngineOp {
    MaterializeAgent {
        owner: OwnerScope,
        token: HandleToken,
        spec: SimAgentSpec,
        pos: [f32; 3],
        yaw: f32,
    },
    UpdateMaterializedAgent {
        owner: OwnerScope,
        token: HandleToken,
        pos: [f32; 3],
        yaw: f32,
    },
    DematerializeAgent {
        owner: OwnerScope,
        token: HandleToken,
    },
    RetireOwner {
        owner: OwnerScope,
    },
}

#[derive(Clone, Debug)]
struct SimAgentRuntime {
    owner: OwnerScope,
    token: HandleToken,
    spec: SimAgentSpec,
    state: SimAgentState,
    pos: [f32; 3],
    yaw: f32,
    waypoint_index: u32,
    materialized_ref: Option<u32>,
    tick_accum: f32,
}

impl SimAgentRuntime {
    fn snapshot(&self) -> SimAgentSnapshot {
        SimAgentSnapshot {
            token: self.token,
            agent_key: self.spec.agent_key.clone(),
            kind: self.spec.kind,
            state: self.state,
            world_id: self.spec.world_id,
            pos: self.pos,
            yaw: self.yaw,
            waypoint_index: self.waypoint_index,
            materialized_ref: self.materialized_ref,
            payload: self.spec.payload.clone(),
        }
    }

    fn event(&self, event_kind: SimAgentEventKind) -> SimAgentEvent {
        SimAgentEvent {
            target_mod_id: self.owner.mod_id.to_string(),
            event_kind,
            token: self.token,
            agent_key: self.spec.agent_key.clone(),
            kind: self.spec.kind,
            state: self.state,
            pos: self.pos,
            yaw: self.yaw,
            waypoint_index: self.waypoint_index,
            materialized_ref: self.materialized_ref,
            payload: self.spec.payload.clone(),
        }
    }
}

#[derive(Default)]
struct Inner {
    agents: BTreeMap<(OwnerScope, HandleToken), SimAgentRuntime>,
    reverb_zones: BTreeMap<(OwnerScope, String), ReverbZoneSpec>,
    /// Per-owner live listener reverb overrides (`set-listener-override`), auto-cleared on retire.
    listener_overrides: BTreeMap<OwnerScope, (ReverbPresetParams, u32)>,
    /// Owner and duration of the fade requested when the last listener override was cleared.
    listener_clear: Option<(OwnerScope, u32)>,
    /// Current listener world/cell + vanilla acoustic-space preset params for `preset-at`.
    vanilla_space: (u32, Option<u32>, Option<ReverbPresetParams>),
    active_reverb: Option<ActiveReverbInfo>,
    engine_ops: Vec<Phase3hEngineOp>,
    pending_events: Vec<SimAgentEvent>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
}

/// Thread-safe engine bridge for API 0.3 Pillar 8 (`world-sim`).
#[derive(Resource, Clone, Default)]
pub struct Phase3hBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase3hBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drain pending engine operations for `CodemodWorldSimPlugin`.
    pub fn drain_engine_ops(&self) -> Vec<Phase3hEngineOp> {
        std::mem::take(&mut self.lock().engine_ops)
    }

    /// Drain pending A-Life events for `events-v03` dispatch.
    pub fn drain_pending_events(&self) -> Vec<SimAgentEvent> {
        std::mem::take(&mut self.lock().pending_events)
    }

    /// Record the live materialized world-ref (if any) back onto a materialized agent.
    pub fn set_materialized_ref(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        world_ref: Option<u32>,
    ) {
        if let Some(agent) = self.lock().agents.get_mut(&(owner.clone(), token)) {
            agent.materialized_ref = world_ref;
        }
    }

    /// Report a handle that finished/failed on the engine side so `fnv-codemod`
    /// reclaims its quota slot.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.agents.remove(&(owner.clone(), token));
        inner.finished_handles.push((owner, token));
    }

    /// Whether any mod reverb zones or listener overrides are currently registered.
    pub fn has_reverb_zones(&self) -> bool {
        let inner = self.lock();
        !inner.reverb_zones.is_empty() || !inner.listener_overrides.is_empty()
    }

    /// Publish the current worldspace, interior cell, and vanilla acoustic-space preset
    /// so `world-sim.preset-at(pos)` can fall back cleanly outside custom zones.
    pub fn publish_vanilla_preset(
        &self,
        world_id: u32,
        cell_id: Option<u32>,
        preset: Option<&crate::reverb::Preset>,
    ) {
        let params = preset.map(crate::codemod_audio_live::preset_to_params);
        self.lock().vanilla_space = (world_id, cell_id, params);
    }

    /// Active listener reverb override (deterministic: highest `OwnerScope`, i.e., latest mod).
    pub fn active_listener_override(&self) -> Option<(ReverbPresetParams, u32)> {
        self.lock()
            .listener_overrides
            .values()
            .next_back()
            .copied()
    }

    /// Active listener reverb override alongside the fade-out duration (`fade_ms`)
    /// requested when the override was last cleared.
    pub fn active_listener_override_and_clear_fade(&self) -> (Option<(ReverbPresetParams, u32)>, u32) {
        let inner = self.lock();
        (
            inner.listener_overrides.values().next_back().copied(),
            inner.listener_clear.as_ref().map_or(0, |(_, duration)| *duration),
        )
    }

    /// Clear any listener override owned by `mod_id` (e.g., on audio fault/overrun).
    pub fn clear_listener_override_for_mod(&self, mod_id: &str) {
        let mut inner = self.lock();
        inner
            .listener_overrides
            .retain(|owner, _| owner.mod_id.as_ref() != mod_id);
        if inner.listener_clear.as_ref().is_some_and(|(owner, _)| owner.mod_id.as_ref() == mod_id) {
            inner.listener_clear = None;
        }
    }

    /// Whether any A-Life sim agents are currently registered.
    pub fn has_agents(&self) -> bool {
        !self.lock().agents.is_empty()
    }

    /// Read-only snapshot of all registered A-Life sim agents for DevTools inspection & gizmos.
    pub fn snapshot_agents(&self) -> Vec<(String, SimAgentSnapshot)> {
        self.lock()
            .agents
            .values()
            .map(|rt| (rt.owner.mod_id.to_string(), rt.snapshot()))
            .collect()
    }

    /// Read-only snapshot of all registered spatial reverb zones for DevTools gizmos.
    pub fn snapshot_reverb_zones(&self) -> Vec<(String, String, ReverbZoneSpec)> {
        self.lock()
            .reverb_zones
            .iter()
            .map(|((owner, layer), spec)| (owner.mod_id.to_string(), layer.clone(), spec.clone()))
            .collect()
    }

    /// Advance all off-screen & online A-Life agents deterministically, update
    /// streaming hysteresis, and queue engine materialization ops & `events-v03`.
    pub fn step_simulation(
        &self,
        dt: f32,
        player_world_id: u32,
        player_pos: [f32; 3],
        player_in_interior: bool,
    ) {
        let dt = if dt.is_finite() && dt > 0.0 {
            dt.min(MAX_SIM_STEP_DT)
        } else {
            0.0
        };
        let mut inner = self.lock();
        if inner.agents.is_empty() {
            return;
        }

        let mut ops = Vec::new();
        let mut events = Vec::new();
        let mut per_mod_ticks: BTreeMap<String, usize> = BTreeMap::new();
        let mut global_ticks = 0usize;

        for agent in inner.agents.values_mut() {
            // 1. Advance deterministically along route even when virtual-offscreen (f64 prevents f32 overflow -> NaN).
            if dt > 0.0 && agent.spec.speed > 0.0 && !agent.spec.route.is_empty() {
                let mut remaining = f64::from(agent.spec.speed) * f64::from(dt);
                let route_len = agent.spec.route.len();
                let max_iters = route_len.saturating_add(1);
                for _ in 0..max_iters {
                    if remaining <= 1e-4 {
                        break;
                    }
                    let idx = (agent.waypoint_index as usize) % route_len;
                    let target = agent.spec.route[idx];
                    let dx = f64::from(target[0]) - f64::from(agent.pos[0]);
                    let dy = f64::from(target[1]) - f64::from(agent.pos[1]);
                    let dz = f64::from(target[2]) - f64::from(agent.pos[2]);
                    let horiz = dx.hypot(dy);
                    if horiz > 1e-6 {
                        let y = dx.atan2(dy) as f32;
                        if y.is_finite() {
                            agent.yaw = y;
                        }
                    }
                    let dist = horiz.hypot(dz);
                    if dist <= remaining {
                        agent.pos = target;
                        remaining -= dist;
                        agent.waypoint_index = ((idx + 1) % route_len) as u32;
                        if route_len == 1 {
                            break;
                        }
                    } else if dist > 1e-6 && dist.is_finite() {
                        let t = remaining / dist;
                        let nx = (f64::from(agent.pos[0]) + dx * t) as f32;
                        let ny = (f64::from(agent.pos[1]) + dy * t) as f32;
                        let nz = (f64::from(agent.pos[2]) + dz * t) as f32;
                        if nx.is_finite() && ny.is_finite() && nz.is_finite() {
                            agent.pos = [nx, ny, nz];
                        }
                        break;
                    } else {
                        break;
                    }
                }
            }

            // 2. Streaming hysteresis: stream-in <= stream_in_radius, stream-out >= stream_out_radius.
            let same_world = !player_in_interior
                && (agent.spec.world_id == 0 || agent.spec.world_id == player_world_id);
            let dist_to_player = dist3_f64(agent.pos, player_pos);

            match agent.state {
                SimAgentState::VirtualOffscreen => {
                    if same_world && dist_to_player <= f64::from(agent.spec.stream_in_radius) {
                        agent.state = SimAgentState::MaterializedOnline;
                        ops.push(Phase3hEngineOp::MaterializeAgent {
                            owner: agent.owner.clone(),
                            token: agent.token,
                            spec: agent.spec.clone(),
                            pos: agent.pos,
                            yaw: agent.yaw,
                        });
                        events.push(agent.event(SimAgentEventKind::Materialized));
                    }
                }
                SimAgentState::MaterializedOnline => {
                    if !same_world || dist_to_player >= f64::from(agent.spec.stream_out_radius) {
                        agent.state = SimAgentState::VirtualOffscreen;
                        agent.materialized_ref = None;
                        ops.push(Phase3hEngineOp::DematerializeAgent {
                            owner: agent.owner.clone(),
                            token: agent.token,
                        });
                        events.push(agent.event(SimAgentEventKind::Dematerialized));
                    } else {
                        ops.push(Phase3hEngineOp::UpdateMaterializedAgent {
                            owner: agent.owner.clone(),
                            token: agent.token,
                            pos: agent.pos,
                            yaw: agent.yaw,
                        });
                    }
                }
            }

            // 3. Periodic off-screen/online simulation tick with per-mod & global budgets.
            if dt > 0.0 {
                agent.tick_accum += dt;
                if agent.tick_accum >= agent.spec.tick_interval_secs {
                    let mod_count = per_mod_ticks
                        .get(&*agent.owner.mod_id)
                        .copied()
                        .unwrap_or(0);
                    if global_ticks < MAX_SIM_TICK_EVENTS_GLOBAL_PER_FRAME
                        && mod_count < MAX_SIM_TICK_EVENTS_PER_MOD_PER_FRAME
                    {
                        agent.tick_accum = (agent.tick_accum - agent.spec.tick_interval_secs)
                            .min(agent.spec.tick_interval_secs);
                        *per_mod_ticks
                            .entry(agent.owner.mod_id.to_string())
                            .or_insert(0) += 1;
                        global_ticks += 1;
                        events.push(agent.event(SimAgentEventKind::Tick));
                    } else {
                        // Defer to next frame without bursting.
                        agent.tick_accum = agent.spec.tick_interval_secs;
                    }
                }
            }
        }

        inner.engine_ops.extend(ops);
        inner.pending_events.extend(events);
    }

    /// Evaluate all registered spatial acoustic reverb zones against the listener
    /// position, updating and returning the deterministic winning zone (if any).
    pub fn evaluate_reverb(
        &self,
        world_id: u32,
        cell_id: Option<u32>,
        listener_pos: [f32; 3],
    ) -> Option<ActiveReverbInfo> {
        let mut inner = self.lock();
        if inner.reverb_zones.is_empty() {
            inner.active_reverb = None;
            return None;
        }

        let mut best: Option<(i32, &str, &str, &ReverbZoneSpec, f32)> = None;

        for ((owner, layer), spec) in &inner.reverb_zones {
            let space_matches = match spec.cell_id {
                Some(target_cell) => cell_id == Some(target_cell),
                None => cell_id.is_none() && (spec.world_id == 0 || spec.world_id == world_id),
            };
            if !space_matches {
                continue;
            }
            let Some(blend) = evaluate_zone_blend(spec, listener_pos) else {
                continue;
            };
            let candidate = (
                spec.priority,
                &*owner.mod_id,
                layer.as_str(),
                spec,
                blend,
            );
            let replaces = match best {
                None => true,
                Some((best_prio, best_mod, best_layer, _, _)) => {
                    candidate.0 > best_prio
                        || (candidate.0 == best_prio
                            && (candidate.1, candidate.2) < (best_mod, best_layer))
                }
            };
            if replaces {
                best = Some(candidate);
            }
        }

        let winner = best.map(|(_, mod_id, layer, spec, blend)| ActiveReverbInfo {
            mod_id: mod_id.to_owned(),
            layer: layer.to_owned(),
            preset: spec.preset,
            wet_scale: spec.wet_scale,
            occlusion_boost: spec.occlusion_boost,
            blend_factor: blend,
        });
        inner.active_reverb = winner.clone();
        winner
    }

    /// Resolve an [`ActiveReverbInfo`] (handling both custom 12-field zone presets and named presets)
    /// into an owned, clamped `Arc<crate::reverb::Preset>`.
    pub fn resolve_active_reverb_preset(
        &self,
        info: &ActiveReverbInfo,
    ) -> Option<Arc<crate::reverb::Preset>> {
        let custom = self
            .lock()
            .reverb_zones
            .iter()
            .find(|((owner, layer), _)| {
                owner.mod_id.as_ref() == info.mod_id.as_str() && layer.as_str() == info.layer.as_str()
            })
            .and_then(|(_, spec)| spec.custom_preset);
        if let Some(params) = custom {
            return Some(crate::codemod_audio_live::params_to_preset(params));
        }
        Self::resolve_preset(info.preset).map(crate::reverb::static_preset_arc)
    }

    /// Resolve a `ReverbPreset` onto `crate::reverb::PRESETS`.
    pub fn resolve_preset(preset: ReverbPreset) -> Option<&'static crate::reverb::Preset> {
        preset
            .aspc_preset_name()
            .and_then(|name| crate::reverb::preset(Some(name)))
    }
}

/// Compute `blend_factor` in `0.0..=1.0` for `listener_pos` against `spec`, or
/// `None` if completely outside the zone + its `fade_distance`.
pub fn evaluate_zone_blend(spec: &ReverbZoneSpec, listener_pos: [f32; 3]) -> Option<f32> {
    let outside_dist: f64 = match spec.shape {
        ReverbZoneShape::Box => {
            let dx = ((f64::from(listener_pos[0]) - f64::from(spec.center[0])).abs()
                - f64::from(spec.half_extents[0]))
            .max(0.0);
            let dy = ((f64::from(listener_pos[1]) - f64::from(spec.center[1])).abs()
                - f64::from(spec.half_extents[1]))
            .max(0.0);
            let dz = ((f64::from(listener_pos[2]) - f64::from(spec.center[2])).abs()
                - f64::from(spec.half_extents[2]))
            .max(0.0);
            dx.hypot(dy).hypot(dz)
        }
        ReverbZoneShape::Sphere => {
            let radius = f64::from(
                spec.half_extents[0]
                    .max(spec.half_extents[1])
                    .max(spec.half_extents[2]),
            );
            (dist3_f64(listener_pos, spec.center) - radius).max(0.0)
        }
    };
    let fade = f64::from(spec.fade_distance);
    if outside_dist <= 0.0 {
        Some(1.0)
    } else if fade > 0.0 && outside_dist < fade {
        Some((1.0 - outside_dist / fade).clamp(0.0, 1.0) as f32)
    } else {
        None
    }
}

fn dist3_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    dx.hypot(dy).hypot(dz)
}

impl Phase3hHost for Phase3hBridge {
    fn apply_actions(&self, actions: &[Phase3hAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3hAction::Command { owner, command } => match command {
                    Phase3hCommand::RegisterSimAgent { token, spec } => {
                        let initial_yaw = spec
                            .route
                            .first()
                            .map(|wp| {
                                let dx = wp[0] - spec.pos[0];
                                let dy = wp[1] - spec.pos[1];
                                if dx * dx + dy * dy > 1e-6 {
                                    dx.atan2(dy)
                                } else {
                                    0.0
                                }
                            })
                            .unwrap_or(0.0);
                        inner.agents.insert(
                            (owner.clone(), *token),
                            SimAgentRuntime {
                                owner: owner.clone(),
                                token: *token,
                                spec: spec.clone(),
                                state: SimAgentState::VirtualOffscreen,
                                pos: spec.pos,
                                yaw: initial_yaw,
                                waypoint_index: 0,
                                materialized_ref: None,
                                tick_accum: 0.0,
                            },
                        );
                    }
                    Phase3hCommand::UpdateSimAgent {
                        token,
                        pos,
                        route,
                        speed,
                        payload,
                    } => {
                        if let Some(agent) = inner.agents.get_mut(&(owner.clone(), *token)) {
                            if let Some(p) = pos {
                                agent.pos = *p;
                            }
                            if let Some(r) = route {
                                agent.spec.route = r.clone();
                                if agent.spec.route.is_empty()
                                    || agent.waypoint_index as usize >= agent.spec.route.len()
                                {
                                    agent.waypoint_index = 0;
                                }
                            }
                            if let Some(s) = speed {
                                agent.spec.speed = *s;
                            }
                            if let Some(pl) = payload {
                                agent.spec.payload = pl.clone();
                            }
                        }
                    }
                    Phase3hCommand::UnregisterSimAgent { token } => {
                        if let Some(removed) = inner.agents.remove(&(owner.clone(), *token)) {
                            if removed.state == SimAgentState::MaterializedOnline {
                                inner.engine_ops.push(Phase3hEngineOp::DematerializeAgent {
                                    owner: owner.clone(),
                                    token: *token,
                                });
                            }
                        }
                    }
                    Phase3hCommand::SetReverbZone { layer, spec } => {
                        inner
                            .reverb_zones
                            .insert((owner.clone(), layer.as_str().to_owned()), spec.clone());
                    }
                    Phase3hCommand::ClearReverbZone { layer } => {
                        inner
                            .reverb_zones
                            .remove(&(owner.clone(), layer.as_str().to_owned()));
                        if inner.reverb_zones.is_empty()
                            || inner.active_reverb.as_ref().is_some_and(|a| {
                                a.mod_id.as_str() == &*owner.mod_id && a.layer == layer.as_str()
                            })
                        {
                            inner.active_reverb = None;
                        }
                    }
                    Phase3hCommand::ClearAllReverbZones => {
                        inner.reverb_zones.retain(|(o, _), _| o != owner);
                        if inner.reverb_zones.is_empty()
                            || inner
                                .active_reverb
                                .as_ref()
                                .is_some_and(|a| a.mod_id.as_str() == &*owner.mod_id)
                        {
                            inner.active_reverb = None;
                        }
                    }
                    Phase3hCommand::SetListenerOverride { preset, fade_ms } => match preset {
                        Some(params) => {
                            inner
                                .listener_overrides
                                .insert(owner.clone(), (params.clamped(), *fade_ms));
                            inner.listener_clear = None;
                        }
                        None => {
                            if inner.listener_overrides.remove(owner).is_some() && inner.listener_overrides.is_empty() {
                                inner.listener_clear = Some((owner.clone(), *fade_ms));
                            }
                        }
                    },
                },
                Phase3hAction::Scope(scope_event) => match scope_event {
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, res) in released {
                            if res.kind == HandleKind::SimAgent {
                                if let Some(removed) = inner.agents.remove(&(owner.clone(), *token))
                                {
                                    if removed.state == SimAgentState::MaterializedOnline {
                                        inner.engine_ops.push(Phase3hEngineOp::DematerializeAgent {
                                            owner: owner.clone(),
                                            token: *token,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    ScopeEvent::LayersCleared {
                        owner,
                        name,
                        targets,
                    } => {
                        if targets
                            .iter()
                            .any(|t| t.starts_with(REVERB_LAYER_TARGET_PREFIX))
                        {
                            inner
                                .reverb_zones
                                .remove(&(owner.clone(), name.as_str().to_owned()));
                            if inner.reverb_zones.is_empty()
                                || inner.active_reverb.as_ref().is_some_and(|a| {
                                    a.mod_id.as_str() == &*owner.mod_id && a.layer == name.as_str()
                                })
                            {
                                inner.active_reverb = None;
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        let retired_tokens: Vec<HandleToken> = inner
                            .agents
                            .keys()
                            .filter(|(o, _)| o == owner)
                            .map(|(_, t)| *t)
                            .collect();
                        for tok in retired_tokens {
                            inner.agents.remove(&(owner.clone(), tok));
                        }
                        inner.reverb_zones.retain(|(o, _), _| o != owner);
                        inner.listener_overrides.remove(owner);
                        if inner.listener_clear.as_ref().is_some_and(|(scope, _)| scope == owner) {
                            inner.listener_clear = None;
                        }
                        if inner.reverb_zones.is_empty()
                            || inner
                                .active_reverb
                                .as_ref()
                                .is_some_and(|a| a.mod_id.as_str() == &*owner.mod_id)
                        {
                            inner.active_reverb = None;
                        }
                        inner
                            .pending_events
                            .retain(|ev| ev.target_mod_id.as_str() != &*owner.mod_id);
                        inner.engine_ops.push(Phase3hEngineOp::RetireOwner {
                            owner: owner.clone(),
                        });
                    }
                },
            }
        }
    }

    fn get_sim_agent(&self, owner: &OwnerScope, token: HandleToken) -> Option<SimAgentSnapshot> {
        self.lock()
            .agents
            .get(&(owner.clone(), token))
            .map(SimAgentRuntime::snapshot)
    }

    fn list_sim_agents(&self, owner: &OwnerScope) -> Vec<SimAgentSnapshot> {
        let mut out: Vec<SimAgentSnapshot> = self
            .lock()
            .agents
            .iter()
            .filter(|((o, _), _)| o == owner)
            .map(|(_, agent)| agent.snapshot())
            .collect();
        out.sort_by(|a, b| a.agent_key.cmp(&b.agent_key).then(a.token.cmp(&b.token)));
        out
    }

    fn get_active_reverb_zone(&self) -> Option<ActiveReverbInfo> {
        self.lock().active_reverb.clone()
    }

    fn preset_at(&self, pos: [f32; 3]) -> Option<ReverbPresetParams> {
        let inner = self.lock();
        let (world_id, cell_id, vanilla_params) = inner.vanilla_space;
        let mut best: Option<(i32, &str, &str, &ReverbZoneSpec)> = None;
        for ((owner, layer), spec) in &inner.reverb_zones {
            let space_matches = match spec.cell_id {
                Some(target_cell) => cell_id == Some(target_cell),
                None => cell_id.is_none() && (spec.world_id == 0 || spec.world_id == world_id),
            };
            if !space_matches || evaluate_zone_blend(spec, pos).is_none() {
                continue;
            }
            let cand = (spec.priority, &*owner.mod_id, layer.as_str(), spec);
            let replaces = match best {
                None => true,
                Some((bp, bm, bl, _)) => {
                    cand.0 > bp || (cand.0 == bp && (cand.1, cand.2) < (bm, bl))
                }
            };
            if replaces {
                best = Some(cand);
            }
        }
        if let Some((_, _, _, spec)) = best {
            if let Some(custom) = spec.custom_preset {
                return Some(custom.clamped());
            }
            return Self::resolve_preset(spec.preset)
                .map(crate::codemod_audio_live::preset_to_params);
        }
        vanilla_params
    }

    fn drain_events(&self) -> Vec<SimAgentEvent> {
        std::mem::take(&mut self.lock().pending_events)
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }

    fn clear_listener_override_for_mod(&self, mod_id: &str) {
        Phase3hBridge::clear_listener_override_for_mod(self, mod_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, LayerName, SessionEpoch, TierKind};
    use fnv_codemod::phase3h::SimAgentKind;

    fn owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(SessionEpoch(1), mod_id, InstanceGeneration(1), TierKind::Gameplay)
    }

    fn tok(id: u64) -> HandleToken {
        HandleToken::new(id).unwrap()
    }

    #[test]
    fn offscreen_route_advances_and_wraps_deterministically() {
        let bridge = Phase3hBridge::new();
        let o = owner("alife-mod");
        bridge.apply_actions(&[Phase3hAction::Command {
            owner: o.clone(),
            command: Phase3hCommand::RegisterSimAgent {
                token: tok(1),
                spec: SimAgentSpec {
                    agent_key: "caravan-1".into(),
                    kind: SimAgentKind::Caravan,
                    world_id: 0,
                    pos: [0.0, 0.0, 0.0],
                    route: vec![[100.0, 0.0, 0.0], [100.0, 100.0, 0.0]],
                    speed: 200.0,
                    stream_in_radius: 512.0,
                    stream_out_radius: 1024.0,
                    tick_interval_secs: 0.25,
                    faction_id: None,
                    actor_form: None,
                    payload: b"credits=42".to_vec(),
                },
            },
        }]);

        // Player is far away (miles off-screen). Step 0.25s => moves 50 units along +X.
        bridge.step_simulation(0.25, 0x000DA726, [50000.0, 50000.0, 0.0], false);
        let snap = bridge.get_sim_agent(&o, tok(1)).unwrap();
        assert_eq!(snap.state, SimAgentState::VirtualOffscreen);
        assert!((snap.pos[0] - 50.0).abs() < 1e-3);
        assert_eq!(snap.waypoint_index, 0);

        // Step another 0.25s => reaches waypoint 0 at (100,0,0), advances waypoint_index to 1.
        bridge.step_simulation(0.25, 0x000DA726, [50000.0, 50000.0, 0.0], false);
        let snap2 = bridge.get_sim_agent(&o, tok(1)).unwrap();
        assert!((snap2.pos[0] - 100.0).abs() < 1e-3);
        assert_eq!(snap2.waypoint_index, 1);

        // Step 0.5s in two 0.25s ticks => moves 100 units along +Y to (100,100,0), wraps to 0.
        bridge.step_simulation(0.25, 0x000DA726, [50000.0, 50000.0, 0.0], false);
        bridge.step_simulation(0.25, 0x000DA726, [50000.0, 50000.0, 0.0], false);
        let snap3 = bridge.get_sim_agent(&o, tok(1)).unwrap();
        assert!((snap3.pos[0] - 100.0).abs() < 1e-3);
        assert!((snap3.pos[1] - 100.0).abs() < 1e-3);
        assert_eq!(snap3.waypoint_index, 0);

        let events = bridge.drain_pending_events();
        assert_eq!(events.len(), 4);
        assert!(events.iter().all(|e| e.event_kind == SimAgentEventKind::Tick));
    }

    #[test]
    fn streaming_hysteresis_materializes_holds_and_dematerializes() {
        let bridge = Phase3hBridge::new();
        let o = owner("alife-mod");
        bridge.apply_actions(&[Phase3hAction::Command {
            owner: o.clone(),
            command: Phase3hCommand::RegisterSimAgent {
                token: tok(2),
                spec: SimAgentSpec {
                    agent_key: "patrol-1".into(),
                    kind: SimAgentKind::Squad,
                    world_id: 0x000DA726,
                    pos: [1000.0, 0.0, 0.0],
                    route: vec![],
                    speed: 0.0,
                    stream_in_radius: 500.0,
                    stream_out_radius: 800.0,
                    tick_interval_secs: 10.0,
                    faction_id: None,
                    actor_form: None,
                    payload: vec![1, 2, 3],
                },
            },
        }]);

        // Distance 600 (> stream_in 500): stays VirtualOffscreen.
        bridge.step_simulation(0.1, 0x000DA726, [400.0, 0.0, 0.0], false);
        assert_eq!(
            bridge.get_sim_agent(&o, tok(2)).unwrap().state,
            SimAgentState::VirtualOffscreen
        );

        // Distance 400 (<= stream_in 500): transitions to MaterializedOnline!
        bridge.step_simulation(0.1, 0x000DA726, [600.0, 0.0, 0.0], false);
        assert_eq!(
            bridge.get_sim_agent(&o, tok(2)).unwrap().state,
            SimAgentState::MaterializedOnline
        );
        let ops = bridge.drain_engine_ops();
        assert!(matches!(ops[0], Phase3hEngineOp::MaterializeAgent { .. }));
        let evs = bridge.drain_pending_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event_kind, SimAgentEventKind::Materialized);

        // Distance 650 (between stream_in 500 and stream_out 800): stays MaterializedOnline (hysteresis!).
        bridge.step_simulation(0.1, 0x000DA726, [350.0, 0.0, 0.0], false);
        assert_eq!(
            bridge.get_sim_agent(&o, tok(2)).unwrap().state,
            SimAgentState::MaterializedOnline
        );
        assert!(bridge.drain_pending_events().is_empty());

        // Distance 850 (>= stream_out 800): transitions back to VirtualOffscreen!
        bridge.step_simulation(0.1, 0x000DA726, [150.0, 0.0, 0.0], false);
        let snap = bridge.get_sim_agent(&o, tok(2)).unwrap();
        assert_eq!(snap.state, SimAgentState::VirtualOffscreen);
        assert_eq!(snap.payload, vec![1, 2, 3]);
        let evs2 = bridge.drain_pending_events();
        assert_eq!(evs2.len(), 1);
        assert_eq!(evs2[0].event_kind, SimAgentEventKind::Dematerialized);
    }

    #[test]
    fn reverb_zones_box_sphere_fade_priority_and_room_reverb_restore() {
        let bridge = Phase3hBridge::new();
        let o_a = owner("mod-a");
        let o_b = owner("mod-b");

        bridge.apply_actions(&[
            Phase3hAction::Command {
                owner: o_a.clone(),
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("canyon").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [100.0, 100.0, 100.0],
                        shape: ReverbZoneShape::Box,
                        preset: ReverbPreset::Canyon,
                        custom_preset: None,
                        wet_scale: 1.25,
                        occlusion_boost: 0.4,
                        priority: 10,
                        fade_distance: 50.0,
                    },
                },
            },
            Phase3hAction::Command {
                owner: o_b.clone(),
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("vault").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [40.0, 40.0, 40.0],
                        shape: ReverbZoneShape::Sphere,
                        preset: ReverbPreset::MetalVault,
                        custom_preset: None,
                        wet_scale: 1.5,
                        occlusion_boost: 0.75,
                        priority: 20,
                        fade_distance: 20.0,
                    },
                },
            },
        ]);

        // Inside both: higher priority MetalVault wins with blend = 1.0.
        let win = bridge.evaluate_reverb(0x000DA726, None, [10.0, 0.0, 0.0]).unwrap();
        assert_eq!(win.preset, ReverbPreset::MetalVault);
        assert!((win.blend_factor - 1.0).abs() < 1e-4);

        // In sphere's fade region (dist=50 => outside_dist=10 of fade 20 => blend 0.5).
        let win_fade = bridge.evaluate_reverb(0x000DA726, None, [50.0, 0.0, 0.0]).unwrap();
        assert_eq!(win_fade.preset, ReverbPreset::MetalVault);
        assert!((win_fade.blend_factor - 0.5).abs() < 1e-4);

        // Outside sphere (dist=125 => outside box by 25 of fade 50 => blend 0.5 on Canyon).
        let win_box = bridge.evaluate_reverb(0x000DA726, None, [125.0, 0.0, 0.0]).unwrap();
        assert_eq!(win_box.preset, ReverbPreset::Canyon);
        assert!((win_box.blend_factor - 0.5).abs() < 1e-4);

        // Wire into real RoomReverb + Sfx + SoundCover and verify exact vanilla restore!
        let mut room = crate::reverb::RoomReverb::default();
        let mut sfx = crate::sfx::Sfx::new(Default::default());
        let vanilla_static = crate::reverb::preset(Some("Mountains")).unwrap();
        let vanilla_p = crate::reverb::static_preset_arc(vanilla_static);
        room.vanilla_preset = Some(vanilla_static);
        room.preset = Some(Arc::clone(&vanilla_p));
        sfx.room_reverb = Some(Arc::clone(&vanilla_p));

        let resolved = bridge.resolve_active_reverb_preset(&win);
        assert_eq!(resolved.as_deref().map(|p| p.name), Some("Plate"));
        room.set_mod_override(&mut sfx, resolved, win.wet_scale * win.blend_factor);
        assert_eq!(room.preset.as_deref().map(|p| p.name), Some("Plate"));
        assert!((sfx.room_reverb_wet_scale - 1.5).abs() < 1e-4);

        // Retire both owners -> no active zone -> exact vanilla XCAS restore.
        bridge.apply_actions(&[
            Phase3hAction::Scope(ScopeEvent::OwnerRetired {
                owner: o_a,
                reason: fnv_codemod::RetireReason::Unload,
                targets: vec![],
                released: vec![],
            }),
            Phase3hAction::Scope(ScopeEvent::OwnerRetired {
                owner: o_b,
                reason: fnv_codemod::RetireReason::Unload,
                targets: vec![],
                released: vec![],
            }),
        ]);
        assert!(bridge.evaluate_reverb(0x000DA726, None, [0.0, 0.0, 0.0]).is_none());
        room.clear_mod_override(&mut sfx);
        assert_eq!(room.preset.as_deref().map(|p| p.name), Some("Mountains"));
        assert_eq!(sfx.room_reverb.as_deref().map(|p| p.name), Some("Mountains"));
        assert!((sfx.room_reverb_wet_scale - 1.0).abs() < 1e-6);
    }

    #[test]
    fn exterior_reverb_zones_never_leak_into_interior_cells() {
        let bridge = Phase3hBridge::new();
        let o = owner("ext-mod");
        bridge.apply_actions(&[
            Phase3hAction::Command {
                owner: o.clone(),
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("wild_ext").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [500.0, 500.0, 500.0],
                        shape: ReverbZoneShape::Box,
                        preset: ReverbPreset::Canyon,
                        custom_preset: None,
                        wet_scale: 1.0,
                        occlusion_boost: 0.2,
                        priority: 5,
                        fade_distance: 64.0,
                    },
                },
            },
            Phase3hAction::Command {
                owner: o,
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("exterior_zone").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0x000DA726,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [500.0, 500.0, 500.0],
                        shape: ReverbZoneShape::Box,
                        preset: ReverbPreset::Mountains,
                        custom_preset: None,
                        wet_scale: 1.0,
                        occlusion_boost: 0.2,
                        priority: 10,
                        fade_distance: 64.0,
                    },
                },
            },
        ]);
        // Exterior matches.
        assert_eq!(
            bridge
                .evaluate_reverb(0x000DA726, None, [0.0, 0.0, 0.0])
                .map(|r| r.preset),
            Some(ReverbPreset::Mountains)
        );
        // Interior cell (even with Location.world still holding 0x000DA726) MUST NOT match exterior zones!
        assert!(bridge
            .evaluate_reverb(0x000DA726, Some(0x0010_0001), [0.0, 0.0, 0.0])
            .is_none());
    }

    #[test]
    fn clearing_or_retiring_winning_zone_clears_stale_active_reverb_with_second_mod_present() {
        let bridge = Phase3hBridge::new();
        let o_a = owner("mod-a");
        let o_b = owner("mod-b");
        bridge.apply_actions(&[
            Phase3hAction::Command {
                owner: o_a.clone(),
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("winner").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [200.0, 200.0, 200.0],
                        shape: ReverbZoneShape::Box,
                        preset: ReverbPreset::MetalVault,
                        custom_preset: None,
                        wet_scale: 1.5,
                        occlusion_boost: 0.5,
                        priority: 20,
                        fade_distance: 32.0,
                    },
                },
            },
            Phase3hAction::Command {
                owner: o_b.clone(),
                command: Phase3hCommand::SetReverbZone {
                    layer: LayerName::new("fallback").unwrap(),
                    spec: ReverbZoneSpec {
                        world_id: 0,
                        cell_id: None,
                        center: [0.0, 0.0, 0.0],
                        half_extents: [200.0, 200.0, 200.0],
                        shape: ReverbZoneShape::Box,
                        preset: ReverbPreset::Cave,
                        custom_preset: None,
                        wet_scale: 1.0,
                        occlusion_boost: 0.1,
                        priority: 10,
                        fade_distance: 32.0,
                    },
                },
            },
        ]);
        assert_eq!(
            bridge
                .evaluate_reverb(0x000DA726, None, [0.0, 0.0, 0.0])
                .unwrap()
                .mod_id,
            "mod-a"
        );
        // Clear mod-a's winning zone while mod-b still has a zone -> active_reverb must immediately clear (never stale!).
        bridge.apply_actions(&[Phase3hAction::Command {
            owner: o_a.clone(),
            command: Phase3hCommand::ClearReverbZone {
                layer: LayerName::new("winner").unwrap(),
            },
        }]);
        assert!(bridge.get_active_reverb_zone().is_none());

        // Re-evaluate picks mod-b; then retiring mod-b while mod-a holds another zone must clear active_reverb too.
        assert_eq!(
            bridge
                .evaluate_reverb(0x000DA726, None, [0.0, 0.0, 0.0])
                .unwrap()
                .mod_id,
            "mod-b"
        );
        bridge.apply_actions(&[Phase3hAction::Command {
            owner: o_a,
            command: Phase3hCommand::SetReverbZone {
                layer: LayerName::new("other").unwrap(),
                spec: ReverbZoneSpec {
                    world_id: 0,
                    cell_id: None,
                    center: [9999.0, 0.0, 0.0],
                    half_extents: [100.0, 100.0, 100.0],
                    shape: ReverbZoneShape::Box,
                    preset: ReverbPreset::City,
                    custom_preset: None,
                    wet_scale: 1.0,
                    occlusion_boost: 0.0,
                    priority: 1,
                    fade_distance: 10.0,
                },
            },
        }]);
        bridge.apply_actions(&[Phase3hAction::Scope(ScopeEvent::OwnerRetired {
            owner: o_b,
            reason: fnv_codemod::RetireReason::Unload,
            targets: vec![],
            released: vec![],
        })]);
        assert!(bridge.get_active_reverb_zone().is_none());
    }

    #[test]
    fn extreme_f32_coordinates_advance_without_nan_or_inf() {
        let bridge = Phase3hBridge::new();
        let o = owner("extreme-mod");
        bridge.apply_actions(&[Phase3hAction::Command {
            owner: o.clone(),
            command: Phase3hCommand::RegisterSimAgent {
                token: tok(99),
                spec: SimAgentSpec {
                    agent_key: "far-runner".into(),
                    kind: SimAgentKind::Caravan,
                    world_id: 0,
                    pos: [-1.0e38, 0.0, 0.0],
                    route: vec![[1.0e38, 0.0, 0.0]],
                    speed: 500.0,
                    stream_in_radius: 512.0,
                    stream_out_radius: 1024.0,
                    tick_interval_secs: 1.0,
                    faction_id: None,
                    actor_form: None,
                    payload: vec![],
                },
            },
        }]);
        bridge.step_simulation(0.25, 0x000DA726, [1.0e38, 1.0e38, 0.0], false);
        let snap = bridge.get_sim_agent(&o, tok(99)).unwrap();
        assert!(snap.pos.iter().all(|v| v.is_finite()), "pos must stay finite: {:?}", snap.pos);
        assert!(snap.yaw.is_finite(), "yaw must stay finite: {}", snap.yaw);
        assert_eq!(snap.state, SimAgentState::VirtualOffscreen);
    }
}
