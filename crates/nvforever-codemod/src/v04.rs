// SPDX-License-Identifier: MIT OR Apache-2.0
//! Opt-in guest API for `codemod.toml` manifests with `api = "0.4"`: the
//! character motion tier (docs/design/code-mods-0.4-animation.md).
//!
//! API 0.4 keeps every 0.1, 0.2 and 0.3 interface unchanged and adds
//! `motion-types`, `pose-control` (`anim.pose`), `movement-control`
//! (`anim.movement`) and `anim-assets`
//! (`anim.assets`). Use [`CodeModV04`] with
//! [`export_codemod_v04!`](crate::export_codemod_v04).
//!
//! A mod with `anim.pose` runs a third instance, the motion instance. Its
//! `init` runs too: check [`motion_types::in_motion_tier`] and make claims
//! only from the gameplay instance.

#[doc(hidden)]
#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit-v04",
        world: "rust-sdk-v04",
        pub_export_macro: true,
        generate_unused_types: true,
        with: {
            "nvforever:api/types@0.1.0": crate::types,
            "nvforever:api/log@0.1.0": crate::log,
            "nvforever:api/game-time@0.1.0": crate::game_time,
            "nvforever:api/random@0.1.0": crate::random,
            "nvforever:api/codemod@0.1.0": crate::codemod,
            "nvforever:api/forms@0.1.0": crate::forms,
            "nvforever:api/refs@0.1.0": crate::refs,
            "nvforever:api/actors@0.1.0": crate::actors,
            "nvforever:api/inventory@0.1.0": crate::inventory,
            "nvforever:api/quests@0.1.0": crate::quests,
            "nvforever:api/globals@0.1.0": crate::globals,
            "nvforever:api/script@0.1.0": crate::script,
            "nvforever:api/storage@0.1.0": crate::storage,
            "nvforever:api/events@0.1.0": crate::events,
            "nvforever:api/hooks@0.1.0": crate::hooks,
            "nvforever:api/config@0.1.0": crate::config,
            "nvforever:api/ui@0.1.0": crate::ui,
            "nvforever:api/visual-bones@0.1.0": crate::visual_bones,
            "nvforever:api/nif-data@0.1.0": crate::nif_data,
            "nvforever:api/world-query@0.1.0": crate::world_query,
            "nvforever:api/modifier-types@0.2.0": crate::v02::modifier_types,
            "nvforever:api/mod-scope@0.2.0": crate::v02::mod_scope,
            "nvforever:api/weather-sky@0.2.0": crate::v02::weather_sky,
            "nvforever:api/vfx-render@0.2.0": crate::v02::vfx_render,
            "nvforever:api/audio-3d@0.2.0": crate::v02::audio_3d,
            "nvforever:api/physics-movement@0.2.0": crate::v02::physics_movement,
            "nvforever:api/input-camera@0.2.0": crate::v02::input_camera,
            "nvforever:api/animations@0.2.0": crate::v02::animations,
            "nvforever:api/spatial-query@0.2.0": crate::v02::spatial_query,
            "nvforever:api/events-v02@0.2.0": crate::v02::events_v02,
            "nvforever:api/hud-overlay@0.2.0": crate::v02::hud_overlay,
            "nvforever:api/combat-pipeline@0.2.0": crate::v02::combat_pipeline,
            "nvforever:api/content@0.2.0": crate::v02::content,
            "nvforever:api/ai-patrols@0.2.0": crate::v02::ai_patrols,
            "nvforever:api/dialogue-audio@0.2.0": crate::v02::dialogue_audio,
            "nvforever:api/quests-world@0.2.0": crate::v02::quests_world,
            "nvforever:api/rpg-economy@0.2.0": crate::v02::rpg_economy,
            "nvforever:api/status-effects@0.2.0": crate::v02::status_effects,
            "nvforever:api/vehicles@0.2.0": crate::v02::vehicles,
            "nvforever:api/coop-net@0.3.0": crate::v03::coop_net,
            "nvforever:api/world-builder@0.3.0": crate::v03::world_builder,
            "nvforever:api/render-fx@0.3.0": crate::v03::render_fx,
            "nvforever:api/mod-interop@0.3.0": crate::v03::mod_interop,
            "nvforever:api/anim-ik@0.3.0": crate::v03::anim_ik,
            "nvforever:api/ui-menus@0.3.0": crate::v03::ui_menus,
            "nvforever:api/world-sim@0.3.0": crate::v03::world_sim,
            "nvforever:api/events-v03@0.3.0": crate::v03::events_v03,
            "nvforever:api/pad-input@0.3.0": crate::v03::pad_input,
            "nvforever:api/player-facing@0.3.0": crate::v03::player_facing,
            "nvforever:api/visual-share@0.3.0": crate::v03::visual_share,
            "nvforever:api/input-camera-ext@0.3.1": crate::v031::input_camera_ext,
            "nvforever:api/assets@0.3.1": crate::v031::assets,
            "nvforever:api/world-builder-ext@0.3.1": crate::v031::world_builder_ext,
            "nvforever:api/anim-ik-ext@0.3.1": crate::v031::anim_ik_ext,
            "nvforever:api/events-v031@0.3.1": crate::v031::events_v031,
            "nvforever:api/audio-3d-ext@0.3.1": crate::v031::audio_3d_ext,
            "nvforever:api/spatial-query-ext@0.3.1": crate::v031::spatial_query_ext,
            "nvforever:api/world-sim-ext@0.3.1": crate::v031::world_sim_ext,
            "nvforever:api/audio-live@0.3.1": crate::v031::audio_live,
            "nvforever:api/actor-query@0.3.1": crate::v031::actor_query,
            "nvforever:api/render-ext@0.3.1": crate::v031::render_ext,
        },
    });
}

pub use anim_events::AnimKey;
pub use bindings::nvforever::api0_4_0::{
    anim_assets, anim_events, anim_ik_v04, camera_cinematic, combat_vats, dialogue_v04,
    events_v04, external_bridge, motion_debug, motion_kernels, motion_types, movement_control,
    physical_rig, pose_control, procedural_gfx, radio_audio, vfx_render_v04, world_builder_v04,
    world_destruct,
};
pub use anim_ik_v04::{ProxyShape, RigProxySpec};
pub use camera_cinematic::{ActorCue, CameraKeyframe, CutsceneSpec, CutsceneState, SubtitleCue};
pub use combat_vats::{VatsPartSpec, VatsTarget};
pub use dialogue_v04::{
    DialogueChoiceSpec, DialogueLayout, DialogueSceneSpec, DialogueStageSpec,
};
pub use events_v04::{
    CutsceneFinishedEvent, DialogueChoiceEvent as DialogueV04ChoiceEvent, DialogueCloseReason,
    DialogueClosedEvent, EventV04, EventV04Kind, NetHttpResponseEvent, NetWsClosedEvent,
    NetWsMessageEvent, NetWsPayload, PropFractureEvent, RadioQuestNewsEvent, RadioTrackEvent,
    VatsPartHitEvent,
};
pub use external_bridge::{HttpHeader, HttpMethod, HttpRequestSpec, WsMessage};
pub use procedural_gfx::{
    BlitOp, CanvasOp, CircleOp, LineOp, ProceduralMeshSpec, RectOp, Rgba8, TextOp,
    TextureBindTarget, Vec2,
};
pub use radio_audio::{
    MusicStem, MusicStemsSpec, RadioStationSpec, RadioTrack, RadioTransmitter,
};
pub use vfx_render_v04::{BatchInstance, ReflectionProbeSpec, StaticBatchSpec, TextureCaps};
pub use world_builder_v04::{
    CellDefSpec, HeightfieldSpec, LightingVolumeShape, LightingVolumeSpec, PlaceKey,
    StaticChunkSpec, WorldspaceSpec,
};
pub use world_destruct::{DebrisSpec, DestructTarget, DestructibleSpec, FractureStage};
pub use motion_debug::Rgba;
pub use motion_kernels::{FeatureMatrix, IndexKind, RowRange};
pub use motion_types::{
    ActionFlags, ActorFrameIn, ActorPost, AnimEvent, BonePose, Foot, FrameFlags, GroundSample,
    HitInfo, Intent, MotionOut, PoseOut, RootTransform, SkeletonInfo, SpeedClass, Stance,
    SuspendReason, ViewOffset,
};
pub use movement_control::{MovementClaim, RootMotionMode};
pub use physical_rig::{BodyMode, BodyState, MotorTarget, Rig, RigLayout};
pub use pose_control::{ClaimBones, ClaimSpec, PoseClaim};

use crate::v02::{DamageDecision, DialogueChoiceEvent, DialogueResponse, EventV02, PreDamageEvent};
use crate::v03::EventV03;
use crate::v031::{AudioDecision, ExtensionEvent, SoundId, SoundStartItem};
use crate::{CallCtx, Event, HookInput, HookOutput, Value};

/// The minor API version expected in `codemod.toml` for this module.
pub const API_VERSION: &str = "0.4";

impl BonePose {
    pub const IDENTITY: Self = Self {
        rot: crate::types::Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
        pos: crate::types::Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    };
}

impl PoseOut {
    /// Write every bone in `pose` (no mask).
    pub fn full(actor: u32, pose: Vec<BonePose>) -> Self {
        Self {
            actor,
            pose,
            mask: Vec::new(),
        }
    }

    /// Write only the bones whose index is in `bones`; `pose` is dense.
    pub fn masked(actor: u32, pose: Vec<BonePose>, bones: impl IntoIterator<Item = u32>) -> Self {
        let mut mask = vec![0u64; pose.len().div_ceil(64)];
        for bone in bones {
            if let Some(word) = mask.get_mut(bone as usize / 64) {
                *word |= 1u64 << (bone % 64);
            }
        }
        Self { actor, pose, mask }
    }
}

pub trait CodeModV04 {
    fn init() -> Result<(), String> {
        Ok(())
    }

    fn on_event(_event: Event) {}

    fn on_event_v02(_event: EventV02) {}

    fn on_event_v03(_event: EventV03) {}

    fn on_interop_call(
        _caller_mod_id: &str,
        _fn_name: &str,
        _payload: &[u8],
    ) -> Result<Vec<u8>, crate::types::Error> {
        Err(crate::types::Error {
            code: crate::types::ErrorCode::NotFound,
            message: "on-interop-call not implemented".into(),
        })
    }

    fn on_pre_damage(_event: PreDamageEvent) -> DamageDecision {
        DamageDecision {
            scale: 1.0,
            flat_delta: 0.0,
            cancel: false,
            reflect_to_attacker: 0.0,
        }
    }

    fn call_function(_id: u32, _args: &[Value], _ctx: &CallCtx) -> Result<Value, String> {
        Ok(Value::None)
    }

    fn on_hook(_input: HookInput) -> Option<HookOutput> {
        None
    }

    fn on_visual_tick(_dt: f32) {}

    fn on_config_changed(_key: &str) {}

    fn on_dialogue_choice(_event: DialogueChoiceEvent) -> DialogueResponse {
        DialogueResponse {
            next_node_id: String::new(),
            text: String::new(),
            choices: Vec::new(),
            close: true,
            audio_asset: None,
            duration_secs: 0.0,
        }
    }

    fn on_shutdown() {}

    /// Motion instance, before movement: one entry per claimed actor this
    /// frame. Return the root motion and per-actor state to keep.
    fn on_motion_prepare(_dt: f32, _frames: Vec<ActorFrameIn>) -> Vec<MotionOut> {
        Vec::new()
    }

    /// Motion instance, after movement and the engine's own animation:
    /// return the poses to write.
    fn on_pose_finalize(_dt: f32, _posts: Vec<ActorPost>) -> Vec<PoseOut> {
        Vec::new()
    }

    fn on_pipboy_input(_action: &str) {}

    fn on_event_v031(_event: ExtensionEvent) {}

    fn on_sounds_start(items: Vec<SoundStartItem>) -> Vec<AudioDecision> {
        items.into_iter().map(|i| i.built_in).collect()
    }

    fn on_audio_tick(_dt: f32) {}

    fn on_sounds_stop(_ids: Vec<SoundId>) {}

    fn on_event_v04(_event: EventV04) {}
}

/// Export one API 0.4 guest entry point from a `cdylib`. Keep the invocation
/// at module scope and declare `api = "0.4"` in `codemod.toml`.
#[macro_export]
macro_rules! export_codemod_v04 {
    ($guest:ty) => {
        struct NvForeverCodeModGuestV04;

        impl $crate::v04::bindings::Guest for NvForeverCodeModGuestV04 {
            fn init() -> Result<(), String> {
                <$guest as $crate::v04::CodeModV04>::init()
            }
            fn on_event(event: $crate::Event) {
                <$guest as $crate::v04::CodeModV04>::on_event(event);
            }
            fn on_event_v02(event: $crate::v02::EventV02) {
                <$guest as $crate::v04::CodeModV04>::on_event_v02(event);
            }
            fn on_event_v03(event: $crate::v03::EventV03) {
                <$guest as $crate::v04::CodeModV04>::on_event_v03(event);
            }
            fn on_interop_call(
                caller_mod_id: String,
                fn_name: String,
                payload: Vec<u8>,
            ) -> Result<Vec<u8>, $crate::types::Error> {
                <$guest as $crate::v04::CodeModV04>::on_interop_call(
                    &caller_mod_id,
                    &fn_name,
                    &payload,
                )
            }
            fn on_pre_damage(
                event: $crate::v02::PreDamageEvent,
            ) -> $crate::v02::DamageDecision {
                <$guest as $crate::v04::CodeModV04>::on_pre_damage(event)
            }
            fn on_dialogue_choice(
                event: $crate::v02::DialogueChoiceEvent,
            ) -> $crate::v02::DialogueResponse {
                <$guest as $crate::v04::CodeModV04>::on_dialogue_choice(event)
            }
            fn call_function(
                id: u32,
                args: Vec<$crate::Value>,
                ctx: $crate::CallCtx,
            ) -> Result<$crate::Value, String> {
                <$guest as $crate::v04::CodeModV04>::call_function(id, &args, &ctx)
            }
            fn on_hook(hook: $crate::Hook, bytes: Vec<u8>) -> Vec<u8> {
                $crate::HookInput::decode(hook, &bytes)
                    .and_then(<$guest as $crate::v04::CodeModV04>::on_hook)
                    .and_then(|output| output.encode_for(hook))
                    .map_or_else(Vec::new, |bytes| bytes.to_vec())
            }
            fn on_visual_tick(dt: f32) {
                <$guest as $crate::v04::CodeModV04>::on_visual_tick(dt);
            }
            fn on_config_changed(key: String) {
                <$guest as $crate::v04::CodeModV04>::on_config_changed(&key);
            }
            fn on_shutdown() {
                <$guest as $crate::v04::CodeModV04>::on_shutdown();
            }
            fn on_motion_prepare(
                dt: f32,
                frames: Vec<$crate::v04::ActorFrameIn>,
            ) -> Vec<$crate::v04::MotionOut> {
                <$guest as $crate::v04::CodeModV04>::on_motion_prepare(dt, frames)
            }
            fn on_pose_finalize(
                dt: f32,
                posts: Vec<$crate::v04::ActorPost>,
            ) -> Vec<$crate::v04::PoseOut> {
                <$guest as $crate::v04::CodeModV04>::on_pose_finalize(dt, posts)
            }
            fn on_pipboy_input(action: String) {
                <$guest as $crate::v04::CodeModV04>::on_pipboy_input(&action);
            }
            fn on_event_v031(event: $crate::v031::ExtensionEvent) {
                <$guest as $crate::v04::CodeModV04>::on_event_v031(event);
            }
            fn on_sounds_start(
                items: Vec<$crate::v031::SoundStartItem>,
            ) -> Vec<$crate::v031::AudioDecision> {
                <$guest as $crate::v04::CodeModV04>::on_sounds_start(items)
            }
            fn on_audio_tick(dt: f32) {
                <$guest as $crate::v04::CodeModV04>::on_audio_tick(dt);
            }
            fn on_sounds_stop(ids: Vec<$crate::v031::SoundId>) {
                <$guest as $crate::v04::CodeModV04>::on_sounds_stop(ids);
            }
            fn on_event_v04(event: $crate::v04::EventV04) {
                <$guest as $crate::v04::CodeModV04>::on_event_v04(event);
            }
        }

        $crate::v04::bindings::export!(NvForeverCodeModGuestV04 with_types_in $crate::v04::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_pose_sets_bits() {
        let out = PoseOut::masked(7, vec![BonePose::IDENTITY; 70], [0, 3, 65, 200]);
        assert_eq!(out.mask, [0b1001, 0b10]);
        assert_eq!(API_VERSION, "0.4");
        assert!(PoseOut::full(7, Vec::new()).mask.is_empty());
    }
}
