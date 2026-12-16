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
        },
    });
}
pub(super) use wit_v04::nvforever::api0_4_0::{
    anim_assets, anim_events, motion_debug, motion_kernels, motion_types, movement_control,
    physical_rig, pose_control,
};
pub(super) use wit_v04::{CodeModHostV04, CodeModHostV04Pre};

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
