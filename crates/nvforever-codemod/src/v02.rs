// SPDX-License-Identifier: MIT OR Apache-2.0
//! Opt-in guest API for `codemod.toml` manifests with `api = "0.2"`.
//!
//! API 0.2 keeps every 0.1 interface, type and callback unchanged and adds
//! `modifier-types` and `mod-scope`. Use [`CodeModV02`] with
//! [`export_codemod_v02!`](crate::export_codemod_v02) instead of the 0.1
//! [`CodeMod`](crate::CodeMod) trait and macro. The 0.1 types (`Value`,
//! `Event`, `CallCtx`, hook codecs) are shared by both API versions.

#[doc(hidden)]
#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit-v02",
        world: "rust-sdk-v02",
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
        },
    });
}

pub use bindings::nvforever::api0_2_0::{
    ai_patrols, animations, audio_3d, combat_pipeline, content, dialogue_audio, events_v02,
    hud_overlay, input_camera, mod_scope, modifier_types, physics_movement, quests_world,
    rpg_economy, spatial_query, status_effects, vehicles, vfx_render, weather_sky,
};
pub use modifier_types::{BlendMode, HandleKind, LayerSpec, OwnedHandle};
pub use weather_sky::{PrecipitationKind, PrecipitationSpec, Rgb, WeatherLayerPatch, WeatherState};
pub use vfx_render::{
    BeamAnchor, BeamSpec, DecalSpec, LightKind, LightSpec, MeshInstanceSpec, ParticleEmitterSpec,
    PostProcessPatch, VfxAnchor,
};
pub use audio_3d::{MusicLayerSpec, SoundSource};
pub use physics_movement::{FalloffMode, GroundState, LedgeHit, SweepHit, SwingMode};
pub use input_camera::{AxisKind, CameraLayerPatch};
pub use spatial_query::RayHit;
pub use events_v02::{
    CraftInfo, CraftOutput, CrosshairTargetInfo, CustomActivateInfo, EffectEndInfo,
    EffectEndReason, EffectTickInfo, EventKindV02, EventV02, FootstepInfo, HackInfo,
    InputActionInfo, JumpInfo, LockpickInfo, MovementTickInfo, ProjectileHitInfo,
    RadialSelectInfo, ReloadInfo, TerminalChoiceInfo, VehicleAiArrivedInfo, VehicleImpactInfo,
    VehicleJointBrokenInfo, WeaponFireInfo, WeatherTickInfo,
};
pub use hud_overlay::{
    HudBarSpec, HudIconSpec, HudRectSpec, HudTextSpec, RadialEntry, RadialMenuSpec, Rgba,
    ScreenPoint, TextAlign,
};
pub use combat_pipeline::{
    DamageDecision, DamageKind, PreDamageEvent, ProjectileSpec, ProjectileVisual,
};
pub use content::{
    AmmoDef, ArmorDef, ConsumableDef, FactionDef, FactionDisposition, FactionRelation,
    FormLayerPatch, MiscDef, NpcDef, NpcFactionRank, NpcItem, PerkDef, RuntimeFormResult,
    SpawnRefSpec, SpawnedRefResult, WeaponDef, WorldObjectDef, WorldObjectKind,
};
pub use ai_patrols::{EncounterSpawnerSpec, MoveSpeed};
pub use dialogue_audio::{
    ActivatorTarget, DialogueCheck, DialogueChoice, DialogueChoiceEvent, DialogueResponse,
    DialogueTarget,
};
pub use quests_world::{MapMarkerSpec, ObjectiveState, ObjectiveTarget, QuestSpec};
pub use rpg_economy::{
    CraftingStation, NoteSpec, RecipeItem, RecipeSpec, TerminalEntry, TerminalSpec, VendorItem,
    VendorSpec,
};
pub use status_effects::{EffectAvMod, EffectCategory, StatusEffectSpec};
pub use vehicles::{
    AiDriveSpec, DriveKind, Quat, SeatRole, SeatSpec, VehicleControls, VehicleJointKind,
    VehicleJointSpec, VehicleJointTarget, VehicleSpec, VehicleState, VehicleTuning, WheelSpec,
    WheelState,
};

use crate::{types, CallCtx, Event, HookInput, HookOutput, Value};

/// The minor API version expected in `codemod.toml` for this module.
pub const API_VERSION: &str = "0.2";

/// Longest layer name accepted by the host, in UTF-8 bytes.
pub const MAX_LAYER_NAME_BYTES: usize = 64;

impl BlendMode {
    /// Every blend mode, in WIT declaration order.
    pub const ALL: [Self; 3] = [Self::Add, Self::Multiply, Self::Override];

    /// The WIT spelling, also used by the Lua script host.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Multiply => "multiply",
            Self::Override => "override",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

impl HandleKind {
    /// Every owned-resource kind, in WIT declaration order.
    pub const ALL: [Self; 29] = [
        Self::Light,
        Self::Beam,
        Self::Rope,
        Self::ParticleEmitter,
        Self::Decal,
        Self::MeshInstance,
        Self::Sound,
        Self::InputBinding,
        Self::Tether,
        Self::RuntimeForm,
        Self::WorldReference,
        Self::LeveledListInjection,
        Self::Animation,
        Self::AttachedProp,
        Self::AiOrder,
        Self::EncounterSpawner,
        Self::DialogueTree,
        Self::Vehicle,
        Self::HudElement,
        Self::Projectile,
        Self::ActivatorPrompt,
        Self::Quest,
        Self::MapMarker,
        Self::Recipe,
        Self::Vendor,
        Self::Note,
        Self::Terminal,
        Self::StatusEffect,
        Self::VehicleJoint,
    ];

    /// The WIT spelling, also used by the Lua script host.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Beam => "beam",
            Self::Rope => "rope",
            Self::ParticleEmitter => "particle-emitter",
            Self::Decal => "decal",
            Self::MeshInstance => "mesh-instance",
            Self::Sound => "sound",
            Self::InputBinding => "input-binding",
            Self::Tether => "tether",
            Self::RuntimeForm => "runtime-form",
            Self::WorldReference => "world-reference",
            Self::LeveledListInjection => "leveled-list-injection",
            Self::Animation => "animation",
            Self::AttachedProp => "attached-prop",
            Self::AiOrder => "ai-order",
            Self::EncounterSpawner => "encounter-spawner",
            Self::DialogueTree => "dialogue-tree",
            Self::Vehicle => "vehicle",
            Self::HudElement => "hud-element",
            Self::Projectile => "projectile",
            Self::ActivatorPrompt => "activator-prompt",
            Self::Quest => "quest",
            Self::MapMarker => "map-marker",
            Self::Recipe => "recipe",
            Self::Vendor => "vendor",
            Self::Note => "note",
            Self::Terminal => "terminal",
            Self::StatusEffect => "status-effect",
            Self::VehicleJoint => "vehicle-joint",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

impl LayerSpec {
    /// Build a layer description. The host validates the name, weight and
    /// quotas when a slice consumes the layer.
    pub fn new(name: impl Into<String>, priority: i32, weight: f32, mode: BlendMode) -> Self {
        Self {
            name: name.into(),
            priority,
            weight,
            mode,
        }
    }

    /// Whether the host's name and weight rules accept this layer.
    pub fn is_valid(&self) -> bool {
        valid_layer_name(&self.name) && self.weight.is_finite() && (0.0..=1.0).contains(&self.weight)
    }
}

/// Host layer-name rule: 1 to 64 bytes of `[A-Za-z0-9_.:-]`.
pub fn valid_layer_name(name: &str) -> bool {
    (1..=MAX_LAYER_NAME_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

impl OwnedHandle {
    /// Release this handle. Stale, foreign or mismatched handles return `not-found`.
    pub fn release(self) -> Result<(), types::Error> {
        mod_scope::release_handle(self)
    }
}

impl Rgb {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }
}

impl PrecipitationKind {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Rain,
        Self::Snow,
        Self::Ash,
        Self::Sandstorm,
        Self::RadStorm,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Rain => "rain",
            Self::Snow => "snow",
            Self::Ash => "ash",
            Self::Sandstorm => "sandstorm",
            Self::RadStorm => "rad-storm",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

impl LightKind {
    pub const ALL: [Self; 2] = [Self::Point, Self::Spot];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Spot => "spot",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

#[allow(clippy::derivable_impls, reason = "struct generated by wit_bindgen")]
impl Default for WeatherLayerPatch {
    fn default() -> Self {
        Self {
            sky_zenith: None,
            sky_horizon: None,
            sky_lower: None,
            sun_color: None,
            sun_direction: None,
            ambient_color: None,
            ambient_intensity: None,
            directional_color: None,
            directional_intensity: None,
            rtgi_tint: None,
            rtgi_bounce_multiplier: None,
            fog_start: None,
            fog_end: None,
            fog_density: None,
            fog_color: None,
            cloud_speed: None,
            cloud_coverage: None,
            cloud_opacity: None,
            cloud_tint: None,
            wind_vector: None,
            wind_turbulence: None,
            precipitation: None,
        }
    }
}

#[allow(clippy::derivable_impls, reason = "struct generated by wit_bindgen")]
impl Default for PostProcessPatch {
    fn default() -> Self {
        Self {
            vignette_intensity: None,
            chromatic_aberration: None,
            radial_blur_intensity: None,
            grade_tint: None,
            saturation: None,
            contrast: None,
            night_vision_intensity: None,
        }
    }
}

#[allow(clippy::derivable_impls, reason = "struct generated by wit_bindgen")]
impl Default for CameraLayerPatch {
    fn default() -> Self {
        Self {
            local_offset: None,
            world_target: None,
            override_pos: None,
            look_at: None,
            lock_player_movement: None,
            fov_offset: None,
            fov_multiplier: None,
            roll_deg: None,
            trauma_shake: None,
            orbit_distance: None,
            pitch_min_deg: None,
            pitch_max_deg: None,
        }
    }
}

impl SwingMode {
    pub const ALL: [Self; 2] = [Self::Spring, Self::Pendulum];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Spring => "spring",
            Self::Pendulum => "pendulum",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

impl FalloffMode {
    pub const ALL: [Self; 2] = [Self::Linear, Self::Quadratic];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Quadratic => "quadratic",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

impl AxisKind {
    pub const ALL: [Self; 4] = [Self::MoveX, Self::MoveY, Self::LookX, Self::LookY];

    pub const fn name(self) -> &'static str {
        match self {
            Self::MoveX => "move-x",
            Self::MoveY => "move-y",
            Self::LookX => "look-x",
            Self::LookY => "look-y",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

impl EventKindV02 {
    pub const ALL: [Self; 20] = [
        Self::WeaponFire,
        Self::ProjectileHit,
        Self::Jump,
        Self::Reload,
        Self::Footstep,
        Self::Craft,
        Self::Lockpick,
        Self::Hack,
        Self::CrosshairTarget,
        Self::WeatherTick,
        Self::MovementTick,
        Self::InputAction,
        Self::RadialSelect,
        Self::CustomActivate,
        Self::TerminalChoice,
        Self::EffectTick,
        Self::EffectEnd,
        Self::VehicleImpact,
        Self::VehicleAiArrived,
        Self::VehicleJointBroken,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::WeaponFire => "weapon-fire",
            Self::ProjectileHit => "projectile-hit",
            Self::Jump => "jump",
            Self::Reload => "reload",
            Self::Footstep => "footstep",
            Self::Craft => "craft",
            Self::Lockpick => "lockpick",
            Self::Hack => "hack",
            Self::CrosshairTarget => "crosshair-target",
            Self::WeatherTick => "weather-tick",
            Self::MovementTick => "movement-tick",
            Self::InputAction => "input-action",
            Self::RadialSelect => "radial-select",
            Self::CustomActivate => "custom-activate",
            Self::TerminalChoice => "terminal-choice",
            Self::EffectTick => "effect-tick",
            Self::EffectEnd => "effect-end",
            Self::VehicleImpact => "vehicle-impact",
            Self::VehicleAiArrived => "vehicle-ai-arrived",
            Self::VehicleJointBroken => "vehicle-joint-broken",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Remove every layer named `name` that this mod owns in the calling tier.
/// Returns whether anything changed.
pub fn clear_layer(name: &str) -> Result<bool, types::Error> {
    mod_scope::clear_layer(name)
}

/// Release one owned handle. Stale, foreign or mismatched handles return `not-found`.
pub fn release_handle(handle: OwnedHandle) -> Result<(), types::Error> {
    mod_scope::release_handle(handle)
}

/// API 0.2 guest callbacks. Every method has a no-op default.
pub trait CodeModV02 {
    fn init() -> Result<(), String> {
        Ok(())
    }

    fn on_event(_event: Event) {}

    fn on_event_v02(_event: EventV02) {}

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

    /// Return `None` to keep the incoming value. Match the output to the input hook.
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

/// Export one API 0.2 guest entry point from a `cdylib`. Keep the invocation
/// at module scope and declare `api = "0.2"` in `codemod.toml`.
#[macro_export]
macro_rules! export_codemod_v02 {
    ($guest:ty) => {
        struct NvForeverCodeModGuestV02;

        impl $crate::v02::bindings::Guest for NvForeverCodeModGuestV02 {
            fn init() -> Result<(), String> {
                <$guest as $crate::v02::CodeModV02>::init()
            }
            fn on_event(event: $crate::Event) {
                <$guest as $crate::v02::CodeModV02>::on_event(event);
            }
            fn on_event_v02(event: $crate::v02::EventV02) {
                <$guest as $crate::v02::CodeModV02>::on_event_v02(event);
            }
            fn on_pre_damage(
                event: $crate::v02::PreDamageEvent,
            ) -> $crate::v02::DamageDecision {
                <$guest as $crate::v02::CodeModV02>::on_pre_damage(event)
            }
            fn on_dialogue_choice(
                event: $crate::v02::DialogueChoiceEvent,
            ) -> $crate::v02::DialogueResponse {
                <$guest as $crate::v02::CodeModV02>::on_dialogue_choice(event)
            }
            fn call_function(
                id: u32,
                args: Vec<$crate::Value>,
                ctx: $crate::CallCtx,
            ) -> Result<$crate::Value, String> {
                <$guest as $crate::v02::CodeModV02>::call_function(id, &args, &ctx)
            }
            fn on_hook(hook: $crate::Hook, bytes: Vec<u8>) -> Vec<u8> {
                $crate::HookInput::decode(hook, &bytes)
                    .and_then(<$guest as $crate::v02::CodeModV02>::on_hook)
                    .and_then(|output| output.encode_for(hook))
                    .map_or_else(Vec::new, |bytes| bytes.to_vec())
            }
            fn on_visual_tick(dt: f32) {
                <$guest as $crate::v02::CodeModV02>::on_visual_tick(dt);
            }
            fn on_config_changed(key: String) {
                <$guest as $crate::v02::CodeModV02>::on_config_changed(&key);
            }
            fn on_shutdown() {
                <$guest as $crate::v02::CodeModV02>::on_shutdown();
            }
        }

        $crate::v02::bindings::export!(NvForeverCodeModGuestV02 with_types_in $crate::v02::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_in_wit_order() {
        assert_eq!(HandleKind::ALL.map(HandleKind::name), [
            "light", "beam", "rope", "particle-emitter", "decal", "mesh-instance",
            "sound", "input-binding", "tether", "runtime-form", "world-reference",
            "leveled-list-injection", "animation", "attached-prop", "ai-order",
            "encounter-spawner", "dialogue-tree", "vehicle", "hud-element", "projectile",
            "activator-prompt", "quest", "map-marker", "recipe", "vendor", "note",
            "terminal", "status-effect", "vehicle-joint",
        ]);
        for kind in HandleKind::ALL {
            assert_eq!(HandleKind::from_name(kind.name()), Some(kind));
        }
        for mode in BlendMode::ALL {
            assert_eq!(BlendMode::from_name(mode.name()), Some(mode));
        }
        assert_eq!(HandleKind::from_name("Light"), None);
    }

    #[test]
    fn layer_spec_validation_matches_host_rules() {
        assert!(LayerSpec::new("dust-storm", 0, 1.0, BlendMode::Add).is_valid());
        assert!(!LayerSpec::new("", 0, 1.0, BlendMode::Add).is_valid());
        assert!(!LayerSpec::new("bad name", 0, 1.0, BlendMode::Add).is_valid());
        assert!(!LayerSpec::new("x".repeat(65), 0, 1.0, BlendMode::Add).is_valid());
        assert!(!LayerSpec::new("ok", 0, 1.5, BlendMode::Add).is_valid());
        assert!(!LayerSpec::new("ok", 0, f32::NAN, BlendMode::Add).is_valid());
    }

    #[test]
    fn sdk_versions_stay_distinct() {
        assert_eq!(API_VERSION, "0.2");
        assert_eq!(crate::API_VERSION, "0.1");
    }
}
