//! Engine-independent API 0.2 Phase 2B types, validation, and host bridge:
//! `physics-movement`, `input-camera`, `animations`, `spatial-query`, and `events-v02`.
//!
//! All guest inputs are validated before any registry mutation or engine
//! command is staged. Committed commands and scope events are delivered in
//! exact chronological order to [`Phase2bHost`] on transaction commit, and
//! rolled back on trap or error.

use crate::modifiers::{LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::phase2a::{
    validate_asset_path, validate_finite, validate_nonzero_vec3, validate_positive_max,
    validate_range, validate_transform, validate_vec3, validate_vec3_max_mag, LayerMeta,
    MeshTransform, MAX_BONE_NAME_BYTES,
};
use crate::runtime::ScopeEvent;
use std::sync::{Arc, Mutex, PoisonError};

/// Target keys in [`crate::modifiers::LayeredModifierRegistry`] for Phase 2B layers.
pub const TARGET_GRAVITY_SCALE_LAYER: &str = "physics.gravity_scale";
pub const TARGET_AIR_CONTROL_LAYER: &str = "physics.air_control";
pub const TARGET_SPEED_MULT_LAYER: &str = "physics.speed_multiplier";
pub const TARGET_FRICTION_SCALE_LAYER: &str = "physics.friction_scale";
pub const TARGET_AIR_DRAG_LAYER: &str = "physics.air_drag";
pub const TARGET_TIME_SCALE_LAYER: &str = "physics.time_scale";
pub const TARGET_CAMERA_LAYER: &str = "camera.layer";

// Bounds matching `crates/fnv-phys/src/movement_mod.rs`, `engine/nvf-play/src/codemod_p2b.rs`,
// and `engine/nvforever/src/codemod_anim.rs`.
pub const MAX_CHAR_SPEED: f32 = 5000.0;
pub const MIN_GRAVITY_SCALE: f32 = 0.0;
pub const MAX_GRAVITY_SCALE: f32 = 5.0;
pub const MIN_AIR_CONTROL_SCALE: f32 = 0.0;
pub const MAX_AIR_CONTROL_SCALE: f32 = 5.0;
pub const MIN_SPEED_MULT: f32 = 0.0;
pub const MAX_SPEED_MULT: f32 = 10.0;
pub const MIN_FRICTION_SCALE: f32 = 0.0;
pub const MAX_FRICTION_SCALE: f32 = 10.0;
pub const MIN_AIR_DRAG: f32 = 0.0;
pub const MAX_AIR_DRAG: f32 = 10.0;
pub const MIN_GLIDE_LIFT: f32 = 0.0;
pub const MAX_GLIDE_LIFT: f32 = 2.0;
pub const MIN_TIME_SCALE: f32 = 0.05;
pub const MAX_TIME_SCALE: f32 = 4.0;
pub const MAX_SWEEP_RADIUS: f32 = 500.0;
pub const MAX_SWEEP_HEIGHT: f32 = 2000.0;
pub const MAX_SWEEP_LENGTH: f32 = 1e5;
pub const MAX_LEDGE_HEIGHT: f32 = 1000.0;
pub const MAX_LEDGE_REACH: f32 = 1000.0;
pub const MAX_TETHER_LENGTH: f32 = 1e5;
pub const MAX_STIFFNESS: f32 = 1e5;
pub const MAX_DAMPING: f32 = 1e4;
pub const MAX_RADIAL_RADIUS: f32 = 1e5;
pub const MAX_RADIAL_FORCE: f32 = 5000.0;
pub const MAX_RADIAL_LIFT: f32 = 5000.0;
pub const MAX_QUERY_RADIUS: f32 = 1e5;
pub const MAX_QUERY_COUNT: u32 = 256;
pub const MAX_FORM_TYPE_FILTERS: usize = 32;
pub const MAX_ACTION_NAME_BYTES: usize = 64;
pub const MAX_BIND_BYTES: usize = 64;
pub const MAX_CAMERA_OFFSET_MAG: f32 = 1e5;
pub const MAX_CAMERA_FOV_OFFSET_DEG: f32 = 45.0;
pub const MIN_CAMERA_FOV_MULT: f32 = 0.25;
pub const MAX_CAMERA_FOV_MULT: f32 = 2.5;
pub const MAX_CAMERA_ROLL_DEG: f32 = 45.0;
pub const MAX_CAMERA_ORBIT_DIST: f32 = 5000.0;
pub const MAX_ANIM_SPEED: f32 = 10.0;
pub const MAX_ANIM_BLEND_SECS: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwingMode {
    Spring,
    Pendulum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FalloffMode {
    Linear,
    Quadratic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SweepHit {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub distance: f32,
    pub hit_ref: Option<u32>,
    pub material: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeHit {
    pub target_point: [f32; 3],
    pub surface_normal: [f32; 3],
    pub ledge_height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundInfo {
    pub grounded: bool,
    pub slope_angle_deg: f32,
    pub ground_distance: f32,
    pub surface_material: Option<String>,
    pub wall_contact_normal: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AxisKind {
    MoveX,
    MoveY,
    LookX,
    LookY,
}

/// Player body visibility mask for cutscene/override camera layers (`input-camera-ext@0.3.1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BodyVisibility {
    #[default]
    Inherit,
    HideThirdPerson,
    HideAll,
}

/// A controller axis read by `pad-input.pad-axis` (API 0.3, #8003).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadAxisKind {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
}

impl PadAxisKind {
    pub const ALL: [Self; 6] = [
        Self::LeftX,
        Self::LeftY,
        Self::RightX,
        Self::RightY,
        Self::LeftTrigger,
        Self::RightTrigger,
    ];

    /// Index into [`PadSnapshot::axes`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A controller stick read by `pad-input.stick-samples`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadStick {
    Left,
    Right,
}

/// Most stick readings kept for one stick in one frame (`pad-input.stick-samples`).
/// The Windows pad backend reads every 8 ms, so a 30 fps frame holds about 4 and a
/// frame of 250 ms (a hitch) about 31 [design, #8003].
pub const MAX_STICK_SAMPLES: usize = 32;

/// One frame of controller state for `pad-input` (#8003): the axes as the game reads
/// them (its dead zones applied; triggers 0 to 1) and every raw reading of each stick
/// since the frame before, oldest first, at most [`MAX_STICK_SAMPLES`] (the newest kept).
/// All zero and empty while mod input is not allowed (a menu, an unfocused window) or
/// the keyboard is the device in use [design].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadSnapshot {
    pub active: bool,
    pub axes: [f32; 6],
    pub left_samples: Vec<[f32; 2]>,
    pub right_samples: Vec<[f32; 2]>,
}

impl PadSnapshot {
    pub fn axis(&self, kind: PadAxisKind) -> f32 {
        self.axes[kind.index()]
    }

    pub fn samples(&self, stick: PadStick) -> &[[f32; 2]] {
        match stick {
            PadStick::Left => &self.left_samples,
            PadStick::Right => &self.right_samples,
        }
    }

    /// Keep the newest [`MAX_STICK_SAMPLES`] of a frame's readings.
    pub fn push_sample(samples: &mut Vec<[f32; 2]>, sample: [f32; 2]) {
        if samples.len() == MAX_STICK_SAMPLES {
            samples.remove(0);
        }
        samples.push(sample);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraLayerPatch {
    pub local_offset: Option<[f32; 3]>,
    pub world_target: Option<[f32; 3]>,
    pub override_pos: Option<[f32; 3]>,
    pub look_at: Option<[f32; 3]>,
    pub lock_player_movement: Option<bool>,
    pub fov_offset: Option<f32>,
    pub fov_multiplier: Option<f32>,
    pub roll_deg: Option<f32>,
    pub trauma_shake: Option<f32>,
    pub orbit_distance: Option<f32>,
    pub pitch_min_deg: Option<f32>,
    pub pitch_max_deg: Option<f32>,
    pub body_visibility: BodyVisibility,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RayHit {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub distance: f32,
    pub hit_ref: Option<u32>,
    pub material: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum EventKindV02 {
    WeaponFire = 1 << 0,
    ProjectileHit = 1 << 1,
    Jump = 1 << 2,
    Reload = 1 << 3,
    Footstep = 1 << 4,
    Craft = 1 << 5,
    Lockpick = 1 << 6,
    Hack = 1 << 7,
    CrosshairTarget = 1 << 8,
    WeatherTick = 1 << 9,
    MovementTick = 1 << 10,
    InputAction = 1 << 11,
    RadialSelect = 1 << 12,
    CustomActivate = 1 << 13,
    TerminalChoice = 1 << 14,
    EffectTick = 1 << 15,
    EffectEnd = 1 << 16,
    VehicleImpact = 1 << 17,
    VehicleAiArrived = 1 << 18,
    VehicleJointBroken = 1 << 19,
}

impl EventKindV02 {
    pub const fn bit(self) -> u32 {
        self as u32
    }
}

/// Maximum rays accepted by a single `spatial-query.raycast-batch` call.
pub const MAX_RAYCAST_BATCH: usize = 64;

/// Semantic ray filter for `spatial-query.raycast-batch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RayFilter {
    /// Maps directly to `occlusion::sound_filter()` (blocks static, doors, props, terrain, ground, glass).
    Sound,
    /// Line-of-sight filter (blocks static, doors, terrain, glass, and actors).
    Sight,
    /// Static architecture and terrain only (no actors or dynamic bodies).
    StaticOnly,
}

impl RayFilter {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Sight => "sight",
            Self::StaticOnly => "static-only",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "sound" => Some(Self::Sound),
            "sight" => Some(Self::Sight),
            "static-only" | "static_only" => Some(Self::StaticOnly),
            _ => None,
        }
    }
}

/// One segment in a `spatial-query.raycast-batch` call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaySegment {
    pub from: [f32; 3],
    pub to: [f32; 3],
}

pub fn validate_ray_batch(rays: &[RaySegment]) -> Result<(), String> {
    if rays.len() > MAX_RAYCAST_BATCH {
        return Err(format!(
            "raycast-batch length {} exceeds max of {MAX_RAYCAST_BATCH} rays per call",
            rays.len()
        ));
    }
    for (idx, r) in rays.iter().enumerate() {
        validate_vec3(r.from, &format!("rays[{idx}].from"))?;
        validate_vec3(r.to, &format!("rays[{idx}].to"))?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectEndReason {
    Expired,
    Cleared,
    Retired,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventV02 {
    WeaponFire {
        shooter: u32,
        weapon: u32,
        projectile: u32,
        mods: u32,
        origin: Option<[f32; 3]>,
        dir: Option<[f32; 3]>,
    },
    ProjectileHit {
        shooter: u32,
        weapon: u32,
        projectile: Option<u32>,
        hit_actor: Option<u32>,
        hit_object: Option<u32>,
        point: [f32; 3],
        normal: [f32; 3],
        material: Option<u32>,
        melee_ray: bool,
    },
    Jump {
        actor: u32,
        feet: [f32; 3],
    },
    Reload {
        actor: u32,
        weapon: u32,
        is_jam: bool,
    },
    Footstep {
        actor: u32,
        feet: [f32; 3],
        left: bool,
        surface_material: Option<u32>,
        running: bool,
    },
    Craft {
        recipe: u32,
        outputs: Vec<(u32, u32)>,
        times: u32,
    },
    Lockpick {
        target: u32,
        owner: Option<u32>,
        forced: bool,
        success: bool,
        pin_broke: bool,
    },
    Hack {
        target: u32,
        granted: bool,
        locked_out: bool,
        guesses: u32,
    },
    CrosshairTarget {
        previous: Option<u32>,
        current: Option<u32>,
    },
    WeatherTick {
        worldspace: u32,
        weather: u32,
        outgoing_weather: Option<u32>,
        fade: f32,
        game_hour: f32,
        quantized_step: u64,
    },
    MovementTick {
        actor: u32,
        dt: f32,
        feet: [f32; 3],
        velocity: [f32; 3],
        grounded: bool,
        swimming: bool,
        sliding: bool,
        wall_normal: Option<[f32; 3]>,
    },
    InputAction {
        /// Owning mod ID when scoped to one mod (e.g. dynamic input action);
        /// `None` broadcasts to all mods subscribed to `InputAction`.
        owner_mod_id: Option<String>,
        name: String,
        pressed: bool,
    },
    RadialSelect {
        /// Owning mod ID for the radial menu handle.
        owner_mod_id: Option<String>,
        handle: u64,
        entry_id: String,
    },
    CustomActivate {
        /// Owning mod ID for the activator prompt handle (if scoped).
        owner_mod_id: Option<String>,
        target: u32,
        actor: u32,
    },
    TerminalChoice {
        /// Owning mod ID for the active terminal handle.
        owner_mod_id: Option<String>,
        terminal: u64,
        page_id: String,
        choice_id: String,
    },
    EffectTick {
        /// Owning mod ID for the status effect definition.
        owner_mod_id: Option<String>,
        actor: u32,
        effect_key: String,
        magnitude: f32,
        remaining_secs: f32,
    },
    EffectEnd {
        /// Owning mod ID for the status effect definition.
        owner_mod_id: Option<String>,
        actor: u32,
        effect_key: String,
        reason: EffectEndReason,
    },
    VehicleImpact {
        /// Owning mod ID for the vehicle handle.
        owner_mod_id: Option<String>,
        handle_token: u64,
        hit_ref: Option<u32>,
        impulse: f32,
        point: [f32; 3],
        normal: [f32; 3],
    },
    VehicleAiArrived {
        owner_mod_id: Option<String>,
        handle_token: u64,
        waypoint_index: u32,
        completed: bool,
    },
    VehicleJointBroken {
        owner_mod_id: Option<String>,
        handle_token: u64,
        vehicle_a_token: u64,
        reason: String,
    },
}

impl EventV02 {
    pub const fn kind(&self) -> EventKindV02 {
        match self {
            Self::WeaponFire { .. } => EventKindV02::WeaponFire,
            Self::ProjectileHit { .. } => EventKindV02::ProjectileHit,
            Self::Jump { .. } => EventKindV02::Jump,
            Self::Reload { .. } => EventKindV02::Reload,
            Self::Footstep { .. } => EventKindV02::Footstep,
            Self::Craft { .. } => EventKindV02::Craft,
            Self::Lockpick { .. } => EventKindV02::Lockpick,
            Self::Hack { .. } => EventKindV02::Hack,
            Self::CrosshairTarget { .. } => EventKindV02::CrosshairTarget,
            Self::WeatherTick { .. } => EventKindV02::WeatherTick,
            Self::MovementTick { .. } => EventKindV02::MovementTick,
            Self::InputAction { .. } => EventKindV02::InputAction,
            Self::RadialSelect { .. } => EventKindV02::RadialSelect,
            Self::CustomActivate { .. } => EventKindV02::CustomActivate,
            Self::TerminalChoice { .. } => EventKindV02::TerminalChoice,
            Self::EffectTick { .. } => EventKindV02::EffectTick,
            Self::EffectEnd { .. } => EventKindV02::EffectEnd,
            Self::VehicleImpact { .. } => EventKindV02::VehicleImpact,
            Self::VehicleAiArrived { .. } => EventKindV02::VehicleAiArrived,
            Self::VehicleJointBroken { .. } => EventKindV02::VehicleJointBroken,
        }
    }
}

/// Committed Phase 2B mutations delivered to [`Phase2bHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum Phase2bCommand {
    SetVelocity {
        owner: OwnerScope,
        target: u32,
        velocity: [f32; 3],
    },
    /// Hold the player's heading for the next frame (`Some`, compass radians), or let go
    /// (`None`) (`player-facing`, 0.3).
    HoldFacing {
        owner: OwnerScope,
        yaw: Option<f32>,
    },
    /// Put the player's weapon away (`player-facing.put-weapon-away`, 0.3).
    PutWeaponAway {
        owner: OwnerScope,
    },
    AddImpulse {
        owner: OwnerScope,
        target: u32,
        impulse: [f32; 3],
    },
    SetGravityScale {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        target: u32,
        scale: f32,
    },
    SetAirControl {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        scale: f32,
    },
    SetSpeedMultiplier {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        target: u32,
        scale: f32,
    },
    SetFrictionScale {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        target: u32,
        scale: f32,
    },
    SetAirDrag {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        target: u32,
        drag: f32,
        glide_lift: f32,
    },
    SetTimeScale {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        world_scale: f32,
        player_scale: f32,
    },
    AttachTether {
        owner: OwnerScope,
        token: HandleToken,
        target: u32,
        anchor_pos: [f32; 3],
        rest_length: f32,
        stiffness: f32,
        damping: f32,
        mode: SwingMode,
    },
    UpdateTether {
        owner: OwnerScope,
        token: HandleToken,
        anchor_pos: [f32; 3],
        rest_length: f32,
    },
    DetachTether {
        owner: OwnerScope,
        token: HandleToken,
    },
    ApplyRadialImpulse {
        owner: OwnerScope,
        origin: [f32; 3],
        radius: f32,
        force: f32,
        falloff: FalloffMode,
        upward_lift: f32,
        affect_actors: bool,
    },
    SetRagdoll {
        owner: OwnerScope,
        target: u32,
        enabled: bool,
    },
    GrabRef {
        owner: OwnerScope,
        token: HandleToken,
        target: u32,
        hold_point: [f32; 3],
        stiffness: f32,
        damping: f32,
    },
    UpdateGrab {
        owner: OwnerScope,
        token: HandleToken,
        hold_point: [f32; 3],
    },
    ReleaseGrab {
        owner: OwnerScope,
        token: HandleToken,
        throw_impulse: Option<[f32; 3]>,
    },
    RegisterAction {
        owner: OwnerScope,
        token: HandleToken,
        name: String,
        default_bind: String,
    },
    ConsumeControl {
        owner: OwnerScope,
        control_name: String,
    },
    SetCameraLayer {
        owner: OwnerScope,
        load_ordinal: u32,
        spec: LayerMeta,
        patch: Box<CameraLayerPatch>,
    },
    ClearCameraLayer {
        owner: OwnerScope,
        name: LayerName,
    },
    PlayAnim {
        owner: OwnerScope,
        token: HandleToken,
        target: u32,
        asset_or_kf: String,
        layer: u8,
        blend_in: f32,
        speed: f32,
        loop_anim: bool,
    },
    StopAnim {
        owner: OwnerScope,
        token: HandleToken,
        blend_out: f32,
    },
    ConsumeAction { owner: OwnerScope, name: String, consumed: bool },
    CameraTrauma { owner: OwnerScope, intensity: f32, duration: f32 },
    BlendTimeScale { owner: OwnerScope, key: String, scale: f32, duration: f32 },
    AttachPropToBone {
        first_person: bool,
        owner: OwnerScope,
        token: HandleToken,
        target: u32,
        bone_name: String,
        mesh_asset: String,
        local_transform: MeshTransform,
    },
    SubscribeEventV02 {
        owner: OwnerScope,
        kind: EventKindV02,
    },
    UnsubscribeEventV02 {
        owner: OwnerScope,
        kind: EventKindV02,
    },
}

/// Single chronologically ordered Phase 2B action delivered to [`Phase2bHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum Phase2bAction {
    Command(Phase2bCommand),
    Scope(ScopeEvent),
}

/// Engine bridge for Phase 2B (`physics-movement`, `input-camera`, `animations`,
/// `spatial-query`, `events-v02`).
pub trait Phase2bHost: Send + Sync {
    fn get_velocity(&self, _target: u32) -> Result<[f32; 3], String> {
        Ok([0.0; 3])
    }

    fn sweep_capsule(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
        _radius: f32,
        _height: f32,
    ) -> Result<Option<SweepHit>, String> {
        Ok(None)
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        _forward: [f32; 3],
        _max_height: f32,
        _max_reach: f32,
    ) -> Result<Option<LedgeHit>, String> {
        Ok(None)
    }

    fn ground_info(&self, _target: u32) -> Result<GroundInfo, String> {
        Ok(GroundInfo::default())
    }

    /// Estimate affected count for `apply-radial-impulse` returned synchronously
    /// to the guest while the actual impulse mutation commits atomically via
    /// [`Phase2bCommand::ApplyRadialImpulse`].
    fn estimate_radial_impulse_count(
        &self,
        _origin: [f32; 3],
        _radius: f32,
        _affect_actors: bool,
    ) -> u32 {
        0
    }

    fn is_action_pressed(&self, _owner: &OwnerScope, _name: &str) -> bool {
        false
    }

    fn just_pressed(&self, _owner: &OwnerScope, _name: &str) -> bool {
        false
    }

    fn just_released(&self, _owner: &OwnerScope, _name: &str) -> bool {
        false
    }

    fn axis(&self, _kind: AxisKind) -> f32 {
        0.0
    }

    /// This frame's controller state for `pad-input` (API 0.3, #8003).
    fn pad_snapshot(&self) -> PadSnapshot {
        PadSnapshot::default()
    }

    fn actors_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        _max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(Vec::new())
    }

    fn refs_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        _form_types: &[[u8; 4]],
        _max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(Vec::new())
    }

    fn find_navmesh_path(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
    ) -> Result<Vec<[f32; 3]>, String> {
        Ok(Vec::new())
    }

    fn sample_terrain_height(&self, _x: f32, _y: f32) -> Option<f32> {
        None
    }

    fn get_biome(&self, _pos: [f32; 3]) -> Option<String> {
        None
    }

    fn raycast(&self, _from: [f32; 3], _to: [f32; 3]) -> Result<Option<RayHit>, String> {
        Ok(None)
    }

    /// Batched physics raycast (up to [`MAX_RAYCAST_BATCH`] = 64 rays per call) with
    /// semantic filter (`sound` maps directly to `occlusion::sound_filter()`).
    fn raycast_batch(
        &self,
        rays: &[RaySegment],
        _filter: RayFilter,
    ) -> Result<Vec<Option<RayHit>>, String> {
        let mut out = Vec::with_capacity(rays.len());
        for r in rays {
            out.push(self.raycast(r.from, r.to)?);
        }
        Ok(out)
    }

    /// Apply a committed Phase 2B command or scope event in chronological order.
    fn apply_action(&self, action: Phase2bAction);

    /// Drain transient handles (e.g. finished non-looping animations or released grabs)
    /// so the host releases them from [`OwnedHandleRegistry`] and recycles per-mod quota.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }

    /// Drain captured Phase 2B gameplay and dynamic-input events for `on-event-v02` dispatch.
    fn drain_events(&self) -> Vec<EventV02> {
        Vec::new()
    }
}

#[derive(Debug, Default)]
pub struct NullPhase2bHost;

impl Phase2bHost for NullPhase2bHost {
    fn apply_action(&self, _: Phase2bAction) {}
}

/// Recording adapter for unit and 2-way (Rust == Luau) parity tests.
#[derive(Clone, Debug, Default)]
pub struct RecordingPhase2bHost {
    state: Arc<Mutex<RecordingState>>,
}

#[derive(Debug, Default)]
struct RecordingState {
    velocity: [f32; 3],
    sweep_hit: Option<SweepHit>,
    ledge_hit: Option<LedgeHit>,
    ground_info: GroundInfo,
    radial_count: u32,
    pressed: bool,
    just_pressed: bool,
    just_released: bool,
    axes: [f32; 4],
    pad: PadSnapshot,
    actors_in_radius: Vec<u32>,
    refs_in_radius: Vec<u32>,
    navmesh_path: Vec<[f32; 3]>,
    terrain_height: Option<f32>,
    biome: Option<String>,
    ray_hit: Option<RayHit>,
    actions: Vec<Phase2bAction>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    events: Vec<EventV02>,
}

impl RecordingPhase2bHost {
    pub fn set_velocity_fixture(&self, v: [f32; 3]) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).velocity = v;
    }

    pub fn set_sweep_hit(&self, hit: Option<SweepHit>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).sweep_hit = hit;
    }

    pub fn set_ledge_hit(&self, hit: Option<LedgeHit>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).ledge_hit = hit;
    }

    pub fn set_ground_info(&self, info: GroundInfo) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).ground_info = info;
    }

    pub fn set_radial_count(&self, count: u32) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).radial_count = count;
    }

    pub fn set_input_flags(&self, pressed: bool, just_pressed: bool, just_released: bool) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.pressed = pressed;
        s.just_pressed = just_pressed;
        s.just_released = just_released;
    }

    pub fn set_axes(&self, move_x: f32, move_y: f32, look_x: f32, look_y: f32) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).axes =
            [move_x, move_y, look_x, look_y];
    }

    pub fn set_pad_snapshot(&self, pad: PadSnapshot) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).pad = pad;
    }

    pub fn set_actors_in_radius(&self, ids: Vec<u32>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actors_in_radius = ids;
    }

    pub fn set_refs_in_radius(&self, ids: Vec<u32>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .refs_in_radius = ids;
    }

    pub fn set_navmesh_path(&self, pts: Vec<[f32; 3]>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .navmesh_path = pts;
    }

    pub fn set_terrain_height(&self, h: Option<f32>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .terrain_height = h;
    }

    pub fn set_biome(&self, biome: Option<String>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).biome = biome;
    }

    pub fn set_ray_hit(&self, hit: Option<RayHit>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).ray_hit = hit;
    }

    pub fn push_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn push_event(&self, event: EventV02) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .events
            .push(event);
    }

    pub fn actions(&self) -> Vec<Phase2bAction> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn take_actions(&self) -> Vec<Phase2bAction> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .actions,
        )
    }

    pub fn commands(&self) -> Vec<Phase2bCommand> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .iter()
            .filter_map(|a| match a {
                Phase2bAction::Command(cmd) => Some(cmd.clone()),
                Phase2bAction::Scope(_) => None,
            })
            .collect()
    }
}

impl Phase2bHost for RecordingPhase2bHost {
    fn get_velocity(&self, _target: u32) -> Result<[f32; 3], String> {
        Ok(self.state.lock().unwrap_or_else(PoisonError::into_inner).velocity)
    }

    fn sweep_capsule(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
        _radius: f32,
        _height: f32,
    ) -> Result<Option<SweepHit>, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sweep_hit
            .clone())
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        _forward: [f32; 3],
        _max_height: f32,
        _max_reach: f32,
    ) -> Result<Option<LedgeHit>, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ledge_hit)
    }

    fn ground_info(&self, _target: u32) -> Result<GroundInfo, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ground_info
            .clone())
    }

    fn estimate_radial_impulse_count(
        &self,
        _origin: [f32; 3],
        _radius: f32,
        _affect_actors: bool,
    ) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .radial_count
    }

    fn is_action_pressed(&self, _owner: &OwnerScope, _name: &str) -> bool {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).pressed
    }

    fn just_pressed(&self, _owner: &OwnerScope, _name: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .just_pressed
    }

    fn just_released(&self, _owner: &OwnerScope, _name: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .just_released
    }

    fn axis(&self, kind: AxisKind) -> f32 {
        let a = self.state.lock().unwrap_or_else(PoisonError::into_inner).axes;
        match kind {
            AxisKind::MoveX => a[0],
            AxisKind::MoveY => a[1],
            AxisKind::LookX => a[2],
            AxisKind::LookY => a[3],
        }
    }

    fn pad_snapshot(&self) -> PadSnapshot {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).pad.clone()
    }

    fn actors_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        let mut out = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actors_in_radius
            .clone();
        out.truncate(max_count as usize);
        Ok(out)
    }

    fn refs_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        _form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        let mut out = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .refs_in_radius
            .clone();
        out.truncate(max_count as usize);
        Ok(out)
    }

    fn find_navmesh_path(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
    ) -> Result<Vec<[f32; 3]>, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .navmesh_path
            .clone())
    }

    fn sample_terrain_height(&self, _x: f32, _y: f32) -> Option<f32> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .terrain_height
    }

    fn get_biome(&self, _pos: [f32; 3]) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .biome
            .clone()
    }

    fn raycast(&self, _from: [f32; 3], _to: [f32; 3]) -> Result<Option<RayHit>, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ray_hit
            .clone())
    }

    fn apply_action(&self, action: Phase2bAction) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .push(action);
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_events(&self) -> Vec<EventV02> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .events,
        )
    }
}

// ---------------------------------------------------------------------------
// Strict validation (called before any registry mutation or engine command)
// ---------------------------------------------------------------------------

pub fn validate_ref_id(r: u32, field: &str) -> Result<(), String> {
    if r == 0 {
        return Err(format!("{field} ref-id must be non-zero"));
    }
    Ok(())
}

pub fn validate_velocity(v: [f32; 3], field: &str) -> Result<(), String> {
    validate_vec3_max_mag(v, MAX_CHAR_SPEED, field)
}

pub fn validate_sweep_capsule(
    from: [f32; 3],
    to: [f32; 3],
    radius: f32,
    height: f32,
) -> Result<(), String> {
    validate_vec3(from, "from")?;
    validate_vec3(to, "to")?;
    validate_positive_max(radius, MAX_SWEEP_RADIUS, "radius")?;
    validate_positive_max(height, MAX_SWEEP_HEIGHT, "height")?;
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    validate_vec3_max_mag(d, MAX_SWEEP_LENGTH, "sweep-length")
}

pub fn validate_find_ledge(
    origin: [f32; 3],
    forward: [f32; 3],
    max_height: f32,
    max_reach: f32,
) -> Result<(), String> {
    validate_vec3(origin, "origin")?;
    validate_nonzero_vec3(forward, "forward")?;
    validate_positive_max(max_height, MAX_LEDGE_HEIGHT, "max-height")?;
    validate_positive_max(max_reach, MAX_LEDGE_REACH, "max-reach")
}

pub fn validate_tether_params(
    anchor_pos: [f32; 3],
    rest_length: f32,
    stiffness: f32,
    damping: f32,
) -> Result<(), String> {
    validate_vec3(anchor_pos, "anchor-pos")?;
    validate_positive_max(rest_length, MAX_TETHER_LENGTH, "rest-length")?;
    validate_range(stiffness, 0.0, MAX_STIFFNESS, "stiffness")?;
    validate_range(damping, 0.0, MAX_DAMPING, "damping")
}

pub fn validate_radial_impulse(
    origin: [f32; 3],
    radius: f32,
    force: f32,
    upward_lift: f32,
) -> Result<(), String> {
    validate_vec3(origin, "origin")?;
    validate_positive_max(radius, MAX_RADIAL_RADIUS, "radius")?;
    validate_range(force, -MAX_RADIAL_FORCE, MAX_RADIAL_FORCE, "force")?;
    validate_range(upward_lift, -MAX_RADIAL_LIFT, MAX_RADIAL_LIFT, "upward-lift")
}

pub fn validate_grab_params(
    hold_point: [f32; 3],
    stiffness: f32,
    damping: f32,
) -> Result<(), String> {
    validate_vec3(hold_point, "hold-point")?;
    validate_positive_max(stiffness, MAX_STIFFNESS, "stiffness")?;
    validate_range(damping, 0.0, MAX_DAMPING, "damping")
}

pub fn validate_action_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_ACTION_NAME_BYTES {
        return Err(format!(
            "action name must be 1..={MAX_ACTION_NAME_BYTES} bytes"
        ));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err("action name may only contain [A-Za-z0-9_.:-]".into());
    }
    Ok(())
}

pub fn validate_bind_name(bind: &str) -> Result<(), String> {
    if bind.is_empty() || bind.len() > MAX_BIND_BYTES {
        return Err(format!("default-bind must be 1..={MAX_BIND_BYTES} bytes"));
    }
    if bind.chars().any(|c| c.is_control()) {
        return Err("default-bind must not contain control characters".into());
    }
    Ok(())
}

pub fn validate_control_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_ACTION_NAME_BYTES {
        return Err(format!(
            "control-name must be 1..={MAX_ACTION_NAME_BYTES} bytes"
        ));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
    {
        return Err("control-name contains invalid characters".into());
    }
    Ok(())
}

pub fn validate_camera_patch(patch: &CameraLayerPatch) -> Result<(), String> {
    if let Some(v) = patch.local_offset {
        validate_vec3_max_mag(v, MAX_CAMERA_OFFSET_MAG, "local-offset")?;
    }
    if let Some(v) = patch.world_target {
        validate_vec3(v, "world-target")?;
    }
    if let Some(v) = patch.override_pos {
        validate_vec3(v, "override-pos")?;
    }
    if let Some(v) = patch.look_at {
        validate_vec3(v, "look-at")?;
    }
    if let Some(v) = patch.fov_offset {
        validate_range(
            v,
            -MAX_CAMERA_FOV_OFFSET_DEG,
            MAX_CAMERA_FOV_OFFSET_DEG,
            "fov-offset",
        )?;
    }
    if let Some(v) = patch.fov_multiplier {
        validate_range(v, MIN_CAMERA_FOV_MULT, MAX_CAMERA_FOV_MULT, "fov-multiplier")?;
    }
    if let Some(v) = patch.roll_deg {
        validate_range(v, -MAX_CAMERA_ROLL_DEG, MAX_CAMERA_ROLL_DEG, "roll-deg")?;
    }
    if let Some(v) = patch.trauma_shake {
        validate_range(v, 0.0, 1.0, "trauma-shake")?;
    }
    if let Some(v) = patch.orbit_distance {
        validate_range(v, 0.0, MAX_CAMERA_ORBIT_DIST, "orbit-distance")?;
    }
    if let Some(v) = patch.pitch_min_deg {
        validate_range(v, -89.0, 89.0, "pitch-min-deg")?;
    }
    if let Some(v) = patch.pitch_max_deg {
        validate_range(v, -89.0, 89.0, "pitch-max-deg")?;
    }
    if let (Some(min_p), Some(max_p)) = (patch.pitch_min_deg, patch.pitch_max_deg) {
        if max_p < min_p {
            return Err("pitch-max-deg must be >= pitch-min-deg".into());
        }
    }
    Ok(())
}

pub fn validate_anim_asset(path: &str) -> Result<(), String> {
    if path.starts_with("assets/") {
        return validate_asset_path(path, &[".kf"], false, "asset-or-kf");
    }
    // Also allow vanilla BSA-relative `.kf` paths (e.g. `meshes/characters/_male/specialidle.kf`)
    // with strict traversal / control-char rejection.
    if path.is_empty() || path.len() > 256 {
        return Err("asset-or-kf must be 1..=256 bytes".into());
    }
    if path.contains([':', '\\']) {
        return Err("asset-or-kf must use forward slashes with no drive/scheme".into());
    }
    for seg in path.split('/') {
        if seg.is_empty()
            || matches!(seg, "." | "..")
            || seg.ends_with([' ', '.'])
            || seg.chars().any(|c| c.is_control() || "<>\"|?*".contains(c))
        {
            return Err("asset-or-kf contains an invalid path segment".into());
        }
    }
    if !path.to_ascii_lowercase().ends_with(".kf") {
        return Err("asset-or-kf must end with .kf".into());
    }
    Ok(())
}

pub fn validate_play_anim(
    target: u32,
    asset_or_kf: &str,
    blend_in: f32,
    speed: f32,
) -> Result<(), String> {
    validate_ref_id(target, "target")?;
    validate_anim_asset(asset_or_kf)?;
    validate_range(blend_in, 0.0, MAX_ANIM_BLEND_SECS, "blend-in")?;
    validate_positive_max(speed, MAX_ANIM_SPEED, "speed")
}

pub fn validate_attach_prop(
    target: u32,
    bone_name: &str,
    mesh_asset: &str,
    local_transform: MeshTransform,
) -> Result<(), String> {
    validate_ref_id(target, "target")?;
    if bone_name.is_empty() || bone_name.len() > MAX_BONE_NAME_BYTES {
        return Err(format!(
            "bone-name must be 1..={MAX_BONE_NAME_BYTES} bytes"
        ));
    }
    if bone_name.chars().any(|c| c.is_control()) {
        return Err("bone-name must not contain control characters".into());
    }
    validate_asset_path(mesh_asset, &[".nif"], true, "mesh-asset")?;
    validate_transform(local_transform)
}

pub fn validate_spatial_radius(pos: [f32; 3], radius: f32, max_count: u32) -> Result<(), String> {
    validate_vec3(pos, "pos")?;
    validate_range(radius, 0.0, MAX_QUERY_RADIUS, "radius")?;
    if max_count == 0 || max_count > MAX_QUERY_COUNT {
        return Err(format!("max-count must be in 1..={MAX_QUERY_COUNT}"));
    }
    Ok(())
}

pub fn validate_form_types(types: &[String]) -> Result<Vec<[u8; 4]>, String> {
    if types.len() > MAX_FORM_TYPE_FILTERS {
        return Err(format!(
            "form-types cannot exceed {MAX_FORM_TYPE_FILTERS} entries"
        ));
    }
    let mut out = Vec::with_capacity(types.len());
    for ft in types {
        let bytes = ft.as_bytes();
        if bytes.len() != 4 || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') {
            return Err(format!("form type {ft:?} must be a 4-char ASCII signature"));
        }
        out.push([
            bytes[0].to_ascii_uppercase(),
            bytes[1].to_ascii_uppercase(),
            bytes[2].to_ascii_uppercase(),
            bytes[3].to_ascii_uppercase(),
        ]);
    }
    Ok(out)
}

pub fn validate_ray_segment(from: [f32; 3], to: [f32; 3]) -> Result<(), String> {
    validate_vec3(from, "from")?;
    validate_vec3(to, "to")?;
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    validate_vec3_max_mag(d, MAX_SWEEP_LENGTH, "ray-length")?;
    validate_finite(d[0], "ray")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase2b_validation_rejects_bad_bounds_and_paths() {
        assert!(validate_velocity([100.0, 200.0, 300.0], "vel").is_ok());
        assert!(validate_velocity([6000.0, 0.0, 0.0], "vel").is_err());
        assert!(validate_velocity([f32::NAN, 0.0, 0.0], "vel").is_err());

        assert!(validate_sweep_capsule([0.0; 3], [0.0, 100.0, 0.0], 16.0, 128.0).is_ok());
        assert!(validate_sweep_capsule([0.0; 3], [0.0, 100.0, 0.0], 600.0, 128.0).is_err());
        assert!(validate_sweep_capsule([0.0; 3], [0.0, 2e5, 0.0], 16.0, 128.0).is_err());

        assert!(validate_find_ledge([0.0; 3], [0.0, 1.0, 0.0], 150.0, 100.0).is_ok());
        assert!(validate_find_ledge([0.0; 3], [0.0, 0.0, 0.0], 150.0, 100.0).is_err());
        assert!(validate_find_ledge([0.0; 3], [0.0, 1.0, 0.0], 1500.0, 100.0).is_err());

        assert!(validate_tether_params([0.0, 0.0, 500.0], 300.0, 50.0, 5.0).is_ok());
        assert!(validate_tether_params([0.0; 3], 0.0, 50.0, 5.0).is_err());
        assert!(validate_tether_params([0.0; 3], 100.0, 2e5, 5.0).is_err());

        assert!(validate_camera_patch(&CameraLayerPatch {
            fov_offset: Some(15.0),
            roll_deg: Some(12.0),
            pitch_min_deg: Some(-60.0),
            pitch_max_deg: Some(60.0),
            ..Default::default()
        })
        .is_ok());
        assert!(validate_camera_patch(&CameraLayerPatch {
            fov_offset: Some(60.0),
            ..Default::default()
        })
        .is_err());
        assert!(validate_camera_patch(&CameraLayerPatch {
            pitch_min_deg: Some(30.0),
            pitch_max_deg: Some(10.0),
            ..Default::default()
        })
        .is_err());

        assert!(validate_anim_asset("assets/anims/swing.kf").is_ok());
        assert!(validate_anim_asset("meshes/characters/_male/specialidle.kf").is_ok());
        assert!(validate_anim_asset("../escape.kf").is_err());
        assert!(validate_anim_asset("assets/anims/not_kf.nif").is_err());

        assert!(validate_attach_prop(
            0x14,
            "Bip01 R Hand",
            "procedural:box",
            MeshTransform {
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
        )
        .is_ok());
        assert!(validate_attach_prop(
            0,
            "Bip01 R Hand",
            "procedural:box",
            MeshTransform {
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
        )
        .is_err());

        assert_eq!(
            validate_form_types(&["npc_".into(), "WEAP".into()]).unwrap(),
            vec![*b"NPC_", *b"WEAP"]
        );
        assert!(validate_form_types(&["TOOLONG".into()]).is_err());
    }
}
