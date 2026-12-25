//! API 0.4 host bindings: the `code-mod-host-v04` world (the character motion
//! tier, docs/design/code-mods-0.4-animation.md).
//!
//! Every 0.1, 0.2 and 0.3 interface is mapped onto the existing generated
//! modules, so a 0.4 store reuses all of their host implementations unchanged.
//! `pose-control` and `movement-control` run on the gameplay instance only;
//! `anim-assets` also runs on the motion instance.

use super::ownership::ScopeError;
use super::{gameplay, types, Data, ErrorCode};
use crate::owned_handles::{HandleError, HandleKind, HandleToken, OwnedResource};
use crate::phase4a::{
    self, ActionFlags, ActorFrameIn, ActorPost, BonePose, ClaimBones, ClaimSpec, FrameFlags,
    GroundSample, Intent, MotionOut, Phase4aCommand, RootMotionMode, RootTransform,
    SkeletonInfo, SpeedClass, Stance,
};
use crate::phase4b::{self, Phase4bCommand};
use crate::phase4c_bridge::{self, Phase4cBridgeHost};
use crate::phase4c_procedural::{self, Phase4cProceduralCommand, Phase4cProceduralHost};
use crate::phase4c_world::{self, Phase4cWorldCommand, Phase4cWorldHost, Phase4cWorldResult};

mod wit_v04 {
    wasmtime::component::bindgen!({
        path: "../../schemas/codemod/wit-v04",
        world: "code-mod-host-v04",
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
            "nvforever:api/input-camera-ext@0.3.1": crate::runtime::v031::input_camera_ext,
            "nvforever:api/assets@0.3.1": crate::runtime::v031::assets,
            "nvforever:api/world-builder-ext@0.3.1": crate::runtime::v031::world_builder_ext,
            "nvforever:api/anim-ik-ext@0.3.1": crate::runtime::v031::anim_ik_ext,
            "nvforever:api/events-v031@0.3.1": crate::runtime::v031::events_v031,
            "nvforever:api/audio-3d-ext@0.3.1": crate::runtime::v031::audio_3d_ext,
            "nvforever:api/spatial-query-ext@0.3.1": crate::runtime::v031::spatial_query_ext,
            "nvforever:api/world-sim-ext@0.3.1": crate::runtime::v031::world_sim_ext,
            "nvforever:api/audio-live@0.3.1": crate::runtime::v031::audio_live,
            "nvforever:api/actor-query@0.3.1": crate::runtime::v031::actor_query,
            "nvforever:api/render-ext@0.3.1": crate::runtime::v031::render_ext,
        },
    });
}
pub(super) use wit_v04::nvforever::api0_4_0::{
    anim_assets, anim_events, anim_ik_v04, camera_cinematic, combat_vats, dialogue_v04,
    events_v04, external_bridge, motion_debug, motion_kernels, motion_types, movement_control,
    physical_rig, pose_control, procedural_gfx, radio_audio, vfx_render_v04, world_builder_v04,
    world_destruct,
};
pub(super) use wit_v04::{CodeModHostV04, CodeModHostV04Pre};

/// `on-event-v04`: `(event) -> ()`.
pub(super) type EventV04Func = wasmtime::component::TypedFunc<(events_v04::EventV04,), ()>;

/// `on-motion-prepare`: `(dt, frames) -> motion-outs`.
pub(super) type MotionPrepareFunc = wasmtime::component::TypedFunc<
    (f32, Vec<motion_types::ActorFrameIn>),
    (Vec<motion_types::MotionOut>,),
>;
/// `on-pose-finalize`: `(dt, posts) -> pose-outs`.
pub(super) type PoseFinalizeFunc = wasmtime::component::TypedFunc<
    (f32, Vec<motion_types::ActorPost>),
    (Vec<motion_types::PoseOut>,),
>;

fn invalid_arg(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::InvalidArg, message.into())
}

fn denied(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Denied, message.into())
}

fn failed(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Failed, message.into())
}

fn wrong_stage(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::WrongStage, message.into())
}

fn handle_error(err: HandleError) -> types::Error {
    scope_error(ScopeError::Handle(err))
}

fn scope_error(err: ScopeError) -> types::Error {
    match err {
        ScopeError::Retired => wrong_stage(err.to_string()),
        ScopeError::Layer(_) => invalid_arg(err.to_string()),
        ScopeError::Handle(HandleError::NotFound) => {
            gameplay::error(ErrorCode::NotFound, err.to_string())
        }
        ScopeError::Handle(
            HandleError::InvalidDependency | HandleError::Cycle | HandleError::TooManyDependencies,
        ) => invalid_arg(err.to_string()),
        ScopeError::Handle(
            HandleError::OwnerQuota | HandleError::GlobalQuota | HandleError::Exhausted,
        ) => failed(err.to_string()),
    }
}

impl Data {
    fn v04_api(&self, interface: &str) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V04 {
            return Err(denied(format!(
                "{interface} requires api = \"0.4\" (manifest declares api = \"{}\")",
                self.api.as_str()
            )));
        }
        Ok(())
    }

    /// Claims: gameplay instance only, outside hooks and shutdown.
    fn v04_claim_stage(&self, interface: &str, permission: &str) -> Result<(), types::Error> {
        self.v04_api(interface)?;
        if self.motion || self.visual_state.is_some() {
            return Err(wrong_stage(format!(
                "{interface} is only available on the gameplay tier"
            )));
        }
        self.permit(permission)?;
        if self.in_hook {
            return Err(wrong_stage(format!("{interface} cannot run inside a hook")));
        }
        if self.in_shutdown {
            return Err(wrong_stage(format!(
                "{interface} cannot run during shutdown"
            )));
        }
        Ok(())
    }

    /// Reads: the gameplay or the motion instance, never the visual one.
    fn v04_read_stage(&self, interface: &str, permission: &str) -> Result<(), types::Error> {
        self.v04_api(interface)?;
        self.check_permission(permission)?;
        if self.visual_state.is_some() || (self.visual_log.is_some() && !self.motion) {
            return Err(wrong_stage(format!(
                "{interface} is not available on the visual tier"
            )));
        }
        Ok(())
    }

    fn phase4a_host(&self) -> Result<std::sync::Arc<dyn phase4a::Phase4aHost>, types::Error> {
        self.scope
            .state()
            .phase4a()
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "motion host is not attached"))
    }

    fn claim(
        &mut self,
        interface: &str,
        permission: &str,
        actor: u32,
        kind: HandleKind,
        quota: usize,
        command: impl FnOnce(HandleToken) -> Phase4aCommand,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage(interface, permission)?;
        if actor == 0 {
            return Err(invalid_arg("actor ref cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        let held = state.handles().owner_kind_backends(&owner, kind);
        if held.iter().any(|&(_, backend)| backend == u64::from(actor)) {
            return Err(failed(format!(
                "this mod already holds a {} on actor {actor:#x}",
                kind.name()
            )));
        }
        if held.len() >= quota {
            return Err(failed(format!(
                "{} quota exceeded (max {quota} per mod)",
                kind.name()
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(kind, u64::from(actor)),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase4a_command(&owner, command(token));
        Ok(token.get())
    }

    fn release(
        &mut self,
        interface: &str,
        permission: &str,
        raw: u64,
        kind: HandleKind,
        command: impl FnOnce(HandleToken) -> Phase4aCommand,
    ) -> Result<(), types::Error> {
        self.v04_claim_stage(interface, permission)?;
        let token = HandleToken::new(raw).ok_or_else(|| invalid_arg("claim token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, kind)
            .map_err(handle_error)?;
        state.record_phase4a_command(&owner, command(token));
        Ok(())
    }
}

impl motion_types::Host for Data {
    fn in_motion_tier(&mut self) -> bool {
        self.motion
    }

    fn motion_load(&mut self) -> f32 {
        if !self.motion {
            return 0.0;
        }
        self.phase4a_host()
            .ok()
            .and_then(|host| host.motion_load(&self.id))
            .filter(|load| load.is_finite())
            .map_or(0.0, |load| load.max(0.0))
    }
}

impl pose_control::Host for Data {
    fn claim_pose(
        &mut self,
        actor: u32,
        spec: pose_control::ClaimSpec,
    ) -> Result<pose_control::PoseClaim, types::Error> {
        let spec = ClaimSpec {
            bones: match spec.bones {
                pose_control::ClaimBones::All => ClaimBones::All,
                pose_control::ClaimBones::LowerBody => ClaimBones::LowerBody,
                pose_control::ClaimBones::UpperBody => ClaimBones::UpperBody,
            },
            extra: spec.extra,
            priority: spec.priority,
            vanilla_as_input: spec.vanilla_as_input,
        };
        let spec = phase4a::validate_claim_spec(actor, &spec).map_err(invalid_arg)?;
        let token = self.claim(
            "pose-control",
            "anim.pose",
            actor,
            HandleKind::PoseClaim,
            phase4a::MAX_POSE_CLAIMS_PER_MOD,
            |token| Phase4aCommand::ClaimPose { token, actor, spec },
        )?;
        Ok(pose_control::PoseClaim { token })
    }

    fn release_pose(&mut self, claim: pose_control::PoseClaim) -> Result<(), types::Error> {
        self.release(
            "pose-control",
            "anim.pose",
            claim.token,
            HandleKind::PoseClaim,
            |token| Phase4aCommand::ReleasePose { token },
        )
    }

    fn claimed_actors(&mut self) -> Vec<u32> {
        if self.v04_read_stage("pose-control", "anim.pose").is_err() {
            return Vec::new();
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        // Claims belong to the gameplay instance; the motion instance asks
        // about the same mod.
        let owner = owner.with_tier(crate::modifiers::TierKind::Gameplay);
        let mut actors: Vec<u32> = state
            .handles()
            .owner_kind_backends(&owner, HandleKind::PoseClaim)
            .into_iter()
            .filter_map(|(_, backend)| u32::try_from(backend).ok())
            .collect();
        actors.sort_unstable();
        actors
    }
}

impl movement_control::Host for Data {
    fn claim_movement(
        &mut self,
        actor: u32,
        mode: movement_control::RootMotionMode,
    ) -> Result<movement_control::MovementClaim, types::Error> {
        let mode = match mode {
            movement_control::RootMotionMode::ModDisplacement => RootMotionMode::ModDisplacement,
            movement_control::RootMotionMode::EngineVelocity => RootMotionMode::EngineVelocity,
        };
        let token = self.claim(
            "movement-control",
            "anim.movement",
            actor,
            HandleKind::MovementClaim,
            phase4a::MAX_MOVEMENT_CLAIMS_PER_MOD,
            |token| Phase4aCommand::ClaimMovement { token, actor, mode },
        )?;
        Ok(movement_control::MovementClaim { token })
    }

    fn release_movement(
        &mut self,
        claim: movement_control::MovementClaim,
    ) -> Result<(), types::Error> {
        self.release(
            "movement-control",
            "anim.movement",
            claim.token,
            HandleKind::MovementClaim,
            |token| Phase4aCommand::ReleaseMovement { token },
        )
    }
}

fn from_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn to_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_quat(q: types::Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn to_quat(q: [f32; 4]) -> types::Quat {
    types::Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

impl anim_assets::Host for Data {
    fn read_package_file(&mut self, path: String) -> Result<Vec<u8>, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        phase4a::validate_package_path(&path).map_err(invalid_arg)?;
        let host = self.phase4a_host()?;
        let bytes = host
            .read_package_file(&self.id, &path)
            .map_err(|e| gameplay::error(ErrorCode::NotFound, e))?;
        if bytes.len() > phase4a::MAX_PACKAGE_FILE_BYTES {
            return Err(failed(format!(
                "{path} is larger than {} bytes",
                phase4a::MAX_PACKAGE_FILE_BYTES
            )));
        }
        Ok(bytes)
    }

    fn read_cache_file(&mut self, name: String) -> Result<Option<Vec<u8>>, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        crate::mod_cache::validate_cache_name(&name).map_err(invalid_arg)?;
        self.phase4a_host()?
            .read_cache_file(&self.id, &name)
            .map_err(failed)
    }

    fn write_cache_file(&mut self, name: String, bytes: Vec<u8>) -> Result<(), types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        crate::mod_cache::validate_cache_name(&name).map_err(invalid_arg)?;
        if bytes.len() > crate::mod_cache::MAX_CACHE_FILE_BYTES {
            return Err(invalid_arg(format!(
                "a cache file is at most {} bytes",
                crate::mod_cache::MAX_CACHE_FILE_BYTES
            )));
        }
        self.phase4a_host()?
            .write_cache_file(&self.id, &name, &bytes)
            .map_err(failed)
    }

    fn read_game_clip(&mut self, path: String) -> Result<anim_assets::GameClip, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        let path = phase4a::validate_game_clip_path(&path).map_err(invalid_arg)?;
        let clip = self
            .phase4a_host()?
            .read_game_clip(&path)
            .map_err(|e| gameplay::error(ErrorCode::NotFound, e))?;
        Ok(anim_assets::GameClip {
            name: clip.name,
            length: clip.length,
            rate: clip.rate,
            looping: clip.looping,
            tracks: clip
                .tracks
                .into_iter()
                .map(|t| anim_assets::GameClipTrack {
                    bone: t.bone,
                    rotations: t.rotations.into_iter().map(to_quat).collect(),
                    positions: t.positions.into_iter().map(to_vec3).collect(),
                })
                .collect(),
            text_keys: clip.text_keys,
        })
    }
}

fn kernel_error(err: crate::motion_kernels::KernelError) -> types::Error {
    match err {
        crate::motion_kernels::KernelError::Invalid(m) => invalid_arg(m),
        crate::motion_kernels::KernelError::Limit(m) => failed(m),
    }
}

impl motion_kernels::Host for Data {
    fn upload_matrix(
        &mut self,
        rows: u32,
        cols: u32,
        data: Vec<f32>,
    ) -> Result<motion_kernels::FeatureMatrix, types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let token = self
            .kernels
            .upload(rows, cols, data)
            .map_err(kernel_error)?;
        Ok(motion_kernels::FeatureMatrix { token })
    }

    fn build_index(
        &mut self,
        m: motion_kernels::FeatureMatrix,
        kind: motion_kernels::IndexKind,
    ) -> Result<(), types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let kind = match kind {
            motion_kernels::IndexKind::None => crate::motion_kernels::IndexKind::None,
            motion_kernels::IndexKind::AabbTree => crate::motion_kernels::IndexKind::AabbTree,
        };
        self.kernels
            .get_mut(m.token)
            .map_err(kernel_error)?
            .build_index(kind);
        Ok(())
    }

    fn nearest(
        &mut self,
        m: motion_kernels::FeatureMatrix,
        query: Vec<f32>,
        weights: Vec<f32>,
        exclude: Vec<motion_kernels::RowRange>,
        k: u8,
    ) -> Result<Vec<(u32, f32)>, types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let exclude: Vec<crate::motion_kernels::RowRange> = exclude
            .into_iter()
            .map(|r| crate::motion_kernels::RowRange {
                start: r.start,
                end: r.end,
            })
            .collect();
        self.kernels
            .get(m.token)
            .map_err(kernel_error)?
            .nearest(&query, &weights, &exclude, k)
            .map_err(kernel_error)
    }

    fn release_matrix(&mut self, m: motion_kernels::FeatureMatrix) -> Result<(), types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        self.kernels.release(m.token).map_err(kernel_error)
    }
}

impl Data {
    /// Rig commands: the motion instance, inside a motion stage.
    fn rig_command(&mut self, command: phase4a::RigCommand) -> Result<(), types::Error> {
        self.v04_api("physical-rig")?;
        self.check_permission("physics.rig")?;
        let Some(buffer) = self.keys.as_mut() else {
            return Err(wrong_stage(
                "physical-rig commands run only inside on-motion-prepare or on-pose-finalize",
            ));
        };
        buffer
            .push_rig(command)
            .map_err(|e| invalid_arg(e.to_string()))
    }

    /// Rig reads: the motion instance.
    fn rig_read(&self) -> Result<std::sync::Arc<dyn phase4a::Phase4aHost>, types::Error> {
        self.v04_read_stage("physical-rig", "physics.rig")?;
        if !self.motion {
            return Err(wrong_stage("physical-rig reads run on the motion tier"));
        }
        self.phase4a_host()
    }
}

impl Data {
    /// A `motion-debug` shape: kept when the call may draw and drawings are
    /// shown; otherwise dropped without an error.
    fn debug_shape(&mut self, shape: phase4a::DebugShape) {
        if self.v04_api("motion-debug").is_err()
            || self.check_permission("debug.draw").is_err()
            || !self.motion
            || self.keys.is_none()
            || !motion_debug::Host::shown(self)
        {
            return;
        }
        if let Some(buffer) = self.keys.as_mut() {
            buffer.push_debug(shape);
        }
    }
}

fn from_rgba(c: motion_debug::Rgba) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

impl motion_debug::Host for Data {
    fn shown(&mut self) -> bool {
        self.motion
            && self.check_permission("debug.draw").is_ok()
            && self
                .phase4a_host()
                .ok()
                .and_then(|host| host.debug_shown())
                .unwrap_or(false)
    }

    fn line(&mut self, start: types::Vec3, end: types::Vec3, color: motion_debug::Rgba) {
        self.debug_shape(phase4a::DebugShape::Line {
            from: from_vec3(start),
            to: from_vec3(end),
            color: from_rgba(color),
        });
    }

    fn label(&mut self, at: types::Vec3, text: String, color: motion_debug::Rgba) {
        self.debug_shape(phase4a::DebugShape::Label {
            at: from_vec3(at),
            text,
            color: from_rgba(color),
        });
    }
}

impl physical_rig::Host for Data {
    fn create_rig(&mut self, actor: u32) -> Result<physical_rig::Rig, types::Error> {
        let token = self.claim(
            "physical-rig",
            "physics.rig",
            actor,
            HandleKind::PhysicalRig,
            phase4a::MAX_RIGS_PER_MOD,
            |token| Phase4aCommand::CreateRig { token, actor },
        )?;
        Ok(physical_rig::Rig { token })
    }

    fn destroy_rig(&mut self, rig: physical_rig::Rig) -> Result<(), types::Error> {
        self.release(
            "physical-rig",
            "physics.rig",
            rig.token,
            HandleKind::PhysicalRig,
            |token| Phase4aCommand::DestroyRig { token },
        )
    }

    fn set_modes(
        &mut self,
        actor: u32,
        modes: Vec<(u16, physical_rig::BodyMode)>,
    ) -> Result<(), types::Error> {
        let modes = modes
            .into_iter()
            .map(|(b, m)| {
                (
                    b,
                    match m {
                        physical_rig::BodyMode::Kinematic => phase4a::BodyMode::Kinematic,
                        physical_rig::BodyMode::Powered => phase4a::BodyMode::Powered,
                        physical_rig::BodyMode::Limp => phase4a::BodyMode::Limp,
                    },
                )
            })
            .collect();
        self.rig_command(phase4a::RigCommand::SetModes { actor, modes })
    }

    fn set_targets(
        &mut self,
        actor: u32,
        targets: Vec<physical_rig::MotorTarget>,
    ) -> Result<(), types::Error> {
        let targets = targets
            .into_iter()
            .map(|t| phase4a::MotorTarget {
                body: t.body,
                rot: from_quat(t.rot),
                stiffness: t.stiffness,
                damping: t.damping,
                max_torque: t.max_torque,
            })
            .collect();
        self.rig_command(phase4a::RigCommand::SetTargets { actor, targets })
    }

    fn impulse_at(
        &mut self,
        actor: u32,
        body: u16,
        point: types::Vec3,
        impulse: types::Vec3,
    ) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::Impulse {
            actor,
            body,
            point: from_vec3(point),
            impulse: from_vec3(impulse),
        })
    }

    fn set_hit_reactions(&mut self, actor: u32, engine: bool) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::HitReactions { actor, engine })
    }

    fn set_death_hold(&mut self, actor: u32, seconds: f32) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::DeathHold { actor, seconds })
    }

    fn layout(&mut self, actor: u32) -> Result<physical_rig::RigLayout, types::Error> {
        let info = self
            .rig_read()?
            .rig_info(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(physical_rig::RigLayout {
            bodies: info.bodies,
            parents: info.parents,
            masses: info.masses,
        })
    }

    fn center_of_mass(&mut self, actor: u32) -> Result<physical_rig::MassCenter, types::Error> {
        let b = self
            .rig_read()?
            .rig_balance(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(physical_rig::MassCenter { pos: to_vec3(b.center), vel: to_vec3(b.velocity), mass: b.mass })
    }

    fn contacts(&mut self, actor: u32) -> Result<Vec<physical_rig::Contact>, types::Error> {
        let b = self
            .rig_read()?
            .rig_balance(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(b.contacts
            .into_iter()
            .map(|c| physical_rig::Contact {
                body: c.body,
                point: to_vec3(c.point),
                normal: to_vec3(c.normal),
                impulse: c.impulse,
                other: c.other,
            })
            .collect())
    }

    fn body_states(&mut self, actor: u32) -> Result<Vec<physical_rig::BodyState>, types::Error> {
        let states = self
            .rig_read()?
            .rig_body_states(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(states
            .into_iter()
            .map(|s| physical_rig::BodyState {
                body: s.body,
                pos: to_vec3(s.pos),
                rot: to_quat(s.rot),
                lin_vel: to_vec3(s.lin_vel),
                ang_vel: to_vec3(s.ang_vel),
            })
            .collect())
    }
}

impl anim_events::Host for Data {
    fn emit(&mut self, actor: u32, key: anim_events::AnimKey) -> Result<(), types::Error> {
        self.v04_api("anim-events")?;
        self.check_permission("anim.pose")?;
        let Some(buffer) = self.keys.as_mut() else {
            return Err(wrong_stage(
                "anim-events.emit runs only inside on-motion-prepare or on-pose-finalize",
            ));
        };
        use anim_events::AnimKey as W;
        use phase4a::AnimKey as K;
        let key = match key {
            W::WeaponAttach => K::WeaponAttach,
            W::WeaponDetach => K::WeaponDetach,
            W::MeleeHitWindow(open) => K::MeleeHitWindow(open),
            W::ThrowRelease => K::ThrowRelease,
            W::ReloadStage(s) => K::ReloadStage(s),
            W::Footstep(motion_types::Foot::Left) => K::Footstep(phase4a::Foot::Left),
            W::Footstep(motion_types::Foot::Right) => K::Footstep(phase4a::Foot::Right),
            W::Land => K::Land,
            W::Sound(name) => K::Sound(name),
        };
        buffer
            .push(actor, key)
            .map_err(|e| invalid_arg(e.to_string()))
    }
}

// ---- motion tier export conversions ----

fn to_pose(p: BonePose) -> motion_types::BonePose {
    motion_types::BonePose {
        rot: to_quat(p.rot),
        pos: to_vec3(p.pos),
    }
}

fn from_pose(p: motion_types::BonePose) -> BonePose {
    BonePose {
        rot: from_quat(p.rot),
        pos: from_vec3(p.pos),
    }
}

fn to_root(r: RootTransform) -> motion_types::RootTransform {
    motion_types::RootTransform {
        pos: to_vec3(r.pos),
        yaw: r.yaw,
    }
}

fn to_ground(g: GroundSample) -> motion_types::GroundSample {
    motion_types::GroundSample {
        grounded: g.grounded,
        normal: to_vec3(g.normal),
        height: g.height,
    }
}

fn to_action_flags(f: ActionFlags) -> motion_types::ActionFlags {
    use motion_types::ActionFlags as W;
    let mut out = W::empty();
    for (bit, flag) in [
        (ActionFlags::JUMP, W::JUMP),
        (ActionFlags::FIRE, W::FIRE),
        (ActionFlags::RELOAD, W::RELOAD),
        (ActionFlags::EQUIP, W::EQUIP),
        (ActionFlags::UNEQUIP, W::UNEQUIP),
        (ActionFlags::MELEE, W::MELEE),
        (ActionFlags::BLOCK, W::BLOCK),
        (ActionFlags::ACTIVATE, W::ACTIVATE),
    ] {
        if f.contains(bit) {
            out |= flag;
        }
    }
    out
}

fn to_frame_flags(f: FrameFlags) -> motion_types::FrameFlags {
    use motion_types::FrameFlags as W;
    let mut out = W::empty();
    for (bit, flag) in [
        (FrameFlags::FIRST_PERSON, W::FIRST_PERSON),
        (FrameFlags::IN_COMBAT, W::IN_COMBAT),
        (FrameFlags::SUSPENDED, W::SUSPENDED),
        (FrameFlags::RAGDOLLED, W::RAGDOLLED),
        (FrameFlags::DEAD, W::DEAD),
    ] {
        if f.contains(bit) {
            out |= flag;
        }
    }
    out
}

fn to_intent(i: &Intent) -> motion_types::Intent {
    motion_types::Intent {
        desired_velocity: to_vec3(i.desired_velocity),
        desired_facing: i.desired_facing,
        stance: match i.stance {
            Stance::Stand => motion_types::Stance::Stand,
            Stance::Sneak => motion_types::Stance::Sneak,
            Stance::Swim => motion_types::Stance::Swim,
            Stance::Airborne => motion_types::Stance::Airborne,
        },
        speed_class: match i.speed_class {
            SpeedClass::Idle => motion_types::SpeedClass::Idle,
            SpeedClass::Walk => motion_types::SpeedClass::Walk,
            SpeedClass::Run => motion_types::SpeedClass::Run,
            SpeedClass::Sprint => motion_types::SpeedClass::Sprint,
        },
        aim_target: i.aim_target.map(to_vec3),
        look_target: i.look_target.map(to_vec3),
        weapon_type: i.weapon_type.clone(),
        weapon_drawn: i.weapon_drawn,
        actions: to_action_flags(i.actions),
        path_corners: i.path_corners.iter().copied().map(to_vec3).collect(),
        analog: i.analog.map(|a| motion_types::AnalogPush {
            push: a.push,
            walk_speed: a.walk_speed,
            full_speed: a.full_speed,
        }),
    }
}

fn to_skeleton(s: &SkeletonInfo) -> motion_types::SkeletonInfo {
    motion_types::SkeletonInfo {
        skeleton_id: s.skeleton_id,
        skeleton_path: s.skeleton_path.clone(),
        names: s.names.clone(),
        parents: s.parents.clone(),
        rest: s.rest.iter().copied().map(to_pose).collect(),
        accum_root: s.accum_root,
        non_accum_root: s.non_accum_root,
    }
}

pub(super) fn to_wit_frame(f: ActorFrameIn) -> motion_types::ActorFrameIn {
    motion_types::ActorFrameIn {
        actor: f.actor,
        lod: f.lod,
        skeleton_id: f.skeleton_id,
        skeleton: f.skeleton.as_ref().map(to_skeleton),
        root: to_root(f.root),
        velocity: to_vec3(f.velocity),
        ground: to_ground(f.ground),
        intent: to_intent(&f.intent),
        speed_mult: f.speed_mult,
        flags: to_frame_flags(f.flags),
        state: f.state,
        events: f
            .events
            .into_iter()
            .rev()
            .take(phase4a::MAX_EVENTS_PER_ACTOR)
            .rev()
            .map(to_event)
            .collect(),
    }
}

fn to_event(e: phase4a::AnimEvent) -> motion_types::AnimEvent {
    use motion_types::AnimEvent as W;
    use phase4a::AnimEvent as E;
    match e {
        E::Equip(t) => W::Equip(t),
        E::Unequip => W::Unequip,
        E::Fire => W::Fire,
        E::ReloadStart(s) => W::ReloadStart(s),
        E::MeleeStart => W::MeleeStart,
        E::Jump => W::Jump,
        E::Land(v) => W::Land(v),
        E::SneakOn => W::SneakOn,
        E::SneakOff => W::SneakOff,
        E::HitTaken(h) => W::HitTaken(motion_types::HitInfo {
            point: to_vec3(h.point),
            direction: to_vec3(h.direction),
            force: h.force,
            body_part: h.body_part,
            weapon_type: h.weapon_type,
            crippled: h.crippled,
        }),
        E::LimbCrippled(l) => W::LimbCrippled(l),
        E::Death => W::Death,
        E::PoseSuspended(r) => W::PoseSuspended(match r {
            phase4a::SuspendReason::Dialogue => motion_types::SuspendReason::Dialogue,
            phase4a::SuspendReason::Dead => motion_types::SuspendReason::Dead,
            phase4a::SuspendReason::OutCold => motion_types::SuspendReason::OutCold,
            phase4a::SuspendReason::Scripted => motion_types::SuspendReason::Scripted,
            phase4a::SuspendReason::Other => motion_types::SuspendReason::Other,
        }),
        E::PoseResumed => W::PoseResumed,
    }
}

pub(super) fn from_wit_motion_out(m: motion_types::MotionOut) -> MotionOut {
    MotionOut {
        actor: m.actor,
        state: m.state,
        displacement: from_vec3(m.displacement),
        facing: m.facing,
        pass_through: m.pass_through,
        view: m.view.map(|v| [v.drop, v.roll]),
    }
}

pub(super) fn to_wit_post(p: ActorPost) -> motion_types::ActorPost {
    motion_types::ActorPost {
        actor: p.actor,
        skeleton_id: p.skeleton_id,
        actual_displacement: to_vec3(p.actual_displacement),
        root: to_root(p.root),
        ground: to_ground(p.ground),
        vanilla_pose: p
            .vanilla_pose
            .map(|pose| pose.into_iter().map(to_pose).collect()),
    }
}

pub(super) fn from_wit_pose_out(p: motion_types::PoseOut) -> (u32, Vec<BonePose>, Vec<u64>) {
    (p.actor, p.pose.into_iter().map(from_pose).collect(), p.mask)
}

// ---------------------------------------------------------------------------
// Cut 4A (Pillars 1–3): radio-audio, combat-vats, camera-cinematic,
// world-destruct, events-v04
// ---------------------------------------------------------------------------

const MAX_RADIO_STATIONS_PER_MOD: usize = 8;
const MAX_MUSIC_STEMS_PER_MOD: usize = 8;
const MAX_VATS_PARTS_PER_MOD: usize = 64;
const MAX_CUTSCENES_PER_MOD: usize = 8;
const MAX_DESTRUCTIBLES_PER_MOD: usize = 256;

fn wit_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn to_wit_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_wit_body_visibility(
    v: crate::runtime::v031::input_camera_ext::BodyVisibility,
) -> crate::phase2b::BodyVisibility {
    use crate::runtime::v031::input_camera_ext::BodyVisibility as W;
    match v {
        W::Inherit => crate::phase2b::BodyVisibility::Inherit,
        W::HideThirdPerson => crate::phase2b::BodyVisibility::HideThirdPerson,
        W::HideAll => crate::phase2b::BodyVisibility::HideAll,
    }
}

fn to_wit_cutscene_state(s: phase4b::CutsceneState) -> camera_cinematic::CutsceneState {
    match s {
        phase4b::CutsceneState::Playing => camera_cinematic::CutsceneState::Playing,
        phase4b::CutsceneState::Completed => camera_cinematic::CutsceneState::Completed,
        phase4b::CutsceneState::Skipped => camera_cinematic::CutsceneState::Skipped,
        phase4b::CutsceneState::Cancelled => camera_cinematic::CutsceneState::Cancelled,
    }
}

fn from_wit_event_kind_v04(kind: events_v04::EventV04Kind) -> phase4b::EventV04Kind {
    match kind {
        events_v04::EventV04Kind::RadioTrackFinished => phase4b::EventV04Kind::RadioTrackFinished,
        events_v04::EventV04Kind::RadioQuestNews => phase4b::EventV04Kind::RadioQuestNews,
        events_v04::EventV04Kind::VatsPartHit => phase4b::EventV04Kind::VatsPartHit,
        events_v04::EventV04Kind::VatsPartDestroyed => phase4b::EventV04Kind::VatsPartDestroyed,
        events_v04::EventV04Kind::CutsceneFinished => phase4b::EventV04Kind::CutsceneFinished,
        events_v04::EventV04Kind::PropStageChanged => phase4b::EventV04Kind::PropStageChanged,
        events_v04::EventV04Kind::PropFractured => phase4b::EventV04Kind::PropFractured,
        events_v04::EventV04Kind::NetHttpResponse => phase4b::EventV04Kind::NetHttpResponse,
        events_v04::EventV04Kind::NetWsMessage => phase4b::EventV04Kind::NetWsMessage,
        events_v04::EventV04Kind::NetWsClosed => phase4b::EventV04Kind::NetWsClosed,
        events_v04::EventV04Kind::DialogueChoice => phase4b::EventV04Kind::DialogueChoice,
        events_v04::EventV04Kind::DialogueClosed => phase4b::EventV04Kind::DialogueClosed,
    }
}

pub(super) fn to_wit_event_v04(event: &phase4b::EventV04) -> events_v04::EventV04 {
    match event {
        phase4b::EventV04::RadioTrackFinished {
            station,
            station_key,
            track_id,
            ..
        } => events_v04::EventV04::RadioTrackFinished(events_v04::RadioTrackEvent {
            station: station.get(),
            station_key: station_key.clone(),
            track_id: track_id.clone(),
        }),
        phase4b::EventV04::RadioQuestNews {
            station,
            station_key,
            quest,
            stage,
            ..
        } => events_v04::EventV04::RadioQuestNews(events_v04::RadioQuestNewsEvent {
            station: station.get(),
            station_key: station_key.clone(),
            quest: *quest,
            stage: *stage,
        }),
        phase4b::EventV04::VatsPartHit {
            part,
            part_id,
            damage,
            remaining_hp,
            destroyed,
            ..
        } => events_v04::EventV04::VatsPartHit(events_v04::VatsPartHitEvent {
            part: part.get(),
            part_id: part_id.clone(),
            damage: *damage,
            remaining_hp: *remaining_hp,
            destroyed: *destroyed,
        }),
        phase4b::EventV04::VatsPartDestroyed {
            part,
            part_id,
            damage,
            remaining_hp,
            destroyed,
            ..
        } => events_v04::EventV04::VatsPartDestroyed(events_v04::VatsPartHitEvent {
            part: part.get(),
            part_id: part_id.clone(),
            damage: *damage,
            remaining_hp: *remaining_hp,
            destroyed: *destroyed,
        }),
        phase4b::EventV04::CutsceneFinished {
            cutscene,
            key,
            state,
            ..
        } => events_v04::EventV04::CutsceneFinished(events_v04::CutsceneFinishedEvent {
            cutscene: cutscene.get(),
            key: key.clone(),
            state: to_wit_cutscene_state(*state),
        }),
        phase4b::EventV04::PropStageChanged {
            handle,
            stage_index,
            remaining_hp,
            breached,
            impact_point,
            ..
        } => events_v04::EventV04::PropStageChanged(events_v04::PropFractureEvent {
            handle: handle.get(),
            stage_index: *stage_index,
            remaining_hp: *remaining_hp,
            breached: *breached,
            impact_point: to_wit_vec3(*impact_point),
        }),
        phase4b::EventV04::PropFractured {
            handle,
            stage_index,
            remaining_hp,
            breached,
            impact_point,
            ..
        } => events_v04::EventV04::PropFractured(events_v04::PropFractureEvent {
            handle: handle.get(),
            stage_index: *stage_index,
            remaining_hp: *remaining_hp,
            breached: *breached,
            impact_point: to_wit_vec3(*impact_point),
        }),
        phase4b::EventV04::NetHttpResponse {
            ticket,
            status,
            headers,
            body,
            error,
            ..
        } => events_v04::EventV04::NetHttpResponse(events_v04::NetHttpResponseEvent {
            ticket: *ticket,
            status: *status,
            headers: headers.clone(),
            body: body.clone(),
            error: error.clone(),
        }),
        phase4b::EventV04::NetWsMessage {
            handle, payload, ..
        } => events_v04::EventV04::NetWsMessage(events_v04::NetWsMessageEvent {
            handle: handle.get(),
            payload: match payload {
                phase4b::NetWsPayload::Text(t) => events_v04::NetWsPayload::Text(t.clone()),
                phase4b::NetWsPayload::Binary(b) => events_v04::NetWsPayload::Binary(b.clone()),
            },
        }),
        phase4b::EventV04::NetWsClosed {
            handle,
            code,
            reason,
            ..
        } => events_v04::EventV04::NetWsClosed(events_v04::NetWsClosedEvent {
            handle: handle.get(),
            code: *code,
            reason: reason.clone(),
        }),
        phase4b::EventV04::DialogueChoice {
            scene, choice_id, ..
        } => events_v04::EventV04::DialogueChoice(events_v04::DialogueChoiceEvent {
            scene: scene.get(),
            choice_id: choice_id.clone(),
        }),
        phase4b::EventV04::DialogueClosed { scene, reason, .. } => {
            events_v04::EventV04::DialogueClosed(events_v04::DialogueClosedEvent {
                scene: scene.get(),
                reason: match reason {
                    phase4b::DialogueCloseReason::ChoiceClosed => {
                        events_v04::DialogueCloseReason::ChoiceClosed
                    }
                    phase4b::DialogueCloseReason::ModClosed => {
                        events_v04::DialogueCloseReason::ModClosed
                    }
                    phase4b::DialogueCloseReason::Escaped => {
                        events_v04::DialogueCloseReason::Escaped
                    }
                    phase4b::DialogueCloseReason::OwnerRetired => {
                        events_v04::DialogueCloseReason::OwnerRetired
                    }
                    phase4b::DialogueCloseReason::Interrupted => {
                        events_v04::DialogueCloseReason::Interrupted
                    }
                },
            })
        }
    }
}

impl Data {
    fn phase4b_host(&self) -> Result<std::sync::Arc<dyn phase4b::Phase4bHost>, types::Error> {
        let state = self.scope.state();
        Ok(state
            .phase4b()
            .unwrap_or_else(|| std::sync::Arc::new(phase4b::NullPhase4bHost)))
    }

    fn alloc_phase4b_handle(
        &self,
        kind: HandleKind,
        quota: usize,
    ) -> Result<HandleToken, types::Error> {
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().owner_kind_backends(&owner, kind).len() >= quota {
            return Err(failed(format!(
                "{} quota exceeded (max {quota} per mod)",
                kind.name()
            )));
        }
        state
            .insert_handle(
                &owner,
                OwnedResource::new(kind, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)
    }

    fn check_phase4b_handle(&self, raw: u64, kind: HandleKind) -> Result<HandleToken, types::Error> {
        let token = HandleToken::new(raw)
            .ok_or_else(|| invalid_arg(format!("invalid {} handle", kind.name())))?;
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().get(&self.scope.owner, token, kind).is_err() {
            return Err(gameplay::error(
                ErrorCode::NotFound,
                format!("{} handle {raw} not owned by this mod", kind.name()),
            ));
        }
        Ok(token)
    }

    fn release_phase4b_handle(
        &self,
        raw: u64,
        kind: HandleKind,
    ) -> Result<Option<HandleToken>, types::Error> {
        let Some(token) = HandleToken::new(raw) else {
            return Ok(None);
        };
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().get(&self.scope.owner, token, kind).is_err() {
            return Ok(None);
        }
        state
            .release_handle(&self.scope.owner, token, kind)
            .map_err(handle_error)?;
        Ok(Some(token))
    }
}

impl radio_audio::Host for Data {
    fn register_radio_station(
        &mut self,
        spec: radio_audio::RadioStationSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let spec = phase4b::RadioStationSpec {
            key: spec.key,
            name: spec.name,
            transmitter: spec.transmitter.map(|tx| phase4b::RadioTransmitter {
                world_id: tx.world_id,
                position: wit_vec3(tx.position),
                radius: tx.radius,
                static_falloff: tx.static_falloff,
            }),
            tracks: spec
                .tracks
                .into_iter()
                .map(|t| phase4b::RadioTrack {
                    id: t.id,
                    asset: t.asset,
                    title: t.title,
                    artist: t.artist,
                    duration_secs: t.duration_secs,
                })
                .collect(),
            shuffle: spec.shuffle,
            loop_playlist: spec.loop_playlist,
            initial_enabled: spec.initial_enabled,
        };
        phase4b::validate_radio_station(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::RadioStation, MAX_RADIO_STATIONS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterRadioStation {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::RadioStation);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_radio_station(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::RadioStation)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterRadioStation {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn queue_radio_dj_line(
        &mut self,
        station: u64,
        asset: String,
        subtitle: Option<String>,
        interrupt: bool,
    ) -> Result<(), types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        phase4b::validate_dj_line(&asset, subtitle.as_deref()).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(station, HandleKind::RadioStation)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::QueueRadioDjLine {
            owner: self.scope.owner.clone(),
            station: token,
            asset,
            subtitle,
            interrupt,
        })
        .map_err(failed)
    }

    fn set_music_stems(
        &mut self,
        spec: radio_audio::MusicStemsSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let spec = phase4b::MusicStemsSpec {
            key: spec.key,
            stems: spec
                .stems
                .into_iter()
                .map(|s| phase4b::MusicStem {
                    name: s.name,
                    asset: s.asset,
                    weight: s.weight,
                })
                .collect(),
            crossfade_ms: spec.crossfade_ms,
            volume: spec.volume,
        };
        phase4b::validate_music_stems(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::MusicStems, MAX_MUSIC_STEMS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::SetMusicStems {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::MusicStems);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn update_music_stem_weights(
        &mut self,
        handle: u64,
        weights: Vec<(String, f32)>,
        crossfade_ms: u32,
    ) -> Result<(), types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        phase4b::validate_stem_weights(&weights, crossfade_ms).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(handle, HandleKind::MusicStems)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UpdateMusicStemWeights {
            owner: self.scope.owner.clone(),
            token,
            weights,
            crossfade_ms,
        })
        .map_err(failed)
    }

    fn clear_music_stems(&mut self, handle: u64, fade_ms: u32) -> Result<bool, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        if fade_ms > 30_000 {
            return Err(invalid_arg("fade_ms must be <= 30000"));
        }
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::MusicStems)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::ClearMusicStems {
            owner: self.scope.owner.clone(),
            token,
            fade_ms,
        })
        .map_err(failed)?;
        Ok(true)
    }
}

impl combat_vats::Host for Data {
    fn register_vats_part(
        &mut self,
        target: combat_vats::VatsTarget,
        spec: combat_vats::VatsPartSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit_mutation("combat.vats")?;
        let target = match target {
            combat_vats::VatsTarget::ActorRef(r) => phase4b::VatsTarget::ActorRef(r),
            combat_vats::VatsTarget::Vehicle(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::Vehicle)?;
                phase4b::VatsTarget::Vehicle(tok)
            }
            combat_vats::VatsTarget::Rig(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::SkinnedRig)?;
                phase4b::VatsTarget::Rig(tok)
            }
        };
        let spec = phase4b::VatsPartSpec {
            part_id: spec.part_id,
            display_name: spec.display_name,
            bone_or_node: spec.bone_or_node,
            local_offset: wit_vec3(spec.local_offset),
            hit_radius: spec.hit_radius,
            hit_chance_mod: spec.hit_chance_mod,
            damage_mult: spec.damage_mult,
            max_hp: spec.max_hp,
            destructible: spec.destructible,
        };
        phase4b::validate_vats_part(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::VatsPart, MAX_VATS_PARTS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterVatsPart {
            owner: self.scope.owner.clone(),
            token,
            target,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::VatsPart);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_vats_part(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit_mutation("combat.vats")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::VatsPart)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterVatsPart {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn get_vats_part_hp(&mut self, handle: u64) -> Result<f32, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit("combat.vats")?;
        let token = self.check_phase4b_handle(handle, HandleKind::VatsPart)?;
        let host = self.phase4b_host()?;
        host.get_vats_part_hp(&self.scope.owner, token)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "VATS part not found"))
    }
}

impl camera_cinematic::Host for Data {
    fn play_cutscene(&mut self, spec: camera_cinematic::CutsceneSpec) -> Result<u64, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit_mutation("camera.cinematic")?;
        let spec = phase4b::CutsceneSpec {
            key: spec.key,
            duration_secs: spec.duration_secs,
            camera_track: spec
                .camera_track
                .into_iter()
                .map(|kf| phase4b::CameraKeyframe {
                    time_secs: kf.time_secs,
                    position: wit_vec3(kf.position),
                    look_at: wit_vec3(kf.look_at),
                    fov_deg: kf.fov_deg,
                    roll_deg: kf.roll_deg,
                })
                .collect(),
            actor_cues: spec
                .actor_cues
                .into_iter()
                .map(|c| phase4b::ActorCue {
                    time_secs: c.time_secs,
                    actor: c.actor,
                    move_to: c.move_to.map(wit_vec3),
                    anim_group: c.anim_group,
                    look_at: c.look_at.map(wit_vec3),
                })
                .collect(),
            subtitles: spec
                .subtitles
                .into_iter()
                .map(|s| phase4b::SubtitleCue {
                    time_secs: s.time_secs,
                    duration_secs: s.duration_secs,
                    speaker: s.speaker,
                    text: s.text,
                    voice_asset: s.voice_asset,
                })
                .collect(),
            letterbox: spec.letterbox,
            body_visibility: from_wit_body_visibility(spec.body_visibility),
            skippable: spec.skippable,
            lock_movement: spec.lock_movement,
            priority: spec.priority,
        };
        phase4b::validate_cutscene(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::Cutscene, MAX_CUTSCENES_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::PlayCutscene {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Cutscene);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn stop_cutscene(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit_mutation("camera.cinematic")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::Cutscene)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::StopCutscene {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn cutscene_status(
        &mut self,
        handle: u64,
    ) -> Result<camera_cinematic::CutsceneState, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit("camera.cinematic")?;
        let token = self.check_phase4b_handle(handle, HandleKind::Cutscene)?;
        let host = self.phase4b_host()?;
        host.cutscene_status(&self.scope.owner, token)
            .map(to_wit_cutscene_state)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "cutscene not found"))
    }
}

impl world_destruct::Host for Data {
    fn register_destructible(
        &mut self,
        target: world_destruct::DestructTarget,
        spec: world_destruct::DestructibleSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let target = match target {
            world_destruct::DestructTarget::WorldRef(r) => phase4b::DestructTarget::WorldRef(r),
            world_destruct::DestructTarget::PropHandle(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::MeshInstance)?;
                phase4b::DestructTarget::PropHandle(tok)
            }
        };
        let spec = phase4b::DestructibleSpec {
            max_hp: spec.max_hp,
            stages: spec
                .stages
                .into_iter()
                .map(|s| phase4b::FractureStage {
                    hp_threshold: s.hp_threshold,
                    replacement_asset: s.replacement_asset,
                    sound_asset: s.sound_asset,
                    vfx_id: s.vfx_id,
                })
                .collect(),
            debris: spec.debris.map(|d| phase4b::DebrisSpec {
                chunk_count: d.chunk_count,
                chunk_asset: d.chunk_asset,
                impulse_scale: d.impulse_scale,
                lifetime_secs: d.lifetime_secs,
            }),
            invalidate_navmesh: spec.invalidate_navmesh,
            disable_collision_on_breach: spec.disable_collision_on_breach,
        };
        phase4b::validate_destructible(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::Destructible, MAX_DESTRUCTIBLES_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterDestructible {
            owner: self.scope.owner.clone(),
            token,
            target,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Destructible);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_destructible(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::Destructible)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterDestructible {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn fracture_prop(
        &mut self,
        handle: u64,
        impact_point: types::Vec3,
        impulse: types::Vec3,
        damage: f32,
    ) -> Result<bool, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let impact_point = wit_vec3(impact_point);
        let impulse = wit_vec3(impulse);
        phase4b::validate_fracture_impulse(impact_point, impulse, damage).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(handle, HandleKind::Destructible)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::FractureProp {
            owner: self.scope.owner.clone(),
            token,
            impact_point,
            impulse,
            damage,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn get_destructible_hp(&mut self, handle: u64) -> Result<f32, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit("world.destruct")?;
        let token = self.check_phase4b_handle(handle, HandleKind::Destructible)?;
        let host = self.phase4b_host()?;
        host.get_destructible_hp(&self.scope.owner, token)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "destructible not found"))
    }
}

impl events_v04::Host for Data {
    fn subscribe_v04(&mut self, kind: events_v04::EventV04Kind) {
        if self.api < crate::ApiVersion::V04 || !self.permissions.contains("events") {
            return;
        }
        self.extensions.events_v04_mask |= from_wit_event_kind_v04(kind).bit();
    }

    fn unsubscribe_v04(&mut self, kind: events_v04::EventV04Kind) {
        if self.api < crate::ApiVersion::V04 || !self.permissions.contains("events") {
            return;
        }
        self.extensions.events_v04_mask &= !from_wit_event_kind_v04(kind).bit();
    }
}

impl Data {
    fn phase4c_procedural_host(&self) -> Result<std::sync::Arc<dyn Phase4cProceduralHost>, String> {
        self.scope
            .state()
            .phase4c_procedural()
            .ok_or_else(|| "procedural-gfx host is not attached".to_owned())
    }

    fn phase4c_bridge_host(&self) -> Result<std::sync::Arc<dyn Phase4cBridgeHost>, String> {
        self.scope
            .state()
            .phase4c_bridge()
            .ok_or_else(|| "external-bridge host is not attached".to_owned())
    }

    fn phase4c_world_host(&self) -> Result<std::sync::Arc<dyn Phase4cWorldHost>, types::Error> {
        self.scope
            .state()
            .phase4c_world()
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "world-v04 host is not attached"))
    }
}

fn from_wit_rgba8(c: procedural_gfx::Rgba8) -> phase4c_procedural::Rgba8 {
    phase4c_procedural::Rgba8 {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn from_wit_canvas_op(op: procedural_gfx::CanvasOp) -> phase4c_procedural::CanvasOp {
    match op {
        procedural_gfx::CanvasOp::Clear(c) => phase4c_procedural::CanvasOp::Clear(from_wit_rgba8(c)),
        procedural_gfx::CanvasOp::FillRect(r) => {
            phase4c_procedural::CanvasOp::FillRect(phase4c_procedural::RectOp {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                color: from_wit_rgba8(r.color),
                stroke_width: r.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::StrokeRect(r) => {
            phase4c_procedural::CanvasOp::StrokeRect(phase4c_procedural::RectOp {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                color: from_wit_rgba8(r.color),
                stroke_width: r.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::Line(l) => {
            phase4c_procedural::CanvasOp::Line(phase4c_procedural::LineOp {
                x0: l.x0,
                y0: l.y0,
                x1: l.x1,
                y1: l.y1,
                color: from_wit_rgba8(l.color),
                thickness: l.thickness,
            })
        }
        procedural_gfx::CanvasOp::FillCircle(c) => {
            phase4c_procedural::CanvasOp::FillCircle(phase4c_procedural::CircleOp {
                cx: c.cx,
                cy: c.cy,
                radius: c.radius,
                color: from_wit_rgba8(c.color),
                stroke_width: c.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::StrokeCircle(c) => {
            phase4c_procedural::CanvasOp::StrokeCircle(phase4c_procedural::CircleOp {
                cx: c.cx,
                cy: c.cy,
                radius: c.radius,
                color: from_wit_rgba8(c.color),
                stroke_width: c.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::Blit(b) => {
            phase4c_procedural::CanvasOp::Blit(phase4c_procedural::BlitOp {
                dst_x: b.dst_x,
                dst_y: b.dst_y,
                src_width: b.src_width,
                src_height: b.src_height,
                pixels: b.pixels,
            })
        }
        procedural_gfx::CanvasOp::BitmapText(t) => {
            phase4c_procedural::CanvasOp::BitmapText(phase4c_procedural::TextOp {
                x: t.x,
                y: t.y,
                text: t.text,
                color: from_wit_rgba8(t.color),
                scale: t.scale,
            })
        }
    }
}

fn from_wit_proc_mesh(spec: procedural_gfx::ProceduralMeshSpec) -> phase4c_procedural::ProceduralMeshSpec {
    phase4c_procedural::ProceduralMeshSpec {
        positions: spec.positions.into_iter().map(wit_vec3).collect(),
        normals: spec.normals.into_iter().map(wit_vec3).collect(),
        uvs: spec.uvs.into_iter().map(|v| [v.x, v.y]).collect(),
        indices: spec.indices,
        world_pos: spec.world_pos.map(wit_vec3),
        double_sided: spec.double_sided,
    }
}

impl procedural_gfx::Host for Data {
    fn create_dynamic_texture(&mut self, width: u32, height: u32) -> Result<u64, String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        phase4c_procedural::validate_texture_dims(width, height)?;
        let token = self
            .alloc_phase4b_handle(
                HandleKind::DynamicTexture,
                phase4c_procedural::MAX_DYNAMIC_TEXTURES_PER_MOD,
            )
            .map_err(|e| e.message)?;
        let host = self.phase4c_procedural_host()?;
        if let Err(err) = host.execute(Phase4cProceduralCommand::CreateDynamicTexture {
            owner: self.scope.owner.clone(),
            token,
            width,
            height,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::DynamicTexture);
            return Err(err);
        }
        Ok(token.get())
    }

    fn draw_canvas_ops(
        &mut self,
        tex: u64,
        ops: Vec<procedural_gfx::CanvasOp>,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let token = self
            .check_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?;
        let ops: Vec<_> = ops.into_iter().map(from_wit_canvas_op).collect();
        phase4c_procedural::validate_canvas_ops(&ops)?;
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DrawCanvasOps {
            owner: self.scope.owner.clone(),
            token,
            ops,
        })
    }

    fn bind_dynamic_texture(
        &mut self,
        target: procedural_gfx::TextureBindTarget,
        tex: u64,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let tex_tok = self
            .check_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?;
        let target = match target {
            procedural_gfx::TextureBindTarget::PropHandle(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::MeshInstance)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::PropHandle(tok)
            }
            procedural_gfx::TextureBindTarget::ProceduralMesh(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::ProceduralMesh)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::ProceduralMesh(tok)
            }
            procedural_gfx::TextureBindTarget::HudElement(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::HudElement)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::HudElement(tok)
            }
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::BindDynamicTexture {
            owner: self.scope.owner.clone(),
            target,
            tex: tex_tok,
        })
    }

    fn create_procedural_mesh(
        &mut self,
        spec: procedural_gfx::ProceduralMeshSpec,
    ) -> Result<u64, String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let spec = from_wit_proc_mesh(spec);
        phase4c_procedural::validate_procedural_mesh(&spec)?;
        let token = self
            .alloc_phase4b_handle(
                HandleKind::ProceduralMesh,
                phase4c_procedural::MAX_PROCEDURAL_MESHES_PER_MOD,
            )
            .map_err(|e| e.message)?;
        let host = self.phase4c_procedural_host()?;
        if let Err(err) = host.execute(Phase4cProceduralCommand::CreateProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::ProceduralMesh);
            return Err(err);
        }
        Ok(token.get())
    }

    fn update_procedural_mesh(
        &mut self,
        mesh: u64,
        spec: procedural_gfx::ProceduralMeshSpec,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let token = self
            .check_phase4b_handle(mesh, HandleKind::ProceduralMesh)
            .map_err(|e| e.message)?;
        let spec = from_wit_proc_mesh(spec);
        phase4c_procedural::validate_procedural_mesh(&spec)?;
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::UpdateProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
            spec,
        })
    }

    fn destroy_dynamic_texture(&mut self, tex: u64) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let Some(token) = self
            .release_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?
        else {
            return Err(format!("dynamic texture handle {tex} not found"));
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DestroyDynamicTexture {
            owner: self.scope.owner.clone(),
            token,
        })
    }

    fn destroy_procedural_mesh(&mut self, mesh: u64) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let Some(token) = self
            .release_phase4b_handle(mesh, HandleKind::ProceduralMesh)
            .map_err(|e| e.message)?
        else {
            return Err(format!("procedural mesh handle {mesh} not found"));
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DestroyProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
        })
    }
}

impl external_bridge::Host for Data {
    fn http_request(&mut self, req: external_bridge::HttpRequestSpec) -> Result<u64, String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        let has_localhost = self.permissions.contains("net.localhost");
        let has_http = self.permissions.contains("net.http");
        if !has_localhost && !has_http {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        if self.in_hook || self.in_shutdown || self.motion || self.visual_state.is_some() {
            return Err("external-bridge is only available on the gameplay tier outside hooks/shutdown".into());
        }
        let spec = phase4c_bridge::HttpRequestSpec {
            method: match req.method {
                external_bridge::HttpMethod::Get => phase4c_bridge::HttpMethod::Get,
                external_bridge::HttpMethod::Post => phase4c_bridge::HttpMethod::Post,
                external_bridge::HttpMethod::Put => phase4c_bridge::HttpMethod::Put,
                external_bridge::HttpMethod::Patch => phase4c_bridge::HttpMethod::Patch,
                external_bridge::HttpMethod::Delete => phase4c_bridge::HttpMethod::Delete,
                external_bridge::HttpMethod::Head => phase4c_bridge::HttpMethod::Head,
            },
            url: req.url,
            headers: req
                .headers
                .into_iter()
                .map(|h| phase4c_bridge::HttpHeader {
                    name: h.name,
                    value: h.value,
                })
                .collect(),
            body: req.body,
            timeout_ms: req.timeout_ms,
        };
        let host = self.phase4c_bridge_host()?;
        host.http_request(&self.scope.owner, has_localhost, has_http, spec)
    }

    fn ws_connect(&mut self, url: String) -> Result<u64, String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        let has_localhost = self.permissions.contains("net.localhost");
        let has_http = self.permissions.contains("net.http");
        if !has_localhost && !has_http {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        if self.in_hook || self.in_shutdown || self.motion || self.visual_state.is_some() {
            return Err("external-bridge is only available on the gameplay tier outside hooks/shutdown".into());
        }
        let token = self
            .alloc_phase4b_handle(HandleKind::WebSocket, phase4c_bridge::MAX_OPEN_WS_PER_MOD)
            .map_err(|e| e.message)?;
        let host = self.phase4c_bridge_host()?;
        if let Err(err) =
            host.ws_connect(&self.scope.owner, token, has_localhost, has_http, url)
        {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::WebSocket);
            return Err(err);
        }
        Ok(token.get())
    }

    fn ws_send(&mut self, ws: u64, msg: external_bridge::WsMessage) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        if !self.permissions.contains("net.localhost") && !self.permissions.contains("net.http") {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        let token = self
            .check_phase4b_handle(ws, HandleKind::WebSocket)
            .map_err(|e| e.message)?;
        let msg = match msg {
            external_bridge::WsMessage::Text(t) => phase4c_bridge::WsMessage::Text(t),
            external_bridge::WsMessage::Binary(b) => phase4c_bridge::WsMessage::Binary(b),
        };
        let host = self.phase4c_bridge_host()?;
        host.ws_send(&self.scope.owner, token, msg)
    }

    fn ws_close(&mut self, ws: u64) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        if !self.permissions.contains("net.localhost") && !self.permissions.contains("net.http") {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        let Some(token) = self
            .release_phase4b_handle(ws, HandleKind::WebSocket)
            .map_err(|e| e.message)?
        else {
            return Err(format!("WebSocket handle {ws} not found"));
        };
        let host = self.phase4c_bridge_host()?;
        host.ws_close(&self.scope.owner, token)
    }

    fn telemetry_broadcast(&mut self, channel: String, payload: Vec<u8>) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        self.permit_mutation("net.localhost").map_err(|e| e.message)?;
        let host = self.phase4c_bridge_host()?;
        host.telemetry_broadcast(&self.scope.owner, channel, payload)
    }
}

fn from_wit_rgb(c: crate::runtime::v02::nvforever::api0_2_0::weather_sky::Rgb) -> crate::phase2a::Rgb {
    crate::phase2a::Rgb {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

impl world_builder_v04::Host for Data {
    fn define_worldspace(
        &mut self,
        spec: world_builder_v04::WorldspaceSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::WorldspaceSpec {
            key: spec.key,
            name: spec.name,
            parent_world_key: spec.parent_world_key,
            climate: spec.climate,
            default_cell_key: spec.default_cell_key,
        };
        phase4c_world::validate_worldspace_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::Worldspace,
            phase4c_world::MAX_WORLDSPACES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::DefineWorldspace {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Worldspace);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn define_cell(&mut self, spec: world_builder_v04::CellDefSpec) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::CellDefSpec {
            world_key: spec.world_key,
            key: spec.key,
            aliases: spec.aliases,
            name: spec.name,
            grid_x: spec.grid_x,
            grid_y: spec.grid_y,
            is_interior: spec.is_interior,
            spawn_pos: [spec.spawn_pos.x, spec.spawn_pos.y, spec.spawn_pos.z],
            spawn_yaw_deg: spec.spawn_yaw_deg,
        };
        phase4c_world::validate_cell_def_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token =
            self.alloc_phase4b_handle(HandleKind::WorldCell, phase4c_world::MAX_CELLS_PER_MOD)?;
        if let Err(err) = host.execute(Phase4cWorldCommand::DefineCell {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::WorldCell);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_static_chunk(
        &mut self,
        spec: world_builder_v04::StaticChunkSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::StaticChunkSpec {
            world_key: spec.world_key,
            cell_key: spec.cell_key,
            chunk_key: spec.chunk_key,
            placement_key: spec.placement_key,
            visual_asset: spec.visual_asset,
            collision_asset: spec.collision_asset,
            position: [spec.position.x, spec.position.y, spec.position.z],
            rotation_deg: [
                spec.rotation_deg.x,
                spec.rotation_deg.y,
                spec.rotation_deg.z,
            ],
            scale: spec.scale,
            stream_radius: spec.stream_radius,
        };
        phase4c_world::validate_static_chunk_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::StaticChunk,
            phase4c_world::MAX_STATIC_CHUNKS_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterStaticChunk {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::StaticChunk);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_heightfield(
        &mut self,
        spec: world_builder_v04::HeightfieldSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::HeightfieldSpec {
            world_key: spec.world_key,
            cell_key: spec.cell_key,
            chunk_key: spec.chunk_key,
            tile_x: spec.tile_x,
            tile_y: spec.tile_y,
            cols: spec.cols,
            rows: spec.rows,
            cell_size: spec.cell_size,
            origin: [spec.origin.x, spec.origin.y, spec.origin.z],
            heights: spec.heights,
            register_collision: spec.register_collision,
        };
        phase4c_world::validate_heightfield_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::Heightfield,
            phase4c_world::MAX_HEIGHTFIELDS_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterHeightfield {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Heightfield);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_lighting_volume(
        &mut self,
        spec: world_builder_v04::LightingVolumeSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::LightingVolumeSpec {
            key: spec.key,
            shape: match spec.shape {
                world_builder_v04::LightingVolumeShape::BoxVolume => {
                    phase4c_world::LightingVolumeShape::BoxVolume
                }
                world_builder_v04::LightingVolumeShape::SphereVolume => {
                    phase4c_world::LightingVolumeShape::SphereVolume
                }
            },
            center: [spec.center.x, spec.center.y, spec.center.z],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            radius: spec.radius,
            priority: spec.priority,
            feather: spec.feather,
            ambient_color: spec.ambient_color.map(from_wit_rgb),
            ambient_intensity: spec.ambient_intensity,
            fog_color: spec.fog_color.map(from_wit_rgb),
            fog_near: spec.fog_near,
            fog_far: spec.fog_far,
            probe_tint: spec.probe_tint.map(from_wit_rgb),
            probe_intensity: spec.probe_intensity,
        };
        phase4c_world::validate_lighting_volume_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::LightingVolume,
            phase4c_world::MAX_LIGHTING_VOLUMES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterLightingVolume {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::LightingVolume);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn current_place(&mut self) -> world_builder_v04::PlaceKey {
        if self.v04_api("world-builder-v04").is_err()
            || self.check_permission("world.build").is_err()
        {
            return world_builder_v04::PlaceKey {
                mod_id: String::new(),
                world_key: String::new(),
                cell_key: String::new(),
                chunk_key: None,
            };
        }
        let place = self
            .phase4c_world_host()
            .map(|h| h.current_place())
            .unwrap_or_default();
        world_builder_v04::PlaceKey {
            mod_id: place.mod_id,
            world_key: place.world_key,
            cell_key: place.cell_key,
            chunk_key: place.chunk_key,
        }
    }
}

impl vfx_render_v04::Host for Data {
    fn spawn_static_batch(
        &mut self,
        spec: vfx_render_v04::StaticBatchSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("vfx-render-v04", "vfx.draw")?;
        let spec = phase4c_world::StaticBatchSpec {
            key: spec.key,
            asset: spec.asset,
            instances: spec
                .instances
                .into_iter()
                .map(|inst| phase4c_world::BatchInstance {
                    position: [inst.position.x, inst.position.y, inst.position.z],
                    rotation_deg: [
                        inst.rotation_deg.x,
                        inst.rotation_deg.y,
                        inst.rotation_deg.z,
                    ],
                    scale: inst.scale,
                })
                .collect(),
            cast_shadows: spec.cast_shadows,
            max_draw_distance: spec.max_draw_distance,
        };
        phase4c_world::validate_static_batch_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::StaticBatch,
            phase4c_world::MAX_STATIC_BATCHES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::SpawnStaticBatch {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::StaticBatch);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_reflection_probe(
        &mut self,
        spec: vfx_render_v04::ReflectionProbeSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("vfx-render-v04", "render.material")?;
        let spec = phase4c_world::ReflectionProbeSpec {
            key: spec.key,
            center: [spec.center.x, spec.center.y, spec.center.z],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            priority: spec.priority,
            feather: spec.feather,
            sky_tint: from_wit_rgb(spec.sky_tint),
            ground_tint: from_wit_rgb(spec.ground_tint),
            intensity: spec.intensity,
        };
        phase4c_world::validate_reflection_probe_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::ReflectionProbe,
            phase4c_world::MAX_REFLECTION_PROBES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterReflectionProbe {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::ReflectionProbe);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn texture_capabilities(&mut self) -> vfx_render_v04::TextureCaps {
        let permitted = self.permissions.contains("assets.preload")
            || self.permissions.contains("vfx.draw")
            || self.permissions.contains("render.material");
        let caps = if self.v04_api("vfx-render-v04").is_ok() && permitted {
            self.phase4c_world_host()
                .map(|h| h.texture_capabilities())
                .unwrap_or_default()
        } else {
            phase4c_world::TextureCaps::default()
        };
        vfx_render_v04::TextureCaps {
            bc7: caps.bc7,
            astc: caps.astc,
            etc2: caps.etc2,
            ktx2: caps.ktx2,
            dds: caps.dds,
            max_texture_dim: caps.max_texture_dim,
        }
    }
}

impl anim_ik_v04::Host for Data {
    fn move_rig_to_navmesh(
        &mut self,
        rig: u64,
        goal: types::Vec3,
        speed: f32,
        max_replans: u32,
    ) -> Result<bool, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        if !(goal.x.is_finite() && goal.y.is_finite() && goal.z.is_finite()) {
            return Err(invalid_arg("navmesh goal must have finite coordinates"));
        }
        if !speed.is_finite() || speed <= 0.0 || speed > 4096.0 {
            return Err(invalid_arg("rig locomotion speed must be finite in (0, 4096]"));
        }
        if max_replans > phase4c_world::MAX_RIG_REPLANS {
            return Err(invalid_arg(format!(
                "max-replans exceeds {}",
                phase4c_world::MAX_RIG_REPLANS
            )));
        }
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::MoveRigToNavmesh {
                owner: self.scope.owner.clone(),
                rig: rig_token,
                goal: [goal.x, goal.y, goal.z],
                speed,
                max_replans,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn stop_rig_locomotion(&mut self, rig: u64) -> Result<bool, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::StopRigLocomotion {
                owner: self.scope.owner.clone(),
                rig: rig_token,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn attach_rig_proxy(
        &mut self,
        rig: u64,
        spec: anim_ik_v04::RigProxySpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        if spec.vats_part {
            self.permit("combat.vats")?;
        }
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let spec = phase4c_world::RigProxySpec {
            part_id: spec.part_id,
            display_name: spec.display_name,
            joint: spec.joint,
            shape: match spec.shape {
                anim_ik_v04::ProxyShape::BoxShape => phase4c_world::ProxyShape::BoxShape,
                anim_ik_v04::ProxyShape::CapsuleShape => phase4c_world::ProxyShape::CapsuleShape,
            },
            local_offset: [
                spec.local_offset.x,
                spec.local_offset.y,
                spec.local_offset.z,
            ],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            radius: spec.radius,
            half_height: spec.half_height,
            damage_mult: spec.damage_mult,
            hit_chance_mod: spec.hit_chance_mod,
            max_hp: spec.max_hp,
            vats_part: spec.vats_part,
        };
        phase4c_world::validate_rig_proxy_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::RigHitProxy,
            phase4c_world::MAX_RIG_PROXIES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::AttachRigProxy {
            owner: self.scope.owner.clone(),
            rig: rig_token,
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::RigHitProxy);
            return Err(failed(err));
        }
        Ok(token.get())
    }
}

fn from_wit_dialogue_stage(stage: dialogue_v04::DialogueStageSpec) -> phase4c_world::DialogueStageSpec {
    phase4c_world::DialogueStageSpec {
        speaker: stage.speaker,
        lines: stage.lines,
        layout: match stage.layout {
            dialogue_v04::DialogueLayout::ListLayout => phase4c_world::DialogueLayout::List,
            dialogue_v04::DialogueLayout::WheelLayout => phase4c_world::DialogueLayout::Wheel,
        },
        choices: stage
            .choices
            .into_iter()
            .map(|c| phase4c_world::DialogueChoiceSpec {
                id: c.id,
                label: c.label,
                enabled: c.enabled,
                closes_scene: c.closes_scene,
            })
            .collect(),
        voice_asset: stage.voice_asset,
        voice_actor: stage.voice_actor,
        voice_duration_secs: stage.voice_duration_secs,
    }
}

impl dialogue_v04::Host for Data {
    fn open_dialogue_scene(
        &mut self,
        spec: dialogue_v04::DialogueSceneSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let spec = phase4c_world::DialogueSceneSpec {
            key: spec.key,
            stage: from_wit_dialogue_stage(spec.stage),
            modal_input: spec.modal_input,
            allow_escape: spec.allow_escape,
        };
        phase4c_world::validate_dialogue_scene_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::DialogueScene,
            phase4c_world::MAX_DIALOGUE_SCENES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::OpenDialogueScene {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::DialogueScene);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn set_dialogue_stage(
        &mut self,
        scene: u64,
        stage: dialogue_v04::DialogueStageSpec,
    ) -> Result<bool, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let scene_token = self.check_phase4b_handle(scene, HandleKind::DialogueScene)?;
        let stage = from_wit_dialogue_stage(stage);
        phase4c_world::validate_dialogue_stage_spec(&stage).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::SetDialogueStage {
                owner: self.scope.owner.clone(),
                scene: scene_token,
                stage,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn close_dialogue_scene(&mut self, scene: u64) -> Result<bool, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let Some(scene_token) = self.release_phase4b_handle(scene, HandleKind::DialogueScene)?
        else {
            return Ok(false);
        };
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::CloseDialogueScene {
                owner: self.scope.owner.clone(),
                scene: scene_token,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_convert_bit_for_bit() {
        let f = to_action_flags(ActionFlags(ActionFlags::JUMP | ActionFlags::ACTIVATE));
        assert!(f.contains(motion_types::ActionFlags::JUMP));
        assert!(f.contains(motion_types::ActionFlags::ACTIVATE));
        assert!(!f.contains(motion_types::ActionFlags::FIRE));
        let f = to_frame_flags(FrameFlags(FrameFlags::DEAD));
        assert_eq!(f, motion_types::FrameFlags::DEAD);
    }

    #[test]
    fn frames_round_trip_their_values() {
        let frame = ActorFrameIn {
            actor: 0x14,
            lod: 1,
            state: vec![1, 2, 3],
            skeleton_id: 9,
            skeleton: Some(SkeletonInfo {
                skeleton_id: 9,
                names: vec!["Bip01".into()],
                parents: vec![-1],
                rest: vec![BonePose::IDENTITY],
                ..Default::default()
            }),
            ..Default::default()
        };
        let wit = to_wit_frame(frame);
        assert_eq!(wit.actor, 0x14);
        assert_eq!(wit.state, [1, 2, 3]);
        let skel = wit.skeleton.unwrap();
        assert_eq!(skel.parents, [-1]);
        assert_eq!(skel.rest[0].rot.w, 1.0);
        let (actor, pose, mask) = from_wit_pose_out(motion_types::PoseOut {
            actor: 0x14,
            pose: vec![to_pose(BonePose::IDENTITY)],
            mask: vec![1],
        });
        assert_eq!(
            (actor, pose, mask),
            (0x14, vec![BonePose::IDENTITY], vec![1])
        );
    }
}
