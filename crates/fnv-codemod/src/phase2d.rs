//! Code-mod API 0.2 Phase 2D domain types, validation, and host-bridge traits:
//! unified rigid-body `vehicles` (`vehicles.control`).

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_finite, validate_vec3};
use crate::ScopeEvent;

/// Dedicated synthetic FormID range for persistent vehicle trunk containers
/// (strictly below `CODEMOD_RUNTIME_FORM_BASE = 0xFE7F_8000` and above
/// `VEHICLE_PHYS_ID_BASE = 0xFE7F_6000..0xFE7F_7000`).
pub const CODEMOD_VEHICLE_TRUNK_FORM_BASE: u32 = 0xFE7F_7000;
pub const CODEMOD_VEHICLE_TRUNK_FORM_END: u32 = 0xFE7F_8000;

pub const MAX_VEHICLES_PER_MOD: usize = 16;
pub const MAX_VEHICLE_DEFS_PER_MOD: usize = 32;
pub const MAX_VEHICLE_WHEELS: usize = 8;
pub const MAX_VEHICLE_SEATS: usize = 8;
pub const MAX_VEHICLE_KEY_BYTES: usize = 128;
pub const MAX_VEHICLE_NAME_BYTES: usize = 128;
pub const MAX_PART_NAME_BYTES: usize = 128;
pub const MAX_VEHICLE_FORCE_N: f32 = 1_000_000.0;
pub const MAX_VEHICLE_TORQUE_NM: f32 = 500_000.0;
pub const MAX_TRUNK_CAPACITY: f32 = 100_000.0;
pub const MAX_AI_WAYPOINTS: usize = 64;
pub const MAX_AI_SPEED_KMH: f32 = 400.0;
pub const MAX_AI_ARRIVAL_RADIUS: f32 = 10_000.0;
pub const MAX_VEHICLE_JOINTS_PER_MOD: usize = 32;
pub const MAX_JOINT_REST_LENGTH: f32 = 20_000.0;
pub const MAX_JOINT_BREAK_FORCE: f32 = 10_000_000.0;
pub const MAX_WINCH_SPEED: f32 = 5_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriveKind {
    Wheeled,
    Bike,
    HoverBoat,
    VtolAircraft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeatRole {
    Driver,
    Passenger,
    Gunner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelSpec {
    pub mount: [f32; 3],
    pub radius: f32,
    pub travel: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub steerable: bool,
    pub driven: bool,
    pub max_steer_rad: f32,
    pub grip: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatSpec {
    pub role: SeatRole,
    pub local_pos: [f32; 3],
    pub exit_offset: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTuning {
    pub engine_force: f32,
    pub brake_force: f32,
    pub max_speed_units: f32,
    pub anti_roll: f32,
    pub bike_lean_max_rad: f32,
    pub hover_height: f32,
    pub buoyancy_strength: f32,
    pub vtol_lift_force: f32,
    pub vtol_torque: f32,
    pub linear_drag: f32,
    pub angular_drag: f32,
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
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpec {
    pub vehicle_key: String,
    pub name: String,
    pub asset: String,
    pub drive_kind: DriveKind,
    pub mass: f32,
    pub half_extents: [f32; 3],
    pub com_offset: [f32; 3],
    pub wheels: Vec<WheelSpec>,
    pub seats: Vec<SeatSpec>,
    pub trunk_capacity: Option<f32>,
    pub tuning: Option<VehicleTuning>,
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelState {
    pub grounded: bool,
    pub slip: f32,
    pub travel: f32,
    pub contact_pos: [f32; 3],
    pub spin_rad: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleState {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub speed_kmh: f32,
    pub rpm: f32,
    pub altitude: f32,
    pub submerged: f32,
    pub wheels: Vec<WheelState>,
}

impl Default for VehicleState {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            rot: [0.0, 0.0, 0.0, 1.0],
            linear_vel: [0.0; 3],
            angular_vel: [0.0; 3],
            speed_kmh: 0.0,
            rpm: 800.0,
            altitude: 0.0,
            submerged: 0.0,
            wheels: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiDriveSpec {
    pub waypoints: Vec<[f32; 3]>,
    /// Target maximum speed in km/h (consistent with [`VehicleState::speed_kmh`]).
    pub max_speed: f32,
    pub loop_route: bool,
    pub arrival_radius: f32,
    pub cruise_altitude: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointKind {
    Hitch,
    TowChain,
    Winch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointTarget {
    Vehicle(HandleToken),
    WorldRef(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleJointSpec {
    pub kind: VehicleJointKind,
    pub vehicle_a: HandleToken,
    pub target: VehicleJointTarget,
    pub anchor_a: [f32; 3],
    pub anchor_b: [f32; 3],
    pub rest_length: f32,
    pub break_force: f32,
    pub winch_speed: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2dCommand {
    DefineVehicle {
        spec: VehicleSpec,
    },
    SpawnVehicle {
        token: HandleToken,
        vehicle_key: String,
        pos: [f32; 3],
        rot: [f32; 4],
    },
    SetControls {
        token: HandleToken,
        controls: VehicleControls,
    },
    ApplyForce {
        token: HandleToken,
        force: [f32; 3],
        local_point: [f32; 3],
    },
    ApplyTorque {
        token: HandleToken,
        torque: [f32; 3],
    },
    SetPartTransform {
        token: HandleToken,
        part_name: String,
        local_pos: [f32; 3],
        local_rot: [f32; 4],
        local_scale: [f32; 3],
    },
    MountActor {
        token: HandleToken,
        seat_index: u32,
        actor: u32,
    },
    DismountActor {
        token: HandleToken,
        actor: u32,
    },
    OpenVehicleTrunk {
        token: HandleToken,
    },
    AiDriveTo {
        token: HandleToken,
        spec: AiDriveSpec,
    },
    ClearAiDrive {
        token: HandleToken,
    },
    AttachVehicleJoint {
        token: HandleToken,
        spec: VehicleJointSpec,
    },
    DetachVehicleJoint {
        token: HandleToken,
    },
    SetWinchLength {
        token: HandleToken,
        rest_length: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2dAction {
    Command {
        owner: OwnerScope,
        command: Phase2dCommand,
    },
    Scope(ScopeEvent),
}

pub trait Phase2dHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase2dAction]);

    fn get_vehicle_state(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Result<VehicleState, String>;

    fn validate_mount(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
        _seat_index: u32,
        _actor: u32,
    ) -> Result<(), String> {
        Ok(())
    }

    fn validate_open_trunk(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<(), String> {
        Ok(())
    }

    fn validate_winch_joint(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<(), String> {
        Ok(())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

pub fn validate_key(key: &str, label: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_VEHICLE_KEY_BYTES {
        return Err(format!("{label} must be 1..={MAX_VEHICLE_KEY_BYTES} bytes"));
    }
    if key.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(format!("{label} contains control characters"));
    }
    Ok(())
}

pub fn validate_quat(q: [f32; 4], label: &str) -> Result<[f32; 4], String> {
    if !q.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} must be finite"));
    }
    let max_abs = q.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    if max_abs == 0.0 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let s = [q[0] / max_abs, q[1] / max_abs, q[2] / max_abs, q[3] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2] + s[3] * s[3]).sqrt();
    if max_abs < 1e-4 && max_abs * s_len < 1e-4 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let inv = s_len.recip();
    Ok([s[0] * inv, s[1] * inv, s[2] * inv, s[3] * inv])
}

pub fn validate_vehicle_spec(spec: &VehicleSpec) -> Result<(), String> {
    validate_key(&spec.vehicle_key, "vehicle_key")?;
    if spec.name.is_empty() || spec.name.len() > MAX_VEHICLE_NAME_BYTES {
        return Err(format!("vehicle name must be 1..={MAX_VEHICLE_NAME_BYTES} bytes"));
    }
    if spec.name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("vehicle name contains control characters".into());
    }
    validate_asset_path(&spec.asset, &[".glb", ".gltf", ".nif"], true, "asset")?;
    validate_finite(spec.mass, "mass")?;
    if !(10.0..=100_000.0).contains(&spec.mass) {
        return Err("vehicle mass must be in 10..=100000 kg".into());
    }
    validate_vec3(spec.half_extents, "half_extents")?;
    if spec.half_extents.iter().any(|&v| !(2.0..=1000.0).contains(&v)) {
        return Err("vehicle half_extents must be in 2..=1000 game units".into());
    }
    validate_vec3(spec.com_offset, "com_offset")?;
    if spec.wheels.len() > MAX_VEHICLE_WHEELS {
        return Err(format!("vehicle wheel count {} exceeds {MAX_VEHICLE_WHEELS}", spec.wheels.len()));
    }
    for (idx, w) in spec.wheels.iter().enumerate() {
        validate_vec3(w.mount, "wheel.mount")?;
        validate_finite(w.radius, "wheel.radius")?;
        validate_finite(w.travel, "wheel.travel")?;
        validate_finite(w.stiffness, "wheel.stiffness")?;
        validate_finite(w.damping, "wheel.damping")?;
        validate_finite(w.max_steer_rad, "wheel.max_steer_rad")?;
        validate_finite(w.grip, "wheel.grip")?;
        if w.radius <= 0.5 || w.travel <= 0.5 || w.stiffness < 0.0 || w.damping < 0.0 || w.grip <= 0.0 {
            return Err(format!("wheel {idx} has invalid non-positive or negative parameters"));
        }
        if !(0.0..=1.2).contains(&w.max_steer_rad) {
            return Err(format!("wheel {idx} max_steer_rad must be in 0..=1.2"));
        }
    }
    if spec.seats.is_empty() || spec.seats.len() > MAX_VEHICLE_SEATS {
        return Err(format!("vehicle seat count must be 1..={MAX_VEHICLE_SEATS}"));
    }
    for s in &spec.seats {
        validate_vec3(s.local_pos, "seat.local_pos")?;
        validate_vec3(s.exit_offset, "seat.exit_offset")?;
    }
    if let Some(cap) = spec.trunk_capacity {
        validate_finite(cap, "trunk_capacity")?;
        if cap <= 0.0 || cap > MAX_TRUNK_CAPACITY {
            return Err(format!("trunk_capacity must be in (0, {MAX_TRUNK_CAPACITY}]"));
        }
    }
    if let Some(t) = spec.tuning {
        for (v, lbl) in [
            (t.engine_force, "engine_force"),
            (t.brake_force, "brake_force"),
            (t.max_speed_units, "max_speed_units"),
            (t.anti_roll, "anti_roll"),
            (t.bike_lean_max_rad, "bike_lean_max_rad"),
            (t.hover_height, "hover_height"),
            (t.buoyancy_strength, "buoyancy_strength"),
            (t.vtol_lift_force, "vtol_lift_force"),
            (t.vtol_torque, "vtol_torque"),
            (t.linear_drag, "linear_drag"),
            (t.angular_drag, "angular_drag"),
        ] {
            validate_finite(v, lbl)?;
            if v < 0.0 {
                return Err(format!("vehicle tuning {lbl} must be >= 0"));
            }
        }
    }
    Ok(())
}

pub fn validate_controls(controls: VehicleControls) -> Result<VehicleControls, String> {
    validate_finite(controls.throttle, "throttle")?;
    validate_finite(controls.steer, "steer")?;
    validate_finite(controls.brake, "brake")?;
    validate_finite(controls.pitch, "pitch")?;
    validate_finite(controls.roll, "roll")?;
    validate_finite(controls.lift, "lift")?;
    Ok(VehicleControls {
        throttle: controls.throttle.clamp(-1.0, 1.0),
        steer: controls.steer.clamp(-1.0, 1.0),
        brake: controls.brake.clamp(0.0, 1.0),
        handbrake: controls.handbrake,
        pitch: controls.pitch.clamp(-1.0, 1.0),
        roll: controls.roll.clamp(-1.0, 1.0),
        lift: controls.lift.clamp(-1.0, 1.0),
    })
}

fn clamp_vec3_len(v: [f32; 3], max_len: f32) -> [f32; 3] {
    let max_abs = v[0].abs().max(v[1].abs()).max(v[2].abs());
    if max_abs == 0.0 {
        return v;
    }
    let s = [v[0] / max_abs, v[1] / max_abs, v[2] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    let len = max_abs * s_len;
    if !len.is_finite() || len > max_len {
        let scale = max_len / s_len;
        [s[0] * scale, s[1] * scale, s[2] * scale]
    } else {
        v
    }
}

pub fn validate_force(force: [f32; 3], local_point: [f32; 3]) -> Result<([f32; 3], [f32; 3]), String> {
    validate_vec3(force, "force")?;
    validate_vec3(local_point, "local_point")?;
    Ok((clamp_vec3_len(force, MAX_VEHICLE_FORCE_N), local_point))
}

pub fn validate_torque(torque: [f32; 3]) -> Result<[f32; 3], String> {
    validate_vec3(torque, "torque")?;
    Ok(clamp_vec3_len(torque, MAX_VEHICLE_TORQUE_NM))
}

pub type ValidatedPartTransform = ([f32; 3], [f32; 4], [f32; 3]);

pub fn validate_part_transform(
    part_name: &str,
    local_pos: [f32; 3],
    local_rot: [f32; 4],
    local_scale: [f32; 3],
) -> Result<ValidatedPartTransform, String> {
    if part_name.is_empty() || part_name.len() > MAX_PART_NAME_BYTES {
        return Err(format!("part_name must be 1..={MAX_PART_NAME_BYTES} bytes"));
    }
    if part_name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("part_name contains control characters".into());
    }
    validate_vec3(local_pos, "local_pos")?;
    let rot = validate_quat(local_rot, "local_rot")?;
    validate_vec3(local_scale, "local_scale")?;
    if local_scale.iter().any(|&s| !(0.001..=100.0).contains(&s)) {
        return Err("local_scale components must be in 0.001..=100.0".into());
    }
    Ok((local_pos, rot, local_scale))
}

pub fn validate_ai_drive_spec(spec: &AiDriveSpec) -> Result<(), String> {
    if spec.waypoints.is_empty() || spec.waypoints.len() > MAX_AI_WAYPOINTS {
        return Err(format!(
            "ai_drive waypoints must contain 1..={MAX_AI_WAYPOINTS} entries"
        ));
    }
    for (idx, wp) in spec.waypoints.iter().enumerate() {
        validate_vec3(*wp, &format!("waypoint[{idx}]"))?;
    }
    validate_finite(spec.max_speed, "max_speed")?;
    if spec.max_speed <= 0.0 || spec.max_speed > MAX_AI_SPEED_KMH {
        return Err(format!("max_speed must be in (0, {MAX_AI_SPEED_KMH}] km/h"));
    }
    validate_finite(spec.arrival_radius, "arrival_radius")?;
    if spec.arrival_radius <= 0.0 || spec.arrival_radius > MAX_AI_ARRIVAL_RADIUS {
        return Err(format!(
            "arrival_radius must be in (0, {MAX_AI_ARRIVAL_RADIUS}] game units"
        ));
    }
    if let Some(alt) = spec.cruise_altitude {
        validate_finite(alt, "cruise_altitude")?;
    }
    Ok(())
}

pub fn validate_vehicle_joint_spec(spec: &VehicleJointSpec) -> Result<(), String> {
    match spec.target {
        VehicleJointTarget::Vehicle(b) => {
            if b == spec.vehicle_a {
                return Err("cannot attach a vehicle joint from a vehicle to itself".into());
            }
        }
        VehicleJointTarget::WorldRef(r) => {
            if r == 0 {
                return Err("world_ref must be non-zero".into());
            }
        }
    }
    validate_vec3(spec.anchor_a, "anchor_a")?;
    validate_vec3(spec.anchor_b, "anchor_b")?;
    validate_finite(spec.rest_length, "rest_length")?;
    match spec.kind {
        VehicleJointKind::Hitch => {
            if spec.rest_length < 0.0 || spec.rest_length > MAX_JOINT_REST_LENGTH {
                return Err(format!(
                    "hitch rest_length must be in [0, {MAX_JOINT_REST_LENGTH}]"
                ));
            }
        }
        VehicleJointKind::TowChain | VehicleJointKind::Winch => {
            if spec.rest_length <= 0.0 || spec.rest_length > MAX_JOINT_REST_LENGTH {
                return Err(format!(
                    "rest_length must be in (0, {MAX_JOINT_REST_LENGTH}]"
                ));
            }
        }
    }
    validate_finite(spec.break_force, "break_force")?;
    if spec.break_force < 0.0 || spec.break_force > MAX_JOINT_BREAK_FORCE {
        return Err(format!(
            "break_force must be in [0, {MAX_JOINT_BREAK_FORCE}]"
        ));
    }
    validate_finite(spec.winch_speed, "winch_speed")?;
    if spec.winch_speed < 0.0 || spec.winch_speed > MAX_WINCH_SPEED {
        return Err(format!("winch_speed must be in [0, {MAX_WINCH_SPEED}]"));
    }
    Ok(())
}

pub fn validate_winch_length(rest_length: f32) -> Result<f32, String> {
    validate_finite(rest_length, "rest_length")?;
    if rest_length < 0.0 || rest_length > MAX_JOINT_REST_LENGTH {
        return Err(format!(
            "winch rest_length must be in [0, {MAX_JOINT_REST_LENGTH}]"
        ));
    }
    Ok(rest_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huge_finite_quat_force_and_torque_normalize_without_overflow() {
        let q = validate_quat([1e20, 0.0, 0.0, 0.0], "rot").expect("huge finite quat");
        assert!((q[0] - 1.0).abs() < 1e-5 && q[1] == 0.0 && q[2] == 0.0 && q[3] == 0.0, "got {q:?}");

        let (f, _) = validate_force([1e20, 0.0, 0.0], [0.0, 0.0, 0.0]).expect("huge finite force");
        assert!((f[0] - MAX_VEHICLE_FORCE_N).abs() < 1.0 && f[1] == 0.0 && f[2] == 0.0, "got {f:?}");

        let t = validate_torque([1e20, 0.0, 0.0]).expect("huge finite torque");
        assert!((t[0] - MAX_VEHICLE_TORQUE_NM).abs() < 1.0 && t[1] == 0.0 && t[2] == 0.0, "got {t:?}");
    }
}
