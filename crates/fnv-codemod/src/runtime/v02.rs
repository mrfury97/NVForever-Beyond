//! API 0.2 host bindings: the `code-mod-host-v02` world, `mod-scope`,
//! `weather-sky`, `vfx-render`, and `audio-3d`.
//!
//! The 0.1 interfaces are mapped onto the existing generated modules, so a
//! 0.2 store reuses every 0.1 host implementation unchanged.

use super::ownership::ScopeError;
use super::{gameplay, types, Data, ErrorCode};
use crate::modifiers::{BlendMode, Layer, LayerName, LayerRow, ModifierError};
use crate::owned_handles::{self, HandleError, HandleToken, OwnedResource};
use crate::phase2a::{self, Phase2aCommand};
use crate::phase2b::{self, Phase2bCommand, Phase2bHost};
use crate::phase2b1::{self, Phase2b1Command, Phase2b1Host};
use crate::phase2c::{self, Phase2cCommand, Phase2cHost};
use crate::phase2c1::{self, Phase2c1Command};
use std::collections::BTreeSet;

wasmtime::component::bindgen!({
    path: "../../schemas/codemod/wit-v02",
    world: "code-mod-host-v02",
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
    },
});

pub(super) use nvforever::api0_2_0::{
    ai_patrols, animations, audio_3d, combat_pipeline, content, dialogue_audio, events_v02,
    hud_overlay, input_camera, mod_scope, modifier_types, physics_movement, quests_world,
    rpg_economy, spatial_query, status_effects, vehicles, vfx_render, weather_sky,
};

impl From<modifier_types::HandleKind> for owned_handles::HandleKind {
    fn from(kind: modifier_types::HandleKind) -> Self {
        use modifier_types::HandleKind as W;
        match kind {
            W::Light => Self::Light,
            W::Beam => Self::Beam,
            W::Rope => Self::Rope,
            W::ParticleEmitter => Self::ParticleEmitter,
            W::Decal => Self::Decal,
            W::MeshInstance => Self::MeshInstance,
            W::Sound => Self::Sound,
            W::InputBinding => Self::InputBinding,
            W::Tether => Self::Tether,
            W::RuntimeForm => Self::RuntimeForm,
            W::WorldReference => Self::WorldReference,
            W::LeveledListInjection => Self::LeveledListInjection,
            W::Animation => Self::Animation,
            W::AttachedProp => Self::AttachedProp,
            W::AiOrder => Self::AiOrder,
            W::EncounterSpawner => Self::EncounterSpawner,
            W::DialogueTree => Self::DialogueTree,
            W::Vehicle => Self::Vehicle,
            W::HudElement => Self::HudElement,
            W::Projectile => Self::Projectile,
            W::ActivatorPrompt => Self::ActivatorPrompt,
            W::Quest => Self::Quest,
            W::MapMarker => Self::MapMarker,
            W::Recipe => Self::Recipe,
            W::Vendor => Self::Vendor,
            W::Note => Self::Note,
            W::Terminal => Self::Terminal,
            W::StatusEffect => Self::StatusEffect,
            W::VehicleJoint => Self::VehicleJoint,
        }
    }
}

impl From<owned_handles::HandleKind> for modifier_types::HandleKind {
    fn from(kind: owned_handles::HandleKind) -> Self {
        use owned_handles::HandleKind as H;
        match kind {
            H::Light => Self::Light,
            H::Beam => Self::Beam,
            H::Rope => Self::Rope,
            H::ParticleEmitter => Self::ParticleEmitter,
            H::Decal => Self::Decal,
            H::MeshInstance => Self::MeshInstance,
            H::Sound => Self::Sound,
            H::InputBinding => Self::InputBinding,
            H::Tether => Self::Tether,
            H::RuntimeForm => Self::RuntimeForm,
            H::WorldReference => Self::WorldReference,
            H::LeveledListInjection => Self::LeveledListInjection,
            H::Animation => Self::Animation,
            H::AttachedProp => Self::AttachedProp,
            H::AiOrder => Self::AiOrder,
            H::EncounterSpawner => Self::EncounterSpawner,
            H::DialogueTree => Self::DialogueTree,
            H::Vehicle => Self::Vehicle,
            H::HudElement => Self::HudElement,
            H::Projectile => Self::Projectile,
            H::ActivatorPrompt => Self::ActivatorPrompt,
            H::Quest => Self::Quest,
            H::MapMarker => Self::MapMarker,
            H::Recipe => Self::Recipe,
            H::Vendor => Self::Vendor,
            H::Note => Self::Note,
            H::Terminal => Self::Terminal,
            H::StatusEffect => Self::StatusEffect,
            H::VehicleJoint => Self::VehicleJoint,
            H::ReplicatedEntity
            | H::InteriorCell
            | H::DoorPortal
            | H::NavmeshRegion
            | H::PostShader
            | H::RenderCamera
            | H::HudRtt
            | H::SkinnedRig
            | H::UiPanel
            | H::SimAgent
            | H::PoseClaim
            | H::MovementClaim
            | H::PhysicalRig
            | H::RadioStation
            | H::MusicStems
            | H::VatsPart
            | H::Cutscene
            | H::Destructible
            | H::DynamicTexture
            | H::ProceduralMesh
            | H::WebSocket
            | H::Worldspace
            | H::WorldCell
            | H::StaticChunk
            | H::Heightfield
            | H::LightingVolume
            | H::StaticBatch
            | H::ReflectionProbe
            | H::RigHitProxy
            | H::DialogueScene => {
                unreachable!("API 0.3/0.4 handle is not part of API 0.2 modifier-types")
            }
        }
    }
}

impl From<modifier_types::BlendMode> for BlendMode {
    fn from(mode: modifier_types::BlendMode) -> Self {
        match mode {
            modifier_types::BlendMode::Add => Self::Add,
            modifier_types::BlendMode::Multiply => Self::Multiply,
            modifier_types::BlendMode::Override => Self::Override,
        }
    }
}

fn from_wit_rgb(c: weather_sky::Rgb) -> phase2a::Rgb {
    phase2a::Rgb::new(c.r, c.g, c.b)
}

pub(super) fn from_wit_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

pub(super) fn to_wit_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_wit_precip_kind(kind: weather_sky::PrecipitationKind) -> phase2a::PrecipitationKind {
    use weather_sky::PrecipitationKind as W;
    match kind {
        W::None => phase2a::PrecipitationKind::None,
        W::Rain => phase2a::PrecipitationKind::Rain,
        W::Snow => phase2a::PrecipitationKind::Snow,
        W::Ash => phase2a::PrecipitationKind::Ash,
        W::Sandstorm => phase2a::PrecipitationKind::Sandstorm,
        W::RadStorm => phase2a::PrecipitationKind::RadStorm,
    }
}

fn to_wit_precip_kind(kind: phase2a::PrecipitationKind) -> weather_sky::PrecipitationKind {
    use phase2a::PrecipitationKind as P;
    match kind {
        P::None => weather_sky::PrecipitationKind::None,
        P::Rain => weather_sky::PrecipitationKind::Rain,
        P::Snow => weather_sky::PrecipitationKind::Snow,
        P::Ash => weather_sky::PrecipitationKind::Ash,
        P::Sandstorm => weather_sky::PrecipitationKind::Sandstorm,
        P::RadStorm => weather_sky::PrecipitationKind::RadStorm,
    }
}

pub(super) fn from_wit_layer_spec(spec: modifier_types::LayerSpec) -> Result<phase2a::LayerMeta, types::Error> {
    let name = LayerName::new(&spec.name)
        .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
    if !spec.weight.is_finite() || !(0.0..=1.0).contains(&spec.weight) {
        return Err(gameplay::error(
            ErrorCode::InvalidArg,
            ModifierError::InvalidWeight.to_string(),
        ));
    }
    Ok(phase2a::LayerMeta {
        name,
        priority: spec.priority,
        weight: spec.weight,
        mode: BlendMode::from(spec.mode),
    })
}

fn from_wit_weather_patch(patch: weather_sky::WeatherLayerPatch) -> phase2a::WeatherLayerPatch {
    phase2a::WeatherLayerPatch {
        sky_zenith: patch.sky_zenith.map(from_wit_rgb),
        sky_horizon: patch.sky_horizon.map(from_wit_rgb),
        sky_lower: patch.sky_lower.map(from_wit_rgb),
        sun_color: patch.sun_color.map(from_wit_rgb),
        sun_direction: patch.sun_direction.map(from_wit_vec3),
        ambient_color: patch.ambient_color.map(from_wit_rgb),
        ambient_intensity: patch.ambient_intensity,
        directional_color: patch.directional_color.map(from_wit_rgb),
        directional_intensity: patch.directional_intensity,
        rtgi_tint: patch.rtgi_tint.map(from_wit_rgb),
        rtgi_bounce_multiplier: patch.rtgi_bounce_multiplier,
        fog_start: patch.fog_start,
        fog_end: patch.fog_end,
        fog_density: patch.fog_density,
        fog_color: patch.fog_color.map(from_wit_rgb),
        cloud_speed: patch.cloud_speed,
        cloud_coverage: patch.cloud_coverage,
        cloud_opacity: patch.cloud_opacity,
        cloud_tint: patch.cloud_tint.map(from_wit_rgb),
        wind_vector: patch.wind_vector.map(from_wit_vec3),
        wind_turbulence: patch.wind_turbulence,
        precipitation: patch.precipitation.map(|p| phase2a::PrecipitationSpec {
            kind: from_wit_precip_kind(p.kind),
            density: p.density,
            speed: p.speed,
            tint: from_wit_rgb(p.tint),
        }),
    }
}

fn from_wit_beam_anchor(anchor: vfx_render::BeamAnchor) -> phase2a::BeamAnchor {
    match anchor {
        vfx_render::BeamAnchor::World(p) => phase2a::BeamAnchor::World(from_wit_vec3(p)),
        vfx_render::BeamAnchor::Bone((actor, bone)) => phase2a::BeamAnchor::Bone { actor, bone },
    }
}

fn from_wit_beam_spec(spec: vfx_render::BeamSpec) -> phase2a::BeamSpec {
    phase2a::BeamSpec {
        start: from_wit_beam_anchor(spec.start),
        end: from_wit_beam_anchor(spec.end),
        width: spec.width,
        color: from_wit_rgb(spec.color),
        alpha: spec.alpha,
        sag: spec.sag,
        segments: spec.segments,
        emissive: spec.emissive,
    }
}

fn from_wit_vfx_anchor(anchor: vfx_render::VfxAnchor) -> phase2a::VfxAnchor {
    match anchor {
        vfx_render::VfxAnchor::World(p) => phase2a::VfxAnchor::World(from_wit_vec3(p)),
        vfx_render::VfxAnchor::Bone((actor, bone, local_offset)) => phase2a::VfxAnchor::Bone {
            actor,
            bone,
            local_offset: from_wit_vec3(local_offset),
        },
    }
}

fn from_wit_light_spec(spec: vfx_render::LightSpec) -> phase2a::LightSpec {
    phase2a::LightSpec {
        kind: match spec.kind {
            vfx_render::LightKind::Point => phase2a::LightKind::Point,
            vfx_render::LightKind::Spot => phase2a::LightKind::Spot,
        },
        anchor: from_wit_vfx_anchor(spec.anchor),
        direction: spec.direction.map(from_wit_vec3),
        color: from_wit_rgb(spec.color),
        intensity: spec.intensity,
        radius: spec.radius,
        inner_angle: spec.inner_angle,
        outer_angle: spec.outer_angle,
        casts_shadows: spec.casts_shadows,
        flicker_amplitude: spec.flicker_amplitude,
        flicker_hz: spec.flicker_hz,
    }
}

fn from_wit_particle_spec(spec: vfx_render::ParticleEmitterSpec) -> phase2a::ParticleEmitterSpec {
    phase2a::ParticleEmitterSpec {
        anchor: from_wit_vfx_anchor(spec.anchor),
        velocity: from_wit_vec3(spec.velocity),
        spread_angle: spec.spread_angle,
        rate: spec.rate,
        lifetime: spec.lifetime,
        size_start: spec.size_start,
        size_end: spec.size_end,
        color_start: from_wit_rgb(spec.color_start),
        color_end: from_wit_rgb(spec.color_end),
        alpha: spec.alpha,
        gravity: spec.gravity,
        texture: spec.texture,
        burst_count: spec.burst_count,
        additive: spec.additive,
        emit_radius: spec.emit_radius,
    }
}

fn from_wit_decal_spec(spec: vfx_render::DecalSpec) -> phase2a::DecalSpec {
    phase2a::DecalSpec {
        position: from_wit_vec3(spec.position),
        normal: from_wit_vec3(spec.normal),
        size: spec.size,
        rotation: spec.rotation,
        color: from_wit_rgb(spec.color),
        alpha: spec.alpha,
        texture: spec.texture,
        lifetime_secs: spec.lifetime_secs,
    }
}

fn from_wit_post_patch(patch: vfx_render::PostProcessPatch) -> phase2a::PostProcessPatch {
    phase2a::PostProcessPatch {
        vignette_intensity: patch.vignette_intensity,
        chromatic_aberration: patch.chromatic_aberration,
        radial_blur_intensity: patch.radial_blur_intensity,
        grade_tint: patch.grade_tint.map(from_wit_rgb),
        saturation: patch.saturation,
        contrast: patch.contrast,
        night_vision_intensity: patch.night_vision_intensity,
    }
}

pub(super) fn from_wit_transform(t: types::Transform) -> phase2a::MeshTransform {
    phase2a::MeshTransform {
        translation: from_wit_vec3(t.translation),
        rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        scale: t.scale,
    }
}

fn from_wit_mesh_spec(spec: vfx_render::MeshInstanceSpec) -> phase2a::MeshInstanceSpec {
    phase2a::MeshInstanceSpec {
        asset: spec.asset,
        transform: from_wit_transform(spec.transform),
        tint: spec.tint.map(from_wit_rgb),
        visible: spec.visible,
    }
}

fn from_wit_sound_source(source: audio_3d::SoundSource) -> phase2a::SoundSource {
    match source {
        audio_3d::SoundSource::Asset(path) => phase2a::SoundSource::Asset(path),
        audio_3d::SoundSource::Form(id) => phase2a::SoundSource::Form(id),
    }
}

fn scope_err(error: ScopeError) -> types::Error {
    match error {
        ScopeError::Retired => gameplay::error(ErrorCode::WrongStage, error.to_string()),
        ScopeError::Layer(
            ModifierError::InvalidName
            | ModifierError::InvalidWeight
            | ModifierError::NonFinite
            | ModifierError::DuplicateRow
            | ModifierError::BatchTooLarge,
        ) => gameplay::error(ErrorCode::InvalidArg, error.to_string()),
        ScopeError::Layer(
            ModifierError::OwnerQuota | ModifierError::GlobalQuota | ModifierError::TargetQuota,
        ) => gameplay::error(ErrorCode::Failed, error.to_string()),
        ScopeError::Handle(HandleError::NotFound) => {
            gameplay::error(ErrorCode::NotFound, error.to_string())
        }
        ScopeError::Handle(
            HandleError::InvalidDependency
            | HandleError::Cycle
            | HandleError::TooManyDependencies,
        ) => gameplay::error(ErrorCode::InvalidArg, error.to_string()),
        ScopeError::Handle(
            HandleError::OwnerQuota | HandleError::GlobalQuota | HandleError::Exhausted,
        ) => gameplay::error(ErrorCode::Failed, error.to_string()),
    }
}

fn invalid_arg(message: String) -> types::Error {
    gameplay::error(ErrorCode::InvalidArg, message)
}

impl modifier_types::Host for Data {}

impl Data {
    fn scope_stage(&self) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V02 {
            return Err(gameplay::error(
                ErrorCode::Denied,
                "mod-scope requires api = \"0.2\"",
            ));
        }
        if self.in_hook {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                "mod-scope imports cannot run in a hook",
            ));
        }
        Ok(())
    }

    fn v02_stage(
        &self,
        interface: &str,
        permission: &str,
        allocating: bool,
    ) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V02 {
            return Err(gameplay::error(
                ErrorCode::Denied,
                format!("{interface} requires api = \"0.2\""),
            ));
        }
        self.check_permission(permission)?;
        if self.in_hook {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                format!("{interface} imports cannot run in a hook"),
            ));
        }
        if allocating && self.in_shutdown {
            return Err(gameplay::error(
                ErrorCode::WrongStage,
                format!("{interface} cannot allocate handles or upsert layers during on-shutdown"),
            ));
        }
        Ok(())
    }

    pub(super) fn load_ordinal(&self) -> u32 {
        u32::try_from(self.mod_index).unwrap_or(u32::MAX)
    }

    fn mint_handle_with_subkind(
        &self,
        kind: owned_handles::HandleKind,
        subkind: u64,
    ) -> Result<(HandleToken, modifier_types::OwnedHandle), types::Error> {
        let mut state = self.scope.state();
        let token = state
            .insert_handle(
                &self.scope.owner,
                OwnedResource::new(kind, subkind),
                BTreeSet::new(),
            )
            .map_err(scope_err)?;
        Ok((
            token,
            modifier_types::OwnedHandle {
                token: token.get(),
                kind: kind.into(),
            },
        ))
    }

    fn check_handle_with_subkind(
        &self,
        handle: modifier_types::OwnedHandle,
        expected: owned_handles::HandleKind,
        subkind: u64,
    ) -> Result<HandleToken, types::Error> {
        let actual = owned_handles::HandleKind::from(handle.kind);
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("{actual} handle {} is not owned by this mod", handle.token),
            )
        };
        if actual != expected {
            return Err(not_found());
        }
        let token = HandleToken::new(handle.token).ok_or_else(not_found)?;
        let state = self.scope.state();
        let entry = state
            .handles()
            .get(&self.scope.owner, token, expected)
            .map_err(|_| not_found())?;
        if entry.resource.backend != subkind {
            return Err(not_found());
        }
        Ok(token)
    }

    pub(super) fn mint_handle(
        &self,
        kind: owned_handles::HandleKind,
    ) -> Result<(HandleToken, modifier_types::OwnedHandle), types::Error> {
        let mut state = self.scope.state();
        let token = state
            .insert_handle(
                &self.scope.owner,
                OwnedResource::new(kind, 0),
                BTreeSet::new(),
            )
            .map_err(scope_err)?;
        Ok((
            token,
            modifier_types::OwnedHandle {
                token: token.get(),
                kind: kind.into(),
            },
        ))
    }

    fn check_handle(
        &self,
        handle: modifier_types::OwnedHandle,
        expected: owned_handles::HandleKind,
    ) -> Result<HandleToken, types::Error> {
        let actual = owned_handles::HandleKind::from(handle.kind);
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("{actual} handle {} is not owned by this mod", handle.token),
            )
        };
        if actual != expected {
            return Err(not_found());
        }
        let token = HandleToken::new(handle.token).ok_or_else(not_found)?;
        let state = self.scope.state();
        state
            .handles()
            .get(&self.scope.owner, token, expected)
            .map_err(|_| not_found())?;
        Ok(token)
    }

    pub(super) fn upsert_layer_sentinel(
        &self,
        target: &str,
        meta: &phase2a::LayerMeta,
    ) -> Result<(), types::Error> {
        let ordinal = self.load_ordinal();
        let row = LayerRow {
            target: target.to_owned(),
            name: meta.name.clone(),
            layer: Layer {
                priority: meta.priority,
                weight: meta.weight,
                mode: meta.mode,
                value: 1.0,
            },
        };
        let mut state = self.scope.state();
        state
            .upsert_layers(&self.scope.owner, ordinal, vec![row])
            .map_err(scope_err)
    }
}

impl mod_scope::Host for Data {
    fn clear_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.scope_stage()?;
        let name = LayerName::new(&name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let scope = &self.scope;
        Ok(scope.state().clear_layer(&scope.owner, &name))
    }

    fn release_handle(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.scope_stage()?;
        let kind = owned_handles::HandleKind::from(handle.kind);
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("{kind} handle {} is not owned by this mod", handle.token),
            )
        };
        let token = HandleToken::new(handle.token).ok_or_else(not_found)?;
        let scope = &self.scope;
        scope
            .state()
            .release_handle(&scope.owner, token, kind)
            .map_err(|_| not_found())
    }
}

impl weather_sky::Host for Data {
    fn set_weather_layer(
        &mut self,
        spec: modifier_types::LayerSpec,
        patch: weather_sky::WeatherLayerPatch,
    ) -> Result<(), types::Error> {
        self.v02_stage("weather-sky", "weather.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        let patch = from_wit_weather_patch(patch);
        phase2a::validate_weather_patch(&patch).map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2a::TARGET_WEATHER_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SetWeatherLayer {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                patch: Box::new(patch),
            },
        );
        Ok(())
    }

    fn clear_weather_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.v02_stage("weather-sky", "weather.write", false)?;
        let name = LayerName::new(&name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let removed = state.clear_layer_target(&owner, phase2a::TARGET_WEATHER_LAYER, &name);
        if removed {
            state.record_command(
                &owner,
                Phase2aCommand::ClearWeatherLayer {
                    owner: owner.clone(),
                    name,
                },
            );
        }
        Ok(removed)
    }

    fn get_weather_state(&mut self) -> Result<weather_sky::WeatherState, types::Error> {
        self.v02_stage("weather-sky", "weather.write", false)?;
        let snap = self.scope.state().weather_state();
        Ok(weather_sky::WeatherState {
            current_weather_id: snap.current_weather_id,
            outgoing_weather_id: snap.outgoing_weather_id,
            transition: snap.transition,
            effective_wind: to_wit_vec3(snap.effective_wind),
            effective_fog_start: snap.effective_fog_start,
            effective_fog_end: snap.effective_fog_end,
            effective_fog_density: snap.effective_fog_density,
            effective_cloud_coverage: snap.effective_cloud_coverage,
            effective_precipitation: to_wit_precip_kind(snap.effective_precipitation),
            is_interior: snap.is_interior,
            is_underwater: snap.is_underwater,
        })
    }

    fn trigger_lightning(
        &mut self,
        pos: types::Vec3,
        intensity: f32,
        color: weather_sky::Rgb,
    ) -> Result<(), types::Error> {
        self.v02_stage("weather-sky", "weather.write", true)?;
        let pos = from_wit_vec3(pos);
        let color = from_wit_rgb(color);
        phase2a::validate_vec3(pos, "pos").map_err(invalid_arg)?;
        phase2a::validate_non_negative(intensity, "intensity").map_err(invalid_arg)?;
        phase2a::validate_rgb(color, "color").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::TriggerLightning {
                owner: owner.clone(),
                pos,
                intensity,
                color,
            },
        );
        Ok(())
    }
}

impl vfx_render::Host for Data {
    fn draw_beam(&mut self, spec: vfx_render::BeamSpec) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_beam_spec(spec);
        phase2a::validate_beam_spec(&spec).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::DrawBeam {
                owner: owner.clone(),
                spec,
            },
        );
        Ok(())
    }

    fn set_rope(
        &mut self,
        handle: Option<modifier_types::OwnedHandle>,
        spec: vfx_render::BeamSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_beam_spec(spec);
        phase2a::validate_beam_spec(&spec).map_err(invalid_arg)?;
        let (token, out_handle) = match handle {
            Some(existing) => {
                let token = self.check_handle(existing, owned_handles::HandleKind::Rope)?;
                (token, existing)
            }
            None => self.mint_handle(owned_handles::HandleKind::Rope)?,
        };
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SetRope {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn spawn_dynamic_light(
        &mut self,
        spec: vfx_render::LightSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_light_spec(spec);
        phase2a::validate_light_spec(&spec).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Light)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SpawnLight {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_light(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: vfx_render::LightSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_light_spec(spec);
        phase2a::validate_light_spec(&spec).map_err(invalid_arg)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Light)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::UpdateLight {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(())
    }

    fn spawn_particle_emitter(
        &mut self,
        spec: vfx_render::ParticleEmitterSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_particle_spec(spec);
        phase2a::validate_particle_spec(&spec, false).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::ParticleEmitter)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SpawnParticleEmitter {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_particle_emitter(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: vfx_render::ParticleEmitterSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_particle_spec(spec);
        phase2a::validate_particle_spec(&spec, false).map_err(invalid_arg)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::ParticleEmitter)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::UpdateParticleEmitter {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(())
    }

    fn burst_particles(
        &mut self,
        spec: vfx_render::ParticleEmitterSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_particle_spec(spec);
        phase2a::validate_particle_spec(&spec, true).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::BurstParticles {
                owner: owner.clone(),
                spec,
            },
        );
        Ok(())
    }

    fn spawn_decal(
        &mut self,
        spec: vfx_render::DecalSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_decal_spec(spec);
        phase2a::validate_decal_spec(&spec).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Decal)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SpawnDecal {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn set_post_process_layer(
        &mut self,
        spec: modifier_types::LayerSpec,
        patch: vfx_render::PostProcessPatch,
    ) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let meta = from_wit_layer_spec(spec)?;
        let patch = from_wit_post_patch(patch);
        phase2a::validate_post_process_patch(&patch).map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2a::TARGET_POST_PROCESS_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SetPostProcessLayer {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                patch,
            },
        );
        Ok(())
    }

    fn clear_post_process_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", false)?;
        let name = LayerName::new(&name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let removed = state.clear_layer_target(&owner, phase2a::TARGET_POST_PROCESS_LAYER, &name);
        if removed {
            state.record_command(
                &owner,
                Phase2aCommand::ClearPostProcessLayer {
                    owner: owner.clone(),
                    name,
                },
            );
        }
        Ok(removed)
    }

    fn spawn_mesh_instance(
        &mut self,
        spec: vfx_render::MeshInstanceSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let spec = from_wit_mesh_spec(spec);
        phase2a::validate_mesh_instance_spec(&spec).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::MeshInstance)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SpawnMeshInstance {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_mesh_instance(
        &mut self,
        handle: modifier_types::OwnedHandle,
        transform: types::Transform,
        visible: bool,
    ) -> Result<(), types::Error> {
        self.v02_stage("vfx-render", "vfx.draw", true)?;
        let transform = from_wit_transform(transform);
        phase2a::validate_transform(transform).map_err(invalid_arg)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::MeshInstance)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::UpdateMeshInstance {
                owner: owner.clone(),
                token,
                transform,
                visible,
            },
        );
        Ok(())
    }
}

impl Data {
    pub(super) fn play_sound_2d_domain(
        &mut self,
        source: phase2a::SoundSource,
        volume: f32,
        pitch: f32,
        opts: phase2a::PlaySoundOptions,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        phase2a::validate_sound_source(&source).map_err(invalid_arg)?;
        phase2a::validate_volume_pitch(volume, pitch).map_err(invalid_arg)?;
        let opts = phase2a::validate_play_sound_options(&opts).map_err(invalid_arg)?;
        self.scope
            .state()
            .check_and_bump_new_sound_rate(&self.id)
            .map_err(|m| gameplay::error(ErrorCode::Failed, m))?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Sound)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::PlaySound2d {
                owner: owner.clone(),
                token,
                source,
                volume,
                pitch,
                category: opts.category,
                initial_decision: opts.initial_decision,
            },
        );
        Ok(out_handle)
    }

    #[allow(clippy::too_many_arguments, reason = "mirrors WIT play-sound-3d-ex params")]
    pub(super) fn play_sound_3d_domain(
        &mut self,
        source: phase2a::SoundSource,
        pos: [f32; 3],
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        opts: phase2a::PlaySoundOptions,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        phase2a::validate_sound_source(&source).map_err(invalid_arg)?;
        phase2a::validate_vec3(pos, "pos").map_err(invalid_arg)?;
        phase2a::validate_volume_pitch(volume, pitch).map_err(invalid_arg)?;
        phase2a::validate_distances(min_dist, max_dist).map_err(invalid_arg)?;
        let opts = phase2a::validate_play_sound_options(&opts).map_err(invalid_arg)?;
        self.scope
            .state()
            .check_and_bump_new_sound_rate(&self.id)
            .map_err(|m| gameplay::error(ErrorCode::Failed, m))?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Sound)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::PlaySound3d {
                owner: owner.clone(),
                token,
                source,
                pos,
                volume,
                pitch,
                min_dist,
                max_dist,
                category: opts.category,
                initial_decision: opts.initial_decision,
            },
        );
        Ok(out_handle)
    }

    #[allow(clippy::too_many_arguments, reason = "mirrors WIT attach-sound-to-ref-ex params")]
    pub(super) fn attach_sound_to_ref_domain(
        &mut self,
        source: phase2a::SoundSource,
        target: u32,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        loop_audio: bool,
        opts: phase2a::PlaySoundOptions,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        phase2a::validate_sound_source(&source).map_err(invalid_arg)?;
        if target == 0 {
            return Err(invalid_arg("target ref-id must be non-zero".into()));
        }
        phase2a::validate_volume_pitch(volume, pitch).map_err(invalid_arg)?;
        phase2a::validate_distances(min_dist, max_dist).map_err(invalid_arg)?;
        let opts = phase2a::validate_play_sound_options(&opts).map_err(invalid_arg)?;
        self.scope
            .state()
            .check_and_bump_new_sound_rate(&self.id)
            .map_err(|m| gameplay::error(ErrorCode::Failed, m))?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Sound)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::AttachSoundToRef {
                owner: owner.clone(),
                token,
                source,
                target,
                volume,
                pitch,
                min_dist,
                max_dist,
                loop_audio,
                category: opts.category,
                initial_decision: opts.initial_decision,
            },
        );
        Ok(out_handle)
    }
}

impl audio_3d::Host for Data {
    fn play_sound_2d(
        &mut self,
        source: audio_3d::SoundSource,
        volume: f32,
        pitch: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("audio-3d", "audio.play", true)?;
        let source = from_wit_sound_source(source);
        self.play_sound_2d_domain(source, volume, pitch, phase2a::PlaySoundOptions::default())
    }

    fn play_sound_3d(
        &mut self,
        source: audio_3d::SoundSource,
        pos: types::Vec3,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("audio-3d", "audio.play", true)?;
        let source = from_wit_sound_source(source);
        let pos = from_wit_vec3(pos);
        self.play_sound_3d_domain(
            source,
            pos,
            volume,
            pitch,
            min_dist,
            max_dist,
            phase2a::PlaySoundOptions::default(),
        )
    }

    fn attach_sound_to_ref(
        &mut self,
        source: audio_3d::SoundSource,
        target: u32,
        volume: f32,
        pitch: f32,
        min_dist: f32,
        max_dist: f32,
        loop_audio: bool,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("audio-3d", "audio.play", true)?;
        let source = from_wit_sound_source(source);
        self.attach_sound_to_ref_domain(
            source,
            target,
            volume,
            pitch,
            min_dist,
            max_dist,
            loop_audio,
            phase2a::PlaySoundOptions::default(),
        )
    }

    fn update_sound(
        &mut self,
        handle: modifier_types::OwnedHandle,
        volume: f32,
        pitch: f32,
        pos: Option<types::Vec3>,
    ) -> Result<(), types::Error> {
        self.v02_stage("audio-3d", "audio.play", true)?;
        phase2a::validate_volume_pitch(volume, pitch).map_err(invalid_arg)?;
        let pos = pos.map(from_wit_vec3);
        if let Some(p) = pos {
            phase2a::validate_vec3(p, "pos").map_err(invalid_arg)?;
        }
        let token = self.check_handle(handle, owned_handles::HandleKind::Sound)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::UpdateSound {
                owner: owner.clone(),
                token,
                volume,
                pitch,
                pos,
            },
        );
        Ok(())
    }

    fn set_music_layer(&mut self, spec: audio_3d::MusicLayerSpec) -> Result<(), types::Error> {
        self.v02_stage("audio-3d", "audio.play", true)?;
        let name = LayerName::new(&spec.name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let music_spec = phase2a::MusicLayerSpec {
            name: name.clone(),
            source: from_wit_sound_source(spec.source),
            priority: spec.priority,
            fade_secs: spec.fade_secs,
            loop_audio: spec.loop_audio,
            volume: spec.volume,
        };
        phase2a::validate_music_layer_spec(&music_spec).map_err(invalid_arg)?;
        let meta = phase2a::LayerMeta {
            name,
            priority: music_spec.priority,
            weight: 1.0,
            mode: BlendMode::Override,
        };
        self.upsert_layer_sentinel(phase2a::TARGET_MUSIC_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SetMusicLayer {
                owner: owner.clone(),
                load_ordinal,
                spec: music_spec,
            },
        );
        Ok(())
    }

    fn clear_music_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.v02_stage("audio-3d", "audio.play", false)?;
        let name = LayerName::new(&name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let removed = state.clear_layer_target(&owner, phase2a::TARGET_MUSIC_LAYER, &name);
        if removed {
            state.record_command(
                &owner,
                Phase2aCommand::ClearMusicLayer {
                    owner: owner.clone(),
                    name,
                },
            );
        }
        Ok(removed)
    }

    fn stop_sound(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.v02_stage("audio-3d", "audio.play", false)?;
        let kind = owned_handles::HandleKind::from(handle.kind);
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("{kind} handle {} is not owned by this mod", handle.token),
            )
        };
        if kind != owned_handles::HandleKind::Sound {
            return Err(not_found());
        }
        let token = HandleToken::new(handle.token).ok_or_else(not_found)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::Sound)
            .map_err(|_| not_found())?;
        state.record_command(
            &owner,
            Phase2aCommand::StopSound {
                owner: owner.clone(),
                token,
            },
        );
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Phase 2B (`physics-movement`, `input-camera`, `animations`, `spatial-query`, `events-v02`)
// ---------------------------------------------------------------------------

fn from_wit_swing_mode(mode: physics_movement::SwingMode) -> phase2b::SwingMode {
    match mode {
        physics_movement::SwingMode::Spring => phase2b::SwingMode::Spring,
        physics_movement::SwingMode::Pendulum => phase2b::SwingMode::Pendulum,
    }
}

fn from_wit_falloff_mode(mode: physics_movement::FalloffMode) -> phase2b::FalloffMode {
    match mode {
        physics_movement::FalloffMode::Linear => phase2b::FalloffMode::Linear,
        physics_movement::FalloffMode::Quadratic => phase2b::FalloffMode::Quadratic,
    }
}

fn from_wit_axis_kind(kind: input_camera::AxisKind) -> phase2b::AxisKind {
    match kind {
        input_camera::AxisKind::MoveX => phase2b::AxisKind::MoveX,
        input_camera::AxisKind::MoveY => phase2b::AxisKind::MoveY,
        input_camera::AxisKind::LookX => phase2b::AxisKind::LookX,
        input_camera::AxisKind::LookY => phase2b::AxisKind::LookY,
    }
}

pub(super) fn from_wit_camera_patch(patch: input_camera::CameraLayerPatch) -> phase2b::CameraLayerPatch {
    phase2b::CameraLayerPatch {
        local_offset: patch.local_offset.map(from_wit_vec3),
        world_target: patch.world_target.map(from_wit_vec3),
        override_pos: patch.override_pos.map(from_wit_vec3),
        look_at: patch.look_at.map(from_wit_vec3),
        lock_player_movement: patch.lock_player_movement,
        fov_offset: patch.fov_offset,
        fov_multiplier: patch.fov_multiplier,
        roll_deg: patch.roll_deg,
        trauma_shake: patch.trauma_shake,
        orbit_distance: patch.orbit_distance,
        pitch_min_deg: patch.pitch_min_deg,
        pitch_max_deg: patch.pitch_max_deg,
        body_visibility: phase2b::BodyVisibility::Inherit,
    }
}

fn from_wit_event_kind_v02(kind: events_v02::EventKindV02) -> phase2b::EventKindV02 {
    use events_v02::EventKindV02 as W;
    match kind {
        W::WeaponFire => phase2b::EventKindV02::WeaponFire,
        W::ProjectileHit => phase2b::EventKindV02::ProjectileHit,
        W::Jump => phase2b::EventKindV02::Jump,
        W::Reload => phase2b::EventKindV02::Reload,
        W::Footstep => phase2b::EventKindV02::Footstep,
        W::Craft => phase2b::EventKindV02::Craft,
        W::Lockpick => phase2b::EventKindV02::Lockpick,
        W::Hack => phase2b::EventKindV02::Hack,
        W::CrosshairTarget => phase2b::EventKindV02::CrosshairTarget,
        W::WeatherTick => phase2b::EventKindV02::WeatherTick,
        W::MovementTick => phase2b::EventKindV02::MovementTick,
        W::InputAction => phase2b::EventKindV02::InputAction,
        W::RadialSelect => phase2b::EventKindV02::RadialSelect,
        W::CustomActivate => phase2b::EventKindV02::CustomActivate,
        W::TerminalChoice => phase2b::EventKindV02::TerminalChoice,
        W::EffectTick => phase2b::EventKindV02::EffectTick,
        W::EffectEnd => phase2b::EventKindV02::EffectEnd,
        W::VehicleImpact => phase2b::EventKindV02::VehicleImpact,
        W::VehicleAiArrived => phase2b::EventKindV02::VehicleAiArrived,
        W::VehicleJointBroken => phase2b::EventKindV02::VehicleJointBroken,
    }
}

pub(super) fn to_wit_event_v02(event: &phase2b::EventV02) -> events_v02::EventV02 {
    use phase2b::EventV02 as E;
    match event {
        E::WeaponFire {
            shooter,
            weapon,
            projectile,
            mods,
            origin,
            dir,
        } => events_v02::EventV02::WeaponFire(events_v02::WeaponFireInfo {
            shooter: *shooter,
            weapon: *weapon,
            projectile: *projectile,
            mods: *mods,
            origin: origin.map(to_wit_vec3),
            dir: dir.map(to_wit_vec3),
        }),
        E::ProjectileHit {
            shooter,
            weapon,
            projectile,
            hit_actor,
            hit_object,
            point,
            normal,
            material,
            melee_ray,
        } => events_v02::EventV02::ProjectileHit(events_v02::ProjectileHitInfo {
            shooter: *shooter,
            weapon: *weapon,
            projectile: *projectile,
            hit_actor: *hit_actor,
            hit_object: *hit_object,
            point: to_wit_vec3(*point),
            normal: to_wit_vec3(*normal),
            material: *material,
            melee_ray: *melee_ray,
        }),
        E::Jump { actor, feet } => events_v02::EventV02::Jump(events_v02::JumpInfo {
            actor: *actor,
            feet: to_wit_vec3(*feet),
        }),
        E::Reload {
            actor,
            weapon,
            is_jam,
        } => events_v02::EventV02::Reload(events_v02::ReloadInfo {
            actor: *actor,
            weapon: *weapon,
            is_jam: *is_jam,
        }),
        E::Footstep {
            actor,
            feet,
            left,
            surface_material,
            running,
        } => events_v02::EventV02::Footstep(events_v02::FootstepInfo {
            actor: *actor,
            feet: to_wit_vec3(*feet),
            left: *left,
            surface_material: *surface_material,
            running: *running,
        }),
        E::Craft {
            recipe,
            outputs,
            times,
        } => events_v02::EventV02::Craft(events_v02::CraftInfo {
            recipe: *recipe,
            outputs: outputs
                .iter()
                .map(|&(item, count)| events_v02::CraftOutput { item, count })
                .collect(),
            times: *times,
        }),
        E::Lockpick {
            target,
            owner,
            forced,
            success,
            pin_broke,
        } => events_v02::EventV02::Lockpick(events_v02::LockpickInfo {
            target: *target,
            owner: *owner,
            forced: *forced,
            success: *success,
            pin_broke: *pin_broke,
        }),
        E::Hack {
            target,
            granted,
            locked_out,
            guesses,
        } => events_v02::EventV02::Hack(events_v02::HackInfo {
            target: *target,
            granted: *granted,
            locked_out: *locked_out,
            guesses: *guesses,
        }),
        E::CrosshairTarget { previous, current } => {
            events_v02::EventV02::CrosshairTarget(events_v02::CrosshairTargetInfo {
                previous: *previous,
                current: *current,
            })
        }
        E::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        } => events_v02::EventV02::WeatherTick(events_v02::WeatherTickInfo {
            worldspace: *worldspace,
            weather: *weather,
            outgoing_weather: *outgoing_weather,
            fade: *fade,
            game_hour: *game_hour,
            quantized_step: *quantized_step,
        }),
        E::MovementTick {
            actor,
            dt,
            feet,
            velocity,
            grounded,
            swimming,
            sliding,
            wall_normal,
        } => events_v02::EventV02::MovementTick(events_v02::MovementTickInfo {
            actor: *actor,
            dt: *dt,
            feet: to_wit_vec3(*feet),
            velocity: to_wit_vec3(*velocity),
            grounded: *grounded,
            swimming: *swimming,
            sliding: *sliding,
            wall_normal: wall_normal.map(to_wit_vec3),
        }),
        E::InputAction { name, pressed, .. } => {
            events_v02::EventV02::InputAction(events_v02::InputActionInfo {
                name: name.clone(),
                pressed: *pressed,
            })
        }
        E::RadialSelect {
            handle, entry_id, ..
        } => events_v02::EventV02::RadialSelect(events_v02::RadialSelectInfo {
            handle: *handle,
            entry_id: entry_id.clone(),
        }),
        E::CustomActivate { target, actor, .. } => {
            events_v02::EventV02::CustomActivate(events_v02::CustomActivateInfo {
                target: *target,
                actor: *actor,
            })
        }
        E::TerminalChoice {
            terminal,
            page_id,
            choice_id,
            ..
        } => events_v02::EventV02::TerminalChoice(events_v02::TerminalChoiceInfo {
            terminal: *terminal,
            page_id: page_id.clone(),
            choice_id: choice_id.clone(),
        }),
        E::EffectTick {
            actor,
            effect_key,
            magnitude,
            remaining_secs,
            ..
        } => events_v02::EventV02::EffectTick(events_v02::EffectTickInfo {
            actor: *actor,
            effect_key: effect_key.clone(),
            magnitude: *magnitude,
            remaining_secs: *remaining_secs,
        }),
        E::EffectEnd {
            actor,
            effect_key,
            reason,
            ..
        } => events_v02::EventV02::EffectEnd(events_v02::EffectEndInfo {
            actor: *actor,
            effect_key: effect_key.clone(),
            reason: match reason {
                phase2b::EffectEndReason::Expired => events_v02::EffectEndReason::Expired,
                phase2b::EffectEndReason::Cleared => events_v02::EffectEndReason::Cleared,
                phase2b::EffectEndReason::Retired => events_v02::EffectEndReason::Retired,
            },
        }),
        E::VehicleImpact {
            handle_token,
            hit_ref,
            impulse,
            point,
            normal,
            ..
        } => events_v02::EventV02::VehicleImpact(events_v02::VehicleImpactInfo {
            handle_token: *handle_token,
            hit_ref: *hit_ref,
            impulse: *impulse,
            point: to_wit_vec3(*point),
            normal: to_wit_vec3(*normal),
        }),
        E::VehicleAiArrived {
            handle_token,
            waypoint_index,
            completed,
            ..
        } => events_v02::EventV02::VehicleAiArrived(events_v02::VehicleAiArrivedInfo {
            handle_token: *handle_token,
            waypoint_index: *waypoint_index,
            completed: *completed,
        }),
        E::VehicleJointBroken {
            handle_token,
            vehicle_a_token,
            reason,
            ..
        } => events_v02::EventV02::VehicleJointBroken(events_v02::VehicleJointBrokenInfo {
            handle_token: *handle_token,
            vehicle_a_token: *vehicle_a_token,
            reason: reason.clone(),
        }),
    }
}

pub(super) fn p2b_host_err(msg: String) -> types::Error {
    gameplay::error(ErrorCode::Failed, msg)
}

impl Data {
    pub(super) fn phase2b_host(&self) -> Option<std::sync::Arc<dyn Phase2bHost>> {
        self.scope.state().phase2b()
    }
}

impl physics_movement::Host for Data {
    fn get_velocity(&mut self, r: u32) -> Result<types::Vec3, types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(to_wit_vec3([0.0; 3]));
        };
        host.get_velocity(r)
            .map(to_wit_vec3)
            .map_err(p2b_host_err)
    }

    fn set_velocity(&mut self, r: u32, vel: types::Vec3) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let velocity = from_wit_vec3(vel);
        phase2b::validate_velocity(velocity, "vel").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetVelocity {
                owner: owner.clone(),
                target: r,
                velocity,
            },
        );
        Ok(())
    }

    fn add_impulse(&mut self, r: u32, impulse: types::Vec3) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let impulse = from_wit_vec3(impulse);
        phase2b::validate_velocity(impulse, "impulse").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::AddImpulse {
                owner: owner.clone(),
                target: r,
                impulse,
            },
        );
        Ok(())
    }

    fn set_gravity_scale(
        &mut self,
        spec: modifier_types::LayerSpec,
        r: u32,
        scale: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        phase2a::validate_range(
            scale,
            phase2b::MIN_GRAVITY_SCALE,
            phase2b::MAX_GRAVITY_SCALE,
            "scale",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_GRAVITY_SCALE_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetGravityScale {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                target: r,
                scale,
            },
        );
        Ok(())
    }

    fn set_air_control(
        &mut self,
        spec: modifier_types::LayerSpec,
        scale: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2a::validate_range(
            scale,
            phase2b::MIN_AIR_CONTROL_SCALE,
            phase2b::MAX_AIR_CONTROL_SCALE,
            "scale",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_AIR_CONTROL_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetAirControl {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                scale,
            },
        );
        Ok(())
    }

    fn set_speed_multiplier(
        &mut self,
        spec: modifier_types::LayerSpec,
        r: u32,
        scale: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        phase2a::validate_range(
            scale,
            phase2b::MIN_SPEED_MULT,
            phase2b::MAX_SPEED_MULT,
            "scale",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_SPEED_MULT_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetSpeedMultiplier {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                target: r,
                scale,
            },
        );
        Ok(())
    }

    fn set_friction_scale(
        &mut self,
        spec: modifier_types::LayerSpec,
        r: u32,
        scale: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        phase2a::validate_range(
            scale,
            phase2b::MIN_FRICTION_SCALE,
            phase2b::MAX_FRICTION_SCALE,
            "scale",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_FRICTION_SCALE_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetFrictionScale {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                target: r,
                scale,
            },
        );
        Ok(())
    }

    fn set_air_drag(
        &mut self,
        spec: modifier_types::LayerSpec,
        r: u32,
        drag: f32,
        glide_lift: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        phase2a::validate_range(drag, phase2b::MIN_AIR_DRAG, phase2b::MAX_AIR_DRAG, "drag")
            .map_err(invalid_arg)?;
        phase2a::validate_range(
            glide_lift,
            phase2b::MIN_GLIDE_LIFT,
            phase2b::MAX_GLIDE_LIFT,
            "glide-lift",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_AIR_DRAG_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetAirDrag {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                target: r,
                drag,
                glide_lift,
            },
        );
        Ok(())
    }

    fn set_time_scale(
        &mut self,
        spec: modifier_types::LayerSpec,
        world_scale: f32,
        player_scale: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let meta = from_wit_layer_spec(spec)?;
        phase2a::validate_range(
            world_scale,
            phase2b::MIN_TIME_SCALE,
            phase2b::MAX_TIME_SCALE,
            "world-scale",
        )
        .map_err(invalid_arg)?;
        phase2a::validate_range(
            player_scale,
            phase2b::MIN_TIME_SCALE,
            phase2b::MAX_TIME_SCALE,
            "player-scale",
        )
        .map_err(invalid_arg)?;
        self.upsert_layer_sentinel(phase2b::TARGET_TIME_SCALE_LAYER, &meta)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetTimeScale {
                owner: owner.clone(),
                load_ordinal,
                spec: meta,
                world_scale,
                player_scale,
            },
        );
        Ok(())
    }

    fn sweep_capsule(
        &mut self,
        from: types::Vec3,
        to: types::Vec3,
        radius: f32,
        height: f32,
    ) -> Result<Option<physics_movement::SweepHit>, types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        let from = from_wit_vec3(from);
        let to = from_wit_vec3(to);
        phase2b::validate_sweep_capsule(from, to, radius, height).map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(None);
        };
        let hit = host
            .sweep_capsule(from, to, radius, height)
            .map_err(p2b_host_err)?;
        Ok(hit.map(|h| physics_movement::SweepHit {
            point: to_wit_vec3(h.point),
            normal: to_wit_vec3(h.normal),
            distance: h.distance,
            hit_ref: h.hit_ref,
            material: h.material,
        }))
    }

    fn find_ledge(
        &mut self,
        origin: types::Vec3,
        forward: types::Vec3,
        max_height: f32,
        max_reach: f32,
    ) -> Result<Option<physics_movement::LedgeHit>, types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        let origin = from_wit_vec3(origin);
        let forward = from_wit_vec3(forward);
        phase2b::validate_find_ledge(origin, forward, max_height, max_reach)
            .map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(None);
        };
        let hit = host
            .find_ledge(origin, forward, max_height, max_reach)
            .map_err(p2b_host_err)?;
        Ok(hit.map(|h| physics_movement::LedgeHit {
            target_point: to_wit_vec3(h.target_point),
            surface_normal: to_wit_vec3(h.surface_normal),
            ledge_height: h.ledge_height,
        }))
    }

    fn ground_info(&mut self, r: u32) -> Result<physics_movement::GroundState, types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let info = match self.phase2b_host() {
            Some(host) => host.ground_info(r).map_err(p2b_host_err)?,
            None => phase2b::GroundInfo::default(),
        };
        Ok(physics_movement::GroundState {
            grounded: info.grounded,
            slope_angle_deg: info.slope_angle_deg,
            ground_distance: info.ground_distance,
            surface_material: info.surface_material,
            wall_contact_normal: info.wall_contact_normal.map(to_wit_vec3),
        })
    }

    fn attach_tether(
        &mut self,
        r: u32,
        anchor_pos: types::Vec3,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
        mode: physics_movement::SwingMode,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let anchor_pos = from_wit_vec3(anchor_pos);
        phase2b::validate_tether_params(anchor_pos, rest_length, stiffness, damping)
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Tether)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::AttachTether {
                owner: owner.clone(),
                token,
                target: r,
                anchor_pos,
                rest_length,
                stiffness,
                damping,
                mode: from_wit_swing_mode(mode),
            },
        );
        Ok(out_handle)
    }

    fn update_tether(
        &mut self,
        handle: modifier_types::OwnedHandle,
        anchor_pos: types::Vec3,
        rest_length: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let anchor_pos = from_wit_vec3(anchor_pos);
        phase2a::validate_vec3(anchor_pos, "anchor-pos").map_err(invalid_arg)?;
        phase2a::validate_positive_max(rest_length, phase2b::MAX_TETHER_LENGTH, "rest-length")
            .map_err(invalid_arg)?;
        let token = self.check_handle_with_subkind(handle, owned_handles::HandleKind::Tether, 0)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::UpdateTether {
                owner: owner.clone(),
                token,
                anchor_pos,
                rest_length,
            },
        );
        Ok(())
    }

    fn detach_tether(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        let token = self.check_handle_with_subkind(handle, owned_handles::HandleKind::Tether, 0)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .release_handle(&owner, token, owned_handles::HandleKind::Tether)
            .map_err(|_| gameplay::error(ErrorCode::NotFound, format!("tether handle {} is not owned by this mod", handle.token)))?;
        state.record_phase2b_command(
            &owner,
            Phase2bCommand::DetachTether {
                owner: owner.clone(),
                token,
            },
        );
        Ok(())
    }

    fn apply_radial_impulse(
        &mut self,
        origin: types::Vec3,
        radius: f32,
        force: f32,
        falloff: physics_movement::FalloffMode,
        upward_lift: f32,
        affect_actors: bool,
    ) -> Result<u32, types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let origin = from_wit_vec3(origin);
        phase2b::validate_radial_impulse(origin, radius, force, upward_lift)
            .map_err(invalid_arg)?;
        let count = self
            .phase2b_host()
            .map_or(0, |h| h.estimate_radial_impulse_count(origin, radius, affect_actors));
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::ApplyRadialImpulse {
                owner: owner.clone(),
                origin,
                radius,
                force,
                falloff: from_wit_falloff_mode(falloff),
                upward_lift,
                affect_actors,
            },
        );
        Ok(count)
    }

    fn set_ragdoll(&mut self, r: u32, enabled: bool) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SetRagdoll {
                owner: owner.clone(),
                target: r,
                enabled,
            },
        );
        Ok(())
    }

    fn grab_ref(
        &mut self,
        r: u32,
        hold_point: types::Vec3,
        stiffness: f32,
        damping: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        phase2b::validate_ref_id(r, "target").map_err(invalid_arg)?;
        let hold_point = from_wit_vec3(hold_point);
        phase2b::validate_grab_params(hold_point, stiffness, damping).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle_with_subkind(owned_handles::HandleKind::Tether, 1)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::GrabRef {
                owner: owner.clone(),
                token,
                target: r,
                hold_point,
                stiffness,
                damping,
            },
        );
        Ok(out_handle)
    }

    fn update_grab(
        &mut self,
        handle: modifier_types::OwnedHandle,
        hold_point: types::Vec3,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", true)?;
        let hold_point = from_wit_vec3(hold_point);
        phase2a::validate_vec3(hold_point, "hold-point").map_err(invalid_arg)?;
        let token = self.check_handle_with_subkind(handle, owned_handles::HandleKind::Tether, 1)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::UpdateGrab {
                owner: owner.clone(),
                token,
                hold_point,
            },
        );
        Ok(())
    }

    fn release_grab(
        &mut self,
        handle: modifier_types::OwnedHandle,
        throw_impulse: Option<types::Vec3>,
    ) -> Result<(), types::Error> {
        self.v02_stage("physics-movement", "physics.write", false)?;
        let throw_impulse = throw_impulse.map(from_wit_vec3);
        if let Some(imp) = throw_impulse {
            phase2b::validate_velocity(imp, "throw-impulse").map_err(invalid_arg)?;
        }
        let token = self.check_handle_with_subkind(handle, owned_handles::HandleKind::Tether, 1)?;
        let owner = self.scope.owner.clone();
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("grab handle {} is not owned by this mod", handle.token),
            )
        };
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::Tether)
            .map_err(|_| not_found())?;
        // Emit ReleaseGrab BEFORE HandlesReleased so the engine applies `throw_impulse`
        // before generic handle teardown removes the grab entry.
        state.record_phase2b_command(
            &owner,
            Phase2bCommand::ReleaseGrab {
                owner: owner.clone(),
                token,
                throw_impulse,
            },
        );
        state
            .release_handle(&owner, token, owned_handles::HandleKind::Tether)
            .map_err(|_| not_found())?;
        Ok(())
    }
}

impl input_camera::Host for Data {
    fn register_action(
        &mut self,
        name: String,
        default_bind: String,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("input-camera", "input.bind", true)?;
        phase2b::validate_action_name(&name).map_err(invalid_arg)?;
        phase2b::validate_bind_name(&default_bind).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::InputBinding)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::RegisterAction {
                owner: owner.clone(),
                token,
                name,
                default_bind,
            },
        );
        Ok(out_handle)
    }

    fn is_pressed(&mut self, name: String) -> bool {
        if self.v02_stage("input-camera", "input.bind", false).is_err()
            || phase2b::validate_action_name(&name).is_err()
        {
            return false;
        }
        let owner = self.scope.owner.clone();
        self.phase2b_host()
            .is_some_and(|h| h.is_action_pressed(&owner, &name))
    }

    fn just_pressed(&mut self, name: String) -> bool {
        if self.v02_stage("input-camera", "input.bind", false).is_err()
            || phase2b::validate_action_name(&name).is_err()
        {
            return false;
        }
        let owner = self.scope.owner.clone();
        self.phase2b_host()
            .is_some_and(|h| h.just_pressed(&owner, &name))
    }

    fn just_released(&mut self, name: String) -> bool {
        if self.v02_stage("input-camera", "input.bind", false).is_err()
            || phase2b::validate_action_name(&name).is_err()
        {
            return false;
        }
        let owner = self.scope.owner.clone();
        self.phase2b_host()
            .is_some_and(|h| h.just_released(&owner, &name))
    }

    fn axis(&mut self, kind: input_camera::AxisKind) -> f32 {
        if self.v02_stage("input-camera", "input.bind", false).is_err() {
            return 0.0;
        }
        let kind = from_wit_axis_kind(kind);
        self.phase2b_host().map_or(0.0, |h| h.axis(kind))
    }

    fn consume_control(&mut self, control_name: String) -> Result<(), types::Error> {
        self.v02_stage("input-camera", "input.bind", true)?;
        phase2b::validate_control_name(&control_name).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::ConsumeControl {
                owner: owner.clone(),
                control_name,
            },
        );
        Ok(())
    }

    fn set_camera_layer(
        &mut self,
        spec: modifier_types::LayerSpec,
        patch: input_camera::CameraLayerPatch,
    ) -> Result<(), types::Error> {
        self.v02_stage("input-camera", "input.bind", true)?;
        let meta = from_wit_layer_spec(spec)?;
        let patch = from_wit_camera_patch(patch);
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

    fn clear_camera_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.v02_stage("input-camera", "input.bind", false)?;
        let name = LayerName::new(&name)
            .map_err(|e| gameplay::error(ErrorCode::InvalidArg, e.to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let removed = state.clear_layer_target(&owner, phase2b::TARGET_CAMERA_LAYER, &name);
        if removed {
            state.record_phase2b_command(
                &owner,
                Phase2bCommand::ClearCameraLayer {
                    owner: owner.clone(),
                    name,
                },
            );
        }
        Ok(removed)
    }
}

impl animations::Host for Data {
    fn play_anim(
        &mut self,
        r: u32,
        asset_or_kf: String,
        layer: u8,
        blend_in: f32,
        speed: f32,
        loop_anim: bool,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("animations", "anim.play", true)?;
        phase2b::validate_play_anim(r, &asset_or_kf, blend_in, speed).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::Animation)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::PlayAnim {
                owner: owner.clone(),
                token,
                target: r,
                asset_or_kf,
                layer,
                blend_in,
                speed,
                loop_anim,
            },
        );
        Ok(out_handle)
    }

    fn stop_anim(
        &mut self,
        handle: modifier_types::OwnedHandle,
        blend_out: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("animations", "anim.play", false)?;
        phase2a::validate_range(blend_out, 0.0, phase2b::MAX_ANIM_BLEND_SECS, "blend-out")
            .map_err(invalid_arg)?;
        let kind = owned_handles::HandleKind::from(handle.kind);
        let not_found = || {
            gameplay::error(
                ErrorCode::NotFound,
                format!("{kind} handle {} is not owned by this mod", handle.token),
            )
        };
        if kind != owned_handles::HandleKind::Animation {
            return Err(not_found());
        }
        let token = HandleToken::new(handle.token).ok_or_else(not_found)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::Animation)
            .map_err(|_| not_found())?;
        // Emit StopAnim BEFORE HandlesReleased so the engine starts `blend_out`
        // before generic handle teardown detaches the handle.
        state.record_phase2b_command(
            &owner,
            Phase2bCommand::StopAnim {
                owner: owner.clone(),
                token,
                blend_out,
            },
        );
        state
            .release_handle(&owner, token, owned_handles::HandleKind::Animation)
            .map_err(|_| not_found())?;
        Ok(())
    }

    fn attach_prop_to_bone(
        &mut self,
        r: u32,
        bone_name: String,
        mesh_asset: String,
        local_transform: types::Transform,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("animations", "anim.play", true)?;
        let local_transform = from_wit_transform(local_transform);
        phase2b::validate_attach_prop(r, &bone_name, &mesh_asset, local_transform)
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_handle(owned_handles::HandleKind::AttachedProp)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::AttachPropToBone {
                first_person: false,
                owner: owner.clone(),
                token,
                target: r,
                bone_name,
                mesh_asset,
                local_transform,
            },
        );
        Ok(out_handle)
    }
}

impl spatial_query::Host for Data {
    fn actors_in_radius(
        &mut self,
        pos: types::Vec3,
        radius: f32,
        max_count: u32,
    ) -> Result<Vec<u32>, types::Error> {
        self.v02_stage("spatial-query", "game.read", false)?;
        let pos = from_wit_vec3(pos);
        phase2b::validate_spatial_radius(pos, radius, max_count).map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(Vec::new());
        };
        host.actors_in_radius(pos, radius, max_count)
            .map_err(p2b_host_err)
    }

    fn refs_in_radius(
        &mut self,
        pos: types::Vec3,
        radius: f32,
        form_types: Vec<String>,
        max_count: u32,
    ) -> Result<Vec<u32>, types::Error> {
        self.v02_stage("spatial-query", "game.read", false)?;
        let pos = from_wit_vec3(pos);
        phase2b::validate_spatial_radius(pos, radius, max_count).map_err(invalid_arg)?;
        let parsed_types = phase2b::validate_form_types(&form_types).map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(Vec::new());
        };
        host.refs_in_radius(pos, radius, &parsed_types, max_count)
            .map_err(p2b_host_err)
    }

    fn find_navmesh_path(
        &mut self,
        from: types::Vec3,
        to: types::Vec3,
    ) -> Result<Vec<types::Vec3>, types::Error> {
        self.v02_stage("spatial-query", "game.read", false)?;
        let from = from_wit_vec3(from);
        let to = from_wit_vec3(to);
        phase2a::validate_vec3(from, "from").map_err(invalid_arg)?;
        phase2a::validate_vec3(to, "to").map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(Vec::new());
        };
        host.find_navmesh_path(from, to)
            .map(|pts| pts.into_iter().map(to_wit_vec3).collect())
            .map_err(p2b_host_err)
    }

    fn sample_terrain_height(&mut self, x: f32, y: f32) -> Option<f32> {
        if self.v02_stage("spatial-query", "game.read", false).is_err()
            || !x.is_finite()
            || !y.is_finite()
        {
            return None;
        }
        self.phase2b_host()
            .and_then(|h| h.sample_terrain_height(x, y))
    }

    fn get_biome(&mut self, pos: types::Vec3) -> Option<String> {
        if self.v02_stage("spatial-query", "game.read", false).is_err() {
            return None;
        }
        let pos = from_wit_vec3(pos);
        if phase2a::validate_vec3(pos, "pos").is_err() {
            return None;
        }
        self.phase2b_host().and_then(|h| h.get_biome(pos))
    }

    fn raycast(
        &mut self,
        from: types::Vec3,
        to: types::Vec3,
    ) -> Result<Option<spatial_query::RayHit>, types::Error> {
        self.v02_stage("spatial-query", "game.read", false)?;
        let from = from_wit_vec3(from);
        let to = from_wit_vec3(to);
        phase2b::validate_ray_segment(from, to).map_err(invalid_arg)?;
        let Some(host) = self.phase2b_host() else {
            return Ok(None);
        };
        let hit = host.raycast(from, to).map_err(p2b_host_err)?;
        Ok(hit.map(|h| spatial_query::RayHit {
            point: to_wit_vec3(h.point),
            normal: to_wit_vec3(h.normal),
            distance: h.distance,
            hit_ref: h.hit_ref,
            material: h.material,
        }))
    }
}

impl events_v02::Host for Data {
    fn subscribe(&mut self, kind: events_v02::EventKindV02) -> Result<(), types::Error> {
        self.v02_stage("events-v02", "events", true)?;
        let k = from_wit_event_kind_v02(kind);
        self.extensions.events_v02_mask |= k.bit();
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::SubscribeEventV02 {
                owner: owner.clone(),
                kind: k,
            },
        );
        Ok(())
    }

    fn unsubscribe(&mut self, kind: events_v02::EventKindV02) -> Result<(), types::Error> {
        self.v02_stage("events-v02", "events", false)?;
        let k = from_wit_event_kind_v02(kind);
        self.extensions.events_v02_mask &= !k.bit();
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b_command(
            &owner,
            Phase2bCommand::UnsubscribeEventV02 {
                owner: owner.clone(),
                kind: k,
            },
        );
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Phase 2B.1 — `hud-overlay` (`ui.overlay`) & `combat-pipeline` (`combat.write`)
// ---------------------------------------------------------------------------

const HUD_SUBKIND_RECT: u64 = 1;
const HUD_SUBKIND_BAR: u64 = 2;
const HUD_SUBKIND_TEXT: u64 = 3;
const HUD_SUBKIND_ICON: u64 = 4;
const HUD_SUBKIND_RADIAL: u64 = 5;

pub(super) fn from_wit_rgba(c: hud_overlay::Rgba) -> phase2b1::Rgba {
    phase2b1::Rgba::new(c.r, c.g, c.b, c.a)
}

fn from_wit_text_align(a: hud_overlay::TextAlign) -> phase2b1::TextAlign {
    match a {
        hud_overlay::TextAlign::Left => phase2b1::TextAlign::Left,
        hud_overlay::TextAlign::Center => phase2b1::TextAlign::Center,
        hud_overlay::TextAlign::Right => phase2b1::TextAlign::Right,
    }
}

fn from_wit_hud_rect(spec: hud_overlay::HudRectSpec) -> phase2b1::HudRectSpec {
    phase2b1::HudRectSpec {
        x: spec.x,
        y: spec.y,
        w: spec.w,
        h: spec.h,
        fill: from_wit_rgba(spec.fill),
        border_width: spec.border_width,
        border_color: from_wit_rgba(spec.border_color),
        z_order: spec.z_order,
        ttl_secs: spec.ttl_secs,
    }
}

fn from_wit_hud_bar(spec: hud_overlay::HudBarSpec) -> phase2b1::HudBarSpec {
    phase2b1::HudBarSpec {
        x: spec.x,
        y: spec.y,
        w: spec.w,
        h: spec.h,
        value: spec.value,
        fill: from_wit_rgba(spec.fill),
        bg: from_wit_rgba(spec.bg),
        border_color: from_wit_rgba(spec.border_color),
        label: spec.label,
        z_order: spec.z_order,
        ttl_secs: spec.ttl_secs,
    }
}

fn from_wit_hud_text(spec: hud_overlay::HudTextSpec) -> phase2b1::HudTextSpec {
    phase2b1::HudTextSpec {
        x: spec.x,
        y: spec.y,
        text: spec.text,
        font_size: spec.font_size,
        color: from_wit_rgba(spec.color),
        align: from_wit_text_align(spec.align),
        shadow: spec.shadow,
        z_order: spec.z_order,
        ttl_secs: spec.ttl_secs,
    }
}

fn from_wit_hud_icon(spec: hud_overlay::HudIconSpec) -> phase2b1::HudIconSpec {
    phase2b1::HudIconSpec {
        asset: spec.asset,
        x: spec.x,
        y: spec.y,
        w: spec.w,
        h: spec.h,
        tint: from_wit_rgba(spec.tint),
        z_order: spec.z_order,
        ttl_secs: spec.ttl_secs,
    }
}

fn from_wit_radial_menu(spec: hud_overlay::RadialMenuSpec) -> phase2b1::RadialMenuSpec {
    phase2b1::RadialMenuSpec {
        center_x: spec.center_x,
        center_y: spec.center_y,
        inner_radius: spec.inner_radius,
        outer_radius: spec.outer_radius,
        entries: spec
            .entries
            .into_iter()
            .map(|e| phase2b1::RadialEntry {
                id: e.id,
                label: e.label,
                icon: e.icon,
                color: from_wit_rgba(e.color),
            })
            .collect(),
        z_order: spec.z_order,
    }
}

pub(super) fn to_wit_pre_damage_event(
    event: &phase2b1::PreDamageEvent,
) -> combat_pipeline::PreDamageEvent {
    let damage_kind = match event.damage_kind {
        phase2b1::DamageKind::Ballistic => combat_pipeline::DamageKind::Ballistic,
        phase2b1::DamageKind::Melee => combat_pipeline::DamageKind::Melee,
        phase2b1::DamageKind::Explosion => combat_pipeline::DamageKind::Explosion,
        phase2b1::DamageKind::Projectile => combat_pipeline::DamageKind::Projectile,
        phase2b1::DamageKind::Fall => combat_pipeline::DamageKind::Fall,
        phase2b1::DamageKind::Trap => combat_pipeline::DamageKind::Trap,
        phase2b1::DamageKind::Other => combat_pipeline::DamageKind::Other,
    };
    combat_pipeline::PreDamageEvent {
        attacker: event.attacker,
        target: event.target,
        base_damage: event.base_damage,
        weapon: event.weapon,
        damage_kind,
        is_critical: event.is_critical,
        is_headshot: event.is_headshot,
        hit_pos: event.hit_pos.map(to_wit_vec3),
    }
}

pub(super) fn from_wit_damage_decision(
    d: combat_pipeline::DamageDecision,
) -> phase2b1::DamageDecision {
    phase2b1::DamageDecision {
        scale: d.scale,
        flat_delta: d.flat_delta,
        cancel: d.cancel,
        reflect_to_attacker: d.reflect_to_attacker,
    }
}

impl Data {
    fn phase2b1_host(&self) -> Option<std::sync::Arc<dyn Phase2b1Host>> {
        self.scope.state().phase2b1()
    }

    fn check_bounded_handle_quota(
        &self,
        kind: owned_handles::HandleKind,
        max_per_mod: usize,
        label: &str,
    ) -> Result<(), types::Error> {
        let state = self.scope.state();
        if state.handles().owner_kind_len(&self.scope.owner, kind) >= max_per_mod {
            return Err(gameplay::error(
                ErrorCode::Failed,
                format!("{label} per-mod quota ({max_per_mod}) exceeded"),
            ));
        }
        Ok(())
    }

    pub(super) fn mint_bounded_handle(
        &self,
        kind: owned_handles::HandleKind,
        subkind: u64,
        max_per_mod: usize,
        label: &str,
    ) -> Result<(HandleToken, modifier_types::OwnedHandle), types::Error> {
        self.check_bounded_handle_quota(kind, max_per_mod, label)?;
        self.mint_handle_with_subkind(kind, subkind)
    }
}

impl hud_overlay::Host for Data {
    fn world_to_screen(&mut self, pos: types::Vec3) -> Option<hud_overlay::ScreenPoint> {
        if self.v02_stage("hud-overlay", "ui.overlay", false).is_err() {
            return None;
        }
        let pos = from_wit_vec3(pos);
        if phase2a::validate_vec3(pos, "pos").is_err() {
            return None;
        }
        self.phase2b1_host()
            .and_then(|h| h.world_to_screen(pos))
            .map(|p| hud_overlay::ScreenPoint {
                x: p.x,
                y: p.y,
                depth: p.depth,
                on_screen: p.on_screen,
            })
    }

    fn draw_rect(
        &mut self,
        spec: hud_overlay::HudRectSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_hud_rect_spec(&from_wit_hud_rect(spec))
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_RECT,
            phase2b1::MAX_HUD_ELEMENTS_PER_MOD,
            "hud-overlay",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::DrawRect {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_rect(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: hud_overlay::HudRectSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_hud_rect_spec(&from_wit_hud_rect(spec))
            .map_err(invalid_arg)?;
        let token = self.check_handle_with_subkind(
            handle,
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_RECT,
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::UpdateRect {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(())
    }

    fn draw_bar(
        &mut self,
        spec: hud_overlay::HudBarSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec =
            phase2b1::validate_hud_bar_spec(&from_wit_hud_bar(spec)).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_BAR,
            phase2b1::MAX_HUD_ELEMENTS_PER_MOD,
            "hud-overlay",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::DrawBar {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_bar(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: hud_overlay::HudBarSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec =
            phase2b1::validate_hud_bar_spec(&from_wit_hud_bar(spec)).map_err(invalid_arg)?;
        let token = self.check_handle_with_subkind(
            handle,
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_BAR,
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::UpdateBar {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(())
    }

    fn draw_text(
        &mut self,
        spec: hud_overlay::HudTextSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_hud_text_spec(&from_wit_hud_text(spec))
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_TEXT,
            phase2b1::MAX_HUD_ELEMENTS_PER_MOD,
            "hud-overlay",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::DrawText {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn update_text(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: hud_overlay::HudTextSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_hud_text_spec(&from_wit_hud_text(spec))
            .map_err(invalid_arg)?;
        let token = self.check_handle_with_subkind(
            handle,
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_TEXT,
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::UpdateText {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(())
    }

    fn draw_icon(
        &mut self,
        spec: hud_overlay::HudIconSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_hud_icon_spec(&from_wit_hud_icon(spec))
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_ICON,
            phase2b1::MAX_HUD_ELEMENTS_PER_MOD,
            "hud-overlay",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::DrawIcon {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }

    fn draw_radial_menu(
        &mut self,
        spec: hud_overlay::RadialMenuSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("hud-overlay", "ui.overlay", true)?;
        let spec = phase2b1::validate_radial_menu_spec(&from_wit_radial_menu(spec))
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::HudElement,
            HUD_SUBKIND_RADIAL,
            phase2b1::MAX_HUD_ELEMENTS_PER_MOD,
            "hud-overlay",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::DrawRadialMenu {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }
}

impl combat_pipeline::Host for Data {
    fn subscribe_pre_damage(&mut self) -> Result<(), types::Error> {
        self.v02_stage("combat-pipeline", "combat.write", true)?;
        self.extensions.pre_damage_subscribed = true;
        Ok(())
    }

    fn unsubscribe_pre_damage(&mut self) -> Result<(), types::Error> {
        self.v02_stage("combat-pipeline", "combat.write", false)?;
        self.extensions.pre_damage_subscribed = false;
        Ok(())
    }

    fn spawn_projectile(
        &mut self,
        spec: combat_pipeline::ProjectileSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("combat-pipeline", "combat.write", true)?;
        let domain = phase2b1::ProjectileSpec {
            visual: match spec.visual {
                combat_pipeline::ProjectileVisual::Form(id) => {
                    phase2b1::ProjectileVisual::Form(id)
                }
                combat_pipeline::ProjectileVisual::Asset(path) => {
                    phase2b1::ProjectileVisual::Asset(path)
                }
            },
            origin: from_wit_vec3(spec.origin),
            direction: from_wit_vec3(spec.direction),
            speed: spec.speed,
            gravity_scale: spec.gravity_scale,
            homing_target: spec.homing_target,
            homing_turn_rate: spec.homing_turn_rate,
            max_bounces: spec.max_bounces,
            damage: spec.damage,
            shooter: spec.shooter,
            impact_radius: spec.impact_radius,
            impact_color: from_wit_rgba(spec.impact_color),
            lifetime_secs: spec.lifetime_secs,
        };
        let spec = phase2b1::validate_projectile_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Projectile,
            0,
            phase2b1::MAX_PROJECTILES_PER_MOD,
            "combat-pipeline projectile",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2b1_command(
            &owner,
            Phase2b1Command::SpawnProjectile {
                owner: owner.clone(),
                token,
                spec,
            },
        );
        Ok(out_handle)
    }
}

// ---------------------------------------------------------------------------
// Phase 2C: `content`, `ai-patrols`, and `dialogue-audio`
// ---------------------------------------------------------------------------

pub(super) fn to_wit_dialogue_choice_event(
    event: &phase2c::DialogueChoiceEvent,
) -> dialogue_audio::DialogueChoiceEvent {
    dialogue_audio::DialogueChoiceEvent {
        npc: event.npc,
        node_id: event.node_id.clone(),
        choice_id: event.choice_id.clone(),
        check_passed: event.check_passed,
    }
}

fn from_wit_dialogue_check(check: dialogue_audio::DialogueCheck) -> phase2c::DialogueCheck {
    match check {
        dialogue_audio::DialogueCheck::Skill((av, threshold)) => {
            phase2c::DialogueCheck::Skill { av, threshold }
        }
        dialogue_audio::DialogueCheck::Special((av, threshold)) => {
            phase2c::DialogueCheck::Special { av, threshold }
        }
        dialogue_audio::DialogueCheck::Caps(amount) => phase2c::DialogueCheck::Caps(amount),
    }
}

fn from_wit_dialogue_choice(c: dialogue_audio::DialogueChoice) -> phase2c::DialogueChoice {
    phase2c::DialogueChoice {
        id: c.id,
        text: c.text,
        check: c.check.map(from_wit_dialogue_check),
        goodbye: c.goodbye,
    }
}

pub(super) fn from_wit_dialogue_response(
    resp: dialogue_audio::DialogueResponse,
) -> phase2c::DialogueResponse {
    phase2c::DialogueResponse {
        next_node_id: resp.next_node_id,
        text: resp.text,
        choices: resp.choices.into_iter().map(from_wit_dialogue_choice).collect(),
        close: resp.close,
        audio_asset: resp.audio_asset,
        duration_secs: resp.duration_secs,
    }
}

impl Data {
    fn phase2c_host(&self) -> Option<std::sync::Arc<dyn Phase2cHost>> {
        self.scope.state().phase2c()
    }

    fn define_runtime_form_inner(
        &mut self,
        spec: phase2c::RuntimeFormSpec,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.v02_stage("content", "content.define", true)?;
        phase2c::validate_runtime_form_spec(&spec).map_err(invalid_arg)?;
        self.check_bounded_handle_quota(
            owned_handles::HandleKind::RuntimeForm,
            256,
            "content runtime-form",
        )?;
        let kind = spec.kind();
        let form_id = match self.phase2c_host() {
            Some(host) => host
                .allocate_runtime_form(&self.id, spec.key(), kind)
                .map_err(p2b_host_err)?,
            None => {
                static FALLBACK_FORM_ID: std::sync::atomic::AtomicU32 =
                    std::sync::atomic::AtomicU32::new(phase2c::CODEMOD_RUNTIME_FORM_BASE);
                FALLBACK_FORM_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            }
        };
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::RuntimeForm,
            u64::from(form_id),
            256,
            "content runtime-form",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(),
                token,
                form_id,
                spec,
            },
        );
        Ok(content::RuntimeFormResult {
            handle: out_handle,
            form_id,
        })
    }

    fn record_ai_order_inner(
        &mut self,
        actor: u32,
        order: phase2c::AiOrderSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("ai-patrols", "ai.control", true)?;
        phase2c::validate_ai_order(actor, &order).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::AiOrder,
            u64::from(actor),
            256,
            "ai-patrols order",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SetAiOrder {
                owner: owner.clone(),
                token,
                actor,
                order,
            },
        );
        Ok(out_handle)
    }
}

impl content::Host for Data {
    fn define_weapon(
        &mut self,
        spec: content::WeaponDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Weapon(phase2c::WeaponDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            model: spec.model,
            damage: spec.damage,
            fire_rate: spec.fire_rate,
            spread: spec.spread,
            clip_size: spec.clip_size,
            ammo: spec.ammo,
            value: spec.value,
            weight: spec.weight,
        }))
    }

    fn define_ammo(
        &mut self,
        spec: content::AmmoDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Ammo(phase2c::AmmoDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            short_name: spec.short_name,
            value: spec.value,
            weight: spec.weight,
            speed: spec.speed,
        }))
    }

    fn define_armor(
        &mut self,
        spec: content::ArmorDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Armor(phase2c::ArmorDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            model: spec.model,
            dt: spec.dt,
            dr: spec.dr,
            value: spec.value,
            weight: spec.weight,
        }))
    }

    fn define_consumable(
        &mut self,
        spec: content::ConsumableDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Consumable(
            phase2c::ConsumableDef {
                key: spec.key,
                clone_from: spec.clone_from,
                name: spec.name,
                model: spec.model,
                heal_hp: spec.heal_hp,
                value: spec.value,
                weight: spec.weight,
            },
        ))
    }

    fn define_misc(
        &mut self,
        spec: content::MiscDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Misc(phase2c::MiscDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            model: spec.model,
            value: spec.value,
            weight: spec.weight,
        }))
    }

    fn define_perk(
        &mut self,
        spec: content::PerkDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Perk(phase2c::PerkDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            description: spec.description,
            min_level: spec.min_level,
            ranks: spec.ranks,
            playable: spec.playable,
        }))
    }

    fn define_faction(
        &mut self,
        spec: content::FactionDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Faction(phase2c::FactionDef {
            key: spec.key,
            name: spec.name,
            hidden: spec.hidden,
            relations: spec
                .relations
                .into_iter()
                .map(|r| phase2c::FactionRelation {
                    other: r.other,
                    disposition: match r.disposition {
                        content::FactionDisposition::Neutral => phase2c::FactionDisposition::Neutral,
                        content::FactionDisposition::Ally => phase2c::FactionDisposition::Ally,
                        content::FactionDisposition::Friend => phase2c::FactionDisposition::Friend,
                        content::FactionDisposition::Enemy => phase2c::FactionDisposition::Enemy,
                    },
                })
                .collect(),
        }))
    }

    fn define_npc(
        &mut self,
        spec: content::NpcDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::Npc(phase2c::NpcDef {
            key: spec.key,
            clone_from: spec.clone_from,
            name: spec.name,
            race: spec.race,
            female: spec.female,
            level: spec.level,
            health: spec.health,
            factions: spec
                .factions
                .into_iter()
                .map(|f| phase2c::NpcFactionRank {
                    faction: f.faction,
                    rank: f.rank,
                })
                .collect(),
            inventory: spec
                .inventory
                .into_iter()
                .map(|i| phase2c::NpcItem {
                    item: i.item,
                    count: i.count,
                    equip: i.equip,
                })
                .collect(),
        }))
    }

    fn define_world_object(
        &mut self,
        spec: content::WorldObjectDef,
    ) -> Result<content::RuntimeFormResult, types::Error> {
        self.define_runtime_form_inner(phase2c::RuntimeFormSpec::WorldObject(
            phase2c::WorldObjectDef {
                key: spec.key,
                clone_from: spec.clone_from,
                kind: match spec.kind {
                    content::WorldObjectKind::Static => phase2c::WorldObjectKind::Static,
                    content::WorldObjectKind::Activator => phase2c::WorldObjectKind::Activator,
                    content::WorldObjectKind::Container => phase2c::WorldObjectKind::Container,
                    content::WorldObjectKind::Light => phase2c::WorldObjectKind::Light,
                },
                name: spec.name,
                model: spec.model,
                light_radius: spec.light_radius,
                light_color: spec.light_color,
            },
        ))
    }

    fn resolve_runtime_form(&mut self, key: String) -> Option<u32> {
        if self.v02_stage("content", "content.define", false).is_err() {
            return None;
        }
        self.phase2c_host()
            .and_then(|host| host.resolve_runtime_form(&self.id, &key))
    }

    fn spawn_world_ref(
        &mut self,
        spec: content::SpawnRefSpec,
    ) -> Result<content::SpawnedRefResult, types::Error> {
        self.v02_stage("content", "content.define", true)?;
        let domain = phase2c::SpawnRefSpec {
            base: spec.base,
            cell: spec.cell,
            position: from_wit_vec3(spec.position),
            rotation: from_wit_vec3(spec.rotation),
            scale: spec.scale,
        };
        phase2c::validate_spawn_ref_spec(&domain).map_err(invalid_arg)?;
        self.check_bounded_handle_quota(
            owned_handles::HandleKind::WorldReference,
            256,
            "content world-reference",
        )?;
        let ref_id = match self.phase2c_host() {
            Some(host) => host
                .allocate_world_ref(domain.base)
                .map_err(p2b_host_err)?,
            None => 0xFF00_1000,
        };
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::WorldReference,
            u64::from(ref_id),
            256,
            "content world-reference",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token,
                ref_id,
                spec: domain,
            },
        );
        Ok(content::SpawnedRefResult {
            handle: out_handle,
            ref_id,
        })
    }

    fn inject_leveled_item(
        &mut self,
        list_id: u32,
        item: u32,
        level: u16,
        count: u16,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("content", "content.define", true)?;
        if list_id == 0 || item == 0 || count == 0 {
            return Err(invalid_arg(
                "inject-leveled-item list_id, item, and count must be non-zero".to_string(),
            ));
        }
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::LeveledListInjection,
            u64::from(list_id),
            256,
            "content leveled-list-injection",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::InjectLeveledItem {
                owner: owner.clone(),
                token,
                list_id,
                item,
                level: level.max(1),
                count,
            },
        );
        Ok(out_handle)
    }

    fn inject_leveled_actor(
        &mut self,
        list_id: u32,
        actor_base: u32,
        level: u16,
        count: u16,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("content", "content.define", true)?;
        if list_id == 0 || actor_base == 0 || count == 0 {
            return Err(invalid_arg(
                "inject-leveled-actor list_id, actor_base, and count must be non-zero".to_string(),
            ));
        }
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::LeveledListInjection,
            u64::from(list_id),
            256,
            "content leveled-list-injection",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::InjectLeveledActor {
                owner: owner.clone(),
                token,
                list_id,
                actor_base,
                level: level.max(1),
                count,
            },
        );
        Ok(out_handle)
    }

    fn patch_form_layer(
        &mut self,
        form: u32,
        spec: modifier_types::LayerSpec,
        patch: content::FormLayerPatch,
    ) -> Result<(), types::Error> {
        self.v02_stage("content", "content.define", true)?;
        if form == 0 {
            return Err(invalid_arg("patch-form-layer form must be non-zero".to_string()));
        }
        let name = LayerName::new(&spec.name).map_err(|e| invalid_arg(e.to_string()))?;
        let domain = phase2c::FormLayerPatch {
            name: patch.name,
            damage: patch.damage,
            fire_rate: patch.fire_rate,
            spread: patch.spread,
            dt: patch.dt,
            dr: patch.dr,
            value: patch.value,
            weight: patch.weight,
            npc_health: patch.npc_health,
            npc_level: patch.npc_level,
            npc_outfit: patch.npc_outfit,
            model: patch.model,
        };
        phase2c::validate_form_layer_patch(&domain).map_err(invalid_arg)?;
        let mode: BlendMode = spec.mode.into();
        if !spec.weight.is_finite() || !(0.0..=1.0).contains(&spec.weight) {
            return Err(invalid_arg("layer weight must be finite in [0.0, 1.0]".to_string()));
        }
        let layer = Layer {
            priority: spec.priority,
            weight: spec.weight,
            mode,
            value: 1.0,
        };
        let owner = self.scope.owner.clone();
        let ordinal = self.load_ordinal();
        let target = format!("content.form:{form:08x}");
        self.scope
            .state()
            .upsert_layers(
                &owner,
                ordinal,
                vec![LayerRow {
                    target,
                    name: name.clone(),
                    layer,
                }],
            )
            .map_err(scope_err)?;
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::PatchFormLayer {
                owner: owner.clone(),
                load_ordinal: ordinal as usize,
                form_id: form,
                name,
                priority: spec.priority,
                weight: spec.weight,
                mode,
                patch: domain,
            },
        );
        Ok(())
    }

    fn clear_form_layer(&mut self, name: String) -> Result<bool, types::Error> {
        self.v02_stage("content", "content.define", false)?;
        let name = LayerName::new(&name).map_err(|e| invalid_arg(e.to_string()))?;
        let owner = self.scope.owner.clone();
        let removed = self
            .scope
            .state()
            .clear_layer_prefix(&owner, "content.form:", &name);
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::ClearFormLayer {
                owner: owner.clone(),
                name,
            },
        );
        Ok(removed)
    }
}

impl ai_patrols::Host for Data {
    fn order_follow(
        &mut self,
        actor: u32,
        target: u32,
        distance: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.record_ai_order_inner(actor, phase2c::AiOrderSpec::Follow { target, distance })
    }

    fn order_patrol(
        &mut self,
        actor: u32,
        waypoints: Vec<types::Vec3>,
        loop_route: bool,
        speed: ai_patrols::MoveSpeed,
        wait_secs: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        let speed = match speed {
            ai_patrols::MoveSpeed::Walk => phase2c::MoveSpeed::Walk,
            ai_patrols::MoveSpeed::Jog => phase2c::MoveSpeed::Jog,
            ai_patrols::MoveSpeed::Run => phase2c::MoveSpeed::Run,
        };
        self.record_ai_order_inner(
            actor,
            phase2c::AiOrderSpec::Patrol {
                waypoints: waypoints.into_iter().map(from_wit_vec3).collect(),
                loop_route,
                speed,
                wait_secs,
            },
        )
    }

    fn order_guard(
        &mut self,
        actor: u32,
        pos: types::Vec3,
        radius: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.record_ai_order_inner(
            actor,
            phase2c::AiOrderSpec::Guard {
                pos: from_wit_vec3(pos),
                radius,
            },
        )
    }

    fn order_move_to(
        &mut self,
        actor: u32,
        pos: types::Vec3,
        speed: ai_patrols::MoveSpeed,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        let speed = match speed {
            ai_patrols::MoveSpeed::Walk => phase2c::MoveSpeed::Walk,
            ai_patrols::MoveSpeed::Jog => phase2c::MoveSpeed::Jog,
            ai_patrols::MoveSpeed::Run => phase2c::MoveSpeed::Run,
        };
        self.record_ai_order_inner(
            actor,
            phase2c::AiOrderSpec::MoveTo {
                pos: from_wit_vec3(pos),
                speed,
            },
        )
    }

    fn order_sandbox(
        &mut self,
        actor: u32,
        pos: types::Vec3,
        radius: f32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.record_ai_order_inner(
            actor,
            phase2c::AiOrderSpec::Sandbox {
                pos: from_wit_vec3(pos),
                radius,
            },
        )
    }

    fn order_attack(
        &mut self,
        actor: u32,
        target: u32,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.record_ai_order_inner(actor, phase2c::AiOrderSpec::Attack { target })
    }

    fn clear_orders(&mut self, actor: u32) -> Result<bool, types::Error> {
        self.v02_stage("ai-patrols", "ai.control", false)?;
        if actor == 0 {
            return Err(invalid_arg("actor ref-id must be non-zero".to_string()));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::ClearAiOrders {
                owner: owner.clone(),
                actor,
            },
        );
        Ok(true)
    }

    fn set_companion(&mut self, actor: u32, enabled: bool) -> Result<(), types::Error> {
        self.v02_stage("ai-patrols", "ai.control", true)?;
        if actor == 0 {
            return Err(invalid_arg("actor ref-id must be non-zero".to_string()));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SetCompanion {
                owner: owner.clone(),
                actor,
                enabled,
            },
        );
        Ok(())
    }

    fn set_aggression(
        &mut self,
        spec: modifier_types::LayerSpec,
        actor: u32,
        value: u8,
    ) -> Result<(), types::Error> {
        self.v02_stage("ai-patrols", "ai.control", true)?;
        if actor == 0 || value > 3 {
            return Err(invalid_arg(
                "set-aggression requires non-zero actor and value in 0..=3".to_string(),
            ));
        }
        let name = LayerName::new(&spec.name).map_err(|e| invalid_arg(e.to_string()))?;
        let mode: BlendMode = spec.mode.into();
        if !spec.weight.is_finite() || !(0.0..=1.0).contains(&spec.weight) {
            return Err(invalid_arg("layer weight must be finite in [0.0, 1.0]".to_string()));
        }
        let layer = Layer {
            priority: spec.priority,
            weight: spec.weight,
            mode,
            value: f64::from(value),
        };
        let owner = self.scope.owner.clone();
        let ordinal = self.load_ordinal();
        self.scope
            .state()
            .upsert_layers(
                &owner,
                ordinal,
                vec![LayerRow {
                    target: format!("ai.aggression:{actor:08x}"),
                    name: name.clone(),
                    layer,
                }],
            )
            .map_err(scope_err)?;
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SetAggressionLayer {
                owner: owner.clone(),
                load_ordinal: ordinal as usize,
                actor,
                name,
                priority: spec.priority,
                weight: spec.weight,
                mode,
                value,
            },
        );
        Ok(())
    }

    fn set_confidence(
        &mut self,
        spec: modifier_types::LayerSpec,
        actor: u32,
        value: u8,
    ) -> Result<(), types::Error> {
        self.v02_stage("ai-patrols", "ai.control", true)?;
        if actor == 0 || value > 4 {
            return Err(invalid_arg(
                "set-confidence requires non-zero actor and value in 0..=4".to_string(),
            ));
        }
        let name = LayerName::new(&spec.name).map_err(|e| invalid_arg(e.to_string()))?;
        let mode: BlendMode = spec.mode.into();
        if !spec.weight.is_finite() || !(0.0..=1.0).contains(&spec.weight) {
            return Err(invalid_arg("layer weight must be finite in [0.0, 1.0]".to_string()));
        }
        let layer = Layer {
            priority: spec.priority,
            weight: spec.weight,
            mode,
            value: f64::from(value),
        };
        let owner = self.scope.owner.clone();
        let ordinal = self.load_ordinal();
        self.scope
            .state()
            .upsert_layers(
                &owner,
                ordinal,
                vec![LayerRow {
                    target: format!("ai.confidence:{actor:08x}"),
                    name: name.clone(),
                    layer,
                }],
            )
            .map_err(scope_err)?;
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SetConfidenceLayer {
                owner: owner.clone(),
                load_ordinal: ordinal as usize,
                actor,
                name,
                priority: spec.priority,
                weight: spec.weight,
                mode,
                value,
            },
        );
        Ok(())
    }

    fn register_encounter_spawner(
        &mut self,
        spec: ai_patrols::EncounterSpawnerSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("ai-patrols", "ai.control", true)?;
        let domain = phase2c::EncounterSpawnerSpec {
            name: spec.name,
            center: from_wit_vec3(spec.center),
            radius: spec.radius,
            actor_bases: spec.actor_bases,
            max_alive: spec.max_alive,
            respawn_secs: spec.respawn_secs,
        };
        phase2c::validate_encounter_spawner(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::EncounterSpawner,
            0,
            64,
            "ai-patrols encounter-spawner",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::RegisterEncounterSpawner {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }
}

impl dialogue_audio::Host for Data {
    fn register_dialogue_root(
        &mut self,
        target: dialogue_audio::DialogueTarget,
        node_id: String,
        greeting: String,
        choices: Vec<dialogue_audio::DialogueChoice>,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("dialogue-audio", "dialogue.write", true)?;
        let domain_target = match target {
            dialogue_audio::DialogueTarget::ActorRef(id) => {
                if id == 0 {
                    return Err(invalid_arg("dialogue actor-ref must be non-zero".to_string()));
                }
                phase2c::DialogueTarget::ActorRef(id)
            }
            dialogue_audio::DialogueTarget::ActorBase(id) => {
                if id == 0 {
                    return Err(invalid_arg("dialogue actor-base must be non-zero".to_string()));
                }
                phase2c::DialogueTarget::ActorBase(id)
            }
        };
        let domain_choices: Vec<_> = choices.into_iter().map(from_wit_dialogue_choice).collect();
        phase2c::validate_dialogue_root(&node_id, &greeting, &domain_choices)
            .map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::DialogueTree,
            0,
            64,
            "dialogue-audio dialogue-tree",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::RegisterDialogueRoot {
                owner: owner.clone(),
                token,
                target: domain_target,
                node_id,
                greeting,
                choices: domain_choices,
            },
        );
        Ok(out_handle)
    }

    fn open_dialogue(&mut self, npc: u32, node_id: String) -> Result<(), types::Error> {
        self.v02_stage("dialogue-audio", "dialogue.write", true)?;
        if npc == 0 || node_id.is_empty() || node_id.len() > phase2c::MAX_DIALOGUE_NODE_BYTES {
            return Err(invalid_arg(
                "open-dialogue requires non-zero npc and valid node_id".to_string(),
            ));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::OpenDialogue {
                owner: owner.clone(),
                npc,
                node_id,
            },
        );
        Ok(())
    }

    fn register_activator_prompt(
        &mut self,
        target: dialogue_audio::ActivatorTarget,
        prompt_text: String,
        verb: String,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("dialogue-audio", "dialogue.write", true)?;
        let domain_target = match target {
            dialogue_audio::ActivatorTarget::WorldRef(id) => {
                if id == 0 {
                    return Err(invalid_arg(
                        "activator world-ref must be non-zero".to_string(),
                    ));
                }
                phase2c::ActivatorTarget::WorldRef(id)
            }
            dialogue_audio::ActivatorTarget::BaseForm(id) => {
                if id == 0 {
                    return Err(invalid_arg(
                        "activator base-form must be non-zero".to_string(),
                    ));
                }
                phase2c::ActivatorTarget::BaseForm(id)
            }
        };
        phase2c::validate_activator_prompt(&prompt_text, &verb).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::ActivatorPrompt,
            0,
            128,
            "dialogue-audio activator-prompt",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::RegisterActivatorPrompt {
                owner: owner.clone(),
                token,
                target: domain_target,
                prompt_text,
                verb,
            },
        );
        Ok(out_handle)
    }

    fn say_line(
        &mut self,
        actor: u32,
        text: String,
        audio_asset: Option<String>,
        duration_secs: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("dialogue-audio", "dialogue.write", true)?;
        phase2c::validate_say_line(actor, &text, audio_asset.as_deref(), duration_secs)
            .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(
            &owner,
            Phase2cCommand::SayLine {
                owner: owner.clone(),
                actor,
                text,
                audio_asset,
                duration_secs,
            },
        );
        Ok(())
    }
}

impl quests_world::Host for Data {
    fn register_quest(
        &mut self,
        spec: quests_world::QuestSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("quests-world", "content.define", true)?;
        let domain = phase2c1::QuestSpec {
            quest_key: spec.quest_key,
            title: spec.title,
            description: spec.description,
            priority: spec.priority,
            active: spec.active,
        };
        phase2c1::validate_quest_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Quest,
            0,
            64,
            "quests-world quest",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::RegisterQuest {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn set_quest_stage(
        &mut self,
        quest_key: String,
        stage: u16,
        log_entry: Option<String>,
    ) -> Result<(), types::Error> {
        self.v02_stage("quests-world", "content.define", true)?;
        phase2c1::validate_quest_stage(&quest_key, log_entry.as_deref()).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::SetQuestStage {
                owner: owner.clone(),
                quest_key,
                stage,
                log_entry,
            },
        );
        Ok(())
    }

    fn set_quest_objective(
        &mut self,
        quest_key: String,
        obj_id: u32,
        text: String,
        target: quests_world::ObjectiveTarget,
        state: quests_world::ObjectiveState,
    ) -> Result<(), types::Error> {
        self.v02_stage("quests-world", "content.define", true)?;
        let domain_target = match target {
            quests_world::ObjectiveTarget::None => phase2c1::ObjectiveTarget::None,
            quests_world::ObjectiveTarget::WorldPos((worldspace, pos)) => {
                phase2c1::ObjectiveTarget::WorldPos {
                    worldspace,
                    position: from_wit_vec3(pos),
                }
            }
            quests_world::ObjectiveTarget::RefTarget(r) => phase2c1::ObjectiveTarget::RefTarget(r),
        };
        let domain_state = match state {
            quests_world::ObjectiveState::Active => phase2c1::ObjectiveState::Active,
            quests_world::ObjectiveState::Completed => phase2c1::ObjectiveState::Completed,
            quests_world::ObjectiveState::Failed => phase2c1::ObjectiveState::Failed,
        };
        phase2c1::validate_quest_objective(&quest_key, &text, domain_target)
            .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::SetQuestObjective {
                owner: owner.clone(),
                quest_key,
                obj_id,
                text,
                target: domain_target,
                state: domain_state,
            },
        );
        Ok(())
    }

    fn register_map_marker(
        &mut self,
        spec: quests_world::MapMarkerSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("quests-world", "content.define", true)?;
        let domain = phase2c1::MapMarkerSpec {
            marker_key: spec.marker_key,
            worldspace: spec.worldspace,
            position: from_wit_vec3(spec.position),
            name: spec.name,
            icon_kind: spec.icon_kind,
            discovered: spec.discovered,
            fast_travel_enabled: spec.fast_travel_enabled,
        };
        phase2c1::validate_map_marker_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::MapMarker,
            0,
            128,
            "quests-world map-marker",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::RegisterMapMarker {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }
}

impl rpg_economy::Host for Data {
    fn define_recipe(
        &mut self,
        spec: rpg_economy::RecipeSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("rpg-economy", "content.define", true)?;
        let domain = phase2c1::RecipeSpec {
            recipe_key: spec.recipe_key,
            name: spec.name,
            station: match spec.station {
                rpg_economy::CraftingStation::Workbench => phase2c1::CraftingStation::Workbench,
                rpg_economy::CraftingStation::Campfire => phase2c1::CraftingStation::Campfire,
                rpg_economy::CraftingStation::ReloadingBench => {
                    phase2c1::CraftingStation::ReloadingBench
                }
            },
            ingredients: spec
                .ingredients
                .into_iter()
                .map(|i| phase2c1::RecipeItem {
                    item: i.item,
                    count: i.count,
                })
                .collect(),
            output: phase2c1::RecipeItem {
                item: spec.output.item,
                count: spec.output.count,
            },
            required_skill: spec.required_skill,
            required_perk: spec.required_perk,
        };
        phase2c1::validate_recipe_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Recipe,
            0,
            128,
            "rpg-economy recipe",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::DefineRecipe {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn register_vendor(
        &mut self,
        spec: rpg_economy::VendorSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("rpg-economy", "content.define", true)?;
        let domain = phase2c1::VendorSpec {
            npc: spec.npc,
            stock: spec
                .stock
                .into_iter()
                .map(|i| phase2c1::VendorItem {
                    item: i.item,
                    count: i.count,
                })
                .collect(),
            caps: spec.caps,
            restock_hours: spec.restock_hours,
        };
        phase2c1::validate_vendor_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Vendor,
            0,
            64,
            "rpg-economy vendor",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::RegisterVendor {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn open_barter(&mut self, npc: u32) -> Result<(), types::Error> {
        self.v02_stage("rpg-economy", "content.define", true)?;
        if npc == 0 {
            return Err(invalid_arg("open-barter npc must be non-zero".to_string()));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::OpenBarter {
                owner: owner.clone(),
                npc,
            },
        );
        Ok(())
    }

    fn define_note(
        &mut self,
        spec: rpg_economy::NoteSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("rpg-economy", "content.define", true)?;
        let domain = phase2c1::NoteSpec {
            note_key: spec.note_key,
            title: spec.title,
            text: spec.text,
            audio_asset: spec.audio_asset,
        };
        phase2c1::validate_note_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Note,
            0,
            128,
            "rpg-economy note",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::DefineNote {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn open_terminal(
        &mut self,
        spec: rpg_economy::TerminalSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("rpg-economy", "content.define", true)?;
        let domain = phase2c1::TerminalSpec {
            page_id: spec.page_id,
            title: spec.title,
            header: spec.header,
            body: spec.body,
            entries: spec
                .entries
                .into_iter()
                .map(|e| phase2c1::TerminalEntry {
                    id: e.id,
                    label: e.label,
                    locked_label: e.locked_label,
                    enabled: e.enabled,
                })
                .collect(),
        };
        phase2c1::validate_terminal_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Terminal,
            0,
            16,
            "rpg-economy terminal",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::OpenTerminal {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn close_terminal(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.v02_stage("rpg-economy", "content.define", false)?;
        if handle.kind != modifier_types::HandleKind::Terminal {
            return Err(invalid_arg(
                "close-terminal requires a terminal handle".to_string(),
            ));
        }
        let token = HandleToken::new(handle.token)
            .ok_or_else(|| invalid_arg("terminal handle token must be non-zero".to_string()))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::Terminal)
            .map_err(|e| scope_err(ScopeError::Handle(e)))?;
        // Emit CloseTerminal BEFORE HandlesReleased so the engine sees the explicit
        // close command before generic handle teardown.
        state.record_phase2c1_command(
            &owner,
            Phase2c1Command::CloseTerminal {
                owner: owner.clone(),
                token,
            },
        );
        state
            .release_handle(&owner, token, owned_handles::HandleKind::Terminal)
            .map_err(|e| scope_err(ScopeError::Handle(e)))?;
        Ok(())
    }
}

impl status_effects::Host for Data {
    fn define_effect(
        &mut self,
        spec: status_effects::StatusEffectSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("status-effects", "content.define", true)?;
        let domain = phase2c1::StatusEffectSpec {
            effect_key: spec.effect_key,
            name: spec.name,
            category: match spec.category {
                status_effects::EffectCategory::Buff => phase2c1::EffectCategory::Buff,
                status_effects::EffectCategory::Debuff => phase2c1::EffectCategory::Debuff,
                status_effects::EffectCategory::Chem => phase2c1::EffectCategory::Chem,
                status_effects::EffectCategory::Disease => phase2c1::EffectCategory::Disease,
            },
            icon: spec.icon,
            tint: spec.tint,
            modifiers: spec
                .modifiers
                .into_iter()
                .map(|m| phase2c1::EffectAvMod {
                    av: m.av,
                    delta: m.delta,
                })
                .collect(),
            tick_interval_secs: spec.tick_interval_secs,
        };
        phase2c1::validate_status_effect_spec(&domain).map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::StatusEffect,
            0,
            64,
            "status-effects effect",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::DefineEffect {
                owner: owner.clone(),
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn apply_effect(
        &mut self,
        actor: u32,
        effect_key: String,
        duration_secs: f32,
        magnitude: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("status-effects", "content.define", true)?;
        phase2c1::validate_apply_effect(actor, &effect_key, duration_secs, magnitude)
            .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::ApplyEffect {
                owner: owner.clone(),
                actor,
                effect_key,
                duration_secs,
                magnitude,
            },
        );
        Ok(())
    }

    fn clear_effect(&mut self, actor: u32, effect_key: String) -> Result<bool, types::Error> {
        self.v02_stage("status-effects", "content.define", false)?;
        if actor == 0 {
            return Err(invalid_arg("actor must be non-zero".to_string()));
        }
        phase2c1::validate_key(&effect_key, "effect-key").map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let existed = self
            .scope
            .state()
            .phase2c1()
            .is_some_and(|h| h.has_active_effect(&owner, actor, &effect_key));
        self.scope.state().record_phase2c1_command(
            &owner,
            Phase2c1Command::ClearEffect {
                owner: owner.clone(),
                actor,
                effect_key,
            },
        );
        Ok(existed)
    }
}

fn from_wit_quat(q: vehicles::Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn to_wit_quat(q: [f32; 4]) -> vehicles::Quat {
    vehicles::Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

impl vehicles::Host for Data {
    fn define_vehicle(&mut self, spec: vehicles::VehicleSpec) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let domain = crate::phase2d::VehicleSpec {
            vehicle_key: spec.vehicle_key,
            name: spec.name,
            asset: spec.asset,
            drive_kind: match spec.drive_kind {
                vehicles::DriveKind::Wheeled => crate::phase2d::DriveKind::Wheeled,
                vehicles::DriveKind::Bike => crate::phase2d::DriveKind::Bike,
                vehicles::DriveKind::HoverBoat => crate::phase2d::DriveKind::HoverBoat,
                vehicles::DriveKind::VtolAircraft => crate::phase2d::DriveKind::VtolAircraft,
            },
            mass: spec.mass,
            half_extents: from_wit_vec3(spec.half_extents),
            com_offset: from_wit_vec3(spec.com_offset),
            wheels: spec
                .wheels
                .into_iter()
                .map(|w| crate::phase2d::WheelSpec {
                    mount: from_wit_vec3(w.mount),
                    radius: w.radius,
                    travel: w.travel,
                    stiffness: w.stiffness,
                    damping: w.damping,
                    steerable: w.steerable,
                    driven: w.driven,
                    max_steer_rad: w.max_steer_rad,
                    grip: w.grip,
                })
                .collect(),
            seats: spec
                .seats
                .into_iter()
                .map(|s| crate::phase2d::SeatSpec {
                    role: match s.role {
                        vehicles::SeatRole::Driver => crate::phase2d::SeatRole::Driver,
                        vehicles::SeatRole::Passenger => crate::phase2d::SeatRole::Passenger,
                        vehicles::SeatRole::Gunner => crate::phase2d::SeatRole::Gunner,
                    },
                    local_pos: from_wit_vec3(s.local_pos),
                    exit_offset: from_wit_vec3(s.exit_offset),
                })
                .collect(),
            trunk_capacity: spec.trunk_capacity,
            tuning: spec.tuning.map(|t| crate::phase2d::VehicleTuning {
                engine_force: t.engine_force,
                brake_force: t.brake_force,
                max_speed_units: t.max_speed_units,
                anti_roll: t.anti_roll,
                bike_lean_max_rad: t.bike_lean_max_rad,
                hover_height: t.hover_height,
                buoyancy_strength: t.buoyancy_strength,
                vtol_lift_force: t.vtol_lift_force,
                vtol_torque: t.vtol_torque,
                linear_drag: t.linear_drag,
                angular_drag: t.angular_drag,
            }),
        };
        crate::phase2d::validate_vehicle_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::DefineVehicle { spec: domain },
        );
        Ok(())
    }

    fn spawn_vehicle(
        &mut self,
        vehicle_key: String,
        pos: types::Vec3,
        rot: vehicles::Quat,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        crate::phase2d::validate_key(&vehicle_key, "vehicle-key").map_err(invalid_arg)?;
        let pos_arr = from_wit_vec3(pos);
        phase2a::validate_vec3(pos_arr, "pos").map_err(invalid_arg)?;
        let rot_arr = crate::phase2d::validate_quat(from_wit_quat(rot), "rot").map_err(invalid_arg)?;
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Vehicle,
            0,
            crate::phase2d::MAX_VEHICLES_PER_MOD,
            "vehicles",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::SpawnVehicle {
                token,
                vehicle_key,
                pos: pos_arr,
                rot: rot_arr,
            },
        );
        Ok(out_handle)
    }

    fn set_controls(
        &mut self,
        handle: modifier_types::OwnedHandle,
        controls: vehicles::VehicleControls,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let domain = crate::phase2d::validate_controls(crate::phase2d::VehicleControls {
            throttle: controls.throttle,
            steer: controls.steer,
            brake: controls.brake,
            handbrake: controls.handbrake,
            pitch: controls.pitch,
            roll: controls.roll,
            lift: controls.lift,
        })
        .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::SetControls {
                token,
                controls: domain,
            },
        );
        Ok(())
    }

    fn apply_force(
        &mut self,
        handle: modifier_types::OwnedHandle,
        force: types::Vec3,
        local_point: types::Vec3,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let (force_arr, local_pt) =
            crate::phase2d::validate_force(from_wit_vec3(force), from_wit_vec3(local_point))
                .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::ApplyForce {
                token,
                force: force_arr,
                local_point: local_pt,
            },
        );
        Ok(())
    }

    fn apply_torque(
        &mut self,
        handle: modifier_types::OwnedHandle,
        torque: types::Vec3,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let torque_arr = crate::phase2d::validate_torque(from_wit_vec3(torque)).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::ApplyTorque {
                token,
                torque: torque_arr,
            },
        );
        Ok(())
    }

    fn set_part_transform(
        &mut self,
        handle: modifier_types::OwnedHandle,
        part_name: String,
        local_pos: types::Vec3,
        local_rot: vehicles::Quat,
        local_scale: types::Vec3,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let (pos, rot, scale) = crate::phase2d::validate_part_transform(
            &part_name,
            from_wit_vec3(local_pos),
            from_wit_quat(local_rot),
            from_wit_vec3(local_scale),
        )
        .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::SetPartTransform {
                token,
                part_name,
                local_pos: pos,
                local_rot: rot,
                local_scale: scale,
            },
        );
        Ok(())
    }

    fn mount_actor(
        &mut self,
        handle: modifier_types::OwnedHandle,
        seat_index: u32,
        actor: u32,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        if actor == 0 {
            return Err(invalid_arg("actor must be non-zero".to_string()));
        }
        if seat_index as usize >= crate::phase2d::MAX_VEHICLE_SEATS {
            return Err(invalid_arg(format!(
                "seat_index {seat_index} exceeds max seats {}",
                crate::phase2d::MAX_VEHICLE_SEATS
            )));
        }
        let owner = self.scope.owner.clone();
        if let Some(host) = self.scope.state().phase2d() {
            host.validate_mount(&owner, token, seat_index, actor)
                .map_err(invalid_arg)?;
        }
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::MountActor {
                token,
                seat_index,
                actor,
            },
        );
        Ok(())
    }

    fn dismount_actor(
        &mut self,
        handle: modifier_types::OwnedHandle,
        actor: u32,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", false)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        if actor == 0 {
            return Err(invalid_arg("actor must be non-zero".to_string()));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::DismountActor { token, actor },
        );
        Ok(())
    }

    fn open_vehicle_trunk(
        &mut self,
        handle: modifier_types::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let owner = self.scope.owner.clone();
        if let Some(host) = self.scope.state().phase2d() {
            host.validate_open_trunk(&owner, token)
                .map_err(invalid_arg)?;
        }
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::OpenVehicleTrunk { token },
        );
        Ok(())
    }

    fn get_vehicle_state(
        &mut self,
        handle: modifier_types::OwnedHandle,
    ) -> Result<vehicles::VehicleState, types::Error> {
        self.v02_stage("vehicles", "vehicles.control", false)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let owner = self.scope.owner.clone();
        let state = match self.scope.state().phase2d() {
            Some(host) => host.get_vehicle_state(&owner, token).map_err(p2b_host_err)?,
            None => crate::phase2d::VehicleState::default(),
        };
        Ok(vehicles::VehicleState {
            pos: to_wit_vec3(state.pos),
            rot: to_wit_quat(state.rot),
            linear_vel: to_wit_vec3(state.linear_vel),
            angular_vel: to_wit_vec3(state.angular_vel),
            speed_kmh: state.speed_kmh,
            rpm: state.rpm,
            altitude: state.altitude,
            submerged: state.submerged,
            wheels: state
                .wheels
                .into_iter()
                .map(|w| vehicles::WheelState {
                    grounded: w.grounded,
                    slip: w.slip,
                    travel: w.travel,
                    contact_pos: to_wit_vec3(w.contact_pos),
                    spin_rad: w.spin_rad,
                })
                .collect(),
        })
    }

    fn ai_drive_to(
        &mut self,
        handle: modifier_types::OwnedHandle,
        spec: vehicles::AiDriveSpec,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let domain = crate::phase2d::AiDriveSpec {
            waypoints: spec.waypoints.into_iter().map(from_wit_vec3).collect(),
            max_speed: spec.max_speed,
            loop_route: spec.loop_route,
            arrival_radius: spec.arrival_radius,
            cruise_altitude: spec.cruise_altitude,
        };
        crate::phase2d::validate_ai_drive_spec(&domain).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::AiDriveTo {
                token,
                spec: domain,
            },
        );
        Ok(())
    }

    fn clear_ai_drive(
        &mut self,
        handle: modifier_types::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", false)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::ClearAiDrive { token },
        );
        Ok(())
    }

    fn attach_vehicle_joint(
        &mut self,
        spec: vehicles::VehicleJointSpec,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let vehicle_a = self.check_handle(spec.vehicle_a, owned_handles::HandleKind::Vehicle)?;
        let target = match spec.target {
            vehicles::VehicleJointTarget::Vehicle(h) => {
                let vehicle_b = self.check_handle(h, owned_handles::HandleKind::Vehicle)?;
                crate::phase2d::VehicleJointTarget::Vehicle(vehicle_b)
            }
            vehicles::VehicleJointTarget::WorldRef(r) => {
                crate::phase2d::VehicleJointTarget::WorldRef(r)
            }
        };
        let domain = crate::phase2d::VehicleJointSpec {
            kind: match spec.kind {
                vehicles::VehicleJointKind::Hitch => crate::phase2d::VehicleJointKind::Hitch,
                vehicles::VehicleJointKind::TowChain => crate::phase2d::VehicleJointKind::TowChain,
                vehicles::VehicleJointKind::Winch => crate::phase2d::VehicleJointKind::Winch,
            },
            vehicle_a,
            target,
            anchor_a: from_wit_vec3(spec.anchor_a),
            anchor_b: from_wit_vec3(spec.anchor_b),
            rest_length: spec.rest_length,
            break_force: spec.break_force,
            winch_speed: spec.winch_speed,
        };
        crate::phase2d::validate_vehicle_joint_spec(&domain).map_err(invalid_arg)?;
        const VEHICLE_JOINT_SUBKIND_HITCH: u64 = 0;
        const VEHICLE_JOINT_SUBKIND_TOW_CHAIN: u64 = 1;
        const VEHICLE_JOINT_SUBKIND_WINCH: u64 = 2;
        let subkind = match domain.kind {
            crate::phase2d::VehicleJointKind::Hitch => VEHICLE_JOINT_SUBKIND_HITCH,
            crate::phase2d::VehicleJointKind::TowChain => VEHICLE_JOINT_SUBKIND_TOW_CHAIN,
            crate::phase2d::VehicleJointKind::Winch => VEHICLE_JOINT_SUBKIND_WINCH,
        };
        let (token, out_handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::VehicleJoint,
            subkind,
            crate::phase2d::MAX_VEHICLE_JOINTS_PER_MOD,
            "vehicle-joints",
        )?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::AttachVehicleJoint {
                token,
                spec: domain,
            },
        );
        Ok(out_handle)
    }

    fn detach_vehicle_joint(
        &mut self,
        handle: modifier_types::OwnedHandle,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", false)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::VehicleJoint)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state
            .handles()
            .get(&owner, token, owned_handles::HandleKind::VehicleJoint)
            .map_err(|e| scope_err(ScopeError::Handle(e)))?;
        // Emit DetachVehicleJoint BEFORE HandlesReleased so the engine sees the
        // explicit detach command before generic handle teardown.
        state.record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::DetachVehicleJoint { token },
        );
        state
            .release_handle(&owner, token, owned_handles::HandleKind::VehicleJoint)
            .map_err(|e| scope_err(ScopeError::Handle(e)))?;
        Ok(())
    }

    fn set_winch_length(
        &mut self,
        handle: modifier_types::OwnedHandle,
        rest_length: f32,
    ) -> Result<(), types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        let token = self.check_handle(handle, owned_handles::HandleKind::VehicleJoint)?;
        let rest_length = crate::phase2d::validate_winch_length(rest_length).map_err(invalid_arg)?;
        const VEHICLE_JOINT_SUBKIND_WINCH: u64 = 2;
        let owner = self.scope.owner.clone();
        let is_winch = self
            .scope
            .state()
            .handles()
            .get(&owner, token, owned_handles::HandleKind::VehicleJoint)
            .is_ok_and(|e| e.resource.backend == VEHICLE_JOINT_SUBKIND_WINCH);
        if !is_winch {
            return Err(invalid_arg(
                "set_winch_length requires a winch joint".to_string(),
            ));
        }
        if let Some(host) = self.scope.state().phase2d() {
            host.validate_winch_joint(&owner, token)
                .map_err(invalid_arg)?;
        }
        self.scope.state().record_phase2d_command(
            &owner,
            crate::phase2d::Phase2dCommand::SetWinchLength { token, rest_length },
        );
        Ok(())
    }
}
