//! Unified first-class rigid-body vehicle physics for Code Mods 0.2 Phase 2D
//! (`DriveKind::{Wheeled, Bike, HoverBoat, VtolAircraft}`).
//!
//! Runs inside [`PhysWorld::step`] once per fixed substep (across regular, seated, and
//! noclip player branches — never double-stepped). All public coordinates, extents,
//! radii, and velocities are in Fallout New Vegas game units (Z-up, +Y forward, +X right),
//! converted internally to Rapier metres via `self.k = 1.0 / params.units_per_metre`.

use crate::layers;
use crate::world::{Filter, Key, Owner, PhysWorld};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::*;
use std::collections::BTreeSet;

/// Dedicated synthetic FormID range for vehicle physics bodies (strictly below
/// `CODEMOD_RUNTIME_FORM_BASE = 0xFE7F_8000` and above `CODEMOD_RECIPE_FORM_END = 0xFE7F_6000`).
pub const VEHICLE_PHYS_ID_BASE: u32 = 0xFE7F_6000;

pub const MAX_VEHICLES_IN_WORLD: usize = 128;
pub const MAX_VEHICLE_WHEELS: usize = 8;
pub const MAX_VEHICLE_LINVEL_MPS: f32 = 120.0;
pub const MAX_VEHICLE_ANGVEL_RAD: f32 = 12.0;
pub const MAX_VEHICLE_FORCE_N: f32 = 1_000_000.0;
pub const MAX_VEHICLE_TORQUE_NM: f32 = 500_000.0;
pub const MAX_IMPACT_EVENTS_PER_WORLD: usize = 64;
pub const DEFAULT_IMPACT_IMPULSE_NS: f32 = 350.0;
pub const MAX_AI_WAYPOINTS: usize = 64;
pub const MAX_VEHICLE_JOINTS_IN_WORLD: usize = 128;
pub const MAX_AI_EVENTS_PER_WORLD: usize = 64;
pub const MAX_JOINT_EVENTS_PER_WORLD: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriveKind {
    Wheeled,
    Bike,
    HoverBoat,
    VtolAircraft,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelSpec {
    /// Wheel suspension mount in vehicle-local game units (+X right, +Y forward, +Z up).
    pub mount: [f32; 3],
    /// Wheel radius in game units (> 0).
    pub radius: f32,
    /// Maximum suspension travel in game units (> 0).
    pub travel: f32,
    /// Suspension spring stiffness (N/m).
    pub stiffness: f32,
    /// Suspension damper coefficient (N·s/m).
    pub damping: f32,
    pub steerable: bool,
    pub driven: bool,
    /// Maximum steering angle in radians (`0.0..=1.2`).
    pub max_steer_rad: f32,
    /// Tire friction coefficient (`0.1..=5.0`).
    pub grip: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTuning {
    /// Total peak drive force across driven wheels or thrust (Newtons).
    pub engine_force: f32,
    /// Total peak braking force across all wheels (Newtons).
    pub brake_force: f32,
    /// Soft top speed in game units/s.
    pub max_speed_units: f32,
    /// Anti-roll bar stiffness (N/m across left/right wheel compression delta).
    pub anti_roll: f32,
    /// Maximum lean angle for `DriveKind::Bike` (radians).
    pub bike_lean_max_rad: f32,
    /// Target hover cushion clearance above water/ground for `DriveKind::HoverBoat` (game units).
    pub hover_height: f32,
    /// Buoyancy multiplier relative to gravity for `DriveKind::HoverBoat`.
    pub buoyancy_strength: f32,
    /// Peak collective vertical lift force for `DriveKind::VtolAircraft` (Newtons).
    /// At `lift == 0.0`, 50% of this value is applied (so `2 * mass * g` hovers cleanly at `lift == 0`).
    pub vtol_lift_force: f32,
    /// Pitch/roll/yaw control torque magnitude for `DriveKind::VtolAircraft` (N·m).
    pub vtol_torque: f32,
    /// Linear aerodynamic/rolling damping coefficient (1/s).
    pub linear_drag: f32,
    /// Angular damping coefficient (1/s).
    pub angular_drag: f32,
    /// Minimum collision impulse (N·s) required to emit a [`VehicleImpact`].
    pub impact_threshold: f32,
}

impl Default for VehicleTuning {
    fn default() -> Self {
        Self {
            engine_force: 14_000.0,
            brake_force: 22_000.0,
            max_speed_units: 1400.0,
            anti_roll: 4_000.0,
            bike_lean_max_rad: 0.45,
            hover_height: 28.0,
            buoyancy_strength: 1.8,
            vtol_lift_force: 22_000.0,
            vtol_torque: 5_000.0,
            linear_drag: 0.18,
            angular_drag: 1.6,
            impact_threshold: DEFAULT_IMPACT_IMPULSE_NS,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpawnSpec {
    pub drive_kind: DriveKind,
    /// Chassis mass in kg (`10.0..=100_000.0`).
    pub mass: f32,
    /// Chassis box collider half-extents in game units.
    pub half_extents: [f32; 3],
    /// Local center-of-mass offset in game units.
    pub com_offset: [f32; 3],
    pub wheels: Vec<WheelSpec>,
    pub tuning: VehicleTuning,
    /// Initial world position in game units.
    pub position: [f32; 3],
    /// Initial world orientation quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleControls {
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub handbrake: bool,
    pub pitch: f32,
    pub roll: f32,
    pub lift: f32,
}

impl VehicleControls {
    pub fn sanitized(self) -> Self {
        let clamp = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        Self {
            throttle: clamp(self.throttle, -1.0, 1.0),
            steer: clamp(self.steer, -1.0, 1.0),
            brake: clamp(self.brake, 0.0, 1.0),
            handbrake: self.handbrake,
            pitch: clamp(self.pitch, -1.0, 1.0),
            roll: clamp(self.roll, -1.0, 1.0),
            lift: clamp(self.lift, -1.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelTelemetry {
    pub grounded: bool,
    pub slip: f32,
    pub travel: f32,
    pub contact_pos: [f32; 3],
    pub spin_rad: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTelemetry {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub speed_kmh: f32,
    pub rpm: f32,
    pub altitude: f32,
    pub submerged: f32,
    pub wheels: Vec<WheelTelemetry>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleImpact {
    pub vehicle_id: u32,
    pub hit_ref: Option<u32>,
    pub impulse: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// Autonomous waypoint-following plan for a vehicle (Phase 2D.1).
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleAiDrive {
    /// World-space waypoints in game units (`1..=MAX_AI_WAYPOINTS`).
    pub waypoints: Vec<[f32; 3]>,
    /// Target maximum speed in km/h (consistent with [`VehicleTelemetry::speed_kmh`]).
    pub max_speed_kmh: f32,
    /// When true, wraps from the last waypoint back to index 0 continuously.
    pub loop_route: bool,
    /// Horizontal arrival distance threshold in game units (> 0).
    pub arrival_radius: f32,
    /// Optional cruise altitude (world Z in game units) for `DriveKind::VtolAircraft`.
    pub cruise_altitude: Option<f32>,
    pub current_waypoint: usize,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleAiArrived {
    pub vehicle_id: u32,
    pub waypoint_index: u32,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointKind {
    Hitch,
    TowChain,
    Winch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointTarget {
    Vehicle(u32),
    WorldRef(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleJointSpec {
    pub kind: VehicleJointKind,
    pub vehicle_a: u32,
    pub target: VehicleJointTarget,
    /// Local anchor on `vehicle_a` in game units.
    pub anchor_a: [f32; 3],
    /// Local anchor on `target` in game units.
    pub anchor_b: [f32; 3],
    /// Initial slack/rest length in game units (`>= 0.0`).
    pub rest_length: f32,
    /// Force threshold in Newtons at which the joint snaps (`0.0` = unbreakable).
    pub break_force: f32,
    /// Winch reel rate in game units/s (`>= 0.0`).
    pub winch_speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleJointBreakReason {
    Overstressed,
    EndpointRemoved,
}

impl VehicleJointBreakReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overstressed => "overstressed",
            Self::EndpointRemoved => "endpoint-removed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleJointBroken {
    pub joint_id: u64,
    pub vehicle_a: u32,
    pub reason: VehicleJointBreakReason,
}

#[derive(Clone)]
pub(crate) struct ActiveVehicleJoint {
    pub spec: VehicleJointSpec,
    pub body_a: RigidBodyHandle,
    pub body_b: RigidBodyHandle,
    pub rapier_joint: Option<ImpulseJointHandle>,
    pub current_rest_length_u: f32,
    pub target_rest_length_u: f32,
}

#[derive(Clone, Copy, Debug)]
struct PendingForce {
    force_n: [f32; 3],
    local_point_units: [f32; 3],
}

#[derive(Clone)]
pub(crate) struct VehicleBody {
    pub body: RigidBodyHandle,
    pub collider: ColliderHandle,
    pub spec: VehicleSpawnSpec,
    pub controls: VehicleControls,
    pub ai_drive: Option<VehicleAiDrive>,
    pub occupants: BTreeSet<u32>,
    pub wheel_state: Vec<WheelTelemetry>,
    prev_compression_m: Vec<f32>,
    pub rpm: f32,
    pub altitude: f32,
    pub submerged: f32,
    pending_forces: Vec<PendingForce>,
    pending_torques: Vec<[f32; 3]>,
}

fn finite3(v: [f32; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn sanitize_quat(q: [f32; 4]) -> Option<Rotation> {
    if !q.iter().all(|x| x.is_finite()) {
        return None;
    }
    let max_abs = q.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    if max_abs == 0.0 {
        return Some(Rotation::IDENTITY);
    }
    let s = [q[0] / max_abs, q[1] / max_abs, q[2] / max_abs, q[3] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2] + s[3] * s[3]).sqrt();
    if max_abs < 1e-4 && max_abs * s_len < 1e-4 {
        return Some(Rotation::IDENTITY);
    }
    let inv = s_len.recip();
    Some(Rotation::from_xyzw(s[0] * inv, s[1] * inv, s[2] * inv, s[3] * inv))
}

fn clamp_vec3(v: Vector, max_len: f32) -> Vector {
    if !v.is_finite() {
        return Vector::ZERO;
    }
    let max_abs = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if max_abs == 0.0 {
        return v;
    }
    let s = v / max_abs;
    let s_len = s.length();
    let len = max_abs * s_len;
    if !len.is_finite() || len > max_len {
        s * (max_len / s_len)
    } else {
        v
    }
}

impl PhysWorld {
    /// Spawn a dynamic rigid-body vehicle in this physics world.
    /// Returns `Err` if the world is at capacity or the spec has non-finite/out-of-range values.
    pub fn add_vehicle(&mut self, vehicle_id: u32, spec: VehicleSpawnSpec) -> Result<(), String> {
        if self.vehicles.len() >= MAX_VEHICLES_IN_WORLD && !self.vehicles.contains_key(&vehicle_id) {
            return Err(format!("vehicle physics capacity ({MAX_VEHICLES_IN_WORLD}) exceeded"));
        }
        if !spec.mass.is_finite() || !(10.0..=100_000.0).contains(&spec.mass) {
            return Err("vehicle mass must be finite and in 10..=100000 kg".into());
        }
        if !finite3(spec.half_extents)
            || spec.half_extents.iter().any(|&e| !(2.0..=1000.0).contains(&e))
        {
            return Err("vehicle half_extents must be finite and in 2..=1000 game units".into());
        }
        if !finite3(spec.com_offset) || !finite3(spec.position) {
            return Err("vehicle com_offset and position must be finite".into());
        }
        let rot = sanitize_quat(spec.rotation)
            .ok_or_else(|| "vehicle rotation quaternion must be finite".to_owned())?;
        if spec.wheels.len() > MAX_VEHICLE_WHEELS {
            return Err(format!("vehicle wheel count {} exceeds {MAX_VEHICLE_WHEELS}", spec.wheels.len()));
        }
        for (idx, w) in spec.wheels.iter().enumerate() {
            if !finite3(w.mount)
                || !w.radius.is_finite()
                || w.radius <= 0.5
                || !w.travel.is_finite()
                || w.travel <= 0.5
                || !w.stiffness.is_finite()
                || w.stiffness < 0.0
                || !w.damping.is_finite()
                || w.damping < 0.0
                || !w.max_steer_rad.is_finite()
                || !w.grip.is_finite()
                || w.grip <= 0.0
            {
                return Err(format!("vehicle wheel {idx} has invalid parameters"));
            }
        }

        // Replace any existing body with the same id cleanly.
        self.remove_vehicle(vehicle_id);

        let k = self.k;
        let hx = spec.half_extents[0] * k;
        let hy = spec.half_extents[1] * k;
        let hz = spec.half_extents[2] * k;

        // Compute box principal moments of inertia for stability, slightly widened for suspension.
        let m = spec.mass;
        let ix = (m / 12.0) * ((2.0 * hy).powi(2) + (2.0 * hz).powi(2)) * 1.15;
        let iy = (m / 12.0) * ((2.0 * hx).powi(2) + (2.0 * hz).powi(2)) * 1.15;
        let iz = (m / 12.0) * ((2.0 * hx).powi(2) + (2.0 * hy).powi(2)) * 1.15;
        let com = Vector::new(
            spec.com_offset[0] * k,
            spec.com_offset[1] * k,
            spec.com_offset[2] * k,
        );
        let mass_props = MassProperties::new(com, m, Vector::new(ix.max(1.0), iy.max(1.0), iz.max(1.0)));

        let owner = Owner::Ref {
            form_id: vehicle_id,
            object: 0,
            layer: layers::PROPS,
        };
        let pose = Pose::from_parts(
            Vector::new(spec.position[0] * k, spec.position[1] * k, spec.position[2] * k),
            rot,
        );
        let rb = RigidBodyBuilder::dynamic()
            .pose(pose)
            .additional_mass_properties(mass_props)
            .ccd_enabled(true)
            .can_sleep(false)
            .linear_damping(spec.tuning.linear_drag.clamp(0.0, 20.0))
            .angular_damping(spec.tuning.angular_drag.clamp(0.0, 20.0))
            .user_data(owner.encode())
            .build();
        let body_handle = self.insert_body(rb);

        let groups = InteractionGroups::new(
            Group::ALL,
            Group::ALL.difference(crate::character::CHARACTER_SOLVER),
            InteractionTestMode::And,
        );
        let collider = ColliderBuilder::cuboid(hx, hy, hz)
            .density(0.0)
            .friction(0.35)
            .restitution(0.05)
            .collision_groups(groups)
            .solver_groups(groups)
            .user_data(owner.encode())
            .build();
        let collider_handle = self.w.insert_collider(collider, Some(body_handle));
        self.mark_dirty(crate::world::DirtyBy::Other);

        let wheel_count = spec.wheels.len();
        self.vehicle_bodies.insert(body_handle, vehicle_id);
        self.vehicles.insert(
            vehicle_id,
            VehicleBody {
                body: body_handle,
                collider: collider_handle,
                spec,
                controls: VehicleControls::default(),
                ai_drive: None,
                occupants: BTreeSet::new(),
                wheel_state: vec![WheelTelemetry::default(); wheel_count],
                prev_compression_m: vec![0.0; wheel_count],
                rpm: 800.0,
                altitude: 0.0,
                submerged: 0.0,
                pending_forces: Vec::new(),
                pending_torques: Vec::new(),
            },
        );
        Ok(())
    }

    /// Remove a vehicle rigid body and collider from the physics world.
    pub fn remove_vehicle(&mut self, vehicle_id: u32) -> bool {
        self.break_joints_for_vehicle(vehicle_id);
        let Some(v) = self.vehicles.remove(&vehicle_id) else {
            return false;
        };
        self.vehicle_bodies.remove(&v.body);
        self.before.forget(v.body);
        self.w.remove_body(v.body);
        self.mark_dirty(crate::world::DirtyBy::Other);
        true
    }

    pub(crate) fn is_vehicle_body(&self, h: RigidBodyHandle) -> bool {
        self.vehicle_bodies.contains_key(&h)
    }

    pub fn set_vehicle_controls(&mut self, vehicle_id: u32, controls: VehicleControls) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.ai_drive = None;
        v.controls = controls.sanitized();
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        true
    }

    /// Assign an autonomous waypoint route to a vehicle.
    pub fn set_vehicle_ai_drive(
        &mut self,
        vehicle_id: u32,
        mut drive: VehicleAiDrive,
    ) -> Result<(), String> {
        if drive.waypoints.is_empty() || drive.waypoints.len() > MAX_AI_WAYPOINTS {
            return Err(format!("ai_drive waypoints must have 1..={MAX_AI_WAYPOINTS} entries"));
        }
        if drive.waypoints.iter().any(|wp| !finite3(*wp)) {
            return Err("ai_drive waypoints must be finite".into());
        }
        if !drive.max_speed_kmh.is_finite() || drive.max_speed_kmh <= 0.0 {
            return Err("ai_drive max_speed_kmh must be finite and > 0".into());
        }
        if !drive.arrival_radius.is_finite() || drive.arrival_radius <= 0.0 {
            return Err("ai_drive arrival_radius must be finite and > 0".into());
        }
        if let Some(alt) = drive.cruise_altitude {
            if !alt.is_finite() {
                return Err("ai_drive cruise_altitude must be finite".into());
            }
        }
        drive.current_waypoint = drive.current_waypoint.min(drive.waypoints.len() - 1);
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let body_h = v.body;
        v.ai_drive = Some(drive);
        if let Some(b) = self.w.bodies.get_mut(body_h) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Clear any active AI driving route on a vehicle.
    pub fn clear_vehicle_ai_drive(&mut self, vehicle_id: u32) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.ai_drive = None;
        true
    }

    /// Drain collected vehicle AI arrival events since the last call.
    pub fn drain_vehicle_ai_arrivals(&mut self) -> Vec<VehicleAiArrived> {
        std::mem::take(&mut self.vehicle_ai_arrivals)
    }

    /// Attach a hitch, tow-chain, or winch joint between a vehicle and another vehicle or
    /// dynamic world reference rigid body.
    pub fn add_vehicle_joint(
        &mut self,
        joint_id: u64,
        spec: VehicleJointSpec,
    ) -> Result<(), String> {
        if self.vehicle_joints.len() >= MAX_VEHICLE_JOINTS_IN_WORLD
            && !self.vehicle_joints.contains_key(&joint_id)
        {
            return Err(format!(
                "vehicle joint capacity ({MAX_VEHICLE_JOINTS_IN_WORLD}) exceeded"
            ));
        }
        if !finite3(spec.anchor_a) || !finite3(spec.anchor_b) {
            return Err("vehicle joint anchors must be finite".into());
        }
        if !spec.rest_length.is_finite() || spec.rest_length < 0.0 {
            return Err("vehicle joint rest_length must be finite and >= 0".into());
        }
        if !spec.break_force.is_finite() || spec.break_force < 0.0 {
            return Err("vehicle joint break_force must be finite and >= 0".into());
        }
        if !spec.winch_speed.is_finite() || spec.winch_speed < 0.0 {
            return Err("vehicle joint winch_speed must be finite and >= 0".into());
        }
        let body_a = self
            .vehicles
            .get(&spec.vehicle_a)
            .map(|v| v.body)
            .ok_or_else(|| format!("unknown vehicle_a {}", spec.vehicle_a))?;
        let body_b = match spec.target {
            VehicleJointTarget::Vehicle(vid_b) => {
                if vid_b == spec.vehicle_a {
                    return Err("cannot attach a vehicle joint to the same vehicle".into());
                }
                self.vehicles
                    .get(&vid_b)
                    .map(|v| v.body)
                    .ok_or_else(|| format!("unknown target vehicle {vid_b}"))?
            }
            VehicleJointTarget::WorldRef(ref_id) => {
                if ref_id == 0 {
                    return Err("world_ref must be non-zero".into());
                }
                self.refs
                    .get(&ref_id)
                    .and_then(|bodies| {
                        bodies
                            .iter()
                            .copied()
                            .find(|&b| self.w.bodies.get(b).is_some_and(|rb| rb.is_dynamic()))
                    })
                    .ok_or_else(|| format!("world_ref {ref_id:#x} has no dynamic rigid body"))?
            }
        };

        self.remove_vehicle_joint(joint_id);

        let k = self.k;
        let rapier_joint = if matches!(spec.kind, VehicleJointKind::Hitch) {
            let pa = Vector::new(spec.anchor_a[0] * k, spec.anchor_a[1] * k, spec.anchor_a[2] * k);
            let pb = Vector::new(spec.anchor_b[0] * k, spec.anchor_b[1] * k, spec.anchor_b[2] * k);
            let j = SphericalJointBuilder::new()
                .local_anchor1(pa)
                .local_anchor2(pb)
                .contacts_enabled(false)
                .build();
            Some(self.w.impulse_joints.insert(body_a, body_b, j, true))
        } else {
            None
        };

        if let Some(b) = self.w.bodies.get_mut(body_a) {
            b.wake_up(true);
        }
        if let Some(b) = self.w.bodies.get_mut(body_b) {
            b.wake_up(true);
        }

        self.vehicle_joints.insert(
            joint_id,
            ActiveVehicleJoint {
                spec,
                body_a,
                body_b,
                rapier_joint,
                current_rest_length_u: spec.rest_length,
                target_rest_length_u: spec.rest_length,
            },
        );
        Ok(())
    }

    /// Remove a vehicle joint cleanly (including any underlying Rapier impulse joint).
    pub fn remove_vehicle_joint(&mut self, joint_id: u64) -> bool {
        let Some(j) = self.vehicle_joints.remove(&joint_id) else {
            return false;
        };
        if let Some(h) = j.rapier_joint {
            self.w.impulse_joints.remove(h, true);
        }
        true
    }

    /// Update the target rest length (game units, `>= 0.0`) of an active winch joint.
    pub fn set_vehicle_winch_length(
        &mut self,
        joint_id: u64,
        rest_length: f32,
    ) -> Result<(), String> {
        if !rest_length.is_finite() || rest_length < 0.0 {
            return Err("winch rest_length must be finite and >= 0".into());
        }
        let j = self
            .vehicle_joints
            .get_mut(&joint_id)
            .ok_or_else(|| format!("unknown vehicle joint {joint_id}"))?;
        if !matches!(j.spec.kind, VehicleJointKind::Winch) {
            return Err("set_vehicle_winch_length requires a winch joint".into());
        }
        j.target_rest_length_u = rest_length;
        let ba = j.body_a;
        let bb = j.body_b;
        if let Some(b) = self.w.bodies.get_mut(ba) {
            b.wake_up(true);
        }
        if let Some(b) = self.w.bodies.get_mut(bb) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Drain collected broken-joint events since the last call.
    pub fn drain_vehicle_joints_broken(&mut self) -> Vec<VehicleJointBroken> {
        std::mem::take(&mut self.vehicle_joints_broken)
    }

    pub(crate) fn break_joints_for_vehicle(&mut self, vehicle_id: u32) {
        let affected: Vec<(u64, u32)> = self
            .vehicle_joints
            .iter()
            .filter(|(_, j)| {
                j.spec.vehicle_a == vehicle_id
                    || matches!(j.spec.target, VehicleJointTarget::Vehicle(b) if b == vehicle_id)
            })
            .map(|(&id, j)| (id, j.spec.vehicle_a))
            .collect();
        for (jid, va) in affected {
            self.remove_vehicle_joint(jid);
            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                self.vehicle_joints_broken.push(VehicleJointBroken {
                    joint_id: jid,
                    vehicle_a: va,
                    reason: VehicleJointBreakReason::EndpointRemoved,
                });
            }
        }
    }

    pub(crate) fn break_joints_for_world_ref(&mut self, ref_id: u32) {
        let affected: Vec<(u64, u32)> = self
            .vehicle_joints
            .iter()
            .filter(|(_, j)| matches!(j.spec.target, VehicleJointTarget::WorldRef(r) if r == ref_id))
            .map(|(&id, j)| (id, j.spec.vehicle_a))
            .collect();
        for (jid, va) in affected {
            self.remove_vehicle_joint(jid);
            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                self.vehicle_joints_broken.push(VehicleJointBroken {
                    joint_id: jid,
                    vehicle_a: va,
                    reason: VehicleJointBreakReason::EndpointRemoved,
                });
            }
        }
    }

    pub fn set_vehicle_occupants(&mut self, vehicle_id: u32, occupants: impl IntoIterator<Item = u32>) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.occupants = occupants.into_iter().collect();
        true
    }

    /// Queue a bounded world-space force (Newtons) at a vehicle-local point (game units),
    /// integrated on the next physics substep.
    pub fn apply_vehicle_force(
        &mut self,
        vehicle_id: u32,
        force_n: [f32; 3],
        local_point_units: [f32; 3],
    ) -> Result<(), String> {
        if !finite3(force_n) || !finite3(local_point_units) {
            return Err("force and local_point must be finite".into());
        }
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let clamped = clamp_vec3(Vector::new(force_n[0], force_n[1], force_n[2]), MAX_VEHICLE_FORCE_N);
        if v.pending_forces.len() < 16 {
            v.pending_forces.push(PendingForce {
                force_n: [clamped.x, clamped.y, clamped.z],
                local_point_units,
            });
        }
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Queue a bounded world-space torque (N·m), integrated on the next physics substep.
    pub fn apply_vehicle_torque(&mut self, vehicle_id: u32, torque_nm: [f32; 3]) -> Result<(), String> {
        if !finite3(torque_nm) {
            return Err("torque must be finite".into());
        }
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let clamped = clamp_vec3(
            Vector::new(torque_nm[0], torque_nm[1], torque_nm[2]),
            MAX_VEHICLE_TORQUE_NM,
        );
        if v.pending_torques.len() < 16 {
            v.pending_torques.push([clamped.x, clamped.y, clamped.z]);
        }
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Snapshot committed vehicle telemetry (game units).
    pub fn vehicle_state(&self, vehicle_id: u32) -> Option<VehicleTelemetry> {
        let v = self.vehicles.get(&vehicle_id)?;
        let body = self.w.bodies.get(v.body)?;
        let k = self.k;
        let pose = body.position();
        let pos = [pose.translation.x / k, pose.translation.y / k, pose.translation.z / k];
        let q = pose.rotation;
        let rot = [q.x, q.y, q.z, q.w];
        let lv = body.linvel();
        let linear_vel = [lv.x / k, lv.y / k, lv.z / k];
        let av = body.angvel();
        let angular_vel = [av.x, av.y, av.z];
        let speed_mps = lv.length();
        let speed_kmh = speed_mps * 3.6;
        Some(VehicleTelemetry {
            pos,
            rot,
            linear_vel,
            angular_vel,
            speed_kmh,
            rpm: v.rpm,
            altitude: v.altitude,
            submerged: v.submerged,
            wheels: v.wheel_state.clone(),
        })
    }

    /// Drain collected vehicle impact events since the last call.
    pub fn drain_vehicle_impacts(&mut self) -> Vec<VehicleImpact> {
        std::mem::take(&mut self.vehicle_impacts)
    }

    /// Solve suspension, tires, bike gyro, hover/buoyancy, VTOL flight, and queued
    /// forces/torques for every active vehicle. Called ONCE per fixed substep in `PhysWorld::step`.
    pub(crate) fn drive_vehicles(&mut self) {
        if self.vehicles.is_empty() {
            return;
        }
        // Ensure queries see static/terrain geometry before casting wheel/altitude rays.
        if self.dirty {
            self.update_queries_no_hitvol();
        }
        let dt = self.params.dt.max(1e-4);
        let k = self.k;
        let gravity_mps2 = self.params.gravity * k;
        let vehicle_ids: Vec<u32> = self.vehicles.keys().copied().collect();

        for vid in vehicle_ids {
            let Some((body_h, drive_kind, mass, half_extents, wheels, tuning, mut controls, mut ai_drive, occupants, prev_comp, prev_spins, pending_forces, pending_torques)) =
                self.vehicles.get_mut(&vid).map(|v| {
                    let spins: Vec<f32> = v.wheel_state.iter().map(|w| w.spin_rad).collect();
                    (
                        v.body,
                        v.spec.drive_kind,
                        v.spec.mass,
                        v.spec.half_extents,
                        v.spec.wheels.clone(),
                        v.spec.tuning,
                        v.controls,
                        v.ai_drive.clone(),
                        v.occupants.clone(),
                        v.prev_compression_m.clone(),
                        spins,
                        std::mem::take(&mut v.pending_forces),
                        std::mem::take(&mut v.pending_torques),
                    )
                })
            else {
                continue;
            };

            let Some((pose, com_m, linvel, angvel)) = self.w.bodies.get(body_h).map(|b| {
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel())
            }) else {
                continue;
            };

            let rot = pose.rotation;
            let pos_m = pose.translation;
            let right_w = rot * Vector::new(1.0, 0.0, 0.0);
            let fwd_w = rot * Vector::new(0.0, 1.0, 0.0);
            let up_w = rot * Vector::new(0.0, 0.0, 1.0);
            let max_speed_mps = (tuning.max_speed_units * k).clamp(1.0, MAX_VEHICLE_LINVEL_MPS);
            let fwd_speed_mps = linvel.dot(fwd_w);

            // 0. Autonomous AI waypoint autopilot (Phase 2D.1, stepped once per substep).
            if let Some(ai) = ai_drive.as_mut() {
                let pos_u = [pos_m.x / k, pos_m.y / k, pos_m.z / k];
                let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                    .try_normalize()
                    .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);

                if !ai.completed && !ai.waypoints.is_empty() {
                    let wp = ai.waypoints[ai.current_waypoint.min(ai.waypoints.len() - 1)];
                    let dx = wp[0] - pos_u[0];
                    let dy = wp[1] - pos_u[1];
                    let horiz_dist = dx.hypot(dy);
                    let target_z = ai.cruise_altitude.unwrap_or(wp[2]);
                    let arrived = if matches!(drive_kind, DriveKind::VtolAircraft) {
                        horiz_dist <= ai.arrival_radius
                            && (target_z - pos_u[2]).abs() <= ai.arrival_radius.max(40.0)
                    } else {
                        horiz_dist <= ai.arrival_radius
                    };
                    if arrived {
                        let arrived_idx = ai.current_waypoint as u32;
                        let is_last = ai.current_waypoint + 1 >= ai.waypoints.len();
                        if ai.loop_route {
                            ai.current_waypoint = if is_last { 0 } else { ai.current_waypoint + 1 };
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: false,
                                });
                            }
                        } else if !is_last {
                            ai.current_waypoint += 1;
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: false,
                                });
                            }
                        } else {
                            ai.completed = true;
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: true,
                                });
                            }
                        }
                    }
                }

                if ai.completed {
                    if matches!(drive_kind, DriveKind::VtolAircraft) {
                        let last_wp = ai.waypoints.last().copied().unwrap_or(pos_u);
                        let target_z_m = ai.cruise_altitude.unwrap_or(last_wp[2]) * k;
                        let z_err_m = target_z_m - pos_m.z;
                        let az = (z_err_m * 2.5 - linvel.z * 2.2).clamp(-6.0, 8.0);
                        let req_force = mass * (gravity_mps2 + az);
                        let collective = req_force / tuning.vtol_lift_force.max(1.0);
                        controls = VehicleControls {
                            throttle: (-fwd_speed_mps * 0.4).clamp(-0.5, 0.5),
                            steer: (angvel.z * 0.6).clamp(-1.0, 1.0),
                            brake: 0.0,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: ((collective - 0.5) * 2.0).clamp(-1.0, 1.0),
                        };
                    } else {
                        controls = VehicleControls {
                            throttle: 0.0,
                            steer: 0.0,
                            brake: 1.0,
                            handbrake: true,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: 0.0,
                        };
                    }
                } else if !ai.waypoints.is_empty() {
                    let wp = ai.waypoints[ai.current_waypoint.min(ai.waypoints.len() - 1)];
                    let dx = wp[0] - pos_u[0];
                    let dy = wp[1] - pos_u[1];
                    let horiz_dist = dx.hypot(dy);
                    let inv_d = if horiz_dist > 1e-4 { 1.0 / horiz_dist } else { 0.0 };
                    let dir_x = dx * inv_d;
                    let dir_y = dy * inv_d;
                    let fwd_dot = dir_x * flat_fwd.x + dir_y * flat_fwd.y;
                    let right_dot = dir_x * flat_right.x + dir_y * flat_right.y;
                    let heading_err = right_dot.atan2(fwd_dot);
                    let target_mps = (ai.max_speed_kmh / 3.6).min(max_speed_mps);

                    if matches!(drive_kind, DriveKind::VtolAircraft) {
                        let target_z_m = ai.cruise_altitude.unwrap_or(wp[2]) * k;
                        let z_err_m = target_z_m - pos_m.z;
                        let az = (z_err_m * 2.5 - linvel.z * 2.2).clamp(-6.0, 8.0);
                        let req_force = mass * (gravity_mps2 + az);
                        let collective = req_force / tuning.vtol_lift_force.max(1.0);
                        let steer = (heading_err * 1.6 + angvel.z * 0.65).clamp(-1.0, 1.0);
                        let approach_mps = (horiz_dist * k * 0.7).min(target_mps);
                        let desired_mps = if fwd_dot > 0.2 { approach_mps * fwd_dot } else { 0.0 };
                        let throttle = ((desired_mps - fwd_speed_mps) * 0.35).clamp(-0.5, 1.0);
                        controls = VehicleControls {
                            throttle,
                            steer,
                            brake: 0.0,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: ((collective - 0.5) * 2.0).clamp(-1.0, 1.0),
                        };
                    } else {
                        let steer = (heading_err / 0.55).clamp(-1.0, 1.0);
                        let turn_factor =
                            1.0 - 0.55 * (heading_err.abs() / std::f32::consts::FRAC_PI_2).clamp(0.0, 1.0);
                        let is_final = !ai.loop_route && ai.current_waypoint + 1 >= ai.waypoints.len();
                        let approach_factor = if is_final {
                            let brake_dist = (ai.arrival_radius * 3.0).max(200.0);
                            (horiz_dist / brake_dist).clamp(0.25, 1.0)
                        } else {
                            1.0
                        };
                        let desired_mps = target_mps * turn_factor * approach_factor;
                        let speed_err = desired_mps - fwd_speed_mps;
                        let (throttle, brake) = if speed_err >= 0.0 {
                            ((speed_err / 3.5).clamp(0.18, 1.0), 0.0)
                        } else {
                            (0.0, ((-speed_err) / 5.0).clamp(0.0, 1.0))
                        };
                        controls = VehicleControls {
                            throttle,
                            steer,
                            brake,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: 0.0,
                        };
                    }
                }
            }

            // Filter out self and any mounted occupant actors/characters from raycasts.
            let mut filter = Filter {
                exclude: vec![Key::Ref(vid)],
                exclude_layers: layers::object_ignores(),
                no_actors: true,
                ..Filter::default()
            };
            for occ in &occupants {
                filter.exclude.push(Key::Character(*occ));
                filter.exclude.push(Key::Actor(*occ));
            }

            // Cast wheel rays (read-only borrow of self via Queries).
            let mut wheel_hits: Vec<Option<crate::world::RayHit>> = Vec::with_capacity(wheels.len());
            let chassis_altitude: f32;
            {
                let q = self.queries_no_hitvol();
                for w in &wheels {
                    let mount_m = pos_m + rot * Vector::new(w.mount[0] * k, w.mount[1] * k, w.mount[2] * k);
                    let origin_u = [mount_m.x / k, mount_m.y / k, mount_m.z / k];
                    let dir = [-up_w.x, -up_w.y, -up_w.z];
                    let hit = q.ray(origin_u, dir, w.travel + w.radius, &filter);
                    wheel_hits.push(hit);
                }
                let center_u = [pos_m.x / k, pos_m.y / k, pos_m.z / k];
                chassis_altitude = q
                    .ray(center_u, [0.0, 0.0, -1.0], 20_000.0, &filter)
                    .map(|h| (h.distance - half_extents[2]).max(0.0))
                    .unwrap_or(0.0);
            }

            let mut total_impulse = Vector::ZERO;
            let mut total_torque_impulse = Vector::ZERO;
            let mut new_wheel_state = Vec::with_capacity(wheels.len());
            let mut new_prev_comp = vec![0.0f32; wheels.len()];
            let mut grounded_count = 0usize;
            let mut driven_count = 0usize;
            for w in &wheels {
                if w.driven {
                    driven_count += 1;
                }
            }
            for h in &wheel_hits {
                if h.is_some() {
                    grounded_count += 1;
                }
            }

            // 1. Raycast N-wheel suspension + combined-traction tire solver.
            for (idx, w) in wheels.iter().enumerate() {
                let prev_c = prev_comp.get(idx).copied().unwrap_or(0.0);
                let prev_spin = prev_spins.get(idx).copied().unwrap_or(0.0);
                let Some(hit) = wheel_hits[idx] else {
                    new_wheel_state.push(WheelTelemetry {
                        grounded: false,
                        slip: 0.0,
                        travel: 0.0,
                        contact_pos: [0.0; 3],
                        spin_rad: prev_spin,
                    });
                    continue;
                };

                let comp_u = (w.travel + w.radius - hit.distance).clamp(0.0, w.travel);
                let comp_m = comp_u * k;
                new_prev_comp[idx] = comp_m;
                let comp_vel = (comp_m - prev_c) / dt;

                let spring_f = w.stiffness * comp_m + w.damping * comp_vel;
                let f_n = spring_f.clamp(0.0, mass * gravity_mps2 * 4.0);

                let contact_m = Vector::new(hit.point[0] * k, hit.point[1] * k, hit.point[2] * k);
                let r_arm = contact_m - com_m;
                let v_pt = linvel + angvel.cross(r_arm);

                // Suspension force along world hit normal / chassis up.
                let hit_n = Vector::new(hit.normal[0], hit.normal[1], hit.normal[2])
                    .try_normalize()
                    .unwrap_or(up_w);
                let susp_imp = hit_n * (f_n * dt);
                total_impulse += susp_imp;
                total_torque_impulse += r_arm.cross(susp_imp);

                // Steered wheel basis on the contact plane.
                let steer_angle = if w.steerable {
                    -controls.steer * w.max_steer_rad.clamp(0.0, 1.2)
                } else {
                    0.0
                };
                let steer_rot = Rotation::from_axis_angle(up_w, steer_angle);
                let mut wheel_fwd = steer_rot * fwd_w;
                wheel_fwd = (wheel_fwd - hit_n * wheel_fwd.dot(hit_n))
                    .try_normalize()
                    .unwrap_or(fwd_w);
                let wheel_right = wheel_fwd.cross(hit_n).try_normalize().unwrap_or(right_w);

                let v_long = v_pt.dot(wheel_fwd);
                let v_lat = v_pt.dot(wheel_right);

                let grip_eff = if controls.handbrake && !w.steerable {
                    w.grip * 0.3
                } else {
                    w.grip
                };
                let max_tire_f = f_n * grip_eff.clamp(0.1, 5.0);

                // Lateral friction.
                let denom = (grounded_count.max(1) as f32) * dt;
                let raw_lat = (-v_lat * mass / denom) * 0.7;
                let mut f_lat = raw_lat.clamp(-max_tire_f, max_tire_f);

                // Longitudinal drive, brake & rolling resistance.
                let mut f_long = 0.0f32;
                if w.driven && controls.throttle.abs() > 1e-3 && !controls.handbrake {
                    let speed_ratio = (fwd_speed_mps.abs() / max_speed_mps).clamp(0.0, 1.0);
                    let same_dir = controls.throttle * fwd_speed_mps >= 0.0;
                    let taper = if same_dir { (1.0 - speed_ratio).max(0.05) } else { 1.0 };
                    f_long += controls.throttle * (tuning.engine_force / (driven_count.max(1) as f32)) * taper;
                }
                let brake_eff = if controls.handbrake { 1.0 } else { controls.brake };
                if brake_eff > 1e-3 {
                    let brake_cap = (tuning.brake_force / (wheels.len().max(1) as f32)) * brake_eff;
                    let stop_f = (-v_long * mass / denom).clamp(-brake_cap, brake_cap);
                    f_long += stop_f;
                } else {
                    // Gentle rolling resistance when coasting.
                    f_long += (-v_long * 0.15 * f_n).clamp(-max_tire_f * 0.25, max_tire_f * 0.25);
                }

                // Combined traction circle clamp.
                let combined = f_long.hypot(f_lat);
                let mut slip = 0.0f32;
                if combined > max_tire_f && combined > 1e-4 {
                    let scale = max_tire_f / combined;
                    f_long *= scale;
                    f_lat *= scale;
                    slip = ((combined - max_tire_f) / max_tire_f.max(1.0)).clamp(0.0, 1.0);
                } else if v_lat.abs() > 1.0 {
                    slip = (v_lat.abs() / (v_long.abs() + 4.0)).clamp(0.0, 1.0);
                }

                let tire_imp = (wheel_fwd * f_long + wheel_right * f_lat) * dt;
                // Apply slightly closer to COM height to keep high-grip cornering from flipping cars.
                let tire_arm = Vector::new(r_arm.x, r_arm.y, r_arm.z * 0.35);
                total_impulse += tire_imp;
                total_torque_impulse += tire_arm.cross(tire_imp);

                let wheel_r_m = (w.radius * k).max(0.05);
                let spin_rad = (prev_spin + (v_long / wheel_r_m) * dt) % std::f32::consts::TAU;
                new_wheel_state.push(WheelTelemetry {
                    grounded: true,
                    slip,
                    travel: comp_u,
                    contact_pos: hit.point,
                    spin_rad,
                });
            }

            // Anti-roll bar for multi-wheel vehicles.
            if matches!(drive_kind, DriveKind::Wheeled) && wheels.len() >= 2 && tuning.anti_roll > 0.0 {
                for i in 0..wheels.len() {
                    if wheels[i].mount[0] >= 0.0 {
                        continue;
                    }
                    // Find right-side partner with closest Y coordinate.
                    if let Some((j, _)) = wheels
                        .iter()
                        .enumerate()
                        .filter(|(_, w)| w.mount[0] > 0.0)
                        .min_by(|(_, a), (_, b)| {
                            (a.mount[1] - wheels[i].mount[1])
                                .abs()
                                .total_cmp(&(b.mount[1] - wheels[i].mount[1]).abs())
                        })
                    {
                        let diff = new_prev_comp[i] - new_prev_comp[j];
                        let anti_f = (diff * tuning.anti_roll).clamp(-mass * gravity_mps2, mass * gravity_mps2);
                        let arm_l = rot * Vector::new(wheels[i].mount[0] * k, wheels[i].mount[1] * k, 0.0);
                        let arm_r = rot * Vector::new(wheels[j].mount[0] * k, wheels[j].mount[1] * k, 0.0);
                        total_torque_impulse += arm_l.cross(-up_w * (anti_f * dt));
                        total_torque_impulse += arm_r.cross(up_w * (anti_f * dt));
                    }
                }
            }

            // 2. DriveKind::Bike speed-dependent lean-banking gyro stabilization.
            if matches!(drive_kind, DriveKind::Bike) {
                let speed_factor = (linvel.length() / 10.0).clamp(0.0, 1.0);
                let target_lean = controls.steer * tuning.bike_lean_max_rad.clamp(0.0, 0.9) * speed_factor;
                // Roll angle: dot(right_w, world_up) ≈ -sin(roll).
                let current_roll = (-right_w.z).clamp(-1.0, 1.0).asin();
                let roll_rate = angvel.dot(fwd_w);
                let kp = mass * 18.0;
                let kd = mass * 4.5;
                let lean_torque = ((target_lean - current_roll) * kp - roll_rate * kd)
                    .clamp(-MAX_VEHICLE_TORQUE_NM, MAX_VEHICLE_TORQUE_NM);
                total_torque_impulse += fwd_w * (lean_torque * dt);
            }

            // 3. DriveKind::HoverBoat multi-point buoyancy / hover cushion + thrust/rudder.
            let mut submerged_frac = 0.0f32;
            if matches!(drive_kind, DriveKind::HoverBoat) {
                let corners_local = [
                    [-half_extents[0] * 0.75, half_extents[1] * 0.75, -half_extents[2]],
                    [half_extents[0] * 0.75, half_extents[1] * 0.75, -half_extents[2]],
                    [-half_extents[0] * 0.75, -half_extents[1] * 0.75, -half_extents[2]],
                    [half_extents[0] * 0.75, -half_extents[1] * 0.75, -half_extents[2]],
                ];
                let hover_h_u = tuning.hover_height.max(4.0);
                let corner_force_cap = mass * gravity_mps2 * tuning.buoyancy_strength.clamp(0.5, 6.0) * 0.5;
                let mut submerged_hits = 0u32;
                let mut corner_support: [(Vector, f32); 4] = [(Vector::ZERO, 0.0); 4];

                let mut corner_water: [Option<f32>; 4] = [None; 4];
                let mut corner_p_m: [Vector; 4] = [Vector::ZERO; 4];
                let mut corner_p_u: [[f32; 3]; 4] = [[0.0; 3]; 4];
                for (ci, cl) in corners_local.iter().enumerate() {
                    let p_m = pos_m + rot * Vector::new(cl[0] * k, cl[1] * k, cl[2] * k);
                    let p_u = [p_m.x / k, p_m.y / k, p_m.z / k];
                    corner_p_m[ci] = p_m;
                    corner_p_u[ci] = p_u;
                    corner_water[ci] = self.water_surface_for(p_u);
                }

                {
                    let q = self.queries_no_hitvol();
                    for ci in 0..4 {
                        let p_m = corner_p_m[ci];
                        let p_u = corner_p_u[ci];
                        let water_z = corner_water[ci];
                        let ground_z = q
                            .ray(p_u, [0.0, 0.0, -1.0], hover_h_u + half_extents[2] * 2.0, &filter)
                            .map(|h| p_u[2] - h.distance);
                        let support_z = match (water_z, ground_z) {
                            (Some(wz), Some(gz)) => Some(wz.max(gz)),
                            (Some(wz), None) => Some(wz),
                            (None, Some(gz)) => Some(gz),
                            (None, None) => None,
                        };
                        if let Some(wz) = water_z {
                            if p_u[2] <= wz + hover_h_u * 0.25 {
                                submerged_hits += 1;
                            }
                        }
                        if let Some(sz) = support_z {
                            let target_z = sz + hover_h_u;
                            let depth_u = (target_z - p_u[2]).clamp(0.0, hover_h_u * 2.5);
                            if depth_u > 0.0 {
                                let ratio = depth_u / hover_h_u;
                                let r_arm = p_m - com_m;
                                let v_z = (linvel + angvel.cross(r_arm)).z;
                                let f_up = (mass * gravity_mps2 * 0.25 * tuning.buoyancy_strength * ratio
                                    - v_z * mass * 0.85)
                                    .clamp(0.0, corner_force_cap);
                                corner_support[ci] = (r_arm, f_up);
                            }
                        }
                    }
                }
                submerged_frac = (submerged_hits as f32) / 4.0;
                for (r_arm, f_up) in corner_support {
                    if f_up > 0.0 {
                        let imp = Vector::new(0.0, 0.0, f_up * dt);
                        total_impulse += imp;
                        total_torque_impulse += r_arm.cross(imp);
                    }
                }
                // Horizontal thrust & rudder torque.
                let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                    .try_normalize()
                    .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);
                let speed_ratio = (linvel.length() / max_speed_mps).clamp(0.0, 1.0);
                let thrust_f = controls.throttle * tuning.engine_force * (1.0 - speed_ratio * 0.85);
                total_impulse += flat_fwd * (thrust_f * dt);
                // Keel lateral drag.
                let lat_v = linvel.dot(flat_right);
                total_impulse += flat_right * (-lat_v * mass * 1.4 * dt);
                // Rudder yaw.
                let yaw_t = -controls.steer * tuning.vtol_torque.max(mass * 3.5);
                total_torque_impulse += Vector::new(0.0, 0.0, yaw_t * dt);
            }

            // 4. DriveKind::VtolAircraft collective lift + cyclic pitch/roll/yaw + aero drag.
            if matches!(drive_kind, DriveKind::VtolAircraft) {
                let collective = (0.5 + 0.5 * controls.lift).clamp(0.0, 1.0);
                let lift_f = collective * tuning.vtol_lift_force.clamp(0.0, MAX_VEHICLE_FORCE_N);
                total_impulse += up_w * (lift_f * dt);
                // Forward cruise thrust.
                if controls.throttle.abs() > 1e-3 {
                    total_impulse += fwd_w * (controls.throttle * tuning.engine_force * dt);
                }
                // Cyclic pitch (around +X right), roll (around +Y forward), yaw (around +Z up).
                let t_mag = tuning.vtol_torque.clamp(0.0, MAX_VEHICLE_TORQUE_NM);
                let ctrl_torque = right_w * (controls.pitch * t_mag)
                    + fwd_w * (controls.roll * t_mag)
                    + up_w * (-controls.steer * t_mag);
                total_torque_impulse += ctrl_torque * dt;
                // Gentle auto-leveling when cyclic pitch/roll inputs are neutral.
                if controls.pitch.abs() < 0.05 && controls.roll.abs() < 0.05 {
                    let level_axis = up_w.cross(Vector::new(0.0, 0.0, 1.0));
                    total_torque_impulse += level_axis * (mass * 6.0 * dt);
                }
                // AI lateral drift damping so VTOL air-taxi tracks waypoints and hovers crisply.
                if ai_drive.is_some() {
                    let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                        .try_normalize()
                        .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                    let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);
                    let lat_v = linvel.dot(flat_right);
                    let lat_damp = (-lat_v * mass * 2.2).clamp(-tuning.engine_force, tuning.engine_force);
                    total_impulse += flat_right * (lat_damp * dt);
                }
            }

            // 5. Queued external forces & torques from `apply-force` / `apply-torque`.
            for pf in pending_forces {
                let f = Vector::new(pf.force_n[0], pf.force_n[1], pf.force_n[2]);
                let p_w = pos_m + rot * Vector::new(
                    pf.local_point_units[0] * k,
                    pf.local_point_units[1] * k,
                    pf.local_point_units[2] * k,
                );
                let imp = f * dt;
                total_impulse += imp;
                total_torque_impulse += (p_w - com_m).cross(imp);
            }
            for pt in pending_torques {
                let t = Vector::new(pt[0], pt[1], pt[2]);
                total_torque_impulse += t * dt;
            }

            // Apply impulses and enforce strict finite velocity clamps.
            if let Some(body) = self.w.bodies.get_mut(body_h) {
                if total_impulse.length_squared() > 1e-12 && total_impulse.is_finite() {
                    body.apply_impulse(total_impulse, true);
                }
                if total_torque_impulse.length_squared() > 1e-12 && total_torque_impulse.is_finite() {
                    body.apply_torque_impulse(total_torque_impulse, true);
                }
                let lv = clamp_vec3(body.linvel(), MAX_VEHICLE_LINVEL_MPS);
                let av = clamp_vec3(body.angvel(), MAX_VEHICLE_ANGVEL_RAD);
                body.set_linvel(lv, false);
                body.set_angvel(av, false);
            }

            // Update telemetry (RPM, altitude, submerged, wheels).
            let target_rpm = 800.0
                + (controls.throttle.abs() * 2400.0)
                + ((linvel.length() / max_speed_mps).clamp(0.0, 1.2) * 3800.0);
            if let Some(v) = self.vehicles.get_mut(&vid) {
                v.controls = controls;
                v.ai_drive = ai_drive;
                v.wheel_state = new_wheel_state;
                v.prev_compression_m = new_prev_comp;
                v.rpm = v.rpm + (target_rpm - v.rpm) * (8.0 * dt).clamp(0.0, 1.0);
                v.altitude = chassis_altitude;
                v.submerged = submerged_frac;
            }
        }
    }

    /// Solve hitch break checks and tow-chain / winch taut-distance constraints once per substep.
    pub(crate) fn drive_vehicle_joints(&mut self) {
        if self.vehicle_joints.is_empty() {
            return;
        }
        let dt = self.params.dt.max(1e-4);
        let k = self.k;
        let joint_ids: Vec<u64> = self.vehicle_joints.keys().copied().collect();

        for jid in joint_ids {
            let Some((spec, body_a, body_b, rapier_joint, mut curr_rest_u, target_rest_u)) =
                self.vehicle_joints.get(&jid).map(|j| {
                    (
                        j.spec,
                        j.body_a,
                        j.body_b,
                        j.rapier_joint,
                        j.current_rest_length_u,
                        j.target_rest_length_u,
                    )
                })
            else {
                continue;
            };

            let alive_a = self.vehicles.contains_key(&spec.vehicle_a)
                && self.w.bodies.get(body_a).is_some();
            let alive_b = match spec.target {
                VehicleJointTarget::Vehicle(vb) => {
                    self.vehicles.contains_key(&vb) && self.w.bodies.get(body_b).is_some()
                }
                VehicleJointTarget::WorldRef(_) => self.w.bodies.get(body_b).is_some(),
            };
            if !alive_a || !alive_b {
                self.remove_vehicle_joint(jid);
                if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                    self.vehicle_joints_broken.push(VehicleJointBroken {
                        joint_id: jid,
                        vehicle_a: spec.vehicle_a,
                        reason: VehicleJointBreakReason::EndpointRemoved,
                    });
                }
                continue;
            }

            let (pose_a, com_a, lv_a, av_a, mass_a) = {
                let b = &self.w.bodies[body_a];
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel(), b.mass().max(1.0))
            };
            let (pose_b, com_b, lv_b, av_b, mass_b) = {
                let b = &self.w.bodies[body_b];
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel(), b.mass().max(1.0))
            };
            let pa_local = Vector::new(spec.anchor_a[0] * k, spec.anchor_a[1] * k, spec.anchor_a[2] * k);
            let pb_local = Vector::new(spec.anchor_b[0] * k, spec.anchor_b[1] * k, spec.anchor_b[2] * k);
            let p_a = pose_a.translation + pose_a.rotation * pa_local;
            let p_b = pose_b.translation + pose_b.rotation * pb_local;
            let delta = p_b - p_a;
            let dist_m = delta.length();
            let m_eff = (mass_a * mass_b) / (mass_a + mass_b).max(1e-3);

            match spec.kind {
                VehicleJointKind::Hitch => {
                    if spec.break_force > 0.0 {
                        // Estimate hitch tension from Rapier joint impulse and anchor separation.
                        let mut force_n = 0.0f32;
                        if let Some(jh) = rapier_joint {
                            if let Some(j) = self.w.impulse_joints.get(jh) {
                                let imp_mag = j.impulses.iter().take(3).map(|x| x * x).sum::<f32>().sqrt();
                                if imp_mag.is_finite() {
                                    force_n = force_n.max(imp_mag / dt);
                                }
                            }
                        }
                        if dist_m > 0.02 {
                            let sep_force = dist_m * m_eff * 240.0;
                            force_n = force_n.max(sep_force);
                        }
                        if force_n > spec.break_force {
                            self.remove_vehicle_joint(jid);
                            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                                self.vehicle_joints_broken.push(VehicleJointBroken {
                                    joint_id: jid,
                                    vehicle_a: spec.vehicle_a,
                                    reason: VehicleJointBreakReason::Overstressed,
                                });
                            }
                        }
                    }
                }
                VehicleJointKind::TowChain | VehicleJointKind::Winch => {
                    if matches!(spec.kind, VehicleJointKind::Winch) {
                        if spec.winch_speed > 0.0 {
                            let max_delta = spec.winch_speed * dt;
                            let diff = target_rest_u - curr_rest_u;
                            curr_rest_u = if diff.abs() <= max_delta {
                                target_rest_u
                            } else {
                                curr_rest_u + diff.signum() * max_delta
                            }
                            .max(0.0);
                        } else {
                            curr_rest_u = target_rest_u.max(0.0);
                        }
                        if let Some(j) = self.vehicle_joints.get_mut(&jid) {
                            j.current_rest_length_u = curr_rest_u;
                        }
                    }

                    let rest_m = (curr_rest_u * k).max(0.0);
                    // Pull ONLY when taut (`dist_m > rest_m`), never push when slack.
                    if dist_m > rest_m && dist_m > 1e-5 {
                        let dir = delta / dist_m;
                        let stretch_m = dist_m - rest_m;
                        let r_a = p_a - com_a;
                        let r_b = p_b - com_b;
                        let v_a = lv_a + av_a.cross(r_a);
                        let v_b = lv_b + av_b.cross(r_b);
                        let v_sep = (v_b - v_a).dot(dir);

                        let k_spring = m_eff * 180.0;
                        let c_damp = m_eff * 18.0;
                        let tension_n = (k_spring * stretch_m + c_damp * v_sep).clamp(0.0, MAX_VEHICLE_FORCE_N);

                        if spec.break_force > 0.0 && tension_n > spec.break_force {
                            self.remove_vehicle_joint(jid);
                            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                                self.vehicle_joints_broken.push(VehicleJointBroken {
                                    joint_id: jid,
                                    vehicle_a: spec.vehicle_a,
                                    reason: VehicleJointBreakReason::Overstressed,
                                });
                            }
                            continue;
                        }

                        if tension_n > 1e-4 {
                            let imp = dir * (tension_n * dt);
                            if let Some(ba) = self.w.bodies.get_mut(body_a) {
                                ba.apply_impulse(imp, true);
                                ba.apply_torque_impulse(r_a.cross(imp), true);
                            }
                            if let Some(bb) = self.w.bodies.get_mut(body_b) {
                                bb.apply_impulse(-imp, true);
                                bb.apply_torque_impulse(r_b.cross(-imp), true);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Collect significant collision impulses on vehicle bodies after `step_world()`.
    pub(crate) fn collect_vehicle_impacts(&mut self) {
        if self.vehicles.is_empty() {
            return;
        }
        let k = self.k;
        let mut events = Vec::new();
        for (&vid, v) in &self.vehicles {
            let threshold = v.spec.tuning.impact_threshold.max(10.0);
            for pair in self.w.contact_pairs_with(v.collider) {
                let other_c = if pair.collider1 == v.collider {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let other_owner = self
                    .w
                    .colliders
                    .get(other_c)
                    .and_then(|co| Owner::decode(co.user_data));
                let hit_ref = match other_owner {
                    Some(Owner::Ref { form_id, .. }) if form_id == vid => continue,
                    Some(Owner::Ref { form_id, .. }) => Some(form_id),
                    Some(Owner::Actor { form_id, .. }) => {
                        if v.occupants.contains(&form_id) {
                            continue;
                        }
                        Some(form_id)
                    }
                    Some(Owner::Character { id }) => {
                        if v.occupants.contains(&id) {
                            continue;
                        }
                        Some(id)
                    }
                    _ => None,
                };
                let mut best_imp = 0.0f32;
                let mut best_point = [0.0f32; 3];
                let mut best_normal = [0.0f32, 0.0, 1.0];
                for manifold in pair.manifolds() {
                    let n = if pair.collider1 == v.collider {
                        manifold.data.normal
                    } else {
                        -manifold.data.normal
                    };
                    for pt in &manifold.points {
                        let imp = pt.data.impulse.abs();
                        if imp > best_imp {
                            best_imp = imp;
                            let world_p = if pair.collider1 == v.collider {
                                self.w.colliders.get(v.collider).map(|c| c.position().transform_point(pt.local_p1))
                            } else {
                                self.w.colliders.get(v.collider).map(|c| c.position().transform_point(pt.local_p2))
                            };
                            if let Some(wp) = world_p {
                                best_point = [wp.x / k, wp.y / k, wp.z / k];
                            }
                            best_normal = [n.x, n.y, n.z];
                        }
                    }
                }
                if best_imp >= threshold && best_imp.is_finite() {
                    events.push(VehicleImpact {
                        vehicle_id: vid,
                        hit_ref,
                        impulse: best_imp,
                        point: best_point,
                        normal: best_normal,
                    });
                }
            }
        }
        for ev in events {
            if self.vehicle_impacts.len() < MAX_IMPACT_EVENTS_PER_WORLD {
                self.vehicle_impacts.push(ev);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::{primitive_object, BoundsMeaning, Primitive, PrimitiveKind};
    use crate::world::{PhysParams, RefPose};

    fn static_box(half_extents: [f32; 3], layer: u8) -> fnv_collide::CollisionObject {
        primitive_object(
            &Primitive {
                bounds: half_extents,
                kind: PrimitiveKind::Box,
                layer: Some(u32::from(layer)),
            },
            BoundsMeaning::HalfExtents,
        )
        .expect("static box")
    }

    fn flat_ground_world() -> PhysWorld {
        let mut w = PhysWorld::new(PhysParams::default());
        let floor = static_box([5000.0, 5000.0, 20.0], layers::GROUND);
        w.add_ref(
            &RefPose {
                form_id: 1,
                position: [0.0, 0.0, -20.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[floor],
        );
        w.update_queries();
        w
    }

    fn buggy_wheels() -> Vec<WheelSpec> {
        let mk = |x: f32, y: f32, steerable: bool, driven: bool| WheelSpec {
            mount: [x, y, -20.0],
            radius: 22.0,
            travel: 24.0,
            stiffness: 24_000.0,
            damping: 3_200.0,
            steerable,
            driven,
            max_steer_rad: 0.55,
            grip: 1.6,
        };
        vec![
            mk(-46.0, 72.0, true, false),
            mk(46.0, 72.0, true, false),
            mk(-46.0, -68.0, false, true),
            mk(46.0, -68.0, false, true),
        ]
    }

    #[test]
    fn wheeled_buggy_suspension_accelerates_steers_and_brakes_without_nan() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 1;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        // Settle onto suspension.
        for _ in 0..90 {
            w.step();
        }
        let settled = w.vehicle_state(vid).expect("state");
        assert!(settled.wheels.iter().all(|wh| wh.grounded), "all 4 wheels should be grounded: {:?}", settled.wheels);
        assert!(settled.pos[2] > 20.0 && settled.pos[2] < 80.0, "resting height z={}", settled.pos[2]);

        // Accelerate forward (+Y).
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..120 {
            w.step();
        }
        let driving = w.vehicle_state(vid).expect("driving state");
        assert!(driving.pos[1] > 120.0, "buggy should accelerate along +Y, got y={}", driving.pos[1]);
        assert!(driving.speed_kmh > 10.0, "speed_kmh should exceed 10, got {}", driving.speed_kmh);
        assert!(driving.rpm > 1200.0);

        // Brake to a stop.
        w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() });
        for _ in 0..180 {
            w.step();
        }
        let braked = w.vehicle_state(vid).expect("braked state");
        assert!(braked.speed_kmh < driving.speed_kmh * 0.4, "braking should slow buggy: {} vs {}", braked.speed_kmh, driving.speed_kmh);
        assert!(braked.pos.iter().all(|v| v.is_finite()));
        assert!(braked.rot.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn bike_stays_upright_with_lean_gyro() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 2;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Bike,
                mass: 240.0,
                half_extents: [18.0, 65.0, 24.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: vec![
                    WheelSpec {
                        mount: [0.0, 52.0, -14.0],
                        radius: 20.0,
                        travel: 18.0,
                        stiffness: 12_000.0,
                        damping: 1_800.0,
                        steerable: true,
                        driven: false,
                        max_steer_rad: 0.5,
                        grip: 1.8,
                    },
                    WheelSpec {
                        mount: [0.0, -52.0, -14.0],
                        radius: 20.0,
                        travel: 18.0,
                        stiffness: 12_000.0,
                        damping: 1_800.0,
                        steerable: false,
                        driven: true,
                        max_steer_rad: 0.0,
                        grip: 1.8,
                    },
                ],
                tuning: VehicleTuning {
                    engine_force: 5_500.0,
                    brake_force: 8_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn bike");

        w.set_vehicle_controls(vid, VehicleControls { throttle: 0.7, steer: 0.3, ..Default::default() });
        for _ in 0..120 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("bike state");
        let q = Rotation::from_xyzw(st.rot[0], st.rot[1], st.rot[2], st.rot[3]);
        let up = q * Vector::new(0.0, 0.0, 1.0);
        assert!(up.z > 0.75, "bike should stay upright while banking, up.z={}", up.z);
        assert!(st.pos[1] > 40.0, "bike should advance forward, y={}", st.pos[1]);
    }

    #[test]
    fn hover_boat_floats_at_water_equilibrium_and_thrusts() {
        let mut w = PhysWorld::new(PhysParams::default());
        w.set_water(crate::water::WaterArea::Interior, Some(100.0));
        let vid = VEHICLE_PHYS_ID_BASE + 3;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::HoverBoat,
                mass: 650.0,
                half_extents: [60.0, 110.0, 24.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    engine_force: 8_000.0,
                    hover_height: 26.0,
                    buoyancy_strength: 1.8,
                    ..Default::default()
                },
                position: [0.0, 0.0, 130.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn boat");

        w.set_vehicle_controls(vid, VehicleControls { throttle: 0.8, ..Default::default() });
        for _ in 0..150 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("boat state");
        assert!(st.pos[2] > 95.0 && st.pos[2] < 185.0, "hover-boat should float near water z=100, got {}", st.pos[2]);
        assert!(st.pos[1] > 60.0, "hover-boat should thrust forward, y={}", st.pos[1]);
    }

    #[test]
    fn vtol_aircraft_climbs_and_hovers() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 4;
        let mass = 1200.0;
        let g_mps2 = w.params.gravity / w.params.units_per_metre;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::VtolAircraft,
                mass,
                half_extents: [80.0, 120.0, 40.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    vtol_lift_force: mass * g_mps2 * 2.0,
                    vtol_torque: mass * 4.0,
                    engine_force: 10_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn vtol");

        w.set_vehicle_controls(vid, VehicleControls { lift: 0.8, throttle: 0.4, ..Default::default() });
        for _ in 0..90 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("vtol state");
        assert!(st.pos[2] > 180.0, "vtol should climb with positive lift, z={}", st.pos[2]);
        assert!(st.altitude > 100.0, "vtol altitude should reflect climb, alt={}", st.altitude);
    }

    #[test]
    fn apply_force_torque_and_impact_collection_work() {
        let mut w = flat_ground_world();
        // Place a solid wall at y = 160.
        let wall = static_box([300.0, 20.0, 200.0], layers::STATIC);
        w.add_ref(
            &RefPose {
                form_id: 99,
                position: [0.0, 160.0, 100.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[wall],
        );
        w.update_queries();

        let vid = VEHICLE_PHYS_ID_BASE + 5;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 800.0,
                half_extents: [45.0, 60.0, 24.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    impact_threshold: 50.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn");

        // Push into the wall with apply_vehicle_force & apply_vehicle_torque.
        let mut saw_wall_hit = false;
        for _ in 0..90 {
            w.apply_vehicle_force(vid, [0.0, 40_000.0, 0.0], [0.0, 0.0, 0.0]).unwrap();
            w.apply_vehicle_torque(vid, [0.0, 0.0, 500.0]).unwrap();
            w.step();
            for imp in w.drain_vehicle_impacts() {
                if imp.vehicle_id == vid && imp.hit_ref == Some(99) && imp.impulse >= 50.0 {
                    saw_wall_hit = true;
                }
            }
        }
        assert!(saw_wall_hit, "vehicle colliding with wall ref 99 should emit VehicleImpact");
        assert!(w.remove_vehicle(vid));
        assert!(w.vehicle_state(vid).is_none());
    }

    #[test]
    fn wheeled_vehicle_accelerates_smoothly_with_character_in_seat() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 6;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        let mut ch = w.add_character(0x14, crate::CharacterParams::default(), [0.0, 0.0, 50.0]);
        w.set_vehicle_occupants(vid, [0x14]);
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..120 {
            if let Some(st) = w.vehicle_state(vid) {
                // Place kinematic character capsule directly inside the chassis seat every substep.
                w.place_character(&mut ch, st.pos);
            }
            w.step();
        }
        let st = w.vehicle_state(vid).expect("driving state with occupant");
        assert!(st.pos[1] > 150.0, "occupant capsule must not impede forward drive, y={}", st.pos[1]);
        assert!(st.speed_kmh > 15.0, "speed_kmh should exceed 15 with occupant seated, got {}", st.speed_kmh);
        assert!(st.pos[2] > 15.0 && st.pos[2] < 80.0, "occupant capsule must not catapult vehicle, z={}", st.pos[2]);
    }

    #[test]
    fn huge_finite_quat_and_force_torque_rescale_without_overflow() {
        let q = sanitize_quat([1e20, 0.0, 0.0, 0.0]).expect("huge finite quat must normalize");
        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        assert!((len - 1.0).abs() < 1e-5, "expected unit quat, got {q:?}");
        assert!((q.x - 1.0).abs() < 1e-5, "expected [1,0,0,0], got {q:?}");

        let f = clamp_vec3(Vector::new(1e20, 0.0, 0.0), MAX_VEHICLE_FORCE_N);
        assert!(f.is_finite());
        assert!((f.x - MAX_VEHICLE_FORCE_N).abs() < 1.0, "got {f:?}");

        let t = clamp_vec3(Vector::new(1e20, 0.0, 0.0), MAX_VEHICLE_TORQUE_NM);
        assert!(t.is_finite());
        assert!((t.x - MAX_VEHICLE_TORQUE_NM).abs() < 1.0, "got {t:?}");
    }

    fn trailer_wheels() -> Vec<WheelSpec> {
        let mk = |x: f32, y: f32| WheelSpec {
            mount: [x, y, -16.0],
            radius: 20.0,
            travel: 20.0,
            stiffness: 18_000.0,
            damping: 2_600.0,
            steerable: false,
            driven: false,
            max_steer_rad: 0.0,
            grip: 1.5,
        };
        vec![mk(-42.0, -18.0), mk(42.0, -18.0)]
    }

    #[test]
    fn ai_wheeled_vehicle_navigates_multi_waypoint_route_and_completes() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 10;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        for _ in 0..60 {
            w.step();
        }
        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[0.0, 350.0, 40.0], [220.0, 650.0, 40.0]],
                max_speed_kmh: 35.0,
                loop_route: false,
                arrival_radius: 90.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set ai drive");

        let mut arrivals = Vec::new();
        for _ in 0..720 {
            w.step();
            arrivals.extend(w.drain_vehicle_ai_arrivals());
            if arrivals.iter().any(|a| a.completed) {
                break;
            }
        }
        assert!(
            arrivals.iter().any(|a| a.vehicle_id == vid && a.waypoint_index == 0 && !a.completed),
            "expected waypoint 0 arrival, got {arrivals:?}"
        );
        assert!(
            arrivals.iter().any(|a| a.vehicle_id == vid && a.waypoint_index == 1 && a.completed),
            "expected final waypoint 1 completion, got {arrivals:?}"
        );
        // After completion, vehicle should brake to a near-stop.
        for _ in 0..120 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("state");
        assert!(st.speed_kmh < 5.0, "AI vehicle should brake on final arrival, speed={}", st.speed_kmh);
    }

    #[test]
    fn ai_wheeled_vehicle_looping_route_wraps_cleanly() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 11;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");
        for _ in 0..45 {
            w.step();
        }
        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[0.0, 220.0, 40.0], [180.0, 320.0, 40.0]],
                max_speed_kmh: 40.0,
                loop_route: true,
                arrival_radius: 100.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set looping ai drive");

        let mut arrivals = Vec::new();
        for _ in 0..900 {
            w.step();
            arrivals.extend(w.drain_vehicle_ai_arrivals());
            if arrivals.len() >= 3 {
                break;
            }
        }
        assert!(arrivals.len() >= 2, "expected multiple looping arrivals, got {arrivals:?}");
        assert!(
            arrivals.iter().all(|a| !a.completed),
            "looping route must never emit completed=true: {arrivals:?}"
        );
        assert_eq!(arrivals[0].waypoint_index, 0);
        assert_eq!(arrivals[1].waypoint_index, 1);
    }

    #[test]
    fn ai_vtol_aircraft_climbs_and_flies_to_aerial_waypoint() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 12;
        let mass = 600.0;
        let g_mps2 = w.params.gravity / w.params.units_per_metre;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::VtolAircraft,
                mass,
                half_extents: [60.0, 80.0, 30.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    vtol_lift_force: mass * g_mps2 * 2.0,
                    vtol_torque: mass * 4.0,
                    engine_force: 9_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn vtol");

        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[120.0, 360.0, 280.0]],
                max_speed_kmh: 45.0,
                loop_route: false,
                arrival_radius: 100.0,
                cruise_altitude: Some(280.0),
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set vtol ai drive");

        let mut completed = false;
        for _ in 0..720 {
            w.step();
            for ev in w.drain_vehicle_ai_arrivals() {
                if ev.vehicle_id == vid && ev.completed {
                    completed = true;
                }
            }
            if completed {
                break;
            }
        }
        let st = w.vehicle_state(vid).expect("vtol state");
        assert!(completed, "VTOL should arrive at aerial waypoint, final pos={:?}", st.pos);
        assert!(st.pos[2] > 200.0, "VTOL should climb to aerial waypoint z~280, got {}", st.pos[2]);
    }

    #[test]
    fn hitched_trailer_follows_ai_tractor_smoothly() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 13;
        let trailer = VEHICLE_PHYS_ID_BASE + 14;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1100.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning {
                    engine_force: 18_000.0,
                    ..Default::default()
                },
                position: [0.0, 220.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            trailer,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 420.0,
                half_extents: [46.0, 72.0, 22.0],
                com_offset: [0.0, -6.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 20.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn trailer");

        w.add_vehicle_joint(
            1,
            VehicleJointSpec {
                kind: VehicleJointKind::Hitch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(trailer),
                anchor_a: [0.0, -104.0, -4.0],
                anchor_b: [0.0, 96.0, -2.0],
                rest_length: 0.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach hitch");

        w.set_vehicle_ai_drive(
            tractor,
            VehicleAiDrive {
                waypoints: vec![[0.0, 820.0, 40.0]],
                max_speed_kmh: 32.0,
                loop_route: false,
                arrival_radius: 90.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set tractor ai drive");

        for _ in 0..360 {
            w.step();
        }
        let st_t = w.vehicle_state(tractor).expect("tractor");
        let st_tr = w.vehicle_state(trailer).expect("trailer");
        assert!(st_t.pos[1] > 420.0, "tractor should drive forward, y={}", st_t.pos[1]);
        assert!(st_tr.pos[1] > 220.0, "hitched trailer should follow tractor, y={}", st_tr.pos[1]);
        let sep = (st_t.pos[1] - st_tr.pos[1]).abs();
        assert!(sep > 140.0 && sep < 260.0, "hitch separation should remain stable (~200u), got {sep}");
        assert!(w.drain_vehicle_joints_broken().is_empty());
    }

    #[test]
    fn winch_reels_towed_dynamic_body_toward_tractor() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 15;
        let towed = VEHICLE_PHYS_ID_BASE + 16;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1500.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 400.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            towed,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 350.0,
                half_extents: [42.0, 64.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn towed");

        // Hold tractor with handbrake while reeling the towed body in from 400u -> 160u.
        w.set_vehicle_controls(tractor, VehicleControls { handbrake: true, brake: 1.0, ..Default::default() });
        w.add_vehicle_joint(
            2,
            VehicleJointSpec {
                kind: VehicleJointKind::Winch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(towed),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 64.0, 0.0],
                rest_length: 250.0,
                break_force: 0.0,
                winch_speed: 120.0,
            },
        )
        .expect("attach winch");
        w.set_vehicle_winch_length(2, 60.0).expect("reel winch in");

        let start_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        for _ in 0..240 {
            w.step();
        }
        let end_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        assert!(
            end_dist < start_dist - 100.0,
            "winch should reel towed body closer: start={start_dist}, end={end_dist}"
        );
    }

    #[test]
    fn joint_snaps_when_break_force_exceeded_and_emits_event() {
        let mut w = flat_ground_world();
        let a = VEHICLE_PHYS_ID_BASE + 17;
        let b = VEHICLE_PHYS_ID_BASE + 18;
        w.add_vehicle(
            a,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 300.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn a");
        w.add_vehicle(
            b,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn b");

        // Attach taut tow-chain with low break_force so immediate stretch snaps it cleanly.
        w.add_vehicle_joint(
            99,
            VehicleJointSpec {
                kind: VehicleJointKind::TowChain,
                vehicle_a: a,
                target: VehicleJointTarget::Vehicle(b),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 96.0, 0.0],
                rest_length: 20.0,
                break_force: 500.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach tow-chain");

        let mut broken = Vec::new();
        for _ in 0..10 {
            w.step();
            broken.extend(w.drain_vehicle_joints_broken());
        }
        assert!(
            broken.iter().any(|ev| ev.joint_id == 99
                && ev.vehicle_a == a
                && ev.reason == VehicleJointBreakReason::Overstressed),
            "expected Overstressed break event, got {broken:?}"
        );
        assert!(!w.remove_vehicle_joint(99), "snapped joint should already be removed");
    }

    #[test]
    fn despawning_coupled_vehicle_cleans_up_joint_without_dangling_handles() {
        let mut w = flat_ground_world();
        let a = VEHICLE_PHYS_ID_BASE + 19;
        let b = VEHICLE_PHYS_ID_BASE + 20;
        w.add_vehicle(
            a,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 200.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn a");
        w.add_vehicle(
            b,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 500.0,
                half_extents: [46.0, 72.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn b");

        w.add_vehicle_joint(
            77,
            VehicleJointSpec {
                kind: VehicleJointKind::Hitch,
                vehicle_a: a,
                target: VehicleJointTarget::Vehicle(b),
                anchor_a: [0.0, -100.0, 0.0],
                anchor_b: [0.0, 100.0, 0.0],
                rest_length: 0.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach hitch");
        assert_eq!(w.stats().joints, 1);

        assert!(w.remove_vehicle(b));
        assert_eq!(w.stats().joints, 0, "Rapier joint must be removed when coupled vehicle despawns");
        let broken = w.drain_vehicle_joints_broken();
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].joint_id, 77);
        assert_eq!(broken[0].reason, VehicleJointBreakReason::EndpointRemoved);
        // Stepping after removal must stay clean with zero panics.
        for _ in 0..30 {
            w.step();
        }
        assert!(w.vehicle_state(a).is_some());
    }

    #[test]
    fn winch_with_zero_speed_snaps_rest_length_and_reels_immediately() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 21;
        let towed = VEHICLE_PHYS_ID_BASE + 22;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1500.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 400.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            towed,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 350.0,
                half_extents: [42.0, 64.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn towed");

        w.set_vehicle_controls(tractor, VehicleControls { handbrake: true, brake: 1.0, ..Default::default() });
        w.add_vehicle_joint(
            200,
            VehicleJointSpec {
                kind: VehicleJointKind::Winch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(towed),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 64.0, 0.0],
                rest_length: 250.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach zero-speed winch");
        w.set_vehicle_winch_length(200, 60.0).expect("set target length");
        let start_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        for _ in 0..180 {
            w.step();
        }
        let end_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        assert!(
            end_dist < start_dist - 100.0,
            "winch with winch_speed==0 should snap rest length and reel body closer: start={start_dist}, end={end_dist}"
        );
    }
}
