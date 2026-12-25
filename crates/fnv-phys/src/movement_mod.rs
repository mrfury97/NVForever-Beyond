//! Layered character movement modifiers, ground/wall contact info, parkour probes,
//! and pendulum/spring-rope tethers (Code Mods 0.2 Phase 2B — `physics-movement`).
//!
//! Every modifier layer is owner-keyed and folded deterministically in ascending
//! `(priority, load_ordinal, owner, layer_name)` order with an empty-layer fast
//! path so unmodded vanilla characters execute the exact existing code path.

use crate::world::Owner;
use std::collections::BTreeMap;

/// How a modifier layer combines with the accumulator `x` given weight `w` and value `v`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BlendOp {
    /// `x + w * v`
    Add,
    /// `x * (1 + w * (v - 1))`
    Multiply,
    /// `x + w * (v - x)`
    Override,
}

impl BlendOp {
    pub fn apply(self, x: f64, weight: f64, value: f64) -> f64 {
        match self {
            Self::Add => x + weight * value,
            Self::Multiply => x * (1.0 + weight * (value - 1.0)),
            Self::Override => x + weight * (value - x),
        }
    }
}

/// Stable owner + layer name key for a modifier entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModLayerKey {
    pub owner: String,
    pub name: String,
}

impl ModLayerKey {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self { owner: owner.into(), name: name.into() }
    }
}

/// One scalar modifier layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModLayer {
    pub priority: i32,
    pub load_ordinal: u32,
    pub weight: f32,
    pub mode: BlendOp,
    pub value: f32,
}

/// Deterministic ordered collection of scalar modifier layers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScalarLayers {
    entries: BTreeMap<ModLayerKey, ModLayer>,
}

impl ScalarLayers {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Insert or replace a layer. Rejects non-finite weights/values or weights outside `[0, 1]`.
    pub fn set(&mut self, key: ModLayerKey, layer: ModLayer) -> bool {
        if !layer.value.is_finite()
            || !layer.weight.is_finite()
            || !(0.0..=1.0).contains(&layer.weight)
            || key.owner.is_empty()
            || key.name.is_empty()
        {
            return false;
        }
        self.entries.insert(key, layer);
        true
    }

    pub fn clear_layer(&mut self, owner: &str, name: &str) -> bool {
        self.entries.remove(&ModLayerKey::new(owner, name)).is_some()
    }

    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|k, _| k.owner != owner);
        before - self.entries.len()
    }

    /// Fold all layers onto `base` in ascending `(priority, load_ordinal, owner, name)` order.
    pub fn fold(&self, base: f32, min: f32, max: f32) -> f32 {
        if self.entries.is_empty() {
            return base;
        }
        let mut ordered: Vec<(&ModLayerKey, &ModLayer)> = self.entries.iter().collect();
        ordered.sort_by(|(ka, la), (kb, lb)| {
            la.priority
                .cmp(&lb.priority)
                .then(la.load_ordinal.cmp(&lb.load_ordinal))
                .then_with(|| ka.owner.cmp(&kb.owner))
                .then_with(|| ka.name.cmp(&kb.name))
        });
        let mut acc = f64::from(base);
        for (_, layer) in ordered {
            let next = layer.mode.apply(acc, f64::from(layer.weight), f64::from(layer.value));
            if next.is_finite() {
                acc = next;
            }
        }
        (acc as f32).clamp(min, max)
    }
}

/// Minimum and maximum bounds for folded scalar movement multipliers [design].
pub const MIN_GRAVITY_SCALE: f32 = 0.0;
pub const MAX_GRAVITY_SCALE: f32 = 10.0;
pub const MIN_AIR_CONTROL_SCALE: f32 = 0.0;
pub const MAX_AIR_CONTROL_SCALE: f32 = 10.0;
pub const MIN_SPEED_MULTIPLIER: f32 = 0.0;
pub const MAX_SPEED_MULTIPLIER: f32 = 10.0;
pub const MIN_FRICTION_SCALE: f32 = 0.0;
pub const MAX_FRICTION_SCALE: f32 = 10.0;
pub const MIN_AIR_DRAG: f32 = 0.0;
pub const MAX_AIR_DRAG: f32 = 10.0;
pub const MIN_GLIDE_LIFT: f32 = 0.0;
pub const MAX_GLIDE_LIFT: f32 = 2.0;

/// Owner-keyed layered movement modifiers attached to a [`crate::Character`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CharacterModifiers {
    pub gravity_scale: ScalarLayers,
    pub air_control_scale: ScalarLayers,
    pub speed_multiplier: ScalarLayers,
    pub friction_scale: ScalarLayers,
    pub air_drag: ScalarLayers,
    pub glide_lift: ScalarLayers,
}

impl CharacterModifiers {
    pub fn is_empty(&self) -> bool {
        self.gravity_scale.is_empty()
            && self.air_control_scale.is_empty()
            && self.speed_multiplier.is_empty()
            && self.friction_scale.is_empty()
            && self.air_drag.is_empty()
            && self.glide_lift.is_empty()
    }

    pub fn effective_gravity_scale(&self) -> f32 {
        self.gravity_scale.fold(1.0, MIN_GRAVITY_SCALE, MAX_GRAVITY_SCALE)
    }

    pub fn effective_air_control_scale(&self) -> f32 {
        self.air_control_scale.fold(1.0, MIN_AIR_CONTROL_SCALE, MAX_AIR_CONTROL_SCALE)
    }

    pub fn effective_speed_multiplier(&self) -> f32 {
        self.speed_multiplier.fold(1.0, MIN_SPEED_MULTIPLIER, MAX_SPEED_MULTIPLIER)
    }

    pub fn effective_friction_scale(&self) -> f32 {
        self.friction_scale.fold(1.0, MIN_FRICTION_SCALE, MAX_FRICTION_SCALE)
    }

    pub fn effective_air_drag(&self) -> f32 {
        self.air_drag.fold(0.0, MIN_AIR_DRAG, MAX_AIR_DRAG)
    }

    pub fn effective_glide_lift(&self) -> f32 {
        self.glide_lift.fold(0.0, MIN_GLIDE_LIFT, MAX_GLIDE_LIFT)
    }

    /// Remove all layers named `name` owned by `owner`. Returns true if any layer was removed.
    pub fn clear_layer(&mut self, owner: &str, name: &str) -> bool {
        let mut removed = false;
        removed |= self.gravity_scale.clear_layer(owner, name);
        removed |= self.air_control_scale.clear_layer(owner, name);
        removed |= self.speed_multiplier.clear_layer(owner, name);
        removed |= self.friction_scale.clear_layer(owner, name);
        removed |= self.air_drag.clear_layer(owner, name);
        removed |= self.glide_lift.clear_layer(owner, name);
        removed
    }

    /// Remove every layer owned by `owner`. Returns total removed count.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        self.gravity_scale.retire_owner(owner)
            + self.air_control_scale.retire_owner(owner)
            + self.speed_multiplier.retire_owner(owner)
            + self.friction_scale.retire_owner(owner)
            + self.air_drag.retire_owner(owner)
            + self.glide_lift.retire_owner(owner)
    }
}

/// Surface and blocking-wall contact snapshot published at the end of every character step.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct GroundInfo {
    pub grounded: bool,
    /// Slope angle of the walkable ground support in degrees (`0.0` when level or airborne).
    pub slope_angle_deg: f32,
    /// Havok material code of the ground support when known.
    pub surface_material: Option<u32>,
    /// Entity owning the ground support collider, if grounded/supported.
    pub support_owner: Option<Owner>,
    /// Physical distance from the feet to the nearest support below (beyond contact gap),
    /// distinct from visual render smoothing.
    pub ground_distance: Option<f32>,
    /// Unit normal pointing away from the most blocking non-walkable wall contacted this step.
    pub wall_contact_normal: Option<[f32; 3]>,
}

/// Result of [`crate::Queries::sweep_capsule`].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct CapsuleSweepHit {
    pub owner: Owner,
    /// Travelled distance in game units (`fraction * motion_length`).
    pub distance: f32,
    /// Fraction of the sweep motion before contact (`0.0..=1.0`).
    pub fraction: f32,
    /// World-space contact point on the hit surface.
    pub point: [f32; 3],
    /// Outward surface normal at the contact point.
    pub normal: [f32; 3],
    /// Havok material code of the hit surface when available.
    pub material: Option<u32>,
}

/// Result of [`crate::PhysWorld::find_ledge`]: a verified walkable ledge with landing clearance.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct LedgeHit {
    /// Verified feet position standing on top of the ledge.
    pub target_point: [f32; 3],
    /// Walkable surface normal at the ledge top.
    pub surface_normal: [f32; 3],
    /// Vertical height of the ledge above the probe origin's feet.
    pub ledge_height: f32,
    /// Entity owning the ledge top surface.
    pub owner: Owner,
    /// Havok material code of the ledge top when available.
    pub material: Option<u32>,
}

/// Rope/tether physics constraint mode for kinematic characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TetherMode {
    /// Soft elastic rope: applies bounded spring tension + radial damping only while taut.
    Spring,
    /// Hard pendulum swing: removes outward radial velocity at the length boundary while
    /// preserving tangential swing momentum, plus bounded collision-swept length correction.
    Pendulum,
}

/// Why a tether specification was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TetherError {
    EmptyOwner,
    NonFinite,
    InvalidLength,
    InvalidStiffness,
    InvalidDamping,
    InvalidBounds,
}

/// Default bounded tether acceleration cap (game units/s²; ~6.5 g at 686.7 u/s²) [design].
pub const DEFAULT_TETHER_MAX_ACCEL: f32 = 4500.0;
/// Default bounded tether speed cap (game units/s; ~31 m/s) [design].
pub const DEFAULT_TETHER_MAX_SPEED: f32 = 2200.0;
/// Default attach height ratio of character capsule height (chest/hand) [design].
pub const DEFAULT_TETHER_ATTACH_RATIO: f32 = 0.72;

/// Configuration for a character rope/pendulum tether.
#[derive(Debug, Clone, PartialEq)]
pub struct TetherSpec {
    pub owner: String,
    pub anchor_pos: [f32; 3],
    pub rest_length: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub mode: TetherMode,
    /// Height above character feet where the tether attaches (game units).
    pub attach_height: f32,
    /// Maximum radial tension acceleration (game units/s²).
    pub max_accel: f32,
    /// Maximum resulting character speed (game units/s).
    pub max_speed: f32,
}

impl TetherSpec {
    pub fn new(
        owner: impl Into<String>,
        anchor_pos: [f32; 3],
        rest_length: f32,
        stiffness: f32,
        damping: f32,
        mode: TetherMode,
        attach_height: f32,
    ) -> Result<Self, TetherError> {
        let spec = Self {
            owner: owner.into(),
            anchor_pos,
            rest_length,
            stiffness,
            damping,
            mode,
            attach_height,
            max_accel: DEFAULT_TETHER_MAX_ACCEL,
            max_speed: DEFAULT_TETHER_MAX_SPEED,
        };
        spec.validate()?;
        Ok(spec)
    }

    pub fn validate(&self) -> Result<(), TetherError> {
        if self.owner.is_empty() {
            return Err(TetherError::EmptyOwner);
        }
        if !self.anchor_pos.iter().all(|v| v.is_finite())
            || !self.rest_length.is_finite()
            || !self.stiffness.is_finite()
            || !self.damping.is_finite()
            || !self.attach_height.is_finite()
            || !self.max_accel.is_finite()
            || !self.max_speed.is_finite()
        {
            return Err(TetherError::NonFinite);
        }
        if self.rest_length <= 1e-3 {
            return Err(TetherError::InvalidLength);
        }
        if self.stiffness < 0.0 {
            return Err(TetherError::InvalidStiffness);
        }
        if self.damping < 0.0 {
            return Err(TetherError::InvalidDamping);
        }
        if self.max_accel <= 0.0 || self.max_speed <= 0.0 || self.attach_height < 0.0 {
            return Err(TetherError::InvalidBounds);
        }
        Ok(())
    }
}

/// Live tether state attached to a [`crate::Character`].
#[derive(Debug, Clone, PartialEq)]
pub struct TetherState {
    pub spec: TetherSpec,
    /// Whether the rope was taut (`current_length > rest_length`) on the last step.
    pub taut: bool,
    /// Distance between actor attach point and anchor after the last step.
    pub current_length: f32,
    /// Committed anchor endpoint published for VFX/beams after the last step.
    pub committed_anchor_pos: [f32; 3],
    /// Committed actor attach endpoint published for VFX/beams after the last step.
    pub committed_actor_attach_pos: [f32; 3],
}

impl TetherState {
    pub fn new(spec: TetherSpec, feet: [f32; 3]) -> Self {
        let attach = [feet[0], feet[1], feet[2] + spec.attach_height];
        let dx = spec.anchor_pos[0] - attach[0];
        let dy = spec.anchor_pos[1] - attach[1];
        let dz = spec.anchor_pos[2] - attach[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        Self {
            taut: dist > spec.rest_length,
            current_length: dist,
            committed_anchor_pos: spec.anchor_pos,
            committed_actor_attach_pos: attach,
            spec,
        }
    }

    pub fn publish(&mut self, feet: [f32; 3]) {
        let attach = [feet[0], feet[1], feet[2] + self.spec.attach_height];
        let dx = self.spec.anchor_pos[0] - attach[0];
        let dy = self.spec.anchor_pos[1] - attach[1];
        let dz = self.spec.anchor_pos[2] - attach[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        self.committed_anchor_pos = self.spec.anchor_pos;
        self.committed_actor_attach_pos = attach;
        self.current_length = if dist.is_finite() { dist } else { 0.0 };
        self.taut = dist.is_finite() && dist > self.spec.rest_length;
    }
}

/// Result of solving one fixed substep of tether constraint on a kinematic character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TetherStepResult {
    /// Updated 3D velocity (game units/s) after spring/pendulum constraint.
    pub velocity: [f32; 3],
    /// Additional bounded positional correction (game units) to be collision-swept this step.
    pub positional_correction: [f32; 3],
    /// True when the tether was taut during this substep.
    pub taut: bool,
}

/// Solve one fixed substep (`dt`) of a tether constraint for a character whose attach point
/// starts at `attach_pos` with current 3D velocity `vel`.
///
/// - Slack (`dist <= rest_length`) or degenerate (`dist < 1e-3` or non-finite): no-op.
/// - `Spring`: applies bounded inward spring acceleration `extension * stiffness` plus
///   outward radial velocity damping `v_out * damping`.
/// - `Pendulum`: applies spring/damping if configured, removes outward radial velocity at
///   the length boundary while preserving 100% of tangential swing momentum, and computes
///   a bounded positional pull along the rope direction so Rapier's `move_shape` can sweep
///   it safely against walls/floors.
pub fn solve_tether_step(
    spec: &TetherSpec,
    attach_pos: [f32; 3],
    mut vel: [f32; 3],
    dt: f32,
) -> TetherStepResult {
    let no_op = TetherStepResult {
        velocity: vel,
        positional_correction: [0.0; 3],
        taut: false,
    };
    if !(dt.is_finite() && dt > 0.0)
        || !attach_pos.iter().all(|v| v.is_finite())
        || !vel.iter().all(|v| v.is_finite())
        || spec.validate().is_err()
    {
        return no_op;
    }
    let to_anchor = [
        spec.anchor_pos[0] - attach_pos[0],
        spec.anchor_pos[1] - attach_pos[1],
        spec.anchor_pos[2] - attach_pos[2],
    ];
    let dist = (to_anchor[0] * to_anchor[0] + to_anchor[1] * to_anchor[1] + to_anchor[2] * to_anchor[2]).sqrt();
    if !dist.is_finite() || dist < 1e-3 {
        return no_op;
    }
    let extension = dist - spec.rest_length;
    if extension <= 0.0 {
        return no_op;
    }
    let dir = [to_anchor[0] / dist, to_anchor[1] / dist, to_anchor[2] / dist];
    let v_in = vel[0] * dir[0] + vel[1] * dir[1] + vel[2] * dir[2];
    let v_out = (-v_in).max(0.0);

    // Bounded spring tension + radial damping along inward rope axis.
    let accel = (extension * spec.stiffness + v_out * spec.damping).clamp(0.0, spec.max_accel);
    if accel > 0.0 {
        let dv = accel * dt;
        vel[0] += dir[0] * dv;
        vel[1] += dir[1] * dv;
        vel[2] += dir[2] * dv;
    }

    let mut correction = [0.0; 3];
    if spec.mode == TetherMode::Pendulum {
        // Remove any remaining outward radial velocity while keeping tangential swing intact.
        let v_in_after = vel[0] * dir[0] + vel[1] * dir[1] + vel[2] * dir[2];
        if v_in_after < 0.0 {
            let remove = -v_in_after;
            vel[0] += dir[0] * remove;
            vel[1] += dir[1] * remove;
            vel[2] += dir[2] * remove;
        }
        // Bounded positional pull folded into the controller's collision sweep.
        let max_pull = (spec.max_speed * dt).min(extension);
        if max_pull > 0.0 {
            correction = [dir[0] * max_pull, dir[1] * max_pull, dir[2] * max_pull];
        }
    }

    // Clamp resulting speed to `max_speed` while preserving direction.
    let speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt();
    if speed > spec.max_speed && speed.is_finite() {
        let s = spec.max_speed / speed;
        vel = [vel[0] * s, vel[1] * s, vel[2] * s];
    }

    TetherStepResult {
        velocity: vel,
        positional_correction: correction,
        taut: true,
    }
}

/// Falloff curve for [`crate::PhysWorld::apply_radial_impulse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RadialFalloff {
    /// `(1 - dist / radius)`
    Linear,
    /// `(1 - dist / radius)^2`
    Quadratic,
    /// Uniform `1.0` inside `radius`.
    Constant,
}

impl RadialFalloff {
    pub fn factor(self, dist: f32, radius: f32) -> f32 {
        if !(dist.is_finite() && radius.is_finite() && radius > 0.0) || dist > radius {
            return 0.0;
        }
        let t = (1.0 - (dist / radius).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Quadratic => t * t,
            Self::Constant => 1.0,
        }
    }
}

/// Maximum bounded velocity delta from a single radial shockwave (game units/s) [design].
pub const MAX_RADIAL_DV: f32 = 2500.0;

/// Maximum magnitude (game units/s) accepted or accumulated for character and rigid-ref
/// velocities and impulses so large finite inputs can never overflow to `Inf`/`NaN` in Rapier [design].
pub const MAX_CHAR_SPEED: f32 = 5000.0;

/// Clamp a single finite character velocity axis to `[-MAX_CHAR_SPEED, MAX_CHAR_SPEED]`.
/// Returns `None` for non-finite values (`NaN`, `±Inf`) [design].
pub fn clamp_char_axis(v: f32) -> Option<f32> {
    v.is_finite().then(|| v.clamp(-MAX_CHAR_SPEED, MAX_CHAR_SPEED))
}

/// Clamp a 2D horizontal character velocity to length `MAX_CHAR_SPEED`, zeroing non-finite
/// components and scaling proportionally in `f64` so large finite values never overflow [design].
pub fn clamp_char_horizontal(v: [f32; 2]) -> [f32; 2] {
    let x = if v[0].is_finite() { f64::from(v[0]) } else { 0.0 };
    let y = if v[1].is_finite() { f64::from(v[1]) } else { 0.0 };
    let len = x.hypot(y);
    let cap = f64::from(MAX_CHAR_SPEED);
    if !len.is_finite() {
        return [0.0, 0.0];
    }
    if len <= cap || len == 0.0 {
        return [x as f32, y as f32];
    }
    let s = cap / len;
    [(x * s) as f32, (y * s) as f32]
}

/// Upper bounds for parkour ledge probes and capsule sweeps (game units) [design].
pub const MAX_LEDGE_HEIGHT: f32 = 1000.0;
pub const MAX_LEDGE_REACH: f32 = 1000.0;
pub const MAX_CAPSULE_SWEEP_RADIUS: f32 = 500.0;
pub const MAX_CAPSULE_SWEEP_LENGTH: f32 = 100_000.0;

/// Clamp a finite 3D vector's Euclidean length to `max_len` using `f64` norm arithmetic so
/// huge finite inputs (e.g. `3e38`) never overflow `f32` squared-length to `Inf`/`NaN`.
/// Returns `None` if any component or `max_len` is non-finite or `max_len < 0`.
pub fn clamp_vec3_length(v: [f32; 3], max_len: f32) -> Option<[f32; 3]> {
    if !v.iter().all(|c| c.is_finite()) || !max_len.is_finite() || max_len < 0.0 {
        return None;
    }
    let (x, y, z) = (f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
    let len = (x * x + y * y + z * z).sqrt();
    if !len.is_finite() {
        return None;
    }
    let cap = f64::from(max_len);
    if len <= cap || len == 0.0 {
        return Some(v);
    }
    let s = cap / len;
    let out = [(x * s) as f32, (y * s) as f32, (z * s) as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

/// Summary of how many bodies/characters were pushed by [`crate::PhysWorld::apply_radial_impulse`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RadialImpulseReport {
    pub rigid_bodies_hit: usize,
    pub characters_hit: usize,
}

/// Default speed/acceleration/throw clamps for spring-damped object grabs [design].
pub const DEFAULT_GRAB_MAX_SPEED: f32 = 1800.0;
pub const DEFAULT_GRAB_MAX_ACCEL: f32 = 6000.0;
pub const MAX_GRAB_THROW_DV: f32 = 2200.0;

/// Why a spring-damped object grab request failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModGrabError {
    EmptyOwner,
    NonFinite,
    InvalidTuning,
    NoDynamicBody,
}

/// Owner-scoped spring-damped rigid-body grab specification (spring-damped hold).
#[derive(Debug, Clone, PartialEq)]
pub struct ModGrabSpec {
    pub owner: String,
    pub form_id: u32,
    pub hold_point: [f32; 3],
    pub stiffness: f32,
    pub damping: f32,
    pub max_speed: f32,
    pub max_accel: f32,
}

impl ModGrabSpec {
    pub fn validate(&self) -> Result<(), ModGrabError> {
        if self.owner.is_empty() {
            return Err(ModGrabError::EmptyOwner);
        }
        if !self.hold_point.iter().all(|v| v.is_finite())
            || !self.stiffness.is_finite()
            || !self.damping.is_finite()
            || !self.max_speed.is_finite()
            || !self.max_accel.is_finite()
        {
            return Err(ModGrabError::NonFinite);
        }
        if self.stiffness <= 0.0
            || self.damping < 0.0
            || self.max_speed <= 0.0
            || self.max_accel <= 0.0
        {
            return Err(ModGrabError::InvalidTuning);
        }
        Ok(())
    }
}
