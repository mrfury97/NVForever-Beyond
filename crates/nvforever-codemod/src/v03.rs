// SPDX-License-Identifier: MIT OR Apache-2.0
//! Opt-in guest API for `codemod.toml` manifests with `api = "0.3"`.
//!
//! API 0.3 keeps every 0.1 and 0.2 interface, type and callback unchanged and
//! adds Pillar 1 `coop-net` (`net.sync`) and `events-v03` (`events`). Use
//! [`CodeModV03`] with [`export_codemod_v03!`](crate::export_codemod_v03)
//! instead of the 0.1/0.2 traits and macros.

#[doc(hidden)]
#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit-v03",
        world: "rust-sdk-v03",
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
        },
    });
}

pub use bindings::nvforever::api0_3_0::{
    anim_ik, coop_net, events_v03, mod_interop, pad_input, player_facing, render_fx, ui_menus, visual_share,
    world_builder, world_sim,
};
pub use pad_input::{PadAxisKind, PadStick, StickSample};
pub use coop_net::{
    LobbyStatus, ModSyncEntry, ModSyncStatus, NetHandleKind, OwnedHandle as NetOwnedHandle,
    PeerInfo, ReplicatedEntityKind, ReplicatedEntitySpec, ReplicatedEntityState,
};
pub use events_v03::{
    EventKindV03, EventV03, InteropTopicEvent, NetMessageInfo, PeerJoinedInfo, PeerLeftInfo,
    PortalTraversedInfo, ReplicatedEntityUpdatedInfo, ReplicatedStateChangedInfo,
};
pub use mod_interop::{ExportedFnInfo, LoadedModInfo};
pub use world_builder::{
    DoorPortalSpec, InteriorCellSpec, NavmeshQuad, NavmeshRegionSpec,
    OwnedHandle as WorldOwnedHandle, SpawnPoint, TerrainBrushKind, TerrainSculptSpec,
    WorldHandleKind,
};
pub use render_fx::{
    HudRttSpec, MaterialOverrideSpec, MaterialTarget, OwnedHandle as RenderFxOwnedHandle,
    PostShaderSpec, RenderCameraSpec, RenderFxHandleKind,
};
pub use anim_ik::{
    ActiveRagdollSpec, AnimIkHandleKind, IkLimb, IkSolver, IkSubject, IkTargetSpec,
    OwnedHandle as AnimIkOwnedHandle, RagdollBoneGroup, SkinnedRigSpec,
};
pub use ui_menus::{
    OwnedHandle as UiMenuOwnedHandle, UiButtonSpec, UiGridSlot, UiHandleKind,
    UiInventoryGridSpec, UiLabelSpec, UiLayoutMode, UiListItem, UiMenuEvent, UiMenuEventKind,
    UiPanelSpec, UiPreview3dSpec, UiPreviewAngles, UiScrollListSpec, UiSliderSpec, UiTabsSpec,
    UiTextInputSpec, UiToggleSpec, UiWidgetKind, UiWidgetSpec, UiWidgetValue,
};
pub use world_sim::{
    ActiveReverbInfo, OwnedHandle as WorldSimOwnedHandle, ReverbPreset, ReverbZoneShape,
    ReverbZoneSpec, SimAgentEvent, SimAgentKind, SimAgentSnapshot, SimAgentSpec, SimAgentState,
    WorldSimHandleKind,
};

use crate::v02::{DamageDecision, DialogueChoiceEvent, DialogueResponse, EventV02, PreDamageEvent};
use crate::{CallCtx, Event, HookInput, HookOutput, Value};

/// The minor API version expected in `codemod.toml` for this module.
pub const API_VERSION: &str = "0.3";

impl ReplicatedEntityKind {
    pub const ALL: [Self; 5] = [
        Self::Weather,
        Self::Quest,
        Self::Vehicle,
        Self::Prop,
        Self::Custom,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Weather => "weather",
            Self::Quest => "quest",
            Self::Vehicle => "vehicle",
            Self::Prop => "prop",
            Self::Custom => "custom",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

impl TerrainBrushKind {
    pub const ALL: [Self; 4] = [Self::Raise, Self::Lower, Self::Flatten, Self::Smooth];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Flatten => "flatten",
            Self::Smooth => "smooth",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

impl ModSyncStatus {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Matching => "matching",
            Self::Missing => "missing",
            Self::VersionMismatch => "version-mismatch",
        }
    }
}

pub trait CodeModV03 {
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
}

/// Export one API 0.3 guest entry point from a `cdylib`. Keep the invocation
/// at module scope and declare `api = "0.3"` in `codemod.toml`.
#[macro_export]
macro_rules! export_codemod_v03 {
    ($guest:ty) => {
        struct NvForeverCodeModGuestV03;

        impl $crate::v03::bindings::Guest for NvForeverCodeModGuestV03 {
            fn init() -> Result<(), String> {
                <$guest as $crate::v03::CodeModV03>::init()
            }
            fn on_event(event: $crate::Event) {
                <$guest as $crate::v03::CodeModV03>::on_event(event);
            }
            fn on_event_v02(event: $crate::v02::EventV02) {
                <$guest as $crate::v03::CodeModV03>::on_event_v02(event);
            }
            fn on_event_v03(event: $crate::v03::EventV03) {
                <$guest as $crate::v03::CodeModV03>::on_event_v03(event);
            }
            fn on_interop_call(
                caller_mod_id: String,
                fn_name: String,
                payload: Vec<u8>,
            ) -> Result<Vec<u8>, $crate::types::Error> {
                <$guest as $crate::v03::CodeModV03>::on_interop_call(
                    &caller_mod_id,
                    &fn_name,
                    &payload,
                )
            }
            fn on_pre_damage(
                event: $crate::v02::PreDamageEvent,
            ) -> $crate::v02::DamageDecision {
                <$guest as $crate::v03::CodeModV03>::on_pre_damage(event)
            }
            fn on_dialogue_choice(
                event: $crate::v02::DialogueChoiceEvent,
            ) -> $crate::v02::DialogueResponse {
                <$guest as $crate::v03::CodeModV03>::on_dialogue_choice(event)
            }
            fn call_function(
                id: u32,
                args: Vec<$crate::Value>,
                ctx: $crate::CallCtx,
            ) -> Result<$crate::Value, String> {
                <$guest as $crate::v03::CodeModV03>::call_function(id, &args, &ctx)
            }
            fn on_hook(hook: $crate::Hook, bytes: Vec<u8>) -> Vec<u8> {
                $crate::HookInput::decode(hook, &bytes)
                    .and_then(<$guest as $crate::v03::CodeModV03>::on_hook)
                    .and_then(|output| output.encode_for(hook))
                    .map_or_else(Vec::new, |bytes| bytes.to_vec())
            }
            fn on_visual_tick(dt: f32) {
                <$guest as $crate::v03::CodeModV03>::on_visual_tick(dt);
            }
            fn on_config_changed(key: String) {
                <$guest as $crate::v03::CodeModV03>::on_config_changed(&key);
            }
            fn on_shutdown() {
                <$guest as $crate::v03::CodeModV03>::on_shutdown();
            }
        }

        $crate::v03::bindings::export!(NvForeverCodeModGuestV03 with_types_in $crate::v03::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v03_entity_kinds_round_trip() {
        for kind in ReplicatedEntityKind::ALL {
            assert_eq!(ReplicatedEntityKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(ReplicatedEntityKind::from_name("unknown"), None);
        assert_eq!(API_VERSION, "0.3");
    }
}
