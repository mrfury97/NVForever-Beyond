// SPDX-License-Identifier: MIT OR Apache-2.0
//! Opt-in guest API for `codemod.toml` manifests with `api = "0.3.1"`.
//!
//! API 0.3.1 keeps every 0.1, 0.2, and 0.3 interface, type, and callback
//! unchanged and adds `input-camera-ext`, `world-builder-ext`, `assets`, and
//! `events-v031`. Use [`CodeModV031`] with
//! [`export_codemod_v031!`](crate::export_codemod_v031).

#[doc(hidden)]
#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit-v031",
        world: "rust-sdk-v031",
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
        },
    });
}

pub use bindings::nvforever::api0_3_1::{
    anim_ik_ext, assets, audio_3d_ext, audio_live, events_v031, input_camera_ext, render_ext, actor_query, spatial_query_ext,
    world_builder_ext, world_sim_ext,
};
pub use assets::{
    AssetBudgetSnapshot, AssetKind, AssetRequest, AssetState, AssetTicket, FailureReason,
};
pub use audio_3d_ext::{InitialAudioDecision, PlaySoundOptions, SoundSourceEx};
pub use audio_live::{
    AudioDecision, CategoryAudioRule, ListenerInfo, SoundId, SoundInfo, SoundStartItem,
};
pub use events_v031::{ExtensionEvent, ExtensionEventKind};
pub use input_camera_ext::BodyVisibility;
pub use spatial_query_ext::{Ray, RayFilter};
pub use world_builder_ext::{Arrival, EnvironmentKind, EnvironmentSpec, TravelState, TravelTicket};
pub use world_sim_ext::{CustomReverbZoneSpec, ReverbPresetChoice, ReverbPresetParams};

use crate::v02::{DamageDecision, DialogueChoiceEvent, DialogueResponse, EventV02, PreDamageEvent};
use crate::v03::EventV03;
use crate::{CallCtx, Event, HookInput, HookOutput, Value};

/// The minor API version expected in `codemod.toml` for this module.
pub const API_VERSION: &str = "0.3.1";

pub trait CodeModV031 {
    fn init() -> Result<(), String> {
        Ok(())
    }

    fn on_event(_event: Event) {}

    fn on_event_v02(_event: EventV02) {}

    fn on_event_v03(_event: EventV03) {}

    fn on_pipboy_input(_action: String) {}
    fn on_event_v031(_event: ExtensionEvent) {}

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

    fn on_sounds_start(items: Vec<SoundStartItem>) -> Vec<AudioDecision> {
        items.into_iter().map(|item| item.built_in).collect()
    }

    fn on_audio_tick(_dt: f32) {}

    fn on_sounds_stop(_ids: Vec<SoundId>) {}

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
}

/// Export one API 0.3.1 guest entry point from a `cdylib`. Keep the invocation
/// at module scope and declare `api = "0.3.1"` in `codemod.toml`.
#[macro_export]
macro_rules! export_codemod_v031 {
    ($guest:ty) => {
        struct NvForeverCodeModGuestV031;

        impl $crate::v031::bindings::Guest for NvForeverCodeModGuestV031 {
            fn init() -> Result<(), String> {
                <$guest as $crate::v031::CodeModV031>::init()
            }
            fn on_event(event: $crate::Event) {
                <$guest as $crate::v031::CodeModV031>::on_event(event);
            }
            fn on_event_v02(event: $crate::v02::EventV02) {
                <$guest as $crate::v031::CodeModV031>::on_event_v02(event);
            }
            fn on_event_v03(event: $crate::v03::EventV03) {
                <$guest as $crate::v031::CodeModV031>::on_event_v03(event);
            }
            fn on_pipboy_input(action: String) {
                <$guest as $crate::v031::CodeModV031>::on_pipboy_input(action);
            }
            fn on_event_v031(event: $crate::v031::ExtensionEvent) {
                <$guest as $crate::v031::CodeModV031>::on_event_v031(event);
            }
            fn on_interop_call(
                caller_mod_id: String,
                fn_name: String,
                payload: Vec<u8>,
            ) -> Result<Vec<u8>, $crate::types::Error> {
                <$guest as $crate::v031::CodeModV031>::on_interop_call(
                    &caller_mod_id,
                    &fn_name,
                    &payload,
                )
            }
            fn on_pre_damage(
                event: $crate::v02::PreDamageEvent,
            ) -> $crate::v02::DamageDecision {
                <$guest as $crate::v031::CodeModV031>::on_pre_damage(event)
            }
            fn on_dialogue_choice(
                event: $crate::v02::DialogueChoiceEvent,
            ) -> $crate::v02::DialogueResponse {
                <$guest as $crate::v031::CodeModV031>::on_dialogue_choice(event)
            }
            fn call_function(
                id: u32,
                args: Vec<$crate::Value>,
                ctx: $crate::CallCtx,
            ) -> Result<$crate::Value, String> {
                <$guest as $crate::v031::CodeModV031>::call_function(id, &args, &ctx)
            }
            fn on_hook(hook: $crate::Hook, bytes: Vec<u8>) -> Vec<u8> {
                $crate::HookInput::decode(hook, &bytes)
                    .and_then(<$guest as $crate::v031::CodeModV031>::on_hook)
                    .and_then(|output| output.encode_for(hook))
                    .map_or_else(Vec::new, |bytes| bytes.to_vec())
            }
            fn on_visual_tick(dt: f32) {
                <$guest as $crate::v031::CodeModV031>::on_visual_tick(dt);
            }
            fn on_sounds_start(
                items: Vec<$crate::v031::SoundStartItem>,
            ) -> Vec<$crate::v031::AudioDecision> {
                <$guest as $crate::v031::CodeModV031>::on_sounds_start(items)
            }
            fn on_audio_tick(dt: f32) {
                <$guest as $crate::v031::CodeModV031>::on_audio_tick(dt);
            }
            fn on_sounds_stop(ids: Vec<$crate::v031::SoundId>) {
                <$guest as $crate::v031::CodeModV031>::on_sounds_stop(ids);
            }
            fn on_config_changed(key: String) {
                <$guest as $crate::v031::CodeModV031>::on_config_changed(&key);
            }
            fn on_shutdown() {
                <$guest as $crate::v031::CodeModV031>::on_shutdown();
            }
        }

        $crate::v031::bindings::export!(NvForeverCodeModGuestV031 with_types_in $crate::v031::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v031_api_version_constant() {
        assert_eq!(API_VERSION, "0.3.1");
    }
}
