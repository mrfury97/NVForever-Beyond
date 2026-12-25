//! API 0.3.1 host bindings: the `code-mod-host-v031` world, `input-camera-ext`,
//! `world-builder-ext`, `assets`, and `events-v031`.
//!
//! All 0.1, 0.2, and 0.3 interfaces are mapped onto the existing generated
//! modules so a 0.3.1 store reuses every 0.1/0.2/0.3 host implementation unchanged.

use super::ownership::ScopeError;
use super::{gameplay, types, v02, v03, Data, ErrorCode};
use crate::owned_handles::{HandleError, HandleKind, HandleToken};
use crate::phase2a::{self, Phase2aCommand};
use crate::phase2b::{self, BodyVisibility, Phase2bCommand};
use crate::phase3_1_audio::{
    self, AudioDecision, AudioLiveCommand, CategoryAudioRule, ListenerInfo, SoundInfo,
    SoundStartItem, MAX_EASE_MS, MAX_GAIN_DB, MAX_LOWPASS_HZ, MAX_MUFFLE, MAX_SEND, MIN_GAIN_DB,
    MIN_LOWPASS_HZ, MIN_MUFFLE, MIN_SEND,
};
use crate::phase3_1_world::{
    validate_asset_request, validate_travel_request, Arrival, AssetBudgetSnapshot, AssetKind,
    AssetRequest, AssetState, EnvironmentKind, EnvironmentSpec, ExtensionEvent, ExtensionEventKind,
    FailureReason, TravelState,
};
use crate::phase3h::{
    self, Phase3hCommand, ReverbPreset, ReverbPresetParams, ReverbZoneSpec,
    MAX_LISTENER_OVERRIDE_FADE_MS,
};

#[allow(
    ambiguous_associated_items,
    reason = "WIT terrain-brush-kind::lower matches wasmtime::component::Lower"
)]
mod wit_v031 {
    wasmtime::component::bindgen!({
        path: "../../schemas/codemod/wit-v031",
        world: "code-mod-host-v031",
        imports: { "nvforever:api/actor-query": async | trappable },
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
            "nvforever:api/coop-net@0.3.0": crate::runtime::v03::coop_net,
            "nvforever:api/world-builder@0.3.0": crate::runtime::v03::world_builder,
            "nvforever:api/render-fx@0.3.0": crate::runtime::v03::render_fx,
            "nvforever:api/mod-interop@0.3.0": crate::runtime::v03::mod_interop,
            "nvforever:api/anim-ik@0.3.0": crate::runtime::v03::anim_ik,
            "nvforever:api/ui-menus@0.3.0": crate::runtime::v03::ui_menus,
            "nvforever:api/world-sim@0.3.0": crate::runtime::v03::world_sim,
            "nvforever:api/events-v03@0.3.0": crate::runtime::v03::events_v03,
            "nvforever:api/pad-input@0.3.0": crate::runtime::v03::pad_input,
            "nvforever:api/player-facing@0.3.0": crate::runtime::v03::player_facing,
            "nvforever:api/visual-share@0.3.0": crate::runtime::v03::visual_share,
        },
    });
}

pub(crate) use wit_v031::{CodeModHostV031, CodeModHostV031Pre};
pub use wit_v031::nvforever::api0_3_1::{
    actor_query, anim_ik_ext, assets, audio_3d_ext, audio_live, events_v031, input_camera_ext,
    render_ext, spatial_query_ext, world_builder_ext, world_sim_ext,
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

fn not_found(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::NotFound, message.into())
}

fn scope_error(err: ScopeError) -> types::Error {
    match err {
        ScopeError::Retired => gameplay::error(ErrorCode::WrongStage, err.to_string()),
        ScopeError::Layer(_) => invalid_arg(err.to_string()),
        ScopeError::Handle(HandleError::NotFound) => not_found(err.to_string()),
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

fn from_wit_body_visibility(v: input_camera_ext::BodyVisibility) -> BodyVisibility {
    match v {
        input_camera_ext::BodyVisibility::Inherit => BodyVisibility::Inherit,
        input_camera_ext::BodyVisibility::HideThirdPerson => BodyVisibility::HideThirdPerson,
        input_camera_ext::BodyVisibility::HideAll => BodyVisibility::HideAll,
    }
}

fn from_wit_asset_kind(k: assets::AssetKind) -> AssetKind {
    match k {
        assets::AssetKind::StaticGltf => AssetKind::StaticGltf,
        assets::AssetKind::SkinnedGltf => AssetKind::SkinnedGltf,
        assets::AssetKind::PcmVoice => AssetKind::PcmVoice,
        assets::AssetKind::Lip => AssetKind::Lip,
    }
}

fn to_wit_failure_reason(r: FailureReason) -> assets::FailureReason {
    match r {
        FailureReason::InvalidAsset => assets::FailureReason::InvalidAsset,
        FailureReason::UnsupportedFormat => assets::FailureReason::UnsupportedFormat,
        FailureReason::Budget => assets::FailureReason::Budget,
        FailureReason::Timeout => assets::FailureReason::Timeout,
        FailureReason::NoSupport => assets::FailureReason::NoSupport,
        FailureReason::NoPath => assets::FailureReason::NoPath,
        FailureReason::Retired => assets::FailureReason::Retired,
        FailureReason::Internal => assets::FailureReason::Internal,
    }
}

fn to_wit_asset_state(s: AssetState) -> assets::AssetState {
    match s {
        AssetState::Queued => assets::AssetState::Queued,
        AssetState::Preparing => assets::AssetState::Preparing,
        AssetState::Uploading => assets::AssetState::Uploading,
        AssetState::Ready => assets::AssetState::Ready,
        AssetState::Cancelled => assets::AssetState::Cancelled,
        AssetState::Failed(r) => assets::AssetState::Failed(to_wit_failure_reason(r)),
    }
}

fn to_wit_budget_snapshot(s: AssetBudgetSnapshot) -> assets::AssetBudgetSnapshot {
    assets::AssetBudgetSnapshot {
        cpu_staging_bytes: s.cpu_staging_bytes,
        gpu_resident_bytes: s.gpu_resident_bytes,
        cpu_staging_cap_bytes: s.cpu_staging_cap_bytes,
        gpu_resident_cap_bytes: s.gpu_resident_cap_bytes,
        pending_jobs: s.pending_jobs,
        pending_job_cap: s.pending_job_cap,
        cache_hits: s.cache_hits,
        budget_denials: s.budget_denials,
    }
}

fn from_wit_env_kind(k: world_builder_ext::EnvironmentKind) -> EnvironmentKind {
    match k {
        world_builder_ext::EnvironmentKind::Interior => EnvironmentKind::Interior,
        world_builder_ext::EnvironmentKind::Exterior => EnvironmentKind::Exterior,
        world_builder_ext::EnvironmentKind::ShelteredExterior => EnvironmentKind::ShelteredExterior,
    }
}

fn to_wit_cell_handle(token: HandleToken) -> v03::world_builder::OwnedHandle {
    v03::world_builder::OwnedHandle {
        token: token.get(),
        kind: v03::world_builder::WorldHandleKind::InteriorCell,
    }
}

fn to_wit_travel_state(s: TravelState) -> world_builder_ext::TravelState {
    match s {
        TravelState::Pending => world_builder_ext::TravelState::Pending,
        TravelState::Committed(Arrival {
            cell,
            feet,
            heading_deg,
        }) => world_builder_ext::TravelState::Committed(world_builder_ext::Arrival {
            cell: to_wit_cell_handle(cell),
            feet: types::Vec3 {
                x: feet[0],
                y: feet[1],
                z: feet[2],
            },
            heading_deg,
        }),
        TravelState::Cancelled => world_builder_ext::TravelState::Cancelled,
        TravelState::Superseded => world_builder_ext::TravelState::Superseded,
        TravelState::Failed(r) => world_builder_ext::TravelState::Failed(to_wit_failure_reason(r)),
    }
}

fn from_wit_event_kind_v031(k: events_v031::ExtensionEventKind) -> ExtensionEventKind {
    match k {
        events_v031::ExtensionEventKind::TravelFinished => ExtensionEventKind::TravelFinished,
        events_v031::ExtensionEventKind::AssetFinished => ExtensionEventKind::AssetFinished,
        events_v031::ExtensionEventKind::InteractableActivated => {
            ExtensionEventKind::InteractableActivated
        }
    }
}

pub(super) fn to_wit_event_v031(ev: &ExtensionEvent) -> events_v031::ExtensionEvent {
    match ev {
        ExtensionEvent::InteractableActivated {
            handle,
            key,
            position: [x, y, z],
            ..
        } => events_v031::ExtensionEvent::InteractableActivated(events_v031::Activation {
            handle: *handle,
            key: key.clone(),
            player: 0x14,
            position: types::Vec3 {
                x: *x,
                y: *y,
                z: *z,
            },
        }),
        ExtensionEvent::TravelFinished { ticket, state, .. } => {
            events_v031::ExtensionEvent::TravelFinished((
                world_builder_ext::TravelTicket { token: *ticket },
                to_wit_travel_state(*state),
            ))
        }
        ExtensionEvent::AssetFinished { ticket, state, .. } => {
            events_v031::ExtensionEvent::AssetFinished((
                assets::AssetTicket { token: *ticket },
                to_wit_asset_state(*state),
            ))
        }
    }
}

fn parse_cell_handle(handle: v03::world_builder::OwnedHandle) -> Result<HandleToken, types::Error> {
    if handle.kind != v03::world_builder::WorldHandleKind::InteriorCell {
        return Err(invalid_arg("handle is not a world-builder interior-cell handle"));
    }
    HandleToken::new(handle.token).ok_or_else(|| invalid_arg("handle token cannot be 0"))
}

impl Data {
    fn v031_stage_inner(
        &self,
        interface: &str,
        permission: &str,
        is_mutation: bool,
        allow_audio_decide: bool,
    ) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V031 {
            return Err(denied(format!(
                "{interface} requires api = \"0.3.1\" (manifest declares api = \"{}\")",
                self.api.as_str()
            )));
        }
        if self.visual_state.is_some() && !(allow_audio_decide && self.in_audio_decide) {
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

    fn v031_stage(
        &self,
        interface: &str,
        permission: &str,
        is_mutation: bool,
    ) -> Result<(), types::Error> {
        self.v031_stage_inner(interface, permission, is_mutation, false)
    }

    fn v031_audio_stage(
        &self,
        interface: &str,
        permission: &str,
        is_mutation: bool,
    ) -> Result<(), types::Error> {
        self.v031_stage_inner(interface, permission, is_mutation, true)
    }

    fn audio_load_ordinal(&self) -> u32 {
        u32::try_from(self.mod_index).unwrap_or(u32::MAX)
    }

    fn warn_audio_clamp_once(&mut self, what: &str) {
        if !self.audio_clamp_warned {
            self.audio_clamp_warned = true;
            tracing::warn!(
                "codemod[{}]: audio-live {what} out of range and was clamped by host (further clamp warnings suppressed)",
                self.id
            );
        }
    }
}

use crate::phase3c::Phase3cCommand;
use super::v02::hud_overlay;

impl Data {
    fn draw_stroke(&mut self, stroke: render_ext::Stroke, end: Option<[f32; 2]>, radius: Option<f32>)
        -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        use crate::phase2b1::{self, Phase2b1Command};
        self.v031_stage("render-ext", "ui.overlay", true)?;
        let color = v02::from_wit_rgba(stroke.color);
        let spec = phase2b1::validate_hud_rect_spec(&phase2b1::HudRectSpec {
            x: stroke.x, y: stroke.y, w: 1.0, h: 1.0, fill: color,
            border_width: stroke.width, border_color: color,
            z_order: stroke.z_order, ttl_secs: stroke.ttl_secs,
        }).map_err(invalid_arg)?;
        if stroke.width <= 0.0 { return Err(invalid_arg("expected positive width")); }
        let mut spec = spec;
        if let Some([x, y]) = end {
            phase2a::validate_range(x, 0.0, 1.0, "x2").map_err(invalid_arg)?;
            phase2a::validate_range(y, 0.0, 1.0, "y2").map_err(invalid_arg)?;
            spec.w = x;
            spec.h = y;
        }
        if let Some(r) = radius {
            phase2a::validate_range(r, 0.5, 4096.0, "radius").map_err(invalid_arg)?;
        }
        let (token, handle) = self.mint_bounded_handle(HandleKind::HudElement, 6, phase2b1::MAX_HUD_ELEMENTS_PER_MOD, "hud-overlay")?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(&owner, Phase2b1Command::DrawStroke {
            owner: owner.clone(), token, spec, radius,
        });
        Ok(handle)
    }
}

impl render_ext::Host for Data {
    fn menu_code(&mut self, name: String) -> Option<u16> {
        self.v031_stage("render-ext", "events", false).ok()?;
        fnv_ui::value::menu_class_number(&name).or_else(|| name.parse().ok())
    }

    fn capture_pipboy_input(&mut self, captured: bool) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "render.rtt", true)?;
        self.permit("events")?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3c_command(&owner, Phase3cCommand::CapturePipboy(captured));
        Ok(())
    }

    fn set_camera_post_shader(&mut self, camera: v03::render_fx::OwnedHandle, shader: v03::render_fx::OwnedHandle) -> Result<(), types::Error> {
        use v03::render_fx::RenderFxHandleKind as Kind;
        self.v031_stage("render-ext", "render.shader", true)?;
        self.permit("render.rtt")?;
        if camera.kind != Kind::RenderCamera || shader.kind != Kind::PostShader {
            return Err(invalid_arg("expected camera and post shader"));
        }
        let camera = HandleToken::new(camera.token).ok_or_else(|| invalid_arg("invalid camera"))?;
        let shader = HandleToken::new(shader.token).ok_or_else(|| invalid_arg("invalid shader"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        for (token, kind) in [(camera, HandleKind::RenderCamera), (shader, HandleKind::PostShader)] {
            state.handles().get(&owner, token, kind).map_err(|e| scope_error(ScopeError::Handle(e)))?;
        }
        state.record_phase3c_command(&owner, Phase3cCommand::CameraShader { camera, shader });
        Ok(())
    }

    fn set_input_consumed(&mut self, name: String, consumed: bool) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "input.bind", true)?;
        phase2b::validate_action_name(&name).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(&owner, Phase2bCommand::ConsumeAction { owner: owner.clone(), name, consumed });
        Ok(())
    }

    fn set_viewmodel_offset_layer(
        &mut self,
        key: String,
        spec: render_ext::ViewmodelOffset,
    ) -> Result<(), types::Error> {
        use crate::modifiers::{BlendMode, LayerName};
        use crate::phase3c::{ViewmodelOffset, VIEWMODEL_TARGET};
        self.v031_stage("render-ext", "input.bind", true)?;
        let layer = LayerName::new(key).map_err(|e| invalid_arg(e.to_string()))?;
        let vec = |v: types::Vec3| [v.x, v.y, v.z];
        let spec = ViewmodelOffset {
            offset: vec(spec.offset),
            rotation_deg: spec.rotation_deg.map(vec).unwrap_or_default(),
            blend: spec.blend.unwrap_or(1.0),
        }.validate().map_err(invalid_arg)?;
        self.upsert_layer_sentinel(VIEWMODEL_TARGET, &phase2a::LayerMeta {
            name: layer.clone(), priority: 0, weight: spec.blend, mode: BlendMode::Add,
        })?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3c_command(
            &owner, Phase3cCommand::ViewmodelOffset { layer, spec: Some(spec) },
        );
        Ok(())
    }

    fn clear_viewmodel_offset_layer(&mut self, key: String) -> Result<bool, types::Error> {
        self.v031_stage("render-ext", "input.bind", true)?;
        let layer = crate::modifiers::LayerName::new(key).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let removed = state.clear_layer_target(&owner, crate::phase3c::VIEWMODEL_TARGET, &layer);
        if removed {
            state.record_phase3c_command(
                &owner, Phase3cCommand::ViewmodelOffset { layer, spec: None },
            );
        }
        Ok(removed)
    }

    fn add_camera_trauma(&mut self, intensity: f32, duration: f32) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "input.bind", true)?;
        phase2a::validate_range(intensity, 0.0, 1.0, "intensity").map_err(invalid_arg)?;
        phase2a::validate_range(duration, 0.01, 10.0, "duration").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(&owner, Phase2bCommand::CameraTrauma { owner: owner.clone(), intensity, duration });
        Ok(())
    }

    fn set_time_scale_layer(&mut self, key: String, scale: f32, duration: f32) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "physics.write", true)?;
        phase2a::validate_range(scale, 0.05, 2.0, "scale").map_err(invalid_arg)?;
        phase2a::validate_range(duration, 0.0, 10.0, "blend").map_err(invalid_arg)?;
        let meta = phase2a::LayerMeta {
            name: crate::modifiers::LayerName::new(&key).map_err(|_| invalid_arg("invalid layer name"))?,
            priority: 0, weight: 1.0, mode: crate::modifiers::BlendMode::Multiply,
        };
        self.upsert_layer_sentinel(phase2b::TARGET_TIME_SCALE_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(&owner, Phase2bCommand::BlendTimeScale { owner: owner.clone(), key, scale, duration });
        Ok(())
    }

    fn attach_prop_to_bone(&mut self, r: u32, bone_name: String, mesh_asset: String, local: types::Transform, first_person: bool) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.v031_stage("render-ext", "anim.play", true)?;
        if first_person && r != fnv_sim::FormId::PLAYER_REF.0 { return Err(invalid_arg("first person requires player")); }
        let local_transform = v02::from_wit_transform(local);
        phase2b::validate_attach_prop(r, &bone_name, &mesh_asset, local_transform).map_err(invalid_arg)?;
        let (token, handle) = self.mint_handle(HandleKind::AttachedProp)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(&owner, Phase2bCommand::AttachPropToBone {
            owner: owner.clone(), token, target: r, bone_name, mesh_asset, local_transform, first_person,
        });
        Ok(handle)
    }

    fn set_vanilla_hud_hidden(&mut self, element: render_ext::HudElement, hidden: bool) -> Result<(), types::Error> {
        use render_ext::HudElement as H;
        self.v031_stage("render-ext", "ui.overlay", true)?;
        let element = match element {
            H::Crosshair => "crosshair", H::Compass => "compass", H::Hp => "hp",
            H::Ap => "ap", H::Ammo => "ammo", H::Sneak => "sneak",
        };
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3c_command(&owner, Phase3cCommand::HudHidden { element, hidden });
        Ok(())
    }

    fn draw_image(&mut self, spec: hud_overlay::HudIconSpec) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.v031_stage("render-ext", "ui.overlay", true)?;
        hud_overlay::Host::draw_icon(self, spec)
    }

    fn draw_line(&mut self, spec: render_ext::Stroke, x2: f32, y2: f32) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.draw_stroke(spec, Some([x2, y2]), None)
    }

    fn draw_circle(&mut self, spec: render_ext::Stroke, radius: f32) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.draw_stroke(spec, None, Some(radius))
    }

    fn player_view(&mut self) -> Result<Option<render_ext::ViewSnapshot>, types::Error> {
        self.v031_stage("render-ext", "game.read", false)?;
        let vec = |[x, y, z]: [f32; 3]| types::Vec3 { x, y, z };
        Ok(self.scope.state().player_view().map(|v| render_ext::ViewSnapshot {
            eye: vec(v.camera.pos),
            forward: vec(v.camera.forward),
            right: vec(v.camera.right),
            up: vec(v.camera.up),
            fov_deg: v.fov_deg,
            is_aiming: v.is_aiming,
            aim_blend: v.aim_blend,
            weapon_drawn: v.weapon_drawn,
            weapon_form: v.weapon_form,
            weapon_editor_id: v.weapon_editor_id,
            crosshair_ref: v.crosshair_ref,
            crosshair_dist: v.crosshair_dist,
            crosshair_point: v.crosshair_point.map(vec),
            has_scope: v.has_scope,
            scope_fov_deg: v.scope_fov_deg,
            sighting_node: v.sighting_node.map(|n| render_ext::NodePose {
                pos: vec(n.pos),
                forward: vec(n.forward),
                right: vec(n.right),
                up: vec(n.up),
            }),
        }))
    }

    fn bind_render_camera_to_pipboy(&mut self, camera: v03::render_fx::OwnedHandle) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "render.rtt", true)?;
        if camera.kind != v03::render_fx::RenderFxHandleKind::RenderCamera {
            return Err(invalid_arg("expected a render camera"));
        }
        let token = HandleToken::new(camera.token).ok_or_else(|| invalid_arg("invalid camera token"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.handles().get(&owner, token, HandleKind::RenderCamera)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_phase3c_command(&owner, crate::phase3c::Phase3cCommand::PipboyCamera(Some(token)));
        Ok(())
    }

    fn unbind_pipboy_camera(&mut self) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "render.rtt", true)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3c_command(&owner, crate::phase3c::Phase3cCommand::PipboyCamera(None));
        Ok(())
    }

    fn set_suppress_vanilla_scope(&mut self, suppress: bool) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "render.rtt", true)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3c_command(&owner, crate::phase3c::Phase3cCommand::SuppressVanillaScope(suppress));
        Ok(())
    }

    fn update_decal(&mut self, handle: v02::modifier_types::OwnedHandle, patch: render_ext::DecalPatch) -> Result<(), types::Error> {
        self.v031_stage("render-ext", "vfx.draw", true)?;
        if handle.kind != v02::modifier_types::HandleKind::Decal {
            return Err(invalid_arg("expected a decal"));
        }
        let token = HandleToken::new(handle.token).ok_or_else(|| invalid_arg("invalid decal token"))?;
        let render_ext::DecalPatch { alpha, scale, position, rotation } = patch;
        let position = position.map(|p| [p.x, p.y, p.z]);
        if let Some(pos) = position {
            phase2a::validate_vec3(pos, "position").map_err(invalid_arg)?;
        }
        if alpha.is_none() && scale.is_none() && position.is_none() && rotation.is_none()
            || rotation.is_some_and(|r| !r.is_finite())
            || alpha.is_some_and(|a| !(0.0..=1.0).contains(&a))
            || scale.is_some_and(|s| !(0.0..=100.0).contains(&s))
        {
            return Err(invalid_arg("expected alpha in [0,1] or scale in [0,100]"));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state.handles().get(&owner, token, HandleKind::Decal)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        state.record_command(&owner, Phase2aCommand::UpdateDecal { owner: owner.clone(), token, alpha, scale, position, rotation });
        Ok(())
    }
}

impl input_camera_ext::Host for Data {
    fn set_camera_layer_with_body(
        &mut self,
        spec: v02::modifier_types::LayerSpec,
        patch: v02::input_camera::CameraLayerPatch,
        visibility: input_camera_ext::BodyVisibility,
    ) -> Result<(), types::Error> {
        self.v031_stage("input-camera-ext", "input.bind", true)?;
        let meta = v02::from_wit_layer_spec(spec)?;
        let mut patch = v02::from_wit_camera_patch(patch);
        patch.body_visibility = from_wit_body_visibility(visibility);
        phase2b::validate_camera_patch(&patch).map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_CAMERA_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetCameraLayer {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                patch: Box::new(patch),
            },
        );
        Ok(())
    }
}

impl assets::Host for Data {
    fn preload(&mut self, request: assets::AssetRequest) -> Result<assets::AssetTicket, types::Error> {
        self.v031_stage("assets", "assets.preload", true)?;
        let req = AssetRequest {
            path: request.path,
            kind: from_wit_asset_kind(request.kind),
        };
        validate_asset_request(&req).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3_1_assets()
            .ok_or_else(|| failed("background asset preparation host is unavailable"))?;
        let token = host.preload(&owner, req).map_err(failed)?;
        Ok(assets::AssetTicket { token })
    }

    fn get_status(&mut self, ticket: assets::AssetTicket) -> Result<assets::AssetState, types::Error> {
        self.v031_stage("assets", "assets.preload", false)?;
        if ticket.token == 0 {
            return Err(invalid_arg("asset ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3_1_assets()
            .ok_or_else(|| failed("background asset preparation host is unavailable"))?;
        let state = host.get_status(&owner, ticket.token).map_err(not_found)?;
        Ok(to_wit_asset_state(state))
    }

    fn cancel(&mut self, ticket: assets::AssetTicket) -> Result<bool, types::Error> {
        self.v031_stage("assets", "assets.preload", true)?;
        if ticket.token == 0 {
            return Err(invalid_arg("asset ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3_1_assets()
            .ok_or_else(|| failed("background asset preparation host is unavailable"))?;
        host.cancel(&owner, ticket.token).map_err(not_found)
    }

    fn release(&mut self, ticket: assets::AssetTicket) -> Result<(), types::Error> {
        self.v031_stage("assets", "assets.preload", true)?;
        if ticket.token == 0 {
            return Err(invalid_arg("asset ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3_1_assets()
            .ok_or_else(|| failed("background asset preparation host is unavailable"))?;
        host.release(&owner, ticket.token).map_err(not_found)
    }

    fn budget_snapshot(&mut self) -> Result<assets::AssetBudgetSnapshot, types::Error> {
        self.v031_stage("assets", "assets.preload", false)?;
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3_1_assets()
            .ok_or_else(|| failed("background asset preparation host is unavailable"))?;
        Ok(to_wit_budget_snapshot(host.budget_snapshot(&owner)))
    }
}

impl Data {
    fn scene_host(&self) -> Result<std::sync::Arc<dyn crate::phase3b::Phase3bHost>, types::Error> {
        self.scope
            .state()
            .phase3b()
            .ok_or_else(|| failed("scene host unavailable"))
    }
    fn checked_rig(&self, rig: v03::anim_ik::OwnedHandle) -> Result<HandleToken, types::Error> {
        self.v031_stage("anim-ik-ext", "anim.rig", true)?;
        if rig.kind != v03::anim_ik::AnimIkHandleKind::SkinnedRig {
            return Err(invalid_arg("expected skinned rig"));
        }
        let token = HandleToken::new(rig.token).ok_or_else(|| invalid_arg("invalid rig"))?;
        self.scope
            .state()
            .handles()
            .get(&self.scope.owner, token, HandleKind::SkinnedRig)
            .map_err(|e| scope_error(ScopeError::Handle(e)))?;
        Ok(token)
    }
}
impl anim_ik_ext::Host for Data {
    fn move_rig_to(
        &mut self,
        rig: v03::anim_ik::OwnedHandle,
        destination: types::Vec3,
        speed: f32,
        ground: bool,
    ) -> Result<u32, types::Error> {
        let rig = self.checked_rig(rig)?;
        self.scene_host()?
            .move_rig_to(
                &self.scope.owner,
                rig,
                v02::from_wit_vec3(destination),
                speed,
                ground,
            )
            .map_err(invalid_arg)
    }
    fn motion_status(&mut self, ticket: u32) -> Result<anim_ik_ext::MotionState, types::Error> {
        self.v031_stage("anim-ik-ext", "anim.rig", false)?;
        use crate::phase3b::MotionState as M;
        use anim_ik_ext::MotionState as W;
        Ok(
            match self
                .scene_host()?
                .motion(&self.scope.owner, ticket, false)
                .map_err(not_found)?
            {
                M::Moving => W::Moving,
                M::Arrived => W::Arrived,
                M::Cancelled => W::Cancelled,
                M::Blocked => W::Blocked,
                M::NoSupport => W::NoSupport,
            },
        )
    }
    fn cancel_motion(&mut self, ticket: u32) -> Result<bool, types::Error> {
        self.v031_stage("anim-ik-ext", "anim.rig", true)?;
        Ok(self
            .scene_host()?
            .motion(&self.scope.owner, ticket, true)
            .map_err(not_found)?
            == crate::phase3b::MotionState::Moving)
    }
    fn set_rig_morph(
        &mut self,
        rig: v03::anim_ik::OwnedHandle,
        target: String,
        weight: f32,
    ) -> Result<(), types::Error> {
        let rig = self.checked_rig(rig)?;
        self.scene_host()?
            .morph(&self.scope.owner, rig, target, Some(weight))
            .map_err(invalid_arg)
    }
    fn clear_rig_morph(
        &mut self,
        rig: v03::anim_ik::OwnedHandle,
        target: String,
    ) -> Result<(), types::Error> {
        let rig = self.checked_rig(rig)?;
        self.scene_host()?
            .morph(&self.scope.owner, rig, target, None)
            .map_err(invalid_arg)
    }
    fn play_voice_with_lip(
        &mut self,
        rig: v03::anim_ik::OwnedHandle,
        spec: anim_ik_ext::Voice,
    ) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        let rig = self.checked_rig(rig)?;
        self.v031_stage("audio-3d-ext", "audio.play", true)?;
        phase2a::validate_asset_path(&spec.audio, &[".wav", ".ogg"], false, "voice")
            .map_err(invalid_arg)?;
        if let Some(p) = &spec.lip {
            phase2a::validate_asset_path(p, &[".lip"], false, "lip").map_err(invalid_arg)?;
        }
        let voice = crate::phase3b::FacialVoice {
            audio: spec.audio,
            lip: spec.lip,
            jaw: spec.jaw,
            channels: spec.channels,
            fade_ms: spec.fade_ms,
        };
        let host = self.scene_host()?;
        host.prepare_voice(&self.scope.owner, rig, &voice)
            .map_err(invalid_arg)?;
        let sound = self.play_sound_2d_domain(
            phase2a::SoundSource::Asset(voice.audio.clone()),
            1.,
            1.,
            phase2a::PlaySoundOptions {
                category: Some("voice".into()),
                initial_decision: None,
            },
        )?;
        let token = HandleToken::new(sound.token).ok_or_else(|| failed("missing audio handle"))?;
        host.bind_voice(&self.scope.owner, rig, token, voice)
            .map_err(failed)?;
        Ok(sound)
    }
}

impl world_builder_ext::Host for Data {
    fn register_interactable(
        &mut self,
        spec: world_builder_ext::Interactable,
    ) -> Result<u32, types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        let rig = spec.rig.map(|r| self.checked_rig(r)).transpose()?;
        self.scene_host()?
            .register_interactable(
                &self.scope.owner,
                crate::phase3b::Interaction {
                    key: spec.key,
                    label: spec.label,
                    action: spec.action,
                    world: spec.world,
                    interior: spec.interior,
                    rig,
                    position: v02::from_wit_vec3(spec.position),
                    radius: spec.radius,
                },
            )
            .map_err(invalid_arg)
    }
    fn unregister_interactable(&mut self, handle: u32) -> Result<bool, types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        Ok(self
            .scene_host()?
            .unregister_interactable(&self.scope.owner, handle))
    }
    fn set_cell_environment(
        &mut self,
        cell: v03::world_builder::OwnedHandle,
        spec: world_builder_ext::EnvironmentSpec,
    ) -> Result<(), types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        let token = parse_cell_handle(cell)?;
        let owner = self.scope.owner.clone();
        let host = {
            let state = self.scope.state();
            state
                .handles()
                .get(&owner, token, HandleKind::InteriorCell)
                .map_err(|e| scope_error(ScopeError::Handle(e)))?;
            state
                .phase3b()
                .ok_or_else(|| failed("world-builder host is unavailable"))?
        };
        let env_spec = EnvironmentSpec {
            kind: from_wit_env_kind(spec.kind),
            climate: spec.climate,
        };
        host.set_cell_environment(&owner, token, env_spec)
            .map_err(failed)
    }

    fn request_travel(
        &mut self,
        cell: v03::world_builder::OwnedHandle,
        feet: Option<types::Vec3>,
        heading_deg: Option<f32>,
    ) -> Result<world_builder_ext::TravelTicket, types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        let token = parse_cell_handle(cell)?;
        let feet_arr = feet.map(|v| [v.x, v.y, v.z]);
        validate_travel_request(feet_arr, heading_deg).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let host = {
            let state = self.scope.state();
            state
                .handles()
                .get(&owner, token, HandleKind::InteriorCell)
                .map_err(|e| scope_error(ScopeError::Handle(e)))?;
            state
                .phase3b()
                .ok_or_else(|| failed("world-builder host is unavailable"))?
        };
        let ticket = host
            .request_travel(&owner, token, feet_arr, heading_deg)
            .map_err(failed)?;
        Ok(world_builder_ext::TravelTicket { token: ticket })
    }

    fn travel_status(
        &mut self,
        ticket: world_builder_ext::TravelTicket,
    ) -> Result<world_builder_ext::TravelState, types::Error> {
        self.v031_stage("world-builder-ext", "world.build", false)?;
        if ticket.token == 0 {
            return Err(invalid_arg("travel ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3b()
            .ok_or_else(|| failed("world-builder host is unavailable"))?;
        let state = host.travel_status(&owner, ticket.token).map_err(not_found)?;
        Ok(to_wit_travel_state(state))
    }

    fn cancel_travel(&mut self, ticket: world_builder_ext::TravelTicket) -> Result<bool, types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        if ticket.token == 0 {
            return Err(invalid_arg("travel ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3b()
            .ok_or_else(|| failed("world-builder host is unavailable"))?;
        host.cancel_travel(&owner, ticket.token).map_err(not_found)
    }

    fn release_travel(&mut self, ticket: world_builder_ext::TravelTicket) -> Result<(), types::Error> {
        self.v031_stage("world-builder-ext", "world.build", true)?;
        if ticket.token == 0 {
            return Err(invalid_arg("travel ticket token cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let host = self
            .scope
            .state()
            .phase3b()
            .ok_or_else(|| failed("world-builder host is unavailable"))?;
        host.release_travel(&owner, ticket.token).map_err(not_found)
    }
}

impl events_v031::Host for Data {
    fn subscribe_v031(&mut self, kind: events_v031::ExtensionEventKind) {
        if self.v031_stage("events-v031", "events", true).is_err() {
            return;
        }
        self.extensions.events_v031_mask |= from_wit_event_kind_v031(kind).bit();
    }

    fn unsubscribe_v031(&mut self, kind: events_v031::ExtensionEventKind) {
        if self.v031_stage("events-v031", "events", true).is_err() {
            return;
        }
        self.extensions.events_v031_mask &= !from_wit_event_kind_v031(kind).bit();
    }
}

fn from_wit_sound_source_ex(source: audio_3d_ext::SoundSourceEx) -> phase2a::SoundSource {
    match source {
        audio_3d_ext::SoundSourceEx::Asset(path) => phase2a::SoundSource::Asset(path),
        audio_3d_ext::SoundSourceEx::Form(id) => phase2a::SoundSource::Form(id),
        audio_3d_ext::SoundSourceEx::VfsPath(path) => phase2a::SoundSource::VfsPath(path),
    }
}

fn from_wit_play_sound_options(opts: audio_3d_ext::PlaySoundOptions) -> phase2a::PlaySoundOptions {
    phase2a::PlaySoundOptions {
        category: opts.category,
        initial_decision: opts.initial_decision.map(|d| phase2a::InitialAudioDecision {
            send: d.send,
            no_reverb: d.no_reverb,
            level_db: d.level_db,
            muffle: d.muffle,
            lowpass_hz: d.lowpass_hz,
        }),
    }
}

impl audio_3d_ext::Host for Data {
    fn is_playing(&mut self, handle: v02::modifier_types::OwnedHandle) -> bool {
        if self.v031_audio_stage("audio-3d-ext", "audio.play", false).is_err() {
            return false;
        }
        if HandleKind::from(handle.kind) != HandleKind::Sound {
            return false;
        }
        let Some(token) = HandleToken::new(handle.token) else {
            return false;
        };
        let owner = self.scope.owner.clone();
        self.scope.state().is_sound_playing(&owner, token)
    }

    fn stop_sound_fade(
        &mut self,
        handle: v02::modifier_types::OwnedHandle,
        fade_ms: u32,
    ) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-3d-ext", "audio.play", true)?;
        if self.in_audio_decide {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                "audio-3d-ext.stop-sound-fade cannot run inside audio hooks",
            ));
        }
        let kind = HandleKind::from(handle.kind);
        let not_found_err = || not_found(format!("{kind} handle {} is not owned by this mod", handle.token));
        if kind != HandleKind::Sound {
            return Err(not_found_err());
        }
        let token = HandleToken::new(handle.token).ok_or_else(not_found_err)?;
        let fade_ms = fade_ms.min(phase2a::MAX_STOP_FADE_MS);
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, HandleKind::Sound)
            .map_err(|_| not_found_err())?;
        // Record StopSoundFade BEFORE HandlesReleased so `drive_codemod_audio` converts the live
        // sound into a `fading_stops` entry before FIFO handle cleanup runs.
        state.record_command(
            &owner,
            Phase2aCommand::StopSoundFade {
                owner: owner.clone(),
                token,
                fade_ms,
            },
        );
        state
            .release_handle(&owner, token, HandleKind::Sound)
            .map_err(|_| not_found_err())?;
        Ok(())
    }

    fn play_sound_2d_ex(
        &mut self,
        source: audio_3d_ext::SoundSourceEx,
        volume: f32,
        pitch: f32,
        opts: audio_3d_ext::PlaySoundOptions,
    ) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.v031_stage("audio-3d-ext", "audio.play", true)?;
        let source = from_wit_sound_source_ex(source);
        let opts = from_wit_play_sound_options(opts);
        self.play_sound_2d_domain(source, volume, pitch, opts)
    }

    fn play_sound_3d_ex(
        &mut self,
        source: audio_3d_ext::SoundSourceEx,
        pos: types::Vec3,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        opts: audio_3d_ext::PlaySoundOptions,
    ) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.v031_stage("audio-3d-ext", "audio.play", true)?;
        let source = from_wit_sound_source_ex(source);
        let pos = v02::from_wit_vec3(pos);
        let opts = from_wit_play_sound_options(opts);
        self.play_sound_3d_domain(source, pos, volume, pitch, min_dist, max_dist, opts)
    }

    fn attach_sound_to_ref_ex(
        &mut self,
        source: audio_3d_ext::SoundSourceEx,
        target: u32,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        loop_audio: bool,
        opts: audio_3d_ext::PlaySoundOptions,
    ) -> Result<v02::modifier_types::OwnedHandle, types::Error> {
        self.v031_stage("audio-3d-ext", "audio.play", true)?;
        let source = from_wit_sound_source_ex(source);
        let opts = from_wit_play_sound_options(opts);
        self.attach_sound_to_ref_domain(
            source,
            target,
            volume,
            pitch,
            min_dist,
            max_dist,
            loop_audio,
            opts,
        )
    }
}

impl spatial_query_ext::Host for Data {
    fn raycast_batch(
        &mut self,
        rays: Vec<spatial_query_ext::Ray>,
        filter: spatial_query_ext::RayFilter,
    ) -> Result<Vec<Option<v02::spatial_query::RayHit>>, types::Error> {
        self.v031_audio_stage("spatial-query-ext", "game.read", false)?;
        let domain_rays: Vec<phase2b::RaySegment> = rays
            .into_iter()
            .map(|r| phase2b::RaySegment {
                from: v02::from_wit_vec3(r.from),
                to: v02::from_wit_vec3(r.to),
            })
            .collect();
        phase2b::validate_ray_batch(&domain_rays).map_err(invalid_arg)?;
        let domain_filter = match filter {
            spatial_query_ext::RayFilter::Sound => phase2b::RayFilter::Sound,
            spatial_query_ext::RayFilter::Sight => phase2b::RayFilter::Sight,
            spatial_query_ext::RayFilter::StaticOnly => phase2b::RayFilter::StaticOnly,
        };
        let Some(host) = self.phase2b_host() else {
            return Ok(vec![None; domain_rays.len()]);
        };
        let hits = host
            .raycast_batch(&domain_rays, domain_filter)
            .map_err(v02::p2b_host_err)?;
        Ok(hits
            .into_iter()
            .map(|opt| {
                opt.map(|h| v02::spatial_query::RayHit {
                    point: v02::to_wit_vec3(h.point),
                    normal: v02::to_wit_vec3(h.normal),
                    distance: h.distance,
                    hit_ref: h.hit_ref,
                    material: h.material,
                })
            })
            .collect())
    }
}

pub(super) fn from_wit_reverb_preset_params(
    p: world_sim_ext::ReverbPresetParams,
) -> ReverbPresetParams {
    ReverbPresetParams {
        room: p.room,
        room_hf: p.room_hf,
        room_rolloff: p.room_rolloff,
        decay_time: p.decay_time,
        decay_hf_ratio: p.decay_hf_ratio,
        reflections: p.reflections,
        reflections_delay: p.reflections_delay,
        reverb: p.reverb,
        reverb_delay: p.reverb_delay,
        diffusion: p.diffusion,
        density: p.density,
        hf_reference: p.hf_reference,
    }
}

pub(super) fn to_wit_reverb_preset_params(
    p: ReverbPresetParams,
) -> world_sim_ext::ReverbPresetParams {
    world_sim_ext::ReverbPresetParams {
        room: p.room,
        room_hf: p.room_hf,
        room_rolloff: p.room_rolloff,
        decay_time: p.decay_time,
        decay_hf_ratio: p.decay_hf_ratio,
        reflections: p.reflections,
        reflections_delay: p.reflections_delay,
        reverb: p.reverb,
        reverb_delay: p.reverb_delay,
        diffusion: p.diffusion,
        density: p.density,
        hf_reference: p.hf_reference,
    }
}

impl world_sim_ext::Host for Data {
    fn set_custom_reverb_zone(
        &mut self,
        layer: String,
        spec: world_sim_ext::CustomReverbZoneSpec,
    ) -> Result<(), types::Error> {
        self.v031_stage("world-sim-ext", "world.sim", true)?;
        let (preset, custom_preset) = match spec.preset {
            world_sim_ext::ReverbPresetChoice::Named(p) => (v03::from_wit_reverb_preset(p), None),
            world_sim_ext::ReverbPresetChoice::Custom(params) => {
                let p = from_wit_reverb_preset_params(params);
                let validated = phase3h::validate_reverb_preset_params(&p).map_err(invalid_arg)?;
                (ReverbPreset::None, Some(validated))
            }
        };
        let domain = ReverbZoneSpec {
            world_id: spec.world_id,
            cell_id: spec.cell_id,
            center: v02::from_wit_vec3(spec.center),
            half_extents: v02::from_wit_vec3(spec.half_extents),
            shape: v03::from_wit_reverb_zone_shape(spec.shape),
            preset,
            custom_preset,
            wet_scale: spec.wet_scale,
            occlusion_boost: spec.occlusion_boost,
            priority: spec.priority,
            fade_distance: spec.fade_distance,
        };
        self.commit_reverb_zone_spec(layer, domain)
    }

    fn set_listener_override(
        &mut self,
        preset: Option<world_sim_ext::ReverbPresetParams>,
        fade_ms: u32,
    ) -> Result<(), types::Error> {
        self.v031_audio_stage("world-sim-ext", "world.sim", true)?;
        let validated = match preset {
            Some(p) => Some(
                phase3h::validate_reverb_preset_params(&from_wit_reverb_preset_params(p))
                    .map_err(invalid_arg)?,
            ),
            None => None,
        };
        let fade_ms = fade_ms.min(MAX_LISTENER_OVERRIDE_FADE_MS);
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase3h_command(
            &owner,
            Phase3hCommand::SetListenerOverride {
                preset: validated,
                fade_ms,
            },
        );
        Ok(())
    }

    fn preset_at(&mut self, pos: types::Vec3) -> Option<world_sim_ext::ReverbPresetParams> {
        if self.v031_audio_stage("world-sim-ext", "world.sim", false).is_err() {
            return None;
        }
        let pos = v02::from_wit_vec3(pos);
        if phase2a::validate_vec3(pos, "pos").is_err() {
            return None;
        }
        self.scope
            .state()
            .preset_at(pos)
            .map(to_wit_reverb_preset_params)
    }
}

pub(super) fn to_wit_sound_info(info: &SoundInfo) -> audio_live::SoundInfo {
    audio_live::SoundInfo {
        id: info.id,
        form: info.form,
        path: info.path.clone(),
        category: info.category.clone(),
        source: info.source,
        position: info.position.map(v02::to_wit_vec3),
        looping: info.looping,
        reverb_control: info.reverb_control,
        min_distance: info.min_distance,
        max_distance: info.max_distance,
        distance_gain: info.distance_gain,
    }
}

pub(super) fn to_wit_listener_info(info: ListenerInfo) -> audio_live::ListenerInfo {
    audio_live::ListenerInfo {
        position: v02::to_wit_vec3(info.position),
        forward: v02::to_wit_vec3(info.forward),
        up: v02::to_wit_vec3(info.up),
        cell: info.cell,
        interior: info.interior,
    }
}

pub(super) fn to_wit_audio_decision(dec: &AudioDecision) -> audio_live::AudioDecision {
    audio_live::AudioDecision {
        send: dec.send,
        preset: dec.preset.map(to_wit_reverb_preset_params),
        no_reverb: dec.no_reverb,
        level_db: dec.level_db,
        lift: dec.lift,
        muffle: dec.muffle,
        lowpass_hz: dec.lowpass_hz,
    }
}

pub(super) fn from_wit_audio_decision(dec: audio_live::AudioDecision) -> AudioDecision {
    AudioDecision {
        send: dec.send,
        preset: dec.preset.map(from_wit_reverb_preset_params),
        no_reverb: dec.no_reverb,
        level_db: dec.level_db,
        lift: dec.lift,
        muffle: dec.muffle,
        lowpass_hz: dec.lowpass_hz,
    }
}

pub(super) fn to_wit_sound_start_item(item: &SoundStartItem) -> audio_live::SoundStartItem {
    audio_live::SoundStartItem {
        info: to_wit_sound_info(&item.info),
        built_in: to_wit_audio_decision(&item.built_in),
    }
}

impl audio_live::Host for Data {
    fn set_category_rule(
        &mut self,
        category: String,
        rule: audio_live::CategoryAudioRule,
    ) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        let category = phase3_1_audio::validate_category(&category).map_err(invalid_arg)?;
        let domain = CategoryAudioRule {
            send_scale: rule.send_scale,
            muffle_scale: rule.muffle_scale,
            level_db: rule.level_db,
            lowpass_hz: rule.lowpass_hz,
            no_reverb: rule.no_reverb,
        };
        let validated = phase3_1_audio::validate_category_rule(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.audio_load_ordinal();
        self.scope
            .state()
            .set_audio_live_rule(&owner, load_ordinal, category, validated);
        Ok(())
    }

    fn clear_category_rule(&mut self, category: String) -> Result<bool, types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        let category = phase3_1_audio::validate_category(&category).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let removed = self.scope.state().clear_audio_live_rule(&owner, category);
        Ok(removed)
    }

    fn register_sound_hook(&mut self, categories: Vec<String>) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if !self.init {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                "register-sound-hook may only be called during init",
            ));
        }
        let validated =
            phase3_1_audio::validate_hook_categories(&categories).map_err(invalid_arg)?;
        self.audio_hook_registered = true;
        self.audio_hook_categories = validated;
        Ok(())
    }

    fn active_sounds(&mut self) -> Vec<audio_live::SoundInfo> {
        if self.v031_audio_stage("audio-live", "audio.control", false).is_err() {
            return Vec::new();
        }
        let Some(host) = self.scope.state().audio_live() else {
            return Vec::new();
        };
        host.active_sounds()
            .iter()
            .take(phase3_1_audio::MAX_ACTIVE_SOUNDS)
            .map(to_wit_sound_info)
            .collect()
    }

    fn listener(&mut self) -> audio_live::ListenerInfo {
        if self.v031_audio_stage("audio-live", "audio.control", false).is_err() {
            return to_wit_listener_info(ListenerInfo::default());
        }
        let info = self
            .scope
            .state()
            .audio_live()
            .map(|h| h.listener())
            .unwrap_or_default();
        to_wit_listener_info(info)
    }

    fn set_muffle(&mut self, id: u64, k: f32, ease_ms: u32) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if id == 0 {
            return Err(invalid_arg("sound-id must be non-zero"));
        }
        let (k, clamped) = phase3_1_audio::clamp_live_param(k, MIN_MUFFLE, MAX_MUFFLE, 0.0);
        if clamped || ease_ms > MAX_EASE_MS {
            self.warn_audio_clamp_once("set-muffle");
        }
        let owner = self.scope.owner.clone();
        let load_ordinal = self.audio_load_ordinal();
        self.scope.state().record_audio_live_command(
            &owner,
            AudioLiveCommand::SetMuffle {
                load_ordinal,
                id,
                k,
                ease_ms: ease_ms.min(MAX_EASE_MS),
            },
        );
        Ok(())
    }

    fn set_send(&mut self, id: u64, send: f32, ease_ms: u32) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if id == 0 {
            return Err(invalid_arg("sound-id must be non-zero"));
        }
        let (send, clamped) = phase3_1_audio::clamp_live_param(send, MIN_SEND, MAX_SEND, 0.0);
        if clamped || ease_ms > MAX_EASE_MS {
            self.warn_audio_clamp_once("set-send");
        }
        let owner = self.scope.owner.clone();
        let load_ordinal = self.audio_load_ordinal();
        self.scope.state().record_audio_live_command(
            &owner,
            AudioLiveCommand::SetSend {
                load_ordinal,
                id,
                send,
                ease_ms: ease_ms.min(MAX_EASE_MS),
            },
        );
        Ok(())
    }

    fn set_gain(&mut self, id: u64, db: f32, ease_ms: u32) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if id == 0 {
            return Err(invalid_arg("sound-id must be non-zero"));
        }
        let (db, clamped) = phase3_1_audio::clamp_live_param(db, MIN_GAIN_DB, MAX_GAIN_DB, 0.0);
        if clamped || ease_ms > MAX_EASE_MS {
            self.warn_audio_clamp_once("set-gain");
        }
        let owner = self.scope.owner.clone();
        let load_ordinal = self.audio_load_ordinal();
        self.scope.state().record_audio_live_command(
            &owner,
            AudioLiveCommand::SetGain {
                load_ordinal,
                id,
                db,
                ease_ms: ease_ms.min(MAX_EASE_MS),
            },
        );
        Ok(())
    }

    fn set_lowpass(&mut self, id: u64, hz: f32, ease_ms: u32) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if id == 0 {
            return Err(invalid_arg("sound-id must be non-zero"));
        }
        let (hz, clamped) =
            phase3_1_audio::clamp_live_param(hz, MIN_LOWPASS_HZ, MAX_LOWPASS_HZ, MAX_LOWPASS_HZ);
        if clamped || ease_ms > MAX_EASE_MS {
            self.warn_audio_clamp_once("set-lowpass");
        }
        let owner = self.scope.owner.clone();
        let load_ordinal = self.audio_load_ordinal();
        self.scope.state().record_audio_live_command(
            &owner,
            AudioLiveCommand::SetLowpass {
                load_ordinal,
                id,
                hz,
                ease_ms: ease_ms.min(MAX_EASE_MS),
            },
        );
        Ok(())
    }

    fn clear(&mut self, id: u64) -> Result<(), types::Error> {
        self.v031_audio_stage("audio-live", "audio.control", true)?;
        if id == 0 {
            return Err(invalid_arg("sound-id must be non-zero"));
        }
        let owner = self.scope.owner.clone();
        self.scope
            .state()
            .record_audio_live_command(&owner, AudioLiveCommand::ClearSound { id });
        Ok(())
    }
}
