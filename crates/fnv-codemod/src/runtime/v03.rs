//! API 0.3 host bindings: the `code-mod-host-v03` world, `coop-net` (`net.sync`),
//! and `events-v03` (`events`).
//!
//! All 0.1 and 0.2 interfaces are mapped onto the existing generated modules so a
//! 0.3 store reuses every 0.1 and 0.2 host implementation unchanged.

use super::ownership::ScopeError;
use super::{gameplay, types, v02, Data, ErrorCode};
use crate::modifiers::LayerName;
use crate::owned_handles::{self, HandleError, HandleToken, OwnedResource};
use crate::phase2b1::Rgba;
use crate::phase3a::{
    self, EventKindV03, EventV03, LobbyStatus, ModSyncStatus, PeerInfo, Phase3aCommand,
    ReplicatedEntityKind, ReplicatedEntitySpec, ReplicatedEntityState,
};
use crate::phase3b::{
    self, DoorPortalSpec, InteriorCellSpec, NavmeshQuad, NavmeshRegionSpec, Phase3bCommand,
    SpawnPoint, TerrainBrushKind, TerrainSculptSpec,
};
use crate::phase3c::{
    self, HudRttSpec, MaterialOverrideSpec, MaterialTarget, Phase3cCommand,
    RenderCameraSpec, MATERIAL_LAYER_TARGET_PREFIX,
};
use crate::phase3d;
use crate::phase3e::{
    self, ActiveRagdollSpec, IkLimb, IkSolver, IkSubject, IkTargetSpec, Phase3eCommand,
    RagdollBoneGroup, SkinnedRigSpec, IK_LAYER_TARGET_PREFIX, RAGDOLL_LAYER_TARGET_PREFIX,
};
use crate::phase3f::{
    self, Phase3fCommand, UiButtonSpec, UiGridSlot, UiInventoryGridSpec, UiLabelSpec,
    UiLayoutMode, UiListItem, UiMenuEventKind, UiPanelSpec, UiPreview3dSpec, UiPreviewAngles,
    UiScrollListSpec, UiSliderSpec, UiTabsSpec, UiTextInputSpec, UiToggleSpec, UiWidgetKind,
    UiWidgetSpec, UiWidgetValue,
};
use crate::phase3h::{
    self, ActiveReverbInfo, Phase3hCommand, ReverbPreset, ReverbZoneShape, ReverbZoneSpec,
    SimAgentEvent, SimAgentKind, SimAgentSnapshot, SimAgentSpec, SimAgentState,
    REVERB_LAYER_TARGET_PREFIX,
};

#[allow(
    ambiguous_associated_items,
    reason = "WIT terrain-brush-kind::lower matches wasmtime::component::Lower"
)]
mod wit_v03 {
    wasmtime::component::bindgen!({
        path: "../../schemas/codemod/wit-v03",
        world: "code-mod-host-v03",
        imports: {
            "nvforever:api/mod-interop": async,
        },
        exports: { default: async },
        with: {
            "nvforever:api/types@0.1.0": crate::runtime::nvforever::api::types,
            "nvforever:api/log@0.1.0": crate::runtime::nvforever::api::log,
            "nvforever:api/game-time@0.1.0": crate::runtime::nvforever::api::game_time,
            "nvforever:api/random@0.1.0": crate::runtime::nvforever::api::random,
            "nvforever:api/codemod@0.1.0": crate::runtime::nvforever::api::codemod,
            "nvforever:api/forms@0.1.0": crate::runtime::nvforever::api::forms,
            "nvforever:api/refs@0.1.0": crate::runtime::nvforever::api::refs,
            "nvforever:api/actors@0.1.0": crate::runtime::nvforever::api::actors,
            "nvforever:api/inventory@0.1.0": crate::runtime::nvforever::api::inventory,
            "nvforever:api/quests@0.1.0": crate::runtime::nvforever::api::quests,
            "nvforever:api/globals@0.1.0": crate::runtime::nvforever::api::globals,
            "nvforever:api/script@0.1.0": crate::runtime::nvforever::api::script,
            "nvforever:api/storage@0.1.0": crate::runtime::nvforever::api::storage,
            "nvforever:api/events@0.1.0": crate::runtime::nvforever::api::events,
            "nvforever:api/hooks@0.1.0": crate::runtime::nvforever::api::hooks,
            "nvforever:api/config@0.1.0": crate::runtime::nvforever::api::config,
            "nvforever:api/ui@0.1.0": crate::runtime::nvforever::api::ui,
            "nvforever:api/visual-bones@0.1.0": crate::runtime::nvforever::api::visual_bones,
            "nvforever:api/nif-data@0.1.0": crate::runtime::nvforever::api::nif_data,
            "nvforever:api/world-query@0.1.0": crate::runtime::nvforever::api::world_query,
            "nvforever:api/modifier-types@0.2.0": crate::runtime::v02::nvforever::api0_2_0::modifier_types,
            "nvforever:api/mod-scope@0.2.0": crate::runtime::v02::nvforever::api0_2_0::mod_scope,
            "nvforever:api/weather-sky@0.2.0": crate::runtime::v02::nvforever::api0_2_0::weather_sky,
            "nvforever:api/vfx-render@0.2.0": crate::runtime::v02::nvforever::api0_2_0::vfx_render,
            "nvforever:api/audio-3d@0.2.0": crate::runtime::v02::nvforever::api0_2_0::audio_3d,
            "nvforever:api/physics-movement@0.2.0": crate::runtime::v02::nvforever::api0_2_0::physics_movement,
            "nvforever:api/input-camera@0.2.0": crate::runtime::v02::nvforever::api0_2_0::input_camera,
            "nvforever:api/animations@0.2.0": crate::runtime::v02::nvforever::api0_2_0::animations,
            "nvforever:api/spatial-query@0.2.0": crate::runtime::v02::nvforever::api0_2_0::spatial_query,
            "nvforever:api/events-v02@0.2.0": crate::runtime::v02::nvforever::api0_2_0::events_v02,
            "nvforever:api/hud-overlay@0.2.0": crate::runtime::v02::nvforever::api0_2_0::hud_overlay,
            "nvforever:api/combat-pipeline@0.2.0": crate::runtime::v02::nvforever::api0_2_0::combat_pipeline,
            "nvforever:api/content@0.2.0": crate::runtime::v02::nvforever::api0_2_0::content,
            "nvforever:api/ai-patrols@0.2.0": crate::runtime::v02::nvforever::api0_2_0::ai_patrols,
            "nvforever:api/dialogue-audio@0.2.0": crate::runtime::v02::nvforever::api0_2_0::dialogue_audio,
            "nvforever:api/quests-world@0.2.0": crate::runtime::v02::nvforever::api0_2_0::quests_world,
            "nvforever:api/rpg-economy@0.2.0": crate::runtime::v02::nvforever::api0_2_0::rpg_economy,
            "nvforever:api/status-effects@0.2.0": crate::runtime::v02::nvforever::api0_2_0::status_effects,
            "nvforever:api/vehicles@0.2.0": crate::runtime::v02::nvforever::api0_2_0::vehicles,
        },
    });
}
pub(super) use wit_v03::{CodeModHostV03, CodeModHostV03Pre};
pub use wit_v03::nvforever::api0_3_0::{
    anim_ik, coop_net, events_v03, mod_interop, pad_input, player_facing, render_fx, ui_menus, visual_share,
    world_builder, world_sim,
};

fn invalid_arg(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::InvalidArg, message.into())
}

fn denied(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Denied, message.into())
}

fn failed(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Failed, message.into())
}

fn scope_error(err: ScopeError) -> types::Error {
    match err {
        ScopeError::Retired => gameplay::error(ErrorCode::WrongStage, err.to_string()),
        ScopeError::Layer(_) => invalid_arg(err.to_string()),
        ScopeError::Handle(HandleError::NotFound) => {
            gameplay::error(ErrorCode::NotFound, err.to_string())
        }
        ScopeError::Handle(
            HandleError::InvalidDependency
            | HandleError::Cycle
            | HandleError::TooManyDependencies,
        ) => invalid_arg(err.to_string()),
        ScopeError::Handle(
            HandleError::OwnerQuota | HandleError::GlobalQuota | HandleError::Exhausted,
        ) => failed(err.to_string()),
    }
}

fn from_wit_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn to_wit_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_wit_quat(q: v02::vehicles::Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn to_wit_quat(q: [f32; 4]) -> v02::vehicles::Quat {
    v02::vehicles::Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

fn from_wit_entity_kind(k: coop_net::ReplicatedEntityKind) -> ReplicatedEntityKind {
    match k {
        coop_net::ReplicatedEntityKind::Weather => ReplicatedEntityKind::Weather,
        coop_net::ReplicatedEntityKind::Quest => ReplicatedEntityKind::Quest,
        coop_net::ReplicatedEntityKind::Vehicle => ReplicatedEntityKind::Vehicle,
        coop_net::ReplicatedEntityKind::Prop => ReplicatedEntityKind::Prop,
        coop_net::ReplicatedEntityKind::Custom => ReplicatedEntityKind::Custom,
    }
}

fn to_wit_entity_kind(k: ReplicatedEntityKind) -> coop_net::ReplicatedEntityKind {
    match k {
        ReplicatedEntityKind::Weather => coop_net::ReplicatedEntityKind::Weather,
        ReplicatedEntityKind::Quest => coop_net::ReplicatedEntityKind::Quest,
        ReplicatedEntityKind::Vehicle => coop_net::ReplicatedEntityKind::Vehicle,
        ReplicatedEntityKind::Prop => coop_net::ReplicatedEntityKind::Prop,
        ReplicatedEntityKind::Custom => coop_net::ReplicatedEntityKind::Custom,
    }
}

fn to_wit_peer_info(p: &PeerInfo) -> coop_net::PeerInfo {
    coop_net::PeerInfo {
        peer_id: p.peer_id,
        name: p.name.clone(),
        is_host: p.is_host,
        ping_ms: p.ping_ms,
    }
}

fn to_wit_mod_sync_status(s: ModSyncStatus) -> coop_net::ModSyncStatus {
    match s {
        ModSyncStatus::Matching => coop_net::ModSyncStatus::Matching,
        ModSyncStatus::Missing => coop_net::ModSyncStatus::Missing,
        ModSyncStatus::VersionMismatch => coop_net::ModSyncStatus::VersionMismatch,
    }
}

fn to_wit_lobby_status(s: LobbyStatus) -> coop_net::LobbyStatus {
    coop_net::LobbyStatus {
        connected: s.connected,
        is_host: s.is_host,
        local_peer_id: s.local_peer_id,
        peers: s.peers.iter().map(to_wit_peer_info).collect(),
        mod_sync: s
            .mod_sync
            .into_iter()
            .map(|e| coop_net::ModSyncEntry {
                peer_id: e.peer_id,
                mod_id: e.mod_id,
                version: e.version,
                sha256: e.sha256,
                status: to_wit_mod_sync_status(e.status),
            })
            .collect(),
    }
}

fn to_wit_entity_state(s: &ReplicatedEntityState) -> coop_net::ReplicatedEntityState {
    coop_net::ReplicatedEntityState {
        entity_key: s.entity_key.clone(),
        owner_mod: s.owner_mod.clone(),
        kind: to_wit_entity_kind(s.kind),
        pos: to_wit_vec3(s.pos),
        rot: to_wit_quat(s.rot),
        vel: to_wit_vec3(s.vel),
        meta: s.meta.clone(),
        seq: s.seq,
    }
}

pub(super) fn to_wit_event_v03(event: &EventV03) -> events_v03::EventV03 {
    match event {
        EventV03::NetMessage {
            sender_peer,
            channel,
            payload,
            reliable,
            ..
        } => events_v03::EventV03::NetMessage(events_v03::NetMessageInfo {
            sender_peer: *sender_peer,
            channel: channel.clone(),
            payload: payload.clone(),
            reliable: *reliable,
        }),
        EventV03::ReplicatedStateChanged {
            table_key,
            entry_key,
            value,
            ..
        } => events_v03::EventV03::ReplicatedStateChanged(events_v03::ReplicatedStateChangedInfo {
            table_key: table_key.clone(),
            entry_key: entry_key.clone(),
            value: value.clone(),
        }),
        EventV03::ReplicatedEntityUpdated {
            entity_key,
            removed,
            state,
            ..
        } => {
            events_v03::EventV03::ReplicatedEntityUpdated(events_v03::ReplicatedEntityUpdatedInfo {
                entity_key: entity_key.clone(),
                removed: *removed,
                state: state.as_ref().map(to_wit_entity_state),
            })
        }
        EventV03::PeerJoined { peer } => {
            events_v03::EventV03::PeerJoined(events_v03::PeerJoinedInfo {
                peer: to_wit_peer_info(peer),
            })
        }
        EventV03::PeerLeft { peer_id } => {
            events_v03::EventV03::PeerLeft(events_v03::PeerLeftInfo { peer_id: *peer_id })
        }
        EventV03::PortalTraversed {
            portal_handle,
            actor,
            dst_cell,
            ..
        } => events_v03::EventV03::PortalTraversed(events_v03::PortalTraversedInfo {
            portal_handle: *portal_handle,
            actor: *actor,
            dst_cell: dst_cell.clone(),
        }),
        EventV03::InteropTopic {
            publisher_mod_id,
            topic,
            payload,
            ..
        } => events_v03::EventV03::InteropTopic(events_v03::InteropTopicEvent {
            publisher_mod_id: publisher_mod_id.clone(),
            topic: topic.clone(),
            payload: payload.clone(),
        }),
        EventV03::UiMenu(ev) => events_v03::EventV03::UiMenu(ui_menus::UiMenuEvent {
            panel: ui_menus::OwnedHandle {
                token: ev.panel_token,
                kind: ui_menus::UiHandleKind::UiPanel,
            },
            panel_key: ev.panel_key.clone(),
            widget_id: ev.widget_id.clone(),
            kind: to_wit_ui_menu_event_kind(ev.kind),
            int_value: ev.int_value,
            float_value: ev.float_value,
            text_value: ev.text_value.clone(),
            from_slot: ev.from_slot,
            to_slot: ev.to_slot,
        }),
        EventV03::SimAgentTick(ev) => {
            events_v03::EventV03::SimAgentTick(to_wit_sim_agent_event(ev))
        }
        EventV03::SimAgentMaterialized(ev) => {
            events_v03::EventV03::SimAgentMaterialized(to_wit_sim_agent_event(ev))
        }
        EventV03::SimAgentDematerialized(ev) => {
            events_v03::EventV03::SimAgentDematerialized(to_wit_sim_agent_event(ev))
        }
    }
}

impl Data {
    // [design] A colon cannot occur in a valid mod ID. This is a local host
    // request, with no nested guest execution or fuel transfer.
    fn surface_call(&self, op: &str, payload: &[u8]) -> Result<Vec<u8>, types::Error> {
        self.v03_stage("surface-weather", "weather.write", !matches!(op, "available" | "sample"))?;
        self.permit("interop.call")?;
        if payload.len() > 2048 || op.len() > 16 {
            return Err(invalid_arg("surface weather request too large"));
        }
        let mut scope = self.scope.state();
        if !scope.interop_mut().check_call_rate(&self.id, payload.len() + op.len()) {
            return Err(failed("surface weather rate limit exceeded"));
        }
        scope.surface_request(&self.scope.owner, op, payload).map_err(|message| match message {
            "no active guest transaction" => gameplay::error(ErrorCode::WrongStage, message),
            "invalid surface weather request" => invalid_arg(message),
            _ => failed(message),
        })
    }

    fn v03_stage(
        &self,
        interface: &str,
        permission: &str,
        is_mutation: bool,
    ) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V03 {
            return Err(denied(format!(
                "{interface} requires api = \"0.3\" (manifest declares api = \"{}\")",
                self.api.as_str()
            )));
        }
        if self.visual_state.is_some() {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                format!("{interface} is only available on the gameplay tier"),
            ));
        }
        self.permit(permission)?;
        if is_mutation {
            if self.in_hook {
                return Err(gameplay::error(
                    ErrorCode::WrongStage,
                    format!("{interface} mutation cannot run inside a hook"),
                ));
            }
            if self.in_shutdown {
                return Err(gameplay::error(
                    ErrorCode::WrongStage,
                    format!("{interface} mutation cannot run during shutdown"),
                ));
            }
        }
        Ok(())
    }

    fn v03_net_stage(&self, is_mutation: bool) -> Result<(), types::Error> {
        self.v03_stage("coop-net", "net.sync", is_mutation)?;
        if self.scope.state().phase3a().is_none() {
            return Err(failed("Code Mod multiplayer sync backend is unavailable"));
        }
        Ok(())
    }

    fn require_authoritative_host(&self, op: &str) -> Result<(), types::Error> {
        let is_host = self
            .scope
            .state()
            .phase3a()
            .is_some_and(|h| h.is_authoritative_host());
        if !is_host {
            return Err(denied(format!(
                "{op} is host-authoritative and cannot be called by a co-op client"
            )));
        }
        Ok(())
    }

    fn check_replicated_entity_handle(
        &self,
        handle: coop_net::OwnedHandle,
    ) -> Result<HandleToken, types::Error> {
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "invalid handle token"))?;
        let owner = self.scope.owner.clone();
        let state = self.scope.state();
        if state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::ReplicatedEntity)
            .is_err()
        {
            return Err(gameplay::error(
                ErrorCode::NotFound,
                "unknown or foreign replicated-entity handle",
            ));
        }
        Ok(token)
    }
}

impl coop_net::Host for Data {
    fn get_lobby_status(&mut self) -> coop_net::LobbyStatus {
        if self.v03_net_stage(false).is_err() {
            return to_wit_lobby_status(LobbyStatus::default());
        }
        let status = self
            .scope
            .state()
            .phase3a()
            .map(|h| h.lobby_status())
            .unwrap_or_default();
        to_wit_lobby_status(status)
    }

    fn send_to_peer(
        &mut self,
        peer_id: u32,
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        if peer_id > u32::from(u8::MAX) {
            return Err(invalid_arg(format!(
                "peer-id {peer_id} exceeds maximum valid peer id {}",
                u8::MAX
            )));
        }
        phase3a::validate_net_key("channel", &channel).map_err(invalid_arg)?;
        phase3a::validate_channel_payload(&payload, reliable).map_err(invalid_arg)?;
        let cost = channel.len().saturating_add(payload.len());
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::SendToPeer {
                peer_id,
                channel,
                payload,
                reliable,
            },
        );
        Ok(())
    }

    fn send_to_host(
        &mut self,
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        phase3a::validate_net_key("channel", &channel).map_err(invalid_arg)?;
        phase3a::validate_channel_payload(&payload, reliable).map_err(invalid_arg)?;
        let cost = channel.len().saturating_add(payload.len());
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::SendToHost {
                channel,
                payload,
                reliable,
            },
        );
        Ok(())
    }

    fn broadcast(
        &mut self,
        channel: String,
        payload: Vec<u8>,
        reliable: bool,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        phase3a::validate_net_key("channel", &channel).map_err(invalid_arg)?;
        phase3a::validate_channel_payload(&payload, reliable).map_err(invalid_arg)?;
        let cost = channel.len().saturating_add(payload.len());
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::Broadcast {
                channel,
                payload,
                reliable,
            },
        );
        Ok(())
    }

    fn set_replicated_state(
        &mut self,
        table_key: String,
        entry_key: String,
        value: Vec<u8>,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        self.require_authoritative_host("set-replicated-state")?;
        phase3a::validate_net_key("table-key", &table_key).map_err(invalid_arg)?;
        phase3a::validate_net_key("entry-key", &entry_key).map_err(invalid_arg)?;
        phase3a::validate_replicated_value(&value).map_err(invalid_arg)?;
        let cost = table_key
            .len()
            .saturating_add(entry_key.len())
            .saturating_add(value.len());
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.can_insert_replicated_state(&owner, &self.id, &table_key, &entry_key) {
            return Err(failed(format!(
                "replicated state entry quota ({}) exceeded",
                phase3a::MAX_REPLICATED_ENTRIES_PER_MOD
            )));
        }
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::SetReplicatedState {
                table_key,
                entry_key,
                value,
            },
        );
        Ok(())
    }

    fn delete_replicated_state(
        &mut self,
        table_key: String,
        entry_key: String,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        self.require_authoritative_host("delete-replicated-state")?;
        phase3a::validate_net_key("table-key", &table_key).map_err(invalid_arg)?;
        phase3a::validate_net_key("entry-key", &entry_key).map_err(invalid_arg)?;
        let cost = table_key.len().saturating_add(entry_key.len());
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::DeleteReplicatedState {
                table_key,
                entry_key,
            },
        );
        Ok(())
    }

    fn get_replicated_state(&mut self, table_key: String, entry_key: String) -> Option<Vec<u8>> {
        if self.v03_net_stage(false).is_err() {
            return None;
        }
        if phase3a::validate_net_key("table-key", &table_key).is_err()
            || phase3a::validate_net_key("entry-key", &entry_key).is_err()
        {
            return None;
        }
        self.scope
            .state()
            .phase3a()
            .and_then(|h| h.get_replicated_state(&self.id, &table_key, &entry_key))
    }

    fn list_replicated_keys(&mut self, table_key: String) -> Vec<String> {
        if self.v03_net_stage(false).is_err() {
            return Vec::new();
        }
        if phase3a::validate_net_key("table-key", &table_key).is_err() {
            return Vec::new();
        }
        self.scope
            .state()
            .phase3a()
            .map(|h| h.list_replicated_keys(&self.id, &table_key))
            .unwrap_or_default()
    }

    fn register_replicated_entity(
        &mut self,
        spec: coop_net::ReplicatedEntitySpec,
    ) -> Result<coop_net::OwnedHandle, types::Error> {
        self.v03_net_stage(true)?;
        self.require_authoritative_host("register-replicated-entity")?;
        let domain = ReplicatedEntitySpec {
            entity_key: spec.entity_key,
            kind: from_wit_entity_kind(spec.kind),
            pos: from_wit_vec3(spec.pos),
            rot: from_wit_quat(spec.rot),
            vel: from_wit_vec3(spec.vel),
            meta: spec.meta,
        };
        let validated = phase3a::validate_replicated_entity_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let current = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::ReplicatedEntity);
        if current >= phase3a::MAX_REPLICATED_ENTITIES_PER_MOD {
            return Err(failed(format!(
                "replicated entity quota ({}) exceeded",
                phase3a::MAX_REPLICATED_ENTITIES_PER_MOD
            )));
        }
        if state.has_effective_entity_key(&owner, &self.id, &validated.entity_key) {
            return Err(invalid_arg(format!(
                "replicated entity key {:?} is already registered",
                validated.entity_key
            )));
        }
        let cost = 40usize
            .saturating_add(validated.entity_key.len())
            .saturating_add(validated.meta.len());
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::ReplicatedEntity, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::RegisterReplicatedEntity {
                token,
                spec: validated,
            },
        );
        Ok(coop_net::OwnedHandle {
            token: token.get(),
            kind: coop_net::NetHandleKind::ReplicatedEntity,
        })
    }

    fn update_replicated_entity(
        &mut self,
        handle: coop_net::OwnedHandle,
        pos: types::Vec3,
        rot: v02::vehicles::Quat,
        vel: types::Vec3,
        meta: Option<Vec<u8>>,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        self.require_authoritative_host("update-replicated-entity")?;
        let token = self.check_replicated_entity_handle(handle)?;
        let (pos, rot, vel) = phase3a::validate_replicated_entity_update(
            from_wit_vec3(pos),
            from_wit_quat(rot),
            from_wit_vec3(vel),
            meta.as_deref(),
        )
        .map_err(invalid_arg)?;
        let cost = 40 + meta.as_ref().map_or(0, Vec::len);
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, cost) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state.record_phase3a_command(
            &owner,
            Phase3aCommand::UpdateReplicatedEntity {
                token,
                pos,
                rot,
                vel,
                meta,
            },
        );
        Ok(())
    }

    fn remove_replicated_entity(
        &mut self,
        handle: coop_net::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v03_net_stage(true)?;
        self.require_authoritative_host("remove-replicated-entity")?;
        let token = self.check_replicated_entity_handle(handle)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.check_net_rate(&self.id, 16) {
            return Err(failed("co-op mod channel rate limit exceeded"));
        }
        state
            .release_handle(&owner, token, owned_handles::HandleKind::ReplicatedEntity)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3a_command(&owner, Phase3aCommand::RemoveReplicatedEntity { token });
        Ok(())
    }

    fn get_replicated_entity(
        &mut self,
        entity_key: String,
    ) -> Option<coop_net::ReplicatedEntityState> {
        if self.v03_net_stage(false).is_err() {
            return None;
        }
        if phase3a::validate_net_key("entity-key", &entity_key).is_err() {
            return None;
        }
        self.scope
            .state()
            .phase3a()
            .and_then(|h| h.get_replicated_entity(&self.id, &entity_key))
            .map(|s| to_wit_entity_state(&s))
    }

    fn list_replicated_entities(&mut self) -> Vec<coop_net::ReplicatedEntityState> {
        if self.v03_net_stage(false).is_err() {
            return Vec::new();
        }
        self.scope
            .state()
            .phase3a()
            .map(|h| {
                h.list_replicated_entities(&self.id)
                    .iter()
                    .map(to_wit_entity_state)
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn from_wit_rgba(c: v02::hud_overlay::Rgba) -> Rgba {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn from_wit_brush_kind(b: world_builder::TerrainBrushKind) -> TerrainBrushKind {
    match b {
        world_builder::TerrainBrushKind::Raise => TerrainBrushKind::Raise,
        world_builder::TerrainBrushKind::Lower => TerrainBrushKind::Lower,
        world_builder::TerrainBrushKind::Flatten => TerrainBrushKind::Flatten,
        world_builder::TerrainBrushKind::Smooth => TerrainBrushKind::Smooth,
    }
}

impl world_builder::Host for Data {
    fn define_interior_cell(
        &mut self,
        spec: world_builder::InteriorCellSpec,
    ) -> Result<world_builder::OwnedHandle, types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let domain = InteriorCellSpec {
            cell_key: spec.cell_key,
            name: spec.name,
            bounds_min: from_wit_vec3(spec.bounds_min),
            bounds_max: from_wit_vec3(spec.bounds_max),
            ambient_color: from_wit_rgba(spec.ambient_color),
            ambient_intensity: spec.ambient_intensity,
            fog_color: from_wit_rgba(spec.fog_color),
            fog_near: spec.fog_near,
            fog_far: spec.fog_far,
            ambient_audio: spec.ambient_audio,
            default_spawn: SpawnPoint {
                pos: from_wit_vec3(spec.default_spawn.pos),
                yaw: spec.default_spawn.yaw,
            },
            shell_asset: spec.shell_asset,
            allow_fast_travel: spec.allow_fast_travel,
        };
        let validated = phase3b::validate_interior_cell_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_effective_interior_cell(&owner, &self.id, &validated.cell_key) {
            return Err(invalid_arg(format!(
                "interior cell {:?} is already defined",
                validated.cell_key
            )));
        }
        let current = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::InteriorCell);
        if current >= phase3b::MAX_INTERIOR_CELLS_PER_MOD {
            return Err(failed(format!(
                "interior cell quota exceeded (max {} per mod)",
                phase3b::MAX_INTERIOR_CELLS_PER_MOD
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::InteriorCell, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::DefineInteriorCell {
                token,
                spec: validated,
            },
        );
        Ok(world_builder::OwnedHandle {
            token: token.get(),
            kind: world_builder::WorldHandleKind::InteriorCell,
        })
    }

    fn register_door_portal(
        &mut self,
        spec: world_builder::DoorPortalSpec,
    ) -> Result<world_builder::OwnedHandle, types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let domain = DoorPortalSpec {
            portal_key: spec.portal_key,
            src_cell: spec.src_cell,
            src_pos: from_wit_vec3(spec.src_pos),
            src_radius: spec.src_radius,
            src_ref: spec.src_ref,
            dst_cell: spec.dst_cell,
            dst_pos: from_wit_vec3(spec.dst_pos),
            dst_yaw: spec.dst_yaw,
            prompt_text: spec.prompt_text,
            visual_asset: spec.visual_asset,
        };
        let validated = phase3b::validate_door_portal_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_effective_door_portal(&owner, &self.id, &validated.portal_key) {
            return Err(invalid_arg(format!(
                "door portal {:?} is already registered",
                validated.portal_key
            )));
        }
        if let Some(ref src) = validated.src_cell {
            if !state.has_effective_interior_cell(&owner, &self.id, src) {
                return Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("unknown src-cell {src:?}"),
                ));
            }
        }
        if let Some(ref dst) = validated.dst_cell {
            if !state.has_effective_interior_cell(&owner, &self.id, dst) {
                return Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("unknown dst-cell {dst:?}"),
                ));
            }
        }
        let current = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::DoorPortal);
        if current >= phase3b::MAX_DOOR_PORTALS_PER_MOD {
            return Err(failed(format!(
                "door portal quota exceeded (max {} per mod)",
                phase3b::MAX_DOOR_PORTALS_PER_MOD
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::DoorPortal, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::RegisterDoorPortal {
                token,
                spec: validated,
            },
        );
        Ok(world_builder::OwnedHandle {
            token: token.get(),
            kind: world_builder::WorldHandleKind::DoorPortal,
        })
    }

    fn teleport_to_interior(
        &mut self,
        cell_key: String,
        pos: Option<types::Vec3>,
        yaw: Option<f32>,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        phase3b::validate_world_key("cell-key", &cell_key).map_err(invalid_arg)?;
        let pos = match pos {
            Some(v) => {
                let p = from_wit_vec3(v);
                crate::phase2a::validate_vec3(p, "pos").map_err(invalid_arg)?;
                Some(p)
            }
            None => None,
        };
        if let Some(y) = yaw {
            if !y.is_finite() {
                return Err(invalid_arg("yaw must be finite"));
            }
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.has_effective_interior_cell(&owner, &self.id, &cell_key) {
            return Err(gameplay::error(
                ErrorCode::NotFound,
                format!("unknown interior cell {cell_key:?}"),
            ));
        }
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::TeleportToInterior { cell_key, pos, yaw },
        );
        Ok(())
    }

    fn exit_interior(&mut self) -> Result<(), types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.record_phase3b_command(&owner, Phase3bCommand::ExitInterior);
        Ok(())
    }

    fn bake_navmesh_region(
        &mut self,
        spec: world_builder::NavmeshRegionSpec,
    ) -> Result<world_builder::OwnedHandle, types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let domain = NavmeshRegionSpec {
            region_key: spec.region_key,
            cell: spec.cell,
            bounds_min: from_wit_vec3(spec.bounds_min),
            bounds_max: from_wit_vec3(spec.bounds_max),
            surfaces: spec
                .surfaces
                .into_iter()
                .map(|q| NavmeshQuad {
                    p0: from_wit_vec3(q.p0),
                    p1: from_wit_vec3(q.p1),
                    p2: from_wit_vec3(q.p2),
                    p3: from_wit_vec3(q.p3),
                })
                .collect(),
        };
        let validated = phase3b::validate_navmesh_region_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_effective_navmesh_region(&owner, &self.id, &validated.region_key) {
            return Err(invalid_arg(format!(
                "navmesh region {:?} is already baked",
                validated.region_key
            )));
        }
        if let Some(ref cell) = validated.cell {
            if !state.has_effective_interior_cell(&owner, &self.id, cell) {
                return Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("unknown interior cell {cell:?}"),
                ));
            }
        }
        let current = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::NavmeshRegion);
        if current >= phase3b::MAX_NAVMESH_REGIONS_PER_MOD {
            return Err(failed(format!(
                "navmesh region quota exceeded (max {} per mod)",
                phase3b::MAX_NAVMESH_REGIONS_PER_MOD
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::NavmeshRegion, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::BakeNavmeshRegion {
                token,
                spec: validated,
            },
        );
        Ok(world_builder::OwnedHandle {
            token: token.get(),
            kind: world_builder::WorldHandleKind::NavmeshRegion,
        })
    }

    fn clear_navmesh_region(
        &mut self,
        handle: world_builder::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        if handle.kind != world_builder::WorldHandleKind::NavmeshRegion {
            return Err(invalid_arg(
                "handle is not a world-builder navmesh-region handle",
            ));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("handle token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::NavmeshRegion)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3b_command(&owner, Phase3bCommand::ClearNavmeshRegion { token });
        Ok(())
    }

    fn set_terrain_sculpt_layer(
        &mut self,
        layer: String,
        spec: world_builder::TerrainSculptSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let domain = TerrainSculptSpec {
            brush: from_wit_brush_kind(spec.brush),
            center: from_wit_vec3(spec.center),
            radius: spec.radius,
            delta_height: spec.delta_height,
            falloff: spec.falloff,
            splat_color: spec.splat_color.map(from_wit_rgba),
        };
        let validated = phase3b::validate_terrain_sculpt_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.can_insert_sculpt_layer(&owner, &self.id, layer_name.as_str()) {
            return Err(failed(format!(
                "terrain sculpt layer quota exceeded (max {} per mod)",
                phase3b::MAX_TERRAIN_SCULPT_LAYERS_PER_MOD
            )));
        }
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::SetTerrainSculptLayer {
                layer: layer_name,
                spec: validated,
            },
        );
        Ok(())
    }

    fn clear_terrain_sculpt_layer(&mut self, layer: String) -> Result<(), types::Error> {
        self.v03_stage("world-builder", "world.build", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.record_phase3b_command(
            &owner,
            Phase3bCommand::ClearTerrainSculptLayer { layer: layer_name },
        );
        Ok(())
    }
}

impl render_fx::Host for Data {
    fn register_post_shader(
        &mut self,
        spec: render_fx::PostShaderSpec,
    ) -> Result<render_fx::OwnedHandle, types::Error> {
        self.v03_stage("render-fx", "render.shader", true)?;
        let shader_key = phase3c::validate_render_key("shader-key", &spec.shader_key)
            .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_effective_post_shader(&owner, &self.id, &shader_key) {
            return Err(invalid_arg(format!(
                "post-shader {:?} is already registered",
                shader_key
            )));
        }
        let owner_count = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::PostShader);
        if owner_count >= phase3c::MAX_POST_SHADERS_PER_MOD {
            return Err(failed(format!(
                "post-shader quota exceeded (max {} per mod)",
                phase3c::MAX_POST_SHADERS_PER_MOD
            )));
        }
        let global_count = state
            .handles()
            .kind_len(owned_handles::HandleKind::PostShader);
        if global_count >= phase3c::MAX_GLOBAL_POST_SHADERS {
            return Err(failed(format!(
                "global post-shader quota exceeded (max {})",
                phase3c::MAX_GLOBAL_POST_SHADERS
            )));
        }
        let budget = state.shader_budget();
        let validated = phase3c::compile_post_shader(
            shader_key, &spec.wgsl_source, spec.priority, &spec.params, budget,
        ).map_err(invalid_arg)?;
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::PostShader, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::RegisterPostShader {
                token,
                spec: validated,
            },
        );
        Ok(render_fx::OwnedHandle {
            token: token.get(),
            kind: render_fx::RenderFxHandleKind::PostShader,
        })
    }

    fn update_post_shader_uniforms(
        &mut self,
        handle: render_fx::OwnedHandle,
        params: Vec<f32>,
        enabled: bool,
    ) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.shader", true)?;
        if handle.kind != render_fx::RenderFxHandleKind::PostShader {
            return Err(invalid_arg("handle is not a render-fx post-shader handle"));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("handle token cannot be 0"))?;
        let validated = phase3c::validate_params(&params).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::PostShader)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::UpdatePostShaderUniforms {
                token,
                params: validated,
                enabled,
            },
        );
        Ok(())
    }

    fn remove_post_shader(&mut self, handle: render_fx::OwnedHandle) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.shader", true)?;
        if handle.kind != render_fx::RenderFxHandleKind::PostShader {
            return Err(invalid_arg("handle is not a render-fx post-shader handle"));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("handle token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::PostShader)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(&owner, Phase3cCommand::RemovePostShader { token });
        Ok(())
    }

    fn create_render_camera(
        &mut self,
        spec: render_fx::RenderCameraSpec,
    ) -> Result<render_fx::OwnedHandle, types::Error> {
        self.v03_stage("render-fx", "render.rtt", true)?;
        let domain = RenderCameraSpec {
            camera_key: spec.camera_key,
            pos: from_wit_vec3(spec.pos),
            rot: from_wit_quat(spec.rot),
            fov_deg: spec.fov_deg,
            width: spec.width,
            height: spec.height,
            update_hz: spec.update_hz,
        };
        let validated = phase3c::validate_render_camera_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_effective_render_camera(&owner, &self.id, &validated.camera_key) {
            return Err(invalid_arg(format!(
                "render-camera {:?} is already registered",
                validated.camera_key
            )));
        }
        let owner_count = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::RenderCamera);
        if owner_count >= phase3c::MAX_RENDER_CAMERAS_PER_MOD {
            return Err(failed(format!(
                "render-camera quota exceeded (max {} per mod)",
                phase3c::MAX_RENDER_CAMERAS_PER_MOD
            )));
        }
        let global_count = state
            .handles()
            .kind_len(owned_handles::HandleKind::RenderCamera);
        if global_count >= phase3c::MAX_GLOBAL_RENDER_CAMERAS {
            return Err(failed(format!(
                "global render-camera quota exceeded (max {})",
                phase3c::MAX_GLOBAL_RENDER_CAMERAS
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::RenderCamera, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::CreateRenderCamera {
                token,
                spec: validated,
            },
        );
        Ok(render_fx::OwnedHandle {
            token: token.get(),
            kind: render_fx::RenderFxHandleKind::RenderCamera,
        })
    }

    fn update_render_camera(
        &mut self,
        handle: render_fx::OwnedHandle,
        pos: types::Vec3,
        rot: v02::vehicles::Quat,
        fov_deg: f32,
        enabled: bool,
    ) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.rtt", true)?;
        if handle.kind != render_fx::RenderFxHandleKind::RenderCamera {
            return Err(invalid_arg("handle is not a render-fx render-camera handle"));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("handle token cannot be 0"))?;
        let pos = from_wit_vec3(pos);
        crate::phase2a::validate_vec3(pos, "pos").map_err(invalid_arg)?;
        let rot = phase3c::validate_quat("rot", from_wit_quat(rot)).map_err(invalid_arg)?;
        if !fov_deg.is_finite()
            || !(phase3c::MIN_RTT_FOV_DEG..=phase3c::MAX_RTT_FOV_DEG).contains(&fov_deg)
        {
            return Err(invalid_arg(format!(
                "fov-deg must be in {}..={}",
                phase3c::MIN_RTT_FOV_DEG,
                phase3c::MAX_RTT_FOV_DEG
            )));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::RenderCamera)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::UpdateRenderCamera {
                token,
                pos,
                rot,
                fov_deg,
                enabled,
            },
        );
        Ok(())
    }

    fn bind_render_camera_to_hud(
        &mut self,
        cam_handle: render_fx::OwnedHandle,
        rect: render_fx::HudRttSpec,
    ) -> Result<render_fx::OwnedHandle, types::Error> {
        self.v03_stage("render-fx", "render.rtt", true)?;
        if cam_handle.kind != render_fx::RenderFxHandleKind::RenderCamera {
            return Err(invalid_arg(
                "cam-handle is not a render-fx render-camera handle",
            ));
        }
        let cam_token = HandleToken::new(cam_handle.token)
            .ok_or_else(|| invalid_arg("cam-handle token cannot be 0"))?;
        let domain = HudRttSpec {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            border_color: rect.border_color.map(from_wit_rgba),
            border_width: rect.border_width,
            z_order: rect.z_order,
            label: rect.label,
        };
        let validated = phase3c::validate_hud_rtt_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, cam_token, owned_handles::HandleKind::RenderCamera)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        let current = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::HudRtt);
        if current >= phase3c::MAX_HUD_RTTS_PER_MOD {
            return Err(failed(format!(
                "hud-rtt quota exceeded (max {} per mod)",
                phase3c::MAX_HUD_RTTS_PER_MOD
            )));
        }
        let mut deps = std::collections::BTreeSet::new();
        deps.insert(cam_token);
        let hud_token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::HudRtt, 0),
                deps,
            )
            .map_err(scope_error)?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::BindRenderCameraToHud {
                hud_token,
                cam_token,
                rect: validated,
            },
        );
        Ok(render_fx::OwnedHandle {
            token: hud_token.get(),
            kind: render_fx::RenderFxHandleKind::HudRtt,
        })
    }

    fn bind_render_camera_to_mesh(
        &mut self,
        cam_handle: render_fx::OwnedHandle,
        mesh_handle: v02::modifier_types::OwnedHandle,
        part_name: Option<String>,
    ) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.rtt", true)?;
        if cam_handle.kind != render_fx::RenderFxHandleKind::RenderCamera {
            return Err(invalid_arg(
                "cam-handle is not a render-fx render-camera handle",
            ));
        }
        if mesh_handle.kind != v02::modifier_types::HandleKind::MeshInstance {
            return Err(invalid_arg("mesh-handle must have kind mesh-instance"));
        }
        let cam_token = HandleToken::new(cam_handle.token)
            .ok_or_else(|| invalid_arg("cam-handle token cannot be 0"))?;
        let mesh_token = HandleToken::new(mesh_handle.token)
            .ok_or_else(|| invalid_arg("mesh-handle token cannot be 0"))?;
        let part_name = phase3c::validate_part_name(&part_name).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, cam_token, owned_handles::HandleKind::RenderCamera)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state
            .handles()
            .get(&owner, mesh_token, owned_handles::HandleKind::MeshInstance)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::BindRenderCameraToMesh {
                cam_token,
                mesh_token,
                part_name,
            },
        );
        Ok(())
    }

    fn destroy_render_camera(
        &mut self,
        handle: render_fx::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.rtt", true)?;
        if handle.kind != render_fx::RenderFxHandleKind::RenderCamera {
            return Err(invalid_arg("handle is not a render-fx render-camera handle"));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("handle token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::RenderCamera)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(&owner, Phase3cCommand::DestroyRenderCamera { token });
        Ok(())
    }

    fn set_material_override_layer(
        &mut self,
        layer: String,
        spec: render_fx::MaterialOverrideSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.material", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        let target = match spec.target {
            render_fx::MaterialTarget::WorldRef(id) => MaterialTarget::WorldRef(id),
            render_fx::MaterialTarget::MeshHandle(h) => {
                if h.kind != v02::modifier_types::HandleKind::MeshInstance {
                    return Err(invalid_arg(
                        "material target mesh-handle must have kind mesh-instance",
                    ));
                }
                let token = HandleToken::new(h.token)
                    .ok_or_else(|| invalid_arg("mesh-handle token cannot be 0"))?;
                state
                    .handles()
                    .get(&owner, token, owned_handles::HandleKind::MeshInstance)
                    .map_err(|e| scope_error(ScopeError::Handle(e)))?;
                MaterialTarget::MeshHandle(token)
            }
            render_fx::MaterialTarget::Form(id) => MaterialTarget::Form(id),
            render_fx::MaterialTarget::GlobalWetness => MaterialTarget::GlobalWetness,
        };
        let domain = MaterialOverrideSpec {
            target,
            roughness_scale: spec.roughness_scale,
            metallic_override: spec.metallic_override,
            wetness: spec.wetness,
            snow_amount: spec.snow_amount,
            emissive_color: spec.emissive_color.map(from_wit_rgba),
            emissive_pulse_hz: spec.emissive_pulse_hz,
            hologram_dissolve: spec.hologram_dissolve,
        };
        let validated = phase3c::validate_material_override_spec(&domain).map_err(invalid_arg)?;
        if !state.can_insert_material_layer(&owner, &self.id, layer_name.as_str()) {
            return Err(failed(format!(
                "material override layer quota exceeded (max {} per mod)",
                phase3c::MAX_MATERIAL_LAYERS_PER_MOD
            )));
        }
        let scope_target = format!("{MATERIAL_LAYER_TARGET_PREFIX}.{}", layer_name.as_str());
        state
            .upsert_layers(
                &owner,
                0,
                vec![crate::modifiers::LayerRow {
                    target: scope_target,
                    name: layer_name.clone(),
                    layer: crate::modifiers::Layer {
                        priority: 0,
                        weight: 1.0,
                        mode: crate::modifiers::BlendMode::Override,
                        value: 1.0,
                    },
                }],
            )
            .map_err(scope_error)?;
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::SetMaterialOverrideLayer {
                layer: layer_name,
                spec: validated,
            },
        );
        Ok(())
    }

    fn clear_material_override_layer(&mut self, layer: String) -> Result<(), types::Error> {
        self.v03_stage("render-fx", "render.material", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let _ = state.clear_layer_prefix(&owner, MATERIAL_LAYER_TARGET_PREFIX, &layer_name);
        state.record_phase3c_command(
            &owner,
            Phase3cCommand::ClearMaterialOverrideLayer { layer: layer_name },
        );
        Ok(())
    }
}

fn from_wit_event_kind_v03(kind: events_v03::EventKindV03) -> EventKindV03 {
    match kind {
        events_v03::EventKindV03::NetMessage => EventKindV03::NetMessage,
        events_v03::EventKindV03::ReplicatedStateChanged => EventKindV03::ReplicatedStateChanged,
        events_v03::EventKindV03::ReplicatedEntityUpdated => EventKindV03::ReplicatedEntityUpdated,
        events_v03::EventKindV03::PeerJoined => EventKindV03::PeerJoined,
        events_v03::EventKindV03::PeerLeft => EventKindV03::PeerLeft,
        events_v03::EventKindV03::PortalTraversed => EventKindV03::PortalTraversed,
        events_v03::EventKindV03::InteropTopic => EventKindV03::InteropTopic,
        events_v03::EventKindV03::UiMenu => EventKindV03::UiMenu,
        events_v03::EventKindV03::SimAgentTick => EventKindV03::SimAgentTick,
        events_v03::EventKindV03::SimAgentMaterialized => EventKindV03::SimAgentMaterialized,
        events_v03::EventKindV03::SimAgentDematerialized => EventKindV03::SimAgentDematerialized,
    }
}

impl mod_interop::Host for Data {
    async fn export_function(
        &mut self,
        fn_name: String,
        schema_hint: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("mod-interop", "interop.export", true)?;
        phase3d::validate_interop_key("fn-name", &fn_name).map_err(invalid_arg)?;
        phase3d::validate_schema_hint(&schema_hint).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .interop_export_function(&owner, fn_name, schema_hint)
            .map_err(failed)
    }

    async fn unexport_function(&mut self, fn_name: String) -> Result<(), types::Error> {
        self.v03_stage("mod-interop", "interop.export", true)?;
        phase3d::validate_interop_key("fn-name", &fn_name).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .interop_unexport_function(&owner, &fn_name)
            .map_err(|msg| gameplay::error(ErrorCode::NotFound, msg))
    }

    async fn publish_topic(
        &mut self,
        topic: String,
        payload: Vec<u8>,
    ) -> Result<u32, types::Error> {
        self.v03_stage("mod-interop", "interop.export", true)?;
        phase3d::validate_interop_key("topic", &topic).map_err(invalid_arg)?;
        phase3d::validate_interop_payload("publish-topic", &payload).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .interop_publish_topic(&owner, topic, payload)
            .map_err(failed)
    }

    async fn subscribe_topic(
        &mut self,
        publisher_mod_id: String,
        topic: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("mod-interop", "interop.call", true)?;
        crate::validate_id(&publisher_mod_id)
            .map_err(|e| invalid_arg(e.to_string()))?;
        phase3d::validate_interop_key("topic", &topic).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .interop_subscribe_topic(&owner, publisher_mod_id, topic)
            .map_err(failed)
    }

    async fn unsubscribe_topic(
        &mut self,
        publisher_mod_id: String,
        topic: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("mod-interop", "interop.call", true)?;
        crate::validate_id(&publisher_mod_id)
            .map_err(|e| invalid_arg(e.to_string()))?;
        phase3d::validate_interop_key("topic", &topic).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .interop_unsubscribe_topic(&owner, &publisher_mod_id, &topic)
            .map_err(|msg| gameplay::error(ErrorCode::NotFound, msg))
    }

    async fn call_mod(
        &mut self,
        target_mod_id: String,
        fn_name: String,
        payload: Vec<u8>,
    ) -> Result<Vec<u8>, types::Error> {
        if target_mod_id == ":surface-weather" {
            return self.surface_call(&fn_name, &payload);
        }
        // Fuel-carved override is installed via `linker_v03` `func_wrap_async`;
        // this fallback keeps the trait impl complete and safe.
        self.v03_stage("mod-interop", "interop.call", true)?;
        crate::validate_id(&target_mod_id).map_err(|e| invalid_arg(e.to_string()))?;
        phase3d::validate_interop_key("fn-name", &fn_name).map_err(invalid_arg)?;
        phase3d::validate_interop_payload("call-mod", &payload).map_err(invalid_arg)?;
        let cost = target_mod_id
            .len()
            .saturating_add(fn_name.len())
            .saturating_add(payload.len());
        if !self.scope.state().interop_mut().check_call_rate(&self.id, cost) {
            return Err(failed("interop call-mod rate limit exceeded"));
        }
        let caller_id = self.id.clone();
        let (result, _) = self
            .bridge
            .request(move |host, game| {
                host.invoke_interop_call(
                    caller_id,
                    target_mod_id,
                    fn_name,
                    payload,
                    super::CALL_FUEL,
                    game,
                )
            })
            .await;
        result
    }

    async fn list_mod_exports(
        &mut self,
        target_mod_id: Option<String>,
    ) -> Vec<mod_interop::ExportedFnInfo> {
        if self.v03_stage("mod-interop", "interop.call", false).is_err() {
            return Vec::new();
        }
        self.scope
            .state()
            .interop_list_exports(target_mod_id.as_deref())
            .into_iter()
            .map(|e| mod_interop::ExportedFnInfo {
                mod_id: e.mod_id,
                fn_name: e.fn_name,
                schema_hint: e.schema_hint,
            })
            .collect()
    }

    async fn list_loaded_mods(&mut self) -> Vec<mod_interop::LoadedModInfo> {
        if self.v03_stage("mod-interop", "interop.call", false).is_err() {
            return Vec::new();
        }
        let versions = self.loaded.read().unwrap();
        let apis = self.loaded_api.read().unwrap();
        versions
            .iter()
            .map(|(mod_id, version)| mod_interop::LoadedModInfo {
                mod_id: mod_id.clone(),
                version: version.clone(),
                api: apis
                    .get(mod_id)
                    .map_or("0.1", |a| a.as_str())
                    .to_owned(),
            })
            .collect()
    }
}

/// Fuel-carved `mod-interop.call-mod` linker wrapper so nested cross-mod calls
/// cannot amplify total turn fuel beyond the caller's remaining budget.
pub(super) async fn call_mod_with_fuel(
    store: &mut wasmtime::StoreContextMut<'_, Data>,
    target_mod_id: String,
    fn_name: String,
    payload: Vec<u8>,
) -> Result<Vec<u8>, types::Error> {
    if target_mod_id == ":surface-weather" {
        return store.data().surface_call(&fn_name, &payload);
    }
    store
        .data()
        .v03_stage("mod-interop", "interop.call", true)?;
    crate::validate_id(&target_mod_id).map_err(|e| invalid_arg(e.to_string()))?;
    phase3d::validate_interop_key("fn-name", &fn_name).map_err(invalid_arg)?;
    phase3d::validate_interop_payload("call-mod", &payload).map_err(invalid_arg)?;
    let caller_id = store.data().id.clone();
    let cost = target_mod_id
        .len()
        .saturating_add(fn_name.len())
        .saturating_add(payload.len());
    if !store
        .data()
        .scope
        .state()
        .interop_mut()
        .check_call_rate(&caller_id, cost)
    {
        return Err(failed("interop call-mod rate limit exceeded"));
    }
    let caller_remaining = store.get_fuel().unwrap_or(0);
    if caller_remaining < phase3d::MIN_INTEROP_CALL_FUEL {
        return Err(failed("insufficient caller fuel for interop call"));
    }
    let callee_budget = caller_remaining.min(super::CALL_FUEL);
    let bridge = store.data().bridge.clone();
    let (result, callee_used) = bridge
        .request(move |host, game| {
            host.invoke_interop_call(
                caller_id,
                target_mod_id,
                fn_name,
                payload,
                callee_budget,
                game,
            )
        })
        .await;
    let remaining_after = caller_remaining.saturating_sub(callee_used);
    let _ = store.set_fuel(remaining_after);
    result
}

impl events_v03::Host for Data {
    fn subscribe_v03(&mut self, kind: events_v03::EventKindV03) {
        if self.v03_stage("events-v03", "events", true).is_err() {
            return;
        }
        let kind = from_wit_event_kind_v03(kind);
        if kind.is_network() && self.v03_net_stage(false).is_err() {
            return;
        }
        self.extensions.events_v03_mask |= kind.bit();
    }

    fn unsubscribe_v03(&mut self, kind: events_v03::EventKindV03) {
        if self.v03_stage("events-v03", "events", true).is_err() {
            return;
        }
        self.extensions.events_v03_mask &= !from_wit_event_kind_v03(kind).bit();
    }
}

fn from_wit_ik_solver(s: anim_ik::IkSolver) -> IkSolver {
    match s {
        anim_ik::IkSolver::TwoBone => IkSolver::TwoBone,
        anim_ik::IkSolver::Fabrik => IkSolver::Fabrik,
    }
}

fn from_wit_ik_limb(l: anim_ik::IkLimb) -> IkLimb {
    match l {
        anim_ik::IkLimb::LeftArm => IkLimb::LeftArm,
        anim_ik::IkLimb::RightArm => IkLimb::RightArm,
        anim_ik::IkLimb::LeftLeg => IkLimb::LeftLeg,
        anim_ik::IkLimb::RightLeg => IkLimb::RightLeg,
        anim_ik::IkLimb::HeadLook => IkLimb::HeadLook,
        anim_ik::IkLimb::CustomChain => IkLimb::CustomChain,
    }
}

fn from_wit_ragdoll_group(g: anim_ik::RagdollBoneGroup) -> RagdollBoneGroup {
    match g {
        anim_ik::RagdollBoneGroup::UpperBody => RagdollBoneGroup::UpperBody,
        anim_ik::RagdollBoneGroup::Head => RagdollBoneGroup::Head,
        anim_ik::RagdollBoneGroup::LeftArm => RagdollBoneGroup::LeftArm,
        anim_ik::RagdollBoneGroup::RightArm => RagdollBoneGroup::RightArm,
        anim_ik::RagdollBoneGroup::Torso => RagdollBoneGroup::Torso,
        anim_ik::RagdollBoneGroup::FullBody => RagdollBoneGroup::FullBody,
    }
}

fn parse_rig_handle(handle: anim_ik::OwnedHandle) -> Result<HandleToken, types::Error> {
    if handle.kind != anim_ik::AnimIkHandleKind::SkinnedRig {
        return Err(invalid_arg("handle is not an anim-ik skinned-rig handle"));
    }
    HandleToken::new(handle.token).ok_or_else(|| invalid_arg("handle token cannot be 0"))
}

impl anim_ik::Host for Data {
    fn spawn_skinned_rig(
        &mut self,
        spec: anim_ik::SkinnedRigSpec,
    ) -> Result<anim_ik::OwnedHandle, types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let domain = SkinnedRigSpec {
            asset_path: spec.asset_path,
            pos: from_wit_vec3(spec.pos),
            rot: from_wit_quat(spec.rot),
            scale: spec.scale,
            initial_clip: spec.initial_clip,
            looping: spec.looping,
            speed: spec.speed,
        };
        let validated = phase3e::validate_skinned_rig_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        let owner_count = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::SkinnedRig);
        if owner_count >= phase3e::MAX_SKINNED_RIGS_PER_MOD {
            return Err(failed(format!(
                "skinned rig quota exceeded (max {} per mod)",
                phase3e::MAX_SKINNED_RIGS_PER_MOD
            )));
        }
        let global_count = state
            .handles()
            .kind_len(owned_handles::HandleKind::SkinnedRig);
        if global_count >= phase3e::MAX_GLOBAL_SKINNED_RIGS {
            return Err(failed(format!(
                "global skinned rig quota exceeded (max {})",
                phase3e::MAX_GLOBAL_SKINNED_RIGS
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::SkinnedRig, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::SpawnSkinnedRig {
                token,
                spec: validated,
            },
        );
        Ok(anim_ik::OwnedHandle {
            token: token.get(),
            kind: anim_ik::AnimIkHandleKind::SkinnedRig,
        })
    }

    fn set_rig_transform(
        &mut self,
        handle: anim_ik::OwnedHandle,
        pos: types::Vec3,
        rot: v02::vehicles::Quat,
        scale: f32,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let pos_arr = from_wit_vec3(pos);
        crate::phase2a::validate_vec3(pos_arr, "rig pos").map_err(invalid_arg)?;
        let rot_arr = phase3e::validate_quat("rig rot", from_wit_quat(rot)).map_err(invalid_arg)?;
        let scale = phase3e::validate_rig_scale(scale).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        // Motion tickets are synchronous; the engine applies this pose later.
        if let Some(scene) = state.phase3b() {
            scene.direct_transform(&owner, token);
        }
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::SetRigTransform {
                token,
                pos: pos_arr,
                rot: rot_arr,
                scale,
            },
        );
        Ok(())
    }

    fn play_rig_clip(
        &mut self,
        handle: anim_ik::OwnedHandle,
        clip_name: String,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let clip_name = phase3e::validate_name("clip-name", &clip_name).map_err(invalid_arg)?;
        let weight = phase3e::validate_unit_weight("clip weight", weight).map_err(invalid_arg)?;
        let speed = phase3e::validate_clip_speed(speed).map_err(invalid_arg)?;
        let blend_secs =
            phase3e::validate_blend_secs("blend-secs", blend_secs).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::PlayRigClip {
                token,
                clip_name,
                weight,
                speed,
                looping,
                blend_secs,
            },
        );
        Ok(())
    }

    fn stop_rig_clip(
        &mut self,
        handle: anim_ik::OwnedHandle,
        clip_name: String,
        blend_out_secs: f32,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let clip_name = phase3e::validate_name("clip-name", &clip_name).map_err(invalid_arg)?;
        let blend_out_secs =
            phase3e::validate_blend_secs("blend-out-secs", blend_out_secs).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::StopRigClip {
                token,
                clip_name,
                blend_out_secs,
            },
        );
        Ok(())
    }

    fn set_rig_joint_override(
        &mut self,
        handle: anim_ik::OwnedHandle,
        joint_name: String,
        rot_euler_deg: types::Vec3,
        pos_offset: types::Vec3,
        weight: f32,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let joint_name = phase3e::validate_name("joint-name", &joint_name).map_err(invalid_arg)?;
        let rot_arr = from_wit_vec3(rot_euler_deg);
        crate::phase2a::validate_vec3(rot_arr, "rot-euler-deg").map_err(invalid_arg)?;
        let pos_arr = from_wit_vec3(pos_offset);
        crate::phase2a::validate_vec3(pos_arr, "pos-offset").map_err(invalid_arg)?;
        let weight =
            phase3e::validate_unit_weight("joint override weight", weight).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::SetRigJointOverride {
                token,
                joint_name,
                rot_euler_deg: rot_arr,
                pos_offset: pos_arr,
                weight,
            },
        );
        Ok(())
    }

    fn clear_rig_joint_override(
        &mut self,
        handle: anim_ik::OwnedHandle,
        joint_name: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let joint_name = phase3e::validate_name("joint-name", &joint_name).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::ClearRigJointOverride { token, joint_name },
        );
        Ok(())
    }

    fn destroy_skinned_rig(&mut self, handle: anim_ik::OwnedHandle) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let token = parse_rig_handle(handle)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3e_command(&owner, Phase3eCommand::DestroySkinnedRig { token });
        Ok(())
    }

    fn set_ik_target(
        &mut self,
        layer: String,
        spec: anim_ik::IkTargetSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        let subject = match spec.subject {
            anim_ik::IkSubject::Actor(actor_ref) => IkSubject::Actor(actor_ref),
            anim_ik::IkSubject::Rig(rig_handle) => {
                let token = parse_rig_handle(rig_handle)?;
                state
                    .handles()
                    .get(&owner, token, owned_handles::HandleKind::SkinnedRig)
                    .map_err(|e| scope_error(ScopeError::Handle(e)))?;
                IkSubject::Rig(token)
            }
        };
        let domain = IkTargetSpec {
            subject,
            solver: from_wit_ik_solver(spec.solver),
            limb: from_wit_ik_limb(spec.limb),
            chain_bones: spec.chain_bones,
            target_pos: from_wit_vec3(spec.target_pos),
            pole_vec: spec.pole_vec.map(from_wit_vec3),
            weight: spec.weight,
            iterations: spec.iterations,
        };
        let validated = phase3e::validate_ik_target_spec(&domain).map_err(invalid_arg)?;
        if !state.can_insert_ik_layer(&owner, &self.id, layer_name.as_str()) {
            return Err(failed(format!(
                "IK layer quota exceeded (max {} per mod)",
                phase3e::MAX_IK_LAYERS_PER_MOD
            )));
        }
        let scope_target = format!("{IK_LAYER_TARGET_PREFIX}.{}", layer_name.as_str());
        state
            .upsert_layers(
                &owner,
                0,
                vec![crate::modifiers::LayerRow {
                    target: scope_target,
                    name: layer_name.clone(),
                    layer: crate::modifiers::Layer {
                        priority: 0,
                        weight: 1.0,
                        mode: crate::modifiers::BlendMode::Override,
                        value: 1.0,
                    },
                }],
            )
            .map_err(scope_error)?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::SetIkTarget {
                layer: layer_name,
                spec: validated,
            },
        );
        Ok(())
    }

    fn clear_ik_target(&mut self, layer: String) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let _ = state.clear_layer_prefix(&owner, IK_LAYER_TARGET_PREFIX, &layer_name);
        state.record_phase3e_command(&owner, Phase3eCommand::ClearIkTarget { layer: layer_name });
        Ok(())
    }

    fn clear_all_ik_targets(&mut self) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let _ = state.clear_all_layers_prefix(&owner, IK_LAYER_TARGET_PREFIX);
        state.record_phase3e_command(&owner, Phase3eCommand::ClearAllIkTargets);
        Ok(())
    }

    fn set_active_ragdoll(
        &mut self,
        layer: String,
        spec: anim_ik::ActiveRagdollSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let domain = ActiveRagdollSpec {
            actor: spec.actor,
            bone_group: from_wit_ragdoll_group(spec.bone_group),
            blend_weight: spec.blend_weight,
            stiffness: spec.stiffness,
            damping: spec.damping,
            max_angle_deg: spec.max_angle_deg,
        };
        let validated = phase3e::validate_active_ragdoll_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        if !state.can_insert_ragdoll_layer(&owner, &self.id, layer_name.as_str()) {
            return Err(failed(format!(
                "active ragdoll layer quota exceeded (max {} per mod)",
                phase3e::MAX_RAGDOLL_LAYERS_PER_MOD
            )));
        }
        let scope_target = format!("{RAGDOLL_LAYER_TARGET_PREFIX}.{}", layer_name.as_str());
        state
            .upsert_layers(
                &owner,
                0,
                vec![crate::modifiers::LayerRow {
                    target: scope_target,
                    name: layer_name.clone(),
                    layer: crate::modifiers::Layer {
                        priority: 0,
                        weight: 1.0,
                        mode: crate::modifiers::BlendMode::Override,
                        value: 1.0,
                    },
                }],
            )
            .map_err(scope_error)?;
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::SetActiveRagdoll {
                layer: layer_name,
                spec: validated,
            },
        );
        Ok(())
    }

    fn impulse_active_ragdoll(
        &mut self,
        actor: u32,
        bone_group: anim_ik::RagdollBoneGroup,
        impulse: types::Vec3,
        duration_secs: f32,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let (clamped_impulse, duration_secs) =
            phase3e::validate_ragdoll_impulse(actor, from_wit_vec3(impulse), duration_secs)
                .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::ImpulseActiveRagdoll {
                actor,
                bone_group: from_wit_ragdoll_group(bone_group),
                impulse: clamped_impulse,
                duration_secs,
            },
        );
        Ok(())
    }

    fn clear_active_ragdoll(&mut self, layer: String) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let _ = state.clear_layer_prefix(&owner, RAGDOLL_LAYER_TARGET_PREFIX, &layer_name);
        state.record_phase3e_command(
            &owner,
            Phase3eCommand::ClearActiveRagdoll { layer: layer_name },
        );
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Pillar 6 (3F): Full Interactive UI Framework (`ui-menus` / `ui.menus`)
// ---------------------------------------------------------------------------

fn to_wit_ui_menu_event_kind(kind: UiMenuEventKind) -> ui_menus::UiMenuEventKind {
    match kind {
        UiMenuEventKind::Clicked => ui_menus::UiMenuEventKind::Clicked,
        UiMenuEventKind::TabChanged => ui_menus::UiMenuEventKind::TabChanged,
        UiMenuEventKind::SliderChanged => ui_menus::UiMenuEventKind::SliderChanged,
        UiMenuEventKind::ToggleChanged => ui_menus::UiMenuEventKind::ToggleChanged,
        UiMenuEventKind::TextChanged => ui_menus::UiMenuEventKind::TextChanged,
        UiMenuEventKind::TextSubmitted => ui_menus::UiMenuEventKind::TextSubmitted,
        UiMenuEventKind::ListSelected => ui_menus::UiMenuEventKind::ListSelected,
        UiMenuEventKind::GridDropped => ui_menus::UiMenuEventKind::GridDropped,
        UiMenuEventKind::PanelClosed => ui_menus::UiMenuEventKind::PanelClosed,
    }
}

fn from_wit_ui_layout_mode(m: ui_menus::UiLayoutMode) -> UiLayoutMode {
    match m {
        ui_menus::UiLayoutMode::FlexColumn => UiLayoutMode::FlexColumn,
        ui_menus::UiLayoutMode::FlexRow => UiLayoutMode::FlexRow,
        ui_menus::UiLayoutMode::Grid => UiLayoutMode::Grid,
    }
}

fn from_wit_text_align(a: v02::hud_overlay::TextAlign) -> crate::phase2b1::TextAlign {
    match a {
        v02::hud_overlay::TextAlign::Left => crate::phase2b1::TextAlign::Left,
        v02::hud_overlay::TextAlign::Center => crate::phase2b1::TextAlign::Center,
        v02::hud_overlay::TextAlign::Right => crate::phase2b1::TextAlign::Right,
    }
}

fn from_wit_grid_slot(s: ui_menus::UiGridSlot) -> UiGridSlot {
    UiGridSlot {
        index: s.index,
        item_id: s.item_id,
        label: s.label,
        count: s.count,
        icon_path: s.icon_path,
        tint: s.tint.map(from_wit_rgba),
    }
}

fn ui_panel_token(handle: ui_menus::OwnedHandle) -> Result<HandleToken, types::Error> {
    if handle.kind != ui_menus::UiHandleKind::UiPanel {
        return Err(invalid_arg("expected a ui-panel handle"));
    }
    HandleToken::new(handle.token).ok_or_else(|| invalid_arg("invalid ui-panel handle token 0"))
}

impl Data {
    /// This frame's controller state, or none without `input.bind` / outside the
    /// gameplay tier (the getters then answer zero and empty) (#8003).
    fn pad_snapshot(&self) -> Option<crate::phase2b::PadSnapshot> {
        self.v03_stage("pad-input", "input.bind", false).ok()?;
        Some(self.scope.state().phase2b()?.pad_snapshot())
    }
}

impl pad_input::Host for Data {
    fn pad_active(&mut self) -> bool {
        self.pad_snapshot().is_some_and(|p| p.active)
    }

    fn pad_axis(&mut self, axis: pad_input::PadAxisKind) -> f32 {
        use crate::phase2b::PadAxisKind;
        let kind = match axis {
            pad_input::PadAxisKind::LeftX => PadAxisKind::LeftX,
            pad_input::PadAxisKind::LeftY => PadAxisKind::LeftY,
            pad_input::PadAxisKind::RightX => PadAxisKind::RightX,
            pad_input::PadAxisKind::RightY => PadAxisKind::RightY,
            pad_input::PadAxisKind::LeftTrigger => PadAxisKind::LeftTrigger,
            pad_input::PadAxisKind::RightTrigger => PadAxisKind::RightTrigger,
        };
        self.pad_snapshot().map_or(0.0, |p| p.axis(kind))
    }

    fn stick_samples(&mut self, stick: pad_input::PadStick) -> Vec<pad_input::StickSample> {
        use crate::phase2b::{PadStick, MAX_STICK_SAMPLES};
        let stick = match stick {
            pad_input::PadStick::Left => PadStick::Left,
            pad_input::PadStick::Right => PadStick::Right,
        };
        let Some(pad) = self.pad_snapshot() else {
            return Vec::new();
        };
        let samples = pad.samples(stick);
        // The bridge already keeps at most MAX_STICK_SAMPLES; a host that does not
        // still hands the guest only the newest ones.
        samples[samples.len().saturating_sub(MAX_STICK_SAMPLES)..]
            .iter()
            .map(|&[x, y]| pad_input::StickSample { x, y })
            .collect()
    }
}

impl player_facing::Host for Data {
    fn hold_facing(&mut self, yaw_rad: f32) -> Result<(), types::Error> {
        self.v03_stage("player-facing", "physics.write", true)?;
        if !yaw_rad.is_finite() {
            return Err(invalid_arg("yaw-rad must be finite"));
        }
        let yaw = yaw_rad.rem_euclid(std::f32::consts::TAU);
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            crate::phase2b::Phase2bCommand::HoldFacing { owner: owner.clone(), yaw: Some(yaw) },
        );
        Ok(())
    }

    fn release_facing(&mut self) -> Result<(), types::Error> {
        self.v03_stage("player-facing", "physics.write", true)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            crate::phase2b::Phase2bCommand::HoldFacing { owner: owner.clone(), yaw: None },
        );
        Ok(())
    }

    fn put_weapon_away(&mut self) -> Result<(), types::Error> {
        self.v03_stage("player-facing", "physics.write", true)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(&owner, crate::phase2b::Phase2bCommand::PutWeaponAway { owner: owner.clone() });
        Ok(())
    }
}

/// The most bytes a mod hands its visual tier at once (`visual-share`).
pub(super) const VISUAL_SHARE_MAX: usize = 4096;

impl visual_share::Host for Data {
    fn publish(&mut self, data: Vec<u8>) -> Result<(), types::Error> {
        self.v03_stage("visual-share", "visual.bones", true)?;
        if data.len() > VISUAL_SHARE_MAX {
            return Err(invalid_arg(format!(
                "visual-share holds at most {VISUAL_SHARE_MAX} bytes ({} given)",
                data.len()
            )));
        }
        *self.visual_share.lock().unwrap() = Some(data);
        Ok(())
    }

    fn latest(&mut self) -> Result<Option<Vec<u8>>, types::Error> {
        if self.api < crate::ApiVersion::V03 {
            return Err(denied(format!(
                "visual-share requires api = \"0.3\" (manifest declares api = \"{}\")",
                self.api.as_str()
            )));
        }
        self.check_permission("visual.bones")?;
        Ok(self.visual_share.lock().unwrap().clone())
    }
}

impl ui_menus::Host for Data {
    fn create_panel(
        &mut self,
        spec: ui_menus::UiPanelSpec,
    ) -> Result<ui_menus::OwnedHandle, types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let domain = UiPanelSpec {
            panel_key: spec.panel_key,
            title: spec.title,
            x: spec.x,
            y: spec.y,
            w: spec.w,
            h: spec.h,
            modal: spec.modal,
            layout: from_wit_ui_layout_mode(spec.layout),
            grid_columns: spec.grid_columns,
            bg_color: from_wit_rgba(spec.bg_color),
            border_color: from_wit_rgba(spec.border_color),
            accent_color: from_wit_rgba(spec.accent_color),
            visible: spec.visible,
        };
        let validated = phase3f::validate_panel_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let owner_count = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::UiPanel);
        if owner_count >= phase3f::MAX_UI_PANELS_PER_MOD {
            return Err(failed(format!(
                "ui-panel per-mod quota exceeded (max {})",
                phase3f::MAX_UI_PANELS_PER_MOD
            )));
        }
        let global_count = state
            .handles()
            .kind_len(owned_handles::HandleKind::UiPanel);
        if global_count >= phase3f::MAX_GLOBAL_UI_PANELS {
            return Err(failed(format!(
                "ui-panel global quota exceeded (max {})",
                phase3f::MAX_GLOBAL_UI_PANELS
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::UiPanel, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3f_command(
            &owner,
            Phase3fCommand::CreatePanel {
                token,
                spec: validated,
            },
        );
        Ok(ui_menus::OwnedHandle {
            token: token.get(),
            kind: ui_menus::UiHandleKind::UiPanel,
        })
    }

    fn set_panel_visible(
        &mut self,
        panel: ui_menus::OwnedHandle,
        visible: bool,
    ) -> Result<(), types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let token = ui_panel_token(panel)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::UiPanel)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3f_command(&owner, Phase3fCommand::SetPanelVisible { token, visible });
        Ok(())
    }

    fn upsert_widget(
        &mut self,
        panel: ui_menus::OwnedHandle,
        widget: ui_menus::UiWidgetSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let token = ui_panel_token(panel)?;
        let kind = match widget.kind {
            ui_menus::UiWidgetKind::Label(l) => UiWidgetKind::Label(UiLabelSpec {
                text: l.text,
                font_size: l.font_size,
                color: from_wit_rgba(l.color),
                align: from_wit_text_align(l.align),
            }),
            ui_menus::UiWidgetKind::Tabs(t) => UiWidgetKind::Tabs(UiTabsSpec {
                labels: t.labels,
                active_index: t.active_index,
            }),
            ui_menus::UiWidgetKind::Button(b) => UiWidgetKind::Button(UiButtonSpec {
                label: b.label,
                enabled: b.enabled,
                accent: b.accent,
            }),
            ui_menus::UiWidgetKind::Slider(s) => UiWidgetKind::Slider(UiSliderSpec {
                label: s.label,
                min: s.min,
                max: s.max,
                step: s.step,
                value: s.value,
            }),
            ui_menus::UiWidgetKind::Toggle(t) => UiWidgetKind::Toggle(UiToggleSpec {
                label: t.label,
                checked: t.checked,
            }),
            ui_menus::UiWidgetKind::TextInput(ti) => UiWidgetKind::TextInput(UiTextInputSpec {
                label: ti.label,
                placeholder: ti.placeholder,
                text: ti.text,
                max_len: ti.max_len,
            }),
            ui_menus::UiWidgetKind::ScrollList(sl) => UiWidgetKind::ScrollList(UiScrollListSpec {
                items: sl
                    .items
                    .into_iter()
                    .map(|i| UiListItem {
                        id: i.id,
                        label: i.label,
                        sublabel: i.sublabel,
                        badge: i.badge,
                    })
                    .collect(),
                selected_id: sl.selected_id,
                max_height_px: sl.max_height_px,
            }),
            ui_menus::UiWidgetKind::InventoryGrid(g) => {
                UiWidgetKind::InventoryGrid(UiInventoryGridSpec {
                    cols: g.cols,
                    rows: g.rows,
                    slots: g.slots.into_iter().map(from_wit_grid_slot).collect(),
                })
            }
            ui_menus::UiWidgetKind::Preview3d(p) => UiWidgetKind::Preview3d(UiPreview3dSpec {
                asset_path: p.asset_path,
                width_px: p.width_px,
                height_px: p.height_px,
                yaw_deg: p.yaw_deg,
                pitch_deg: p.pitch_deg,
                zoom: p.zoom,
                auto_spin_deg_per_sec: p.auto_spin_deg_per_sec,
                bg_color: from_wit_rgba(p.bg_color),
            }),
        };
        let domain = UiWidgetSpec {
            widget_id: widget.widget_id,
            kind,
            parent_tab: widget.parent_tab,
            order: widget.order,
            grid_span: widget.grid_span,
        };
        let validated = phase3f::validate_widget_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::UiPanel)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state
            .check_ui_widget_quotas(
                &owner,
                token,
                &validated.widget_id,
                validated.kind.is_preview_3d(),
            )
            .map_err(failed)?;
        state.record_phase3f_command(
            &owner,
            Phase3fCommand::UpsertWidget {
                token,
                widget: validated,
            },
        );
        Ok(())
    }

    fn remove_widget(
        &mut self,
        panel: ui_menus::OwnedHandle,
        widget_id: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let token = ui_panel_token(panel)?;
        let widget_id = phase3f::validate_key("widget-id", &widget_id).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::UiPanel)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3f_command(&owner, Phase3fCommand::RemoveWidget { token, widget_id });
        Ok(())
    }

    fn set_widget_value(
        &mut self,
        panel: ui_menus::OwnedHandle,
        widget_id: String,
        value: ui_menus::UiWidgetValue,
    ) -> Result<(), types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let token = ui_panel_token(panel)?;
        let widget_id = phase3f::validate_key("widget-id", &widget_id).map_err(invalid_arg)?;
        let domain_val = match value {
            ui_menus::UiWidgetValue::Text(s) => UiWidgetValue::Text(s),
            ui_menus::UiWidgetValue::Slider(v) => UiWidgetValue::Slider(v),
            ui_menus::UiWidgetValue::Toggle(b) => UiWidgetValue::Toggle(b),
            ui_menus::UiWidgetValue::ActiveTab(i) => UiWidgetValue::ActiveTab(i),
            ui_menus::UiWidgetValue::ListSelection(s) => UiWidgetValue::ListSelection(s),
            ui_menus::UiWidgetValue::GridSlots(slots) => {
                UiWidgetValue::GridSlots(slots.into_iter().map(from_wit_grid_slot).collect())
            }
            ui_menus::UiWidgetValue::PreviewAngles(a) => {
                UiWidgetValue::PreviewAngles(UiPreviewAngles {
                    yaw_deg: a.yaw_deg,
                    pitch_deg: a.pitch_deg,
                    zoom: a.zoom,
                })
            }
        };
        let validated = phase3f::validate_widget_value(&domain_val).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::UiPanel)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3f_command(
            &owner,
            Phase3fCommand::SetWidgetValue {
                token,
                widget_id,
                value: validated,
            },
        );
        Ok(())
    }

    fn destroy_panel(&mut self, panel: ui_menus::OwnedHandle) -> Result<(), types::Error> {
        self.v03_stage("ui-menus", "ui.menus", true)?;
        let token = ui_panel_token(panel)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::UiPanel)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3f_command(&owner, Phase3fCommand::DestroyPanel { token });
        Ok(())
    }
}

fn from_wit_sim_agent_kind(k: world_sim::SimAgentKind) -> SimAgentKind {
    match k {
        world_sim::SimAgentKind::Caravan => SimAgentKind::Caravan,
        world_sim::SimAgentKind::Squad => SimAgentKind::Squad,
        world_sim::SimAgentKind::Creature => SimAgentKind::Creature,
        world_sim::SimAgentKind::Vehicle => SimAgentKind::Vehicle,
        world_sim::SimAgentKind::EconomyNode => SimAgentKind::EconomyNode,
    }
}

fn to_wit_sim_agent_kind(k: SimAgentKind) -> world_sim::SimAgentKind {
    match k {
        SimAgentKind::Caravan => world_sim::SimAgentKind::Caravan,
        SimAgentKind::Squad => world_sim::SimAgentKind::Squad,
        SimAgentKind::Creature => world_sim::SimAgentKind::Creature,
        SimAgentKind::Vehicle => world_sim::SimAgentKind::Vehicle,
        SimAgentKind::EconomyNode => world_sim::SimAgentKind::EconomyNode,
    }
}

fn to_wit_sim_agent_state(s: SimAgentState) -> world_sim::SimAgentState {
    match s {
        SimAgentState::VirtualOffscreen => world_sim::SimAgentState::VirtualOffscreen,
        SimAgentState::MaterializedOnline => world_sim::SimAgentState::MaterializedOnline,
    }
}

pub(super) fn from_wit_reverb_zone_shape(s: world_sim::ReverbZoneShape) -> ReverbZoneShape {
    match s {
        world_sim::ReverbZoneShape::Box => ReverbZoneShape::Box,
        world_sim::ReverbZoneShape::Sphere => ReverbZoneShape::Sphere,
    }
}

pub(super) fn from_wit_reverb_preset(p: world_sim::ReverbPreset) -> ReverbPreset {
    match p {
        world_sim::ReverbPreset::None => ReverbPreset::None,
        world_sim::ReverbPreset::Cave => ReverbPreset::Cave,
        world_sim::ReverbPreset::Canyon => ReverbPreset::Canyon,
        world_sim::ReverbPreset::MetalVault => ReverbPreset::MetalVault,
        world_sim::ReverbPreset::StoneCorridor => ReverbPreset::StoneCorridor,
        world_sim::ReverbPreset::SewerPipe => ReverbPreset::SewerPipe,
        world_sim::ReverbPreset::Auditorium => ReverbPreset::Auditorium,
        world_sim::ReverbPreset::Hangar => ReverbPreset::Hangar,
        world_sim::ReverbPreset::Underwater => ReverbPreset::Underwater,
        world_sim::ReverbPreset::Mountains => ReverbPreset::Mountains,
        world_sim::ReverbPreset::City => ReverbPreset::City,
        world_sim::ReverbPreset::SmallRoom => ReverbPreset::SmallRoom,
        world_sim::ReverbPreset::LargeRoom => ReverbPreset::LargeRoom,
    }
}

fn to_wit_reverb_preset(p: ReverbPreset) -> world_sim::ReverbPreset {
    match p {
        ReverbPreset::None => world_sim::ReverbPreset::None,
        ReverbPreset::Cave => world_sim::ReverbPreset::Cave,
        ReverbPreset::Canyon => world_sim::ReverbPreset::Canyon,
        ReverbPreset::MetalVault => world_sim::ReverbPreset::MetalVault,
        ReverbPreset::StoneCorridor => world_sim::ReverbPreset::StoneCorridor,
        ReverbPreset::SewerPipe => world_sim::ReverbPreset::SewerPipe,
        ReverbPreset::Auditorium => world_sim::ReverbPreset::Auditorium,
        ReverbPreset::Hangar => world_sim::ReverbPreset::Hangar,
        ReverbPreset::Underwater => world_sim::ReverbPreset::Underwater,
        ReverbPreset::Mountains => world_sim::ReverbPreset::Mountains,
        ReverbPreset::City => world_sim::ReverbPreset::City,
        ReverbPreset::SmallRoom => world_sim::ReverbPreset::SmallRoom,
        ReverbPreset::LargeRoom => world_sim::ReverbPreset::LargeRoom,
    }
}

fn to_wit_sim_agent_snapshot(s: SimAgentSnapshot) -> world_sim::SimAgentSnapshot {
    world_sim::SimAgentSnapshot {
        handle: world_sim::OwnedHandle {
            token: s.token.get(),
            kind: world_sim::WorldSimHandleKind::SimAgent,
        },
        agent_key: s.agent_key,
        kind: to_wit_sim_agent_kind(s.kind),
        state: to_wit_sim_agent_state(s.state),
        world_id: s.world_id,
        pos: to_wit_vec3(s.pos),
        yaw: s.yaw,
        waypoint_index: s.waypoint_index,
        materialized_ref: s.materialized_ref,
        payload: s.payload,
    }
}

fn to_wit_sim_agent_event(ev: &SimAgentEvent) -> world_sim::SimAgentEvent {
    world_sim::SimAgentEvent {
        handle: world_sim::OwnedHandle {
            token: ev.token.get(),
            kind: world_sim::WorldSimHandleKind::SimAgent,
        },
        agent_key: ev.agent_key.clone(),
        kind: to_wit_sim_agent_kind(ev.kind),
        state: to_wit_sim_agent_state(ev.state),
        pos: to_wit_vec3(ev.pos),
        yaw: ev.yaw,
        waypoint_index: ev.waypoint_index,
        materialized_ref: ev.materialized_ref,
        payload: ev.payload.clone(),
    }
}

fn to_wit_active_reverb(info: ActiveReverbInfo) -> world_sim::ActiveReverbInfo {
    world_sim::ActiveReverbInfo {
        mod_id: info.mod_id,
        layer: info.layer,
        preset: to_wit_reverb_preset(info.preset),
        wet_scale: info.wet_scale,
        occlusion_boost: info.occlusion_boost,
        blend_factor: info.blend_factor,
    }
}

fn sim_agent_token(handle: world_sim::OwnedHandle) -> Result<HandleToken, types::Error> {
    if handle.kind != world_sim::WorldSimHandleKind::SimAgent {
        return Err(invalid_arg("expected sim-agent handle"));
    }
    HandleToken::new(handle.token).ok_or_else(|| invalid_arg("invalid zero handle token"))
}

impl Data {
    pub(super) fn commit_reverb_zone_spec(
        &mut self,
        layer: String,
        domain: ReverbZoneSpec,
    ) -> Result<(), types::Error> {
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let validated = phase3h::validate_reverb_zone_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .can_insert_reverb_layer(&owner, layer_name.as_str())
            .map_err(failed)?;
        let target = format!("{REVERB_LAYER_TARGET_PREFIX}.{}", layer_name.as_str());
        state
            .upsert_layers(
                &owner,
                0,
                vec![crate::modifiers::LayerRow {
                    target,
                    name: layer_name.clone(),
                    layer: crate::modifiers::Layer {
                        priority: validated.priority,
                        weight: 1.0,
                        mode: crate::modifiers::BlendMode::Override,
                        value: f64::from(validated.wet_scale),
                    },
                }],
            )
            .map_err(scope_error)?;
        state.record_phase3h_command(
            &owner,
            Phase3hCommand::SetReverbZone {
                layer: layer_name,
                spec: validated,
            },
        );
        Ok(())
    }
}

impl world_sim::Host for Data {
    fn register_sim_agent(
        &mut self,
        spec: world_sim::SimAgentSpec,
    ) -> Result<world_sim::OwnedHandle, types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let domain = SimAgentSpec {
            agent_key: spec.agent_key,
            kind: from_wit_sim_agent_kind(spec.kind),
            world_id: spec.world_id,
            pos: from_wit_vec3(spec.pos),
            route: spec.route.into_iter().map(from_wit_vec3).collect(),
            speed: spec.speed,
            stream_in_radius: spec.stream_in_radius,
            stream_out_radius: spec.stream_out_radius,
            tick_interval_secs: spec.tick_interval_secs,
            faction_id: spec.faction_id,
            actor_form: spec.actor_form,
            payload: spec.payload,
        };
        let validated = phase3h::validate_sim_agent_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.has_sim_agent_key(&owner, &validated.agent_key) {
            return Err(failed(format!(
                "duplicate sim-agent key {:?}",
                validated.agent_key
            )));
        }
        let owner_count = state
            .handles()
            .owner_kind_len(&owner, owned_handles::HandleKind::SimAgent);
        if owner_count >= phase3h::MAX_SIM_AGENTS_PER_MOD {
            return Err(failed(format!(
                "sim-agent quota exceeded (max {} per mod)",
                phase3h::MAX_SIM_AGENTS_PER_MOD
            )));
        }
        let global_count = state
            .handles()
            .kind_len(owned_handles::HandleKind::SimAgent);
        if global_count >= phase3h::MAX_GLOBAL_SIM_AGENTS {
            return Err(failed(format!(
                "global sim-agent quota exceeded (max {} total)",
                phase3h::MAX_GLOBAL_SIM_AGENTS
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(owned_handles::HandleKind::SimAgent, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase3h_command(
            &owner,
            Phase3hCommand::RegisterSimAgent {
                token,
                spec: validated,
            },
        );
        Ok(world_sim::OwnedHandle {
            token: token.get(),
            kind: world_sim::WorldSimHandleKind::SimAgent,
        })
    }

    fn update_sim_agent(
        &mut self,
        handle: world_sim::OwnedHandle,
        pos: Option<types::Vec3>,
        route: Option<Vec<types::Vec3>>,
        speed: Option<f32>,
        payload: Option<Vec<u8>>,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let token = sim_agent_token(handle)?;
        let pos = match pos {
            Some(p) => {
                let v = from_wit_vec3(p);
                crate::phase2a::validate_vec3(v, "pos").map_err(invalid_arg)?;
                Some(v)
            }
            None => None,
        };
        let route = match route {
            Some(r) => {
                let pts: Vec<[f32; 3]> = r.into_iter().map(from_wit_vec3).collect();
                Some(phase3h::validate_route(&pts).map_err(invalid_arg)?)
            }
            None => None,
        };
        let speed = match speed {
            Some(s) => Some(phase3h::validate_speed(s).map_err(invalid_arg)?),
            None => None,
        };
        let payload = match payload {
            Some(pl) => Some(phase3h::validate_payload(&pl).map_err(invalid_arg)?),
            None => None,
        };
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SimAgent)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3h_command(
            &owner,
            Phase3hCommand::UpdateSimAgent {
                token,
                pos,
                route,
                speed,
                payload,
            },
        );
        Ok(())
    }

    fn get_sim_agent(
        &mut self,
        handle: world_sim::OwnedHandle,
    ) -> Option<world_sim::SimAgentSnapshot> {
        if self.v03_stage("world-sim", "world.sim", false).is_err() {
            return None;
        }
        let token = sim_agent_token(handle).ok()?;
        let owner = self.scope.owner.clone();
        let state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::SimAgent)
            .ok()?;
        state
            .get_sim_agent_effective(&owner, token)
            .map(to_wit_sim_agent_snapshot)
    }

    fn list_sim_agents(&mut self) -> Vec<world_sim::SimAgentSnapshot> {
        if self.v03_stage("world-sim", "world.sim", false).is_err() {
            return Vec::new();
        }
        let owner = self.scope.owner.clone();
        let state = self.scope.state();
        state
            .list_sim_agents_effective(&owner)
            .into_iter()
            .map(to_wit_sim_agent_snapshot)
            .collect()
    }

    fn unregister_sim_agent(
        &mut self,
        handle: world_sim::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let token = sim_agent_token(handle)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::SimAgent)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3h_command(&owner, Phase3hCommand::UnregisterSimAgent { token });
        Ok(())
    }

    fn set_reverb_zone(
        &mut self,
        layer: String,
        spec: world_sim::ReverbZoneSpec,
    ) -> Result<(), types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let domain = ReverbZoneSpec {
            world_id: spec.world_id,
            cell_id: spec.cell_id,
            center: from_wit_vec3(spec.center),
            half_extents: from_wit_vec3(spec.half_extents),
            shape: from_wit_reverb_zone_shape(spec.shape),
            preset: from_wit_reverb_preset(spec.preset),
            custom_preset: None,
            wet_scale: spec.wet_scale,
            occlusion_boost: spec.occlusion_boost,
            priority: spec.priority,
            fade_distance: spec.fade_distance,
        };
        self.commit_reverb_zone_spec(layer, domain)
    }

    fn clear_reverb_zone(&mut self, layer: String) -> Result<(), types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let layer_name = LayerName::new(&layer).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.clear_layer_prefix(&owner, REVERB_LAYER_TARGET_PREFIX, &layer_name);
        state.record_phase3h_command(&owner, Phase3hCommand::ClearReverbZone { layer: layer_name });
        Ok(())
    }

    fn clear_all_reverb_zones(&mut self) -> Result<(), types::Error> {
        self.v03_stage("world-sim", "world.sim", true)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.clear_all_layers_prefix(&owner, REVERB_LAYER_TARGET_PREFIX);
        state.record_phase3h_command(&owner, Phase3hCommand::ClearAllReverbZones);
        Ok(())
    }

    fn get_active_reverb_zone(&mut self) -> Option<world_sim::ActiveReverbInfo> {
        if self.v03_stage("world-sim", "world.sim", false).is_err() {
            return None;
        }
        self.scope
            .state()
            .get_active_reverb_zone()
            .map(to_wit_active_reverb)
    }
}
