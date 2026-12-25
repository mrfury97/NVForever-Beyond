//! Live engine bridge for Code Mods 0.2 Phase 2D (`vehicles` / `vehicles.control`).
//!
//! Connects `fnv_codemod::Host` to `fnv_phys::PhysWorld` rigid-body vehicles,
//! reciprocal seat occupancy (`PlayerSeat` + NPC seating + `character_spot` safe dismount),
//! persistent vehicle trunk containers (`OpenContainer`), `events-v02::vehicle-impact`
//! dispatch, and bounded `.nvfsave` `codemod_vehicles_v1` persistence.

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b::EventV02;
use fnv_codemod::phase2d::{
    AiDriveSpec, DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleControls,
    VehicleJointKind, VehicleJointSpec, VehicleJointTarget, VehicleSpec, VehicleState, WheelState,
    CODEMOD_VEHICLE_TRUNK_FORM_BASE, CODEMOD_VEHICLE_TRUNK_FORM_END, MAX_VEHICLE_DEFS_PER_MOD,
};
use fnv_codemod::ScopeEvent;
use fnv_phys::{
    DriveKind as PhysDriveKind, VehicleAiDrive as PhysVehicleAiDrive,
    VehicleControls as PhysVehicleControls, VehicleJointKind as PhysVehicleJointKind,
    VehicleJointSpec as PhysVehicleJointSpec, VehicleJointTarget as PhysVehicleJointTarget,
    VehicleSpawnSpec, VehicleTuning as PhysVehicleTuning, WheelSpec as PhysWheelSpec,
    VEHICLE_PHYS_ID_BASE,
};
use fnv_save::{CodemodVehiclesSection, SavedCodemodVehicle, SavedVehicleTrunkItem};
use fnv_sim::forms::{BaseData, BaseForm};
use fnv_sim::FormId;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

const PLAYER_REF: u32 = 0x14;
const MAX_PHYS_SLOTS: u32 = 0x0FFF;
const MAX_PENDING_MOUNTS: usize = 64;
const MAX_PENDING_DISMOUNTS: usize = 64;
const MAX_PENDING_TRUNK_OPENS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartTransform {
    pub local_pos: [f32; 3],
    pub local_rot: [f32; 4],
    pub local_scale: [f32; 3],
}

pub(crate) struct VehicleSeatSnapshot {
    pub name: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub half_extents: [f32; 3],
    pub has_trunk: bool,
    pub seats: Vec<SeatSnapshot>,
}

pub(crate) struct SeatSnapshot {
    pub role: fnv_codemod::phase2d::SeatRole,
    pub local_pos: [f32; 3],
    pub occupant: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct VehicleRenderItem {
    pub token: HandleToken,
    pub mod_id: String,
    pub asset: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub part_transforms: BTreeMap<String, PartTransform>,
}

#[derive(Clone, Debug)]
struct LiveVehicle {
    owner: OwnerScope,
    token: HandleToken,
    phys_id: u32,
    trunk_base: Option<u32>,
    trunk_id: Option<u32>,
    trunk_world: Option<u64>,
    vehicle_key: String,
    spec: VehicleSpec,
    spawned_in_phys: bool,
    trunk_initialized: bool,
    restored_trunk_items: Vec<SavedVehicleTrunkItem>,
    controls: VehicleControls,
    ai_drive: Option<AiDriveSpec>,
    ai_drive_dirty: bool,
    pending_forces: Vec<([f32; 3], [f32; 3])>,
    pending_torques: Vec<[f32; 3]>,
    seats: Vec<Option<u32>>,
    part_transforms: BTreeMap<String, PartTransform>,
    last_state: VehicleState,
}

#[derive(Clone, Debug)]
struct LiveVehicleJoint {
    owner: OwnerScope,
    token: HandleToken,
    spec: VehicleJointSpec,
    spawned_in_phys: bool,
    target_rest_length: f32,
    winch_dirty: bool,
}

struct PendingDismount {
    actor: u32,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
}

#[derive(Default)]
struct Phase2dState {
    defs: BTreeMap<(String, String), VehicleSpec>,
    vehicles: BTreeMap<HandleToken, LiveVehicle>,
    joints: BTreeMap<HandleToken, LiveVehicleJoint>,
    phys_to_token: BTreeMap<u32, HandleToken>,
    pending_mount: Vec<(OwnerScope, HandleToken, u32, u32)>,
    pending_dismount: Vec<(OwnerScope, HandleToken, u32)>,
    pending_trunk_open: Vec<(OwnerScope, HandleToken)>,
    pending_despawn_phys: Vec<u32>,
    pending_despawn_joints: Vec<u64>,
    pending_joint_broken_events: Vec<EventV02>,
    pending_cleanup_trunks: Vec<(u32, Option<u32>, Option<u64>)>,
    pending_dismount_actors: Vec<PendingDismount>,
    pending_npc_dismount_poses: Vec<(u32, [f32; 3])>,
    saved_vehicles: Vec<SavedCodemodVehicle>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    next_phys_offset: u32,
    next_trunk_offset: u32,
    holding_player_seat: bool,
}

impl Phase2dState {
    fn alloc_phys_id(&mut self) -> u32 {
        for _ in 0..MAX_PHYS_SLOTS {
            let id = VEHICLE_PHYS_ID_BASE + (self.next_phys_offset % MAX_PHYS_SLOTS);
            self.next_phys_offset = self.next_phys_offset.wrapping_add(1);
            if !self.phys_to_token.contains_key(&id) {
                return id;
            }
        }
        VEHICLE_PHYS_ID_BASE
    }

    fn alloc_trunk_id(&mut self) -> u32 {
        let span = CODEMOD_VEHICLE_TRUNK_FORM_END - CODEMOD_VEHICLE_TRUNK_FORM_BASE;
        for _ in 0..span {
            let id = CODEMOD_VEHICLE_TRUNK_FORM_BASE + (self.next_trunk_offset % span);
            self.next_trunk_offset = self.next_trunk_offset.wrapping_add(1);
            if !self.vehicles.values().any(|v| v.trunk_base == Some(id))
                && !self.pending_cleanup_trunks.iter().any(|(base, _, _)| *base == id) {
                return id;
            }
        }
        CODEMOD_VEHICLE_TRUNK_FORM_BASE
    }

    fn retire_joint(&mut self, token: HandleToken, reason: Option<&str>) {
        let Some(j) = self.joints.remove(&token) else {
            return;
        };
        if j.spawned_in_phys {
            self.pending_despawn_joints.push(token.get());
        }
        if let Some(reason_str) = reason {
            self.pending_joint_broken_events.push(EventV02::VehicleJointBroken {
                owner_mod_id: Some(j.owner.mod_id.to_string()),
                handle_token: token.get(),
                vehicle_a_token: j.spec.vehicle_a.get(),
                reason: reason_str.to_owned(),
            });
            self.finished_handles.push((j.owner, token));
        }
    }

    fn retire_vehicle(&mut self, token: HandleToken) {
        let coupled_joints: Vec<HandleToken> = self
            .joints
            .iter()
            .filter(|(_, j)| {
                j.spec.vehicle_a == token
                    || matches!(j.spec.target, VehicleJointTarget::Vehicle(b) if b == token)
            })
            .map(|(&jt, _)| jt)
            .collect();
        for jt in coupled_joints {
            self.retire_joint(jt, Some("endpoint-removed"));
        }
        let Some(v) = self.vehicles.remove(&token) else {
            return;
        };
        self.phys_to_token.remove(&v.phys_id);
        if v.spawned_in_phys {
            self.pending_despawn_phys.push(v.phys_id);
        }
        if let Some(base) = v.trunk_base {
            self.pending_cleanup_trunks.push((base, v.trunk_id, v.trunk_world));
        }
        for (idx, occ) in v.seats.iter().enumerate() {
            if let Some(actor) = occ {
                let exit = v
                    .spec
                    .seats
                    .get(idx)
                    .map(|s| s.exit_offset)
                    .unwrap_or([-90.0, 0.0, 24.0]);
                self.pending_dismount_actors.push(PendingDismount {
                    actor: *actor,
                    veh_pos: v.last_state.pos,
                    veh_rot: v.last_state.rot,
                    exit_offset: exit,
                });
            }
        }
    }

    fn apply_command(&mut self, owner: OwnerScope, cmd: Phase2dCommand) {
        match cmd {
            Phase2dCommand::DefineVehicle { spec } => {
                let mod_id = owner.mod_id.to_string();
                let mod_count = self
                    .defs
                    .keys()
                    .filter(|(m, _)| m == &mod_id)
                    .count();
                let key = (mod_id, spec.vehicle_key.clone());
                if mod_count < MAX_VEHICLE_DEFS_PER_MOD || self.defs.contains_key(&key) {
                    self.defs.insert(key, spec);
                }
            }
            Phase2dCommand::SpawnVehicle {
                token,
                vehicle_key,
                pos,
                rot,
            } => {
                let mod_id = owner.mod_id.to_string();
                let Some(spec) = self.defs.get(&(mod_id.clone(), vehicle_key.clone())).cloned()
                else {
                    self.finished_handles.push((owner, token));
                    return;
                };
                // Check for saved pose & trunk contents for this (mod_id, vehicle_key).
                let mut spawn_pos = pos;
                let mut spawn_rot = rot;
                let mut restored_trunk_items = Vec::new();
                if let Some(idx) = self
                    .saved_vehicles
                    .iter()
                    .position(|s| s.mod_id == mod_id && s.vehicle_key == vehicle_key)
                {
                    let saved = self.saved_vehicles.remove(idx);
                    spawn_pos = saved.pos;
                    spawn_rot = saved.rot;
                    restored_trunk_items = saved.trunk_items;
                }
                let phys_id = self.alloc_phys_id();
                let trunk_base = spec.trunk_capacity.map(|_| self.alloc_trunk_id());
                let seat_count = spec.seats.len();
                let wheel_count = spec.wheels.len();
                self.phys_to_token.insert(phys_id, token);
                self.vehicles.insert(
                    token,
                    LiveVehicle {
                        owner,
                        token,
                        phys_id,
                        trunk_base,
                        trunk_id: None,
                        trunk_world: None,
                        vehicle_key,
                        spec,
                        spawned_in_phys: false,
                        trunk_initialized: false,
                        restored_trunk_items,
                        controls: VehicleControls::default(),
                        ai_drive: None,
                        ai_drive_dirty: false,
                        pending_forces: Vec::new(),
                        pending_torques: Vec::new(),
                        seats: vec![None; seat_count],
                        part_transforms: BTreeMap::new(),
                        last_state: VehicleState {
                            pos: spawn_pos,
                            rot: spawn_rot,
                            wheels: vec![WheelState::default(); wheel_count],
                            ..VehicleState::default()
                        },
                    },
                );
            }
            Phase2dCommand::SetControls { token, controls } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.controls = controls;
                    if v.ai_drive.is_some() {
                        v.ai_drive = None;
                        v.ai_drive_dirty = true;
                    }
                }
            }
            Phase2dCommand::ApplyForce {
                token,
                force,
                local_point,
            } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if v.pending_forces.len() < 16 {
                        v.pending_forces.push((force, local_point));
                    }
                }
            }
            Phase2dCommand::ApplyTorque { token, torque } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if v.pending_torques.len() < 16 {
                        v.pending_torques.push(torque);
                    }
                }
            }
            Phase2dCommand::SetPartTransform {
                token,
                part_name,
                local_pos,
                local_rot,
                local_scale,
            } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if v.part_transforms.len() < 64 || v.part_transforms.contains_key(&part_name) {
                        v.part_transforms.insert(
                            part_name,
                            PartTransform {
                                local_pos,
                                local_rot,
                                local_scale,
                            },
                        );
                    }
                }
            }
            Phase2dCommand::MountActor {
                token,
                seat_index,
                actor,
            } => {
                if self.pending_mount.len() < MAX_PENDING_MOUNTS {
                    self.pending_mount.push((owner, token, seat_index, actor));
                }
            }
            Phase2dCommand::DismountActor { token, actor } => {
                if self.pending_dismount.len() < MAX_PENDING_DISMOUNTS {
                    self.pending_dismount.push((owner, token, actor));
                }
            }
            Phase2dCommand::OpenVehicleTrunk { token } => {
                if self.pending_trunk_open.len() < MAX_PENDING_TRUNK_OPENS {
                    self.pending_trunk_open.push((owner, token));
                }
            }
            Phase2dCommand::AiDriveTo { token, spec } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.ai_drive = Some(spec);
                    v.ai_drive_dirty = true;
                }
            }
            Phase2dCommand::ClearAiDrive { token } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.ai_drive = None;
                    v.ai_drive_dirty = true;
                }
            }
            Phase2dCommand::AttachVehicleJoint { token, spec } => {
                let target_rest_length = spec.rest_length;
                self.joints.insert(
                    token,
                    LiveVehicleJoint {
                        owner,
                        token,
                        spec,
                        spawned_in_phys: false,
                        target_rest_length,
                        winch_dirty: false,
                    },
                );
            }
            Phase2dCommand::DetachVehicleJoint { token } => {
                self.retire_joint(token, None);
            }
            Phase2dCommand::SetWinchLength { token, rest_length } => {
                if let Some(j) = self.joints.get_mut(&token).filter(|j| j.owner == owner) {
                    if matches!(j.spec.kind, VehicleJointKind::Winch) {
                        j.target_rest_length = rest_length;
                        j.winch_dirty = true;
                    }
                }
            }
        }
    }

    fn apply_scope(&mut self, event: ScopeEvent) {
        match event {
            ScopeEvent::HandlesReleased { released, .. } => {
                for (tok, _) in released {
                    self.retire_joint(tok, None);
                    self.retire_vehicle(tok);
                }
            }
            ScopeEvent::OwnerRetired { owner, .. } => {
                let joints_to_retire: Vec<HandleToken> = self
                    .joints
                    .values()
                    .filter(|j| j.owner == owner)
                    .map(|j| j.token)
                    .collect();
                for jtok in joints_to_retire {
                    self.retire_joint(jtok, None);
                }
                let to_retire: Vec<HandleToken> = self
                    .vehicles
                    .values()
                    .filter(|v| v.owner == owner)
                    .map(|v| v.token)
                    .collect();
                for tok in to_retire {
                    self.retire_vehicle(tok);
                }
                self.defs.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
                self.pending_mount.retain(|(o, _, _, _)| o != &owner);
                self.pending_dismount.retain(|(o, _, _)| o != &owner);
                self.pending_trunk_open.retain(|(o, _)| o != &owner);
            }
            _ => {}
        }
    }
}

#[derive(Resource, Clone, Default)]
pub struct Phase2dBridge {
    inner: Arc<Mutex<Phase2dState>>,
}

impl Phase2dBridge {
    pub(crate) fn vehicles_snapshot(&self) -> Vec<VehicleSeatSnapshot> {
        self.lock().vehicles.values().map(|v| VehicleSeatSnapshot {
            name: v.spec.name.clone(),
            pos: v.last_state.pos,
            rot: v.last_state.rot,
            half_extents: v.spec.half_extents,
            has_trunk: v.spec.trunk_capacity.is_some(),
            seats: v.spec.seats.iter().zip(&v.seats).map(|(seat, &occupant)| SeatSnapshot {
                role: seat.role,
                local_pos: seat.local_pos,
                occupant,
            }).collect(),
        }).collect()
    }

    #[cfg(test)]
    pub(crate) fn test_trunk_id(&self, token: HandleToken) -> Option<u32> {
        self.lock().vehicles.get(&token).and_then(|v| v.trunk_id)
    }

    #[cfg(test)]
    pub(crate) fn test_set_vehicle_pose(&self, token: HandleToken, pos: [f32; 3], rot: [f32; 4]) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.last_state.pos = pos;
            v.last_state.rot = rot;
        }
    }

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase2dState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn render_snapshot(&self) -> Vec<VehicleRenderItem> {
        let st = self.lock();
        st.vehicles
            .values()
            .map(|v| VehicleRenderItem {
                token: v.token,
                mod_id: v.owner.mod_id.to_string(),
                asset: v.spec.asset.clone(),
                pos: v.last_state.pos,
                rot: v.last_state.rot,
                part_transforms: v.part_transforms.clone(),
            })
            .collect()
    }

    /// Snapshot live 2D.1 vehicle joint endpoint segments `(anchor_a_world, anchor_b_world)`
    /// for Pillar 7 (`3G`) DevTools wireframe gizmos.
    pub fn snapshot_joint_segments(&self) -> Vec<([f32; 3], [f32; 3])> {
        let st = self.lock();
        let mut out = Vec::new();
        for joint in st.joints.values() {
            let Some(va) = st.vehicles.get(&joint.spec.vehicle_a) else {
                continue;
            };
            let pa = [
                va.last_state.pos[0] + joint.spec.anchor_a[0],
                va.last_state.pos[1] + joint.spec.anchor_a[1],
                va.last_state.pos[2] + joint.spec.anchor_a[2],
            ];
            let pb = match joint.spec.target {
                fnv_codemod::phase2d::VehicleJointTarget::Vehicle(tok_b) => {
                    let Some(vb) = st.vehicles.get(&tok_b) else {
                        continue;
                    };
                    [
                        vb.last_state.pos[0] + joint.spec.anchor_b[0],
                        vb.last_state.pos[1] + joint.spec.anchor_b[1],
                        vb.last_state.pos[2] + joint.spec.anchor_b[2],
                    ]
                }
                fnv_codemod::phase2d::VehicleJointTarget::WorldRef(_) => joint.spec.anchor_b,
            };
            out.push((pa, pb));
        }
        out
    }

    pub fn report_load_failed(&self, token: HandleToken) {
        let mut st = self.lock();
        if let Some(owner) = st.vehicles.get(&token).map(|v| v.owner.clone()) {
            st.finished_handles.push((owner, token));
            st.retire_vehicle(token);
        }
    }

    pub fn build_save_section(&self, sim: &crate::sim::SimState) -> Option<CodemodVehiclesSection> {
        let st = self.lock();
        let mut vehicles: Vec<SavedCodemodVehicle> = Vec::new();
        for v in st.vehicles.values() {
            if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
                break;
            }
            if !is_valid_saved_vehicle_pose(v.last_state.pos, v.last_state.rot) {
                warn!(
                    "codemod[vehicles]: omitting vehicle {}:{} from save due to non-finite or overflowing pose (pos={:?}, rot={:?})",
                    v.owner.mod_id, v.vehicle_key, v.last_state.pos, v.last_state.rot
                );
                continue;
            }
            let mut trunk_items = Vec::new();
            if v.trunk_base.is_some() {
                if !v.trunk_initialized {
                    trunk_items = v
                        .restored_trunk_items
                        .iter()
                        .take(fnv_save::MAX_CODEMOD_TRUNK_ITEMS)
                        .cloned()
                        .collect();
                } else if let Some(Ok(inv)) = v.trunk_id.map(|tid| sim.world.inspect_inventory(FormId(tid))) {
                    for (item_id, count) in inv.iter() {
                        if item_id.0 != 0 && count > 0 {
                            trunk_items.push(SavedVehicleTrunkItem {
                                item: item_id.0,
                                count: count as u32,
                            });
                            if trunk_items.len() >= fnv_save::MAX_CODEMOD_TRUNK_ITEMS {
                                break;
                            }
                        }
                    }
                }
            }
            vehicles.push(SavedCodemodVehicle {
                mod_id: v.owner.mod_id.to_string(),
                vehicle_key: v.vehicle_key.clone(),
                pos: v.last_state.pos,
                rot: v.last_state.rot,
                trunk_items,
            });
        }
        // Preserve inert tombstones for uninstalled mods within remaining budget.
        for saved in &st.saved_vehicles {
            if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
                break;
            }
            if !is_valid_saved_vehicle_pose(saved.pos, saved.rot) {
                warn!(
                    "codemod[vehicles]: omitting saved vehicle tombstone {}:{} from save due to non-finite or overflowing pose (pos={:?}, rot={:?})",
                    saved.mod_id, saved.vehicle_key, saved.pos, saved.rot
                );
                continue;
            }
            if !vehicles
                .iter()
                .any(|v| v.mod_id == saved.mod_id && v.vehicle_key == saved.vehicle_key)
            {
                let mut entry = saved.clone();
                entry.trunk_items.truncate(fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
                vehicles.push(entry);
            }
        }
        if vehicles.is_empty() {
            return None;
        }
        Some(CodemodVehiclesSection {
            version: CodemodVehiclesSection::CURRENT_VERSION,
            vehicles,
        })
    }

    pub fn restore_from_save(&self, section: Option<CodemodVehiclesSection>) {
        let mut st = self.lock();
        let active_joints: Vec<HandleToken> = st.joints.keys().copied().collect();
        for jtok in active_joints {
            st.retire_joint(jtok, None);
        }
        let active: Vec<HandleToken> = st.vehicles.keys().copied().collect();
        for tok in active {
            st.retire_vehicle(tok);
        }
        st.defs.clear();
        st.pending_mount.clear();
        st.pending_dismount.clear();
        st.pending_trunk_open.clear();
        st.pending_joint_broken_events.clear();
        st.pending_dismount_actors.clear();
        st.pending_npc_dismount_poses.clear();
        st.holding_player_seat = false;
        st.saved_vehicles = section.map(|s| s.vehicles).unwrap_or_default();
    }
}

impl Phase2dHost for Phase2dBridge {
    fn apply_actions(&self, actions: &[Phase2dAction]) {
        let mut st = self.lock();
        for action in actions {
            match action {
                Phase2dAction::Command { owner, command } => {
                    st.apply_command(owner.clone(), command.clone());
                }
                Phase2dAction::Scope(ev) => st.apply_scope(ev.clone()),
            }
        }
    }

    fn get_vehicle_state(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Result<VehicleState, String> {
        let st = self.lock();
        let v = st
            .vehicles
            .get(&token)
            .filter(|v| &v.owner == owner)
            .ok_or_else(|| format!("vehicle handle {} not found", token.get()))?;
        Ok(v.last_state.clone())
    }

    fn validate_mount(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        seat_index: u32,
        actor: u32,
    ) -> Result<(), String> {
        let st = self.lock();
        let Some(v) = st.vehicles.get(&token).filter(|v| &v.owner == owner) else {
            // Vehicle may have been spawned in the same still-open transaction.
            return Ok(());
        };
        let Some(slot) = v.seats.get(seat_index as usize) else {
            return Err(format!(
                "seat_index {seat_index} out of range for vehicle '{}' ({} seats)",
                v.vehicle_key,
                v.seats.len()
            ));
        };
        if let Some(existing) = *slot {
            if existing != actor {
                return Err(format!("seat {seat_index} is already occupied"));
            }
        }
        Ok(())
    }

    fn validate_open_trunk(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        let st = self.lock();
        let Some(v) = st.vehicles.get(&token).filter(|v| &v.owner == owner) else {
            return Ok(());
        };
        if v.trunk_base.is_none() {
            return Err(format!("vehicle '{}' has no trunk configured", v.vehicle_key));
        }
        Ok(())
    }

    fn validate_winch_joint(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        let st = self.lock();
        let Some(j) = st.joints.get(&token).filter(|j| &j.owner == owner) else {
            return Ok(());
        };
        if !matches!(j.spec.kind, VehicleJointKind::Winch) {
            return Err("set_winch_length requires a winch joint".into());
        }
        Ok(())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        let mut st = self.lock();
        std::mem::take(&mut st.finished_handles)
    }
}

fn is_valid_saved_vehicle_pose(pos: [f32; 3], rot: [f32; 4]) -> bool {
    let rot_len_sq =
        rot[0] * rot[0] + rot[1] * rot[1] + rot[2] * rot[2] + rot[3] * rot[3];
    pos.iter().all(|x| x.is_finite())
        && rot.iter().all(|x| x.is_finite())
        && rot_len_sq.is_finite()
}

fn rotate_vec3_by_quat(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    let quat = if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    let r = quat * Vec3::from_array(v);
    [r.x, r.y, r.z]
}

fn transform_point(pos: [f32; 3], rot: [f32; 4], local: [f32; 3]) -> [f32; 3] {
    let r = rotate_vec3_by_quat(rot, local);
    [pos[0] + r[0], pos[1] + r[1], pos[2] + r[2]]
}

fn to_phys_spawn_spec(spec: &VehicleSpec, pos: [f32; 3], rot: [f32; 4]) -> VehicleSpawnSpec {
    let t = spec.tuning.unwrap_or_default();
    VehicleSpawnSpec {
        drive_kind: match spec.drive_kind {
            DriveKind::Wheeled => PhysDriveKind::Wheeled,
            DriveKind::Bike => PhysDriveKind::Bike,
            DriveKind::HoverBoat => PhysDriveKind::HoverBoat,
            DriveKind::VtolAircraft => PhysDriveKind::VtolAircraft,
        },
        mass: spec.mass,
        half_extents: spec.half_extents,
        com_offset: spec.com_offset,
        wheels: spec
            .wheels
            .iter()
            .map(|w| PhysWheelSpec {
                mount: w.mount,
                radius: w.radius,
                travel: w.travel,
                stiffness: w.stiffness,
                damping: w.damping,
                steerable: w.steerable,
                driven: w.driven,
                max_steer_rad: w.max_steer_rad,
                grip: w.grip,
            })
            .collect(),
        tuning: PhysVehicleTuning {
            engine_force: t.engine_force,
            brake_force: t.brake_force,
            max_speed_units: t.max_speed_units,
            anti_roll: t.anti_roll,
            bike_lean_max_rad: t.bike_lean_max_rad,
            hover_height: t.hover_height,
            buoyancy_strength: t.buoyancy_strength,
            vtol_lift_force: t.vtol_lift_force,
            vtol_torque: t.vtol_torque,
            linear_drag: t.linear_drag,
            angular_drag: t.angular_drag,
            impact_threshold: fnv_phys::vehicles::DEFAULT_IMPACT_IMPULSE_NS,
        },
        position: pos,
        rotation: rot,
    }
}

fn find_safe_dismount_spot(
    phys: &mut crate::phys::PhysState,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
) -> [f32; 3] {
    let candidates = [
        transform_point(veh_pos, veh_rot, exit_offset),
        transform_point(veh_pos, veh_rot, [-exit_offset[0], exit_offset[1], exit_offset[2]]),
        transform_point(veh_pos, veh_rot, [0.0, -140.0, 24.0]),
        transform_point(veh_pos, veh_rot, [0.0, 0.0, 96.0]),
    ];
    if let Some(ch) = phys.player.as_ref() {
        for cand in candidates {
            if let Ok(spot) = phys.world.character_spot(ch, cand) {
                return spot;
            }
        }
    }
    candidates[0]
}

/// Pre-physics sync: spawn/despawn vehicle bodies in `PhysWorld`, push controls/forces/torques,
/// and apply pending mount/dismount transitions (updating `PlayerSeat`).
pub(crate) fn pre_physics_vehicles(
    bridge: Option<Res<Phase2dBridge>>,
    p2c: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    phys: Option<ResMut<crate::phys::PhysState>>,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    mut player: ResMut<crate::player::Player>,
) {
    let Some(bridge) = bridge else { return };
    let Some(mut phys) = phys else { return };
    let mut st = bridge.lock();

    let resolve_actor = |raw: u32| -> u32 {
        if raw == PLAYER_REF {
            return PLAYER_REF;
        }
        p2c.as_deref()
            .map(|b| b.resolve_world_ref(raw))
            .unwrap_or(raw)
    };

    // 1. Remove retired vehicle joints and rigid bodies from PhysWorld.
    for jid in st.pending_despawn_joints.drain(..) {
        phys.world.remove_vehicle_joint(jid);
    }
    for pid in st.pending_despawn_phys.drain(..) {
        phys.world.remove_vehicle(pid);
    }

    // 2. Spawn new vehicles into PhysWorld and push controls/AI/forces/torques.
    let tokens: Vec<HandleToken> = st.vehicles.keys().copied().collect();
    for tok in tokens {
        let Some(v) = st.vehicles.get_mut(&tok) else { continue };
        let mut just_spawned = false;
        if !v.spawned_in_phys {
            let spawn_spec = to_phys_spawn_spec(&v.spec, v.last_state.pos, v.last_state.rot);
            match phys.world.add_vehicle(v.phys_id, spawn_spec) {
                Ok(()) => {
                    v.spawned_in_phys = true;
                    just_spawned = true;
                }
                Err(e) => {
                    warn!("codemod[vehicles]: failed to spawn physics body for {}: {e}", v.vehicle_key);
                    let owner = v.owner.clone();
                    st.finished_handles.push((owner, tok));
                    st.retire_vehicle(tok);
                    continue;
                }
            }
        }
        if just_spawned || v.ai_drive_dirty {
            v.ai_drive_dirty = false;
            if let Some(ref ai) = v.ai_drive {
                let _ = phys.world.set_vehicle_ai_drive(
                    v.phys_id,
                    PhysVehicleAiDrive {
                        waypoints: ai.waypoints.clone(),
                        max_speed_kmh: ai.max_speed,
                        loop_route: ai.loop_route,
                        arrival_radius: ai.arrival_radius,
                        cruise_altitude: ai.cruise_altitude,
                        current_waypoint: 0,
                        completed: false,
                    },
                );
            } else {
                phys.world.clear_vehicle_ai_drive(v.phys_id);
            }
        }
        if v.ai_drive.is_none() {
            let controls = PhysVehicleControls {
                throttle: v.controls.throttle,
                steer: v.controls.steer,
                brake: v.controls.brake,
                handbrake: v.controls.handbrake,
                pitch: v.controls.pitch,
                roll: v.controls.roll,
                lift: v.controls.lift,
            };
            phys.world.set_vehicle_controls(v.phys_id, controls);
        }
        let occ: Vec<u32> = v.seats.iter().flatten().copied().collect();
        phys.world.set_vehicle_occupants(v.phys_id, occ);
        for (f, lp) in v.pending_forces.drain(..) {
            let _ = phys.world.apply_vehicle_force(v.phys_id, f, lp);
        }
        for t in v.pending_torques.drain(..) {
            let _ = phys.world.apply_vehicle_torque(v.phys_id, t);
        }
    }

    // 2b. Spawn new vehicle joints & apply winch length updates into PhysWorld.
    let joint_tokens: Vec<HandleToken> = st.joints.keys().copied().collect();
    for jtok in joint_tokens {
        let Some((spec, spawned, target_len, winch_dirty)) = st
            .joints
            .get(&jtok)
            .map(|j| (j.spec, j.spawned_in_phys, j.target_rest_length, j.winch_dirty))
        else {
            continue;
        };
        if !spawned {
            let phys_a = st
                .vehicles
                .get(&spec.vehicle_a)
                .filter(|v| v.spawned_in_phys)
                .map(|v| v.phys_id);
            let phys_target = match spec.target {
                VehicleJointTarget::Vehicle(vb) => st
                    .vehicles
                    .get(&vb)
                    .filter(|v| v.spawned_in_phys)
                    .map(|v| PhysVehicleJointTarget::Vehicle(v.phys_id)),
                VehicleJointTarget::WorldRef(raw) => {
                    let resolved = p2c.as_deref().map(|b| b.resolve_world_ref(raw)).unwrap_or(raw);
                    Some(PhysVehicleJointTarget::WorldRef(resolved))
                }
            };
            let (Some(va_phys), Some(target_phys)) = (phys_a, phys_target) else {
                warn!("codemod[vehicles]: retiring joint {} because endpoint is missing", jtok.get());
                st.retire_joint(jtok, Some("endpoint-removed"));
                continue;
            };
            let phys_spec = PhysVehicleJointSpec {
                kind: match spec.kind {
                    VehicleJointKind::Hitch => PhysVehicleJointKind::Hitch,
                    VehicleJointKind::TowChain => PhysVehicleJointKind::TowChain,
                    VehicleJointKind::Winch => PhysVehicleJointKind::Winch,
                },
                vehicle_a: va_phys,
                target: target_phys,
                anchor_a: spec.anchor_a,
                anchor_b: spec.anchor_b,
                rest_length: spec.rest_length,
                break_force: spec.break_force,
                winch_speed: spec.winch_speed,
            };
            match phys.world.add_vehicle_joint(jtok.get(), phys_spec) {
                Ok(()) => {
                    if let Some(j) = st.joints.get_mut(&jtok) {
                        j.spawned_in_phys = true;
                        if j.winch_dirty {
                            let _ = phys.world.set_vehicle_winch_length(jtok.get(), target_len);
                            j.winch_dirty = false;
                        }
                    }
                }
                Err(e) => {
                    warn!("codemod[vehicles]: failed to attach joint {}: {e}", jtok.get());
                    st.retire_joint(jtok, Some("invalid-target"));
                }
            }
        } else if winch_dirty {
            let _ = phys.world.set_vehicle_winch_length(jtok.get(), target_len);
            if let Some(j) = st.joints.get_mut(&jtok) {
                j.winch_dirty = false;
            }
        }
    }

    // 3. Process pending mounts (refuse overwriting an already-occupied seat).
    let pending_mounts = std::mem::take(&mut st.pending_mount);
    for (owner, tok, seat_idx, raw_actor) in pending_mounts {
        let actor = resolve_actor(raw_actor);
        let seat_available = st
            .vehicles
            .get(&tok)
            .filter(|v| v.owner == owner)
            .and_then(|v| v.seats.get(seat_idx as usize))
            .is_some_and(|slot| slot.is_none() || *slot == Some(actor));
        if !seat_available {
            continue;
        }
        // Remove actor from any other vehicle seat first.
        for other in st.vehicles.values_mut() {
            for slot in &mut other.seats {
                if *slot == Some(actor) {
                    *slot = None;
                }
            }
        }
        if let Some(v) = st.vehicles.get_mut(&tok).filter(|v| v.owner == owner) {
            if let Some(slot) = v.seats.get_mut(seat_idx as usize) {
                *slot = Some(actor);
                if actor == PLAYER_REF {
                    let seat_local = v
                        .spec
                        .seats
                        .get(seat_idx as usize)
                        .map(|s| s.local_pos)
                        .unwrap_or([0.0, 0.0, 20.0]);
                    let world_seat = transform_point(v.last_state.pos, v.last_state.rot, seat_local);
                    seat.hold = Some(world_seat);
                    seat.seated = true;
                    seat.leave = false;
                    player.feet = world_seat;
                    st.holding_player_seat = true;
                }
            }
        }
    }

    // 4. Process explicit dismounts.
    let pending_dismounts = std::mem::take(&mut st.pending_dismount);
    for (owner, tok, raw_actor) in pending_dismounts {
        let actor = resolve_actor(raw_actor);
        if let Some(v) = st.vehicles.get_mut(&tok).filter(|v| v.owner == owner) {
            let mut found_exit = None;
            for (idx, slot) in v.seats.iter_mut().enumerate() {
                if *slot == Some(actor) {
                    *slot = None;
                    found_exit = Some((
                        v.last_state.pos,
                        v.last_state.rot,
                        v.spec
                            .seats
                            .get(idx)
                            .map(|s| s.exit_offset)
                            .unwrap_or([-90.0, 0.0, 24.0]),
                    ));
                }
            }
            if let Some((vp, vr, exit)) = found_exit {
                st.pending_dismount_actors.push(PendingDismount {
                    actor,
                    veh_pos: vp,
                    veh_rot: vr,
                    exit_offset: exit,
                });
            }
        }
    }

    // 5. Execute all queued dismounts (player AND companion/NPCs, including on despawn/unload/reload!).
    let dismounts = std::mem::take(&mut st.pending_dismount_actors);
    for d in dismounts {
        let spot = find_safe_dismount_spot(&mut phys, d.veh_pos, d.veh_rot, d.exit_offset);
        if d.actor == PLAYER_REF {
            seat.hold = None;
            seat.seated = false;
            seat.leave = false;
            st.holding_player_seat = false;
            player.feet = spot;
            let p = &mut *phys;
            if let Some(c) = p.player.as_mut() {
                p.world.place_character(c, spot);
                c.grounded = true;
                c.ground_gap = Some(0.0);
            }
            p.prev_feet = spot;
        } else {
            let p = &mut *phys;
            if let Some(npc_ch) = p.npcs.get_mut(&d.actor) {
                p.world.place_character(&mut npc_ch.ch, spot);
                npc_ch.ch.grounded = true;
                npc_ch.ch.ground_gap = Some(0.0);
            }
            st.pending_npc_dismount_poses.push((d.actor, spot));
        }
    }

    // 6. Keep PlayerSeat held if player is currently seated in any live vehicle.
    let mut player_seat_pos = None;
    for v in st.vehicles.values() {
        for (idx, occ) in v.seats.iter().enumerate() {
            if *occ == Some(PLAYER_REF) {
                let local = v
                    .spec
                    .seats
                    .get(idx)
                    .map(|s| s.local_pos)
                    .unwrap_or([0.0, 0.0, 20.0]);
                player_seat_pos = Some(transform_point(v.last_state.pos, v.last_state.rot, local));
            }
        }
    }
    if let Some(pos) = player_seat_pos {
        seat.hold = Some(pos);
        seat.seated = true;
        seat.leave = false;
        st.holding_player_seat = true;
    } else if st.holding_player_seat {
        seat.hold = None;
        seat.seated = false;
        st.holding_player_seat = false;
    }
}

/// Post-physics sync: pull committed vehicle telemetry from `PhysWorld`, update mounted
/// actor poses, dispatch `events-v02::vehicle-impact`, and service trunk open/cleanup.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_physics_vehicles(
    time: Res<Time>,
    bridge: Option<Res<Phase2dBridge>>,
    p2c: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    mut phys: Option<ResMut<crate::phys::PhysState>>,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    mut player: ResMut<crate::player::Player>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut open_container: MessageWriter<crate::OpenContainer>,
    mut active_menu: Option<ResMut<crate::menu::ActiveMenu>>,
    state: Res<State<crate::PlayState>>,
    mut next_state: ResMut<NextState<crate::PlayState>>,
) {
    let Some(bridge) = bridge else { return };
    let mut impacts_to_dispatch: Vec<EventV02> = Vec::new();
    let mut seated_player_tick: Option<([f32; 3], [f32; 3], bool)> = None;
    let mut trunks_to_open: Vec<(OwnerScope, HandleToken)> = Vec::new();
    let trunks_to_cleanup: Vec<(u32, Option<u32>, Option<u64>)>;
    let mut npc_seat_updates: Vec<(u32, [f32; 3])> = Vec::new();
    let npc_dismount_updates: Vec<(u32, [f32; 3])>;

    {
        let mut st = bridge.lock();
        if let Some(phys) = phys.as_deref_mut() {
            // 1. Read committed telemetry from PhysWorld.
            for v in st.vehicles.values_mut() {
                if !v.spawned_in_phys {
                    continue;
                }
                if let Some(tel) = phys.world.vehicle_state(v.phys_id) {
                    v.last_state = VehicleState {
                        pos: tel.pos,
                        rot: tel.rot,
                        linear_vel: tel.linear_vel,
                        angular_vel: tel.angular_vel,
                        speed_kmh: tel.speed_kmh,
                        rpm: tel.rpm,
                        altitude: tel.altitude,
                        submerged: tel.submerged,
                        wheels: tel
                            .wheels
                            .into_iter()
                            .map(|w| WheelState {
                                grounded: w.grounded,
                                slip: w.slip,
                                travel: w.travel,
                                contact_pos: w.contact_pos,
                                spin_rad: w.spin_rad,
                            })
                            .collect(),
                    };
                }
                // Keep mounted player & NPCs locked to authoritative seat pose.
                for (idx, occ) in v.seats.iter().enumerate() {
                    let Some(actor) = occ else { continue };
                    let local = v
                        .spec
                        .seats
                        .get(idx)
                        .map(|s| s.local_pos)
                        .unwrap_or([0.0, 0.0, 20.0]);
                    let world_pos = transform_point(v.last_state.pos, v.last_state.rot, local);
                    if *actor == PLAYER_REF {
                        seat.hold = Some(world_pos);
                        player.feet = world_pos;
                        let p = &mut *phys;
                        if let Some(c) = p.player.as_mut() {
                            p.world.place_character(c, world_pos);
                        }
                        p.prev_feet = world_pos;
                        let grounded = v.last_state.wheels.iter().any(|w| w.grounded);
                        seated_player_tick = Some((world_pos, v.last_state.linear_vel, grounded));
                    } else {
                        npc_seat_updates.push((*actor, world_pos));
                    }
                }
            }

            // 2. Drain vehicle impacts from PhysWorld -> EventV02::VehicleImpact.
            for imp in phys.world.drain_vehicle_impacts() {
                let Some(&tok) = st.phys_to_token.get(&imp.vehicle_id) else { continue };
                let Some(v) = st.vehicles.get(&tok) else { continue };
                let hit_ref = imp.hit_ref.map(|raw| {
                    p2c.as_deref()
                        .map(|b| b.resolve_bridge_ref(raw))
                        .unwrap_or(raw)
                });
                impacts_to_dispatch.push(EventV02::VehicleImpact {
                    owner_mod_id: Some(v.owner.mod_id.to_string()),
                    handle_token: tok.get(),
                    hit_ref,
                    impulse: imp.impulse,
                    point: imp.point,
                    normal: imp.normal,
                });
            }

            // 2b. Drain AI arrival events from PhysWorld -> EventV02::VehicleAiArrived.
            for arr in phys.world.drain_vehicle_ai_arrivals() {
                let Some(&tok) = st.phys_to_token.get(&arr.vehicle_id) else { continue };
                let Some(v) = st.vehicles.get(&tok) else { continue };
                impacts_to_dispatch.push(EventV02::VehicleAiArrived {
                    owner_mod_id: Some(v.owner.mod_id.to_string()),
                    handle_token: tok.get(),
                    waypoint_index: arr.waypoint_index,
                    completed: arr.completed,
                });
            }

            // 2c. Drain broken-joint events from PhysWorld -> reclaim handle & dispatch.
            for brk in phys.world.drain_vehicle_joints_broken() {
                let Some(jtok) = HandleToken::new(brk.joint_id) else { continue };
                if let Some(j) = st.joints.remove(&jtok) {
                    impacts_to_dispatch.push(EventV02::VehicleJointBroken {
                        owner_mod_id: Some(j.owner.mod_id.to_string()),
                        handle_token: jtok.get(),
                        vehicle_a_token: j.spec.vehicle_a.get(),
                        reason: brk.reason.as_str().to_owned(),
                    });
                    st.finished_handles.push((j.owner, jtok));
                }
            }
        }
        impacts_to_dispatch.append(&mut st.pending_joint_broken_events);

        // 3. Collect pending trunk opens & cleanups.
        let pending_trunks = std::mem::take(&mut st.pending_trunk_open);
        trunks_to_open.extend(pending_trunks);
        trunks_to_cleanup = std::mem::take(&mut st.pending_cleanup_trunks);
        npc_dismount_updates = std::mem::take(&mut st.pending_npc_dismount_poses);
    }

    // 4. Apply NPC seat/dismount positions, trunk creation/opening, and trunk cleanup in SimState.
    if let Some(sim) = sim.as_deref_mut() {
        for (npc, pos) in npc_seat_updates.into_iter().chain(npc_dismount_updates) {
            if let Ok(r) = sim.world.get(FormId(npc)) {
                r.pos = pos;
            }
        }
        for (owner, token) in trunks_to_open {
            let vehicle = {
                let st = bridge.lock();
                st.vehicles.get(&token).filter(|v| v.owner == owner).cloned()
            };
            let Some(vehicle) = vehicle else { continue };
            let Some(base) = vehicle.trunk_base else { continue };
            let fid = if let Some(tid) = vehicle.trunk_id {
                let fid = FormId(tid);
                if vehicle.trunk_world != Some(sim.world.instance_id())
                    || !sim.world.is_transient_reference(fid)
                    || !sim.world.peek(fid).is_some_and(|r| r.base == FormId(base))
                    || sim.world.inspect_inventory(fid).is_err()
                {
                    warn!("codemod vehicle trunk reference is unavailable");
                    continue;
                }
                fid
            } else {
                let base_id = FormId(base);
                sim.forms.upsert_runtime_base(BaseForm {
                    id: base_id,
                    sig: *b"CONT",
                    edid: Some(format!("CodemodVehicleTrunk_{base:08X}")),
                    name: Some(format!("{} Trunk", vehicle.spec.name)),
                    script: None,
                    prompt: None,
                    voice_filter: false,
                    data: BaseData::Container(fnv_sim::forms::Container {
                        respawns: false,
                        entries: Vec::new(),
                    }),
                });
                let fid = match sim.world.place(base_id, None, vehicle.last_state.pos, [0.0; 3], 1) {
                    Ok(fid) => fid,
                    Err(error) => {
                        warn!("codemod vehicle trunk placement failed: {error}");
                        sim.forms.remove_runtime_base(base_id);
                        continue;
                    }
                };
                sim.world.mark_transient_reference(fid).expect("newly created trunk reference");
                let mut success = true;
                for it in &vehicle.restored_trunk_items {
                    let count = i32::try_from(it.count).unwrap_or(i32::MAX);
                    match sim.world.add_item(fid, FormId(it.item), count) {
                        Ok(added) if added == [(FormId(it.item), count)] => {}
                        Ok(_) => {
                            warn!("codemod vehicle trunk restore did not add the saved stack");
                            success = false;
                            break;
                        }
                        Err(error) => {
                            warn!("codemod vehicle trunk restore failed: {error}");
                            success = false;
                            break;
                        }
                    }
                }
                if !success {
                    let _ = sim.world.remove_all_items(fid);
                    let _ = sim.world.set_deleted(fid, true);
                    sim.forms.remove_runtime_base(base_id);
                    continue;
                }
                {
                    let mut st = bridge.lock();
                    let Some(v) = st.vehicles.get_mut(&token).filter(|v| v.owner == owner) else {
                        let _ = sim.world.remove_all_items(fid);
                        let _ = sim.world.set_deleted(fid, true);
                        sim.forms.remove_runtime_base(base_id);
                        continue;
                    };
                    v.trunk_id = Some(fid.0);
                    v.trunk_world = Some(sim.world.instance_id());
                    v.trunk_initialized = true;
                    v.restored_trunk_items.clear();
                }
                fid
            };
            if *state.get() == crate::PlayState::Playing {
                open_container.write(crate::OpenContainer { container: fid.0 });
            }
        }
        for (base, tid, world_id) in trunks_to_cleanup {
            if let Some(fid) = tid.map(FormId) {
                let owned_here = world_id == Some(sim.world.instance_id())
                    && sim.world.is_transient_reference(fid)
                    && sim.world.peek(fid).is_some_and(|reference| reference.base == FormId(base));
                if owned_here {
                    if let Some(am) = active_menu.as_deref_mut() {
                        if am.0.as_ref().is_some_and(|m| {
                            matches!(m.mode, crate::menu::Mode::Container(id) if id == fid)
                        }) {
                            am.0 = None;
                            if *state.get() == crate::PlayState::Menu {
                                next_state.set(crate::PlayState::Playing);
                            }
                        }
                    }
                    let _ = sim.world.remove_all_items(fid);
                    let _ = sim.world.set_deleted(fid, true);
                }
            }
            if !bridge.lock().vehicles.values().any(|v| v.trunk_base == Some(base)) {
                sim.forms.remove_runtime_base(FormId(base));
            }
        }
    }

    // 5. Dispatch vehicle-impact events and seated player movement-tick (only while Playing!).
    let playing = *state.get() == crate::PlayState::Playing;
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if !impacts_to_dispatch.is_empty() || (playing && seated_player_tick.is_some()) {
        if let (Some(rt), Some(sim)) = (
            script.as_deref_mut().and_then(|s| s.rt.as_mut()),
            sim.as_deref_mut(),
        ) {
            for ev in impacts_to_dispatch {
                crate::codemods::dispatch_event_v02(rt, sim, ev);
            }
            if playing {
                if let Some((feet, velocity, grounded)) = seated_player_tick {
                    crate::codemods::dispatch_event_v02(
                        rt,
                        sim,
                        EventV02::MovementTick {
                            actor: PLAYER_REF,
                            dt,
                            feet,
                            velocity,
                            grounded,
                            swimming: false,
                            sliding: false,
                            wall_normal: None,
                        },
                    );
                }
            }
        }
    }
}

pub struct CodemodPhase2dPlugin;

impl Plugin for CodemodPhase2dPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModVehicles.configure(app);
        app.add_systems(
            Update,
            (
                pre_physics_vehicles
                    .in_set(crate::PlaySet::Input),
                post_physics_vehicles
                    .in_set(crate::ScriptStep::CodeModVehicles)
                    .after(crate::PlaySet::Physics),
            )
                .run_if(crate::codemods::host_active_or_standalone),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase2d::{SeatRole, SeatSpec};

    fn owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(SessionEpoch(1), mod_id, InstanceGeneration(1), TierKind::Gameplay)
    }

    fn sample_spec(with_trunk: bool) -> VehicleSpec {
        VehicleSpec {
            vehicle_key: "buggy".into(),
            name: "Buggy".into(),
            asset: "assets/buggy.glb".into(),
            drive_kind: DriveKind::Wheeled,
            mass: 900.0,
            half_extents: [42.0, 84.0, 14.0],
            com_offset: [0.0, 0.0, -8.0],
            wheels: vec![],
            seats: vec![SeatSpec {
                role: SeatRole::Driver,
                local_pos: [-16.0, -6.0, 16.0],
                exit_offset: [-98.0, 0.0, 28.0],
            }],
            trunk_capacity: with_trunk.then_some(250.0),
            tuning: None,
        }
    }

    #[test]
    fn stale_trunk_cleanup_does_not_touch_replacement_world_references() {
        use crate::codemods::m3b_tests::{discover, installed, script_app, sim};
        use crate::script::ScriptState;
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        installed(&home, "trunk-fixture", &["ui"], &[]);
        let bridge = Phase2dBridge::new();
        let own = owner("vehicle-a");
        let token = HandleToken::new(1).unwrap();
        let commands = || [
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::OpenVehicleTrunk { token } },
        ];
        let mut app = script_app(discover(&home), ScriptState::over_no_plugins());
        app.init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>()
            .insert_resource(bridge.clone());
        let world = app.world_mut();
        // Capture an incoming save with an ordinary container before starting the
        // outgoing world; both worlds allocate their first dynamic reference alike.
        let mut incoming = sim();
        let ordinary_base = FormId(0x1235);
        incoming.forms.upsert_runtime_base(BaseForm {
            id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
            voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        });
        let incoming_id = incoming.world.place(ordinary_base, None, [0.0; 3], [0.0; 3], 1).unwrap();
        incoming.world.inventory_mut(incoming_id).unwrap().add(FormId(0x1234), 7);
        let incoming_save = {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut incoming, |rt| rt.game.snapshot())
        };
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        let old = FormId(bridge.test_trunk_id(token).unwrap());
        let old_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        assert_eq!(old, incoming_id);
        bridge.restore_from_save(None);
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            sim.forms.upsert_runtime_base(BaseForm {
                id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
                voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
            });
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, incoming_save).unwrap();
        });
        world.insert_resource(State::new(crate::PlayState::Menu));
        world.insert_resource(crate::menu::ActiveMenu(Some(crate::menu::model::MenuModel::test_empty(crate::menu::Mode::Container(old)))));
        world.run_system_once(post_physics_vehicles).unwrap();
        assert!(matches!(world.resource::<crate::menu::ActiveMenu>().0.as_ref().map(|m| &m.mode), Some(crate::menu::Mode::Container(id)) if *id == old));
        assert_eq!(world.resource::<crate::sim::SimState>().world.inspect_inventory(old).unwrap().iter().collect::<Vec<_>>(), vec![(FormId(0x1234), 7)]);
        assert!(world.resource::<crate::sim::SimState>().forms.get(old_base).is_none());
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            sim.world.number_created_from(old.0 + 1);
        }
        world.insert_resource(State::new(crate::PlayState::Playing));
        // A newly opened trunk in another restored world may reuse the old numeric ID.
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        let old = FormId(bridge.test_trunk_id(token).unwrap());
        let old_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        let mut older_world = sim();
        let mut older_save = {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut older_world, |rt| rt.game.snapshot())
        };
        older_save.sim.next_dynamic = old.0;
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            version: 1, vehicles: vec![SavedCodemodVehicle {
                mod_id: "vehicle-a".into(), vehicle_key: "buggy".into(), pos: [0.0; 3],
                rot: [0.0, 0.0, 0.0, 1.0], trunk_items: vec![SavedVehicleTrunkItem { item: 0x1234, count: 9 }],
            }],
        }));
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            use fnv_sim::forms::{Item, ItemKind};
            sim.forms.upsert_runtime_base(BaseForm {
                id: FormId(0x1234), sig: *b"MISC", edid: None, name: None, script: None, prompt: None, voice_filter: false,
                data: BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5),
                    slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
                    armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None,
                    weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false,
                    thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None,
                    cant_be_taken: false, modulates_voice: false, weapon_traits: None }),
            });
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, older_save).unwrap();
        });
        world.insert_resource(crate::menu::ActiveMenu(Some(crate::menu::model::MenuModel::test_empty(crate::menu::Mode::Container(old)))));
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        assert_eq!(bridge.test_trunk_id(token), Some(old.0));
        assert_eq!(world.resource::<crate::sim::SimState>().world.inspect_inventory(old).unwrap().iter().collect::<Vec<_>>(), vec![(FormId(0x1234), 9)]);
        assert!(matches!(world.resource::<crate::menu::ActiveMenu>().0.as_ref().map(|m| &m.mode), Some(crate::menu::Mode::Container(id)) if *id == old));
        let new_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        assert_ne!(new_base, old_base);
        assert!(world.resource::<crate::sim::SimState>().forms.get(old_base).is_none());
        assert!(world.resource::<crate::sim::SimState>().forms.get(new_base).is_some());
    }

    #[test]
    fn trunk_open_retry_snapshot_and_restore_keep_only_vehicle_section() {
        use crate::codemods::m3b_tests::{discover, installed, script_app};
        use crate::script::ScriptState;
        use fnv_sim::forms::{Item, ItemKind};
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        installed(&home, "trunk-fixture", &["ui"], &[]);
        let bridge = Phase2dBridge::new();
        let own = owner("vehicle-a");
        let other = owner("vehicle-b");
        let token = HandleToken::new(1).unwrap();
        let other_token = HandleToken::new(2).unwrap();
        let item_id = FormId(0x1234);
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            version: 1,
            vehicles: vec![SavedCodemodVehicle {
                mod_id: "vehicle-a".into(), vehicle_key: "buggy".into(),
                pos: [1.0, 2.0, 3.0], rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: vec![SavedVehicleTrunkItem { item: item_id.0, count: 7 }],
            }],
        }));
        for (scope, tok) in [(own.clone(), token), (other.clone(), other_token)] {
            bridge.apply_actions(&[
                Phase2dAction::Command { owner: scope.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
                Phase2dAction::Command { owner: scope, command: Phase2dCommand::SpawnVehicle {
                    token: tok, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
                }},
            ]);
        }
        let mut app = script_app(discover(&home), ScriptState::over_no_plugins());
        app.init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>()
            .insert_resource(bridge.clone());
        let world = app.world_mut();
        let open = |owner: OwnerScope, token| Phase2dAction::Command {
            owner, command: Phase2dCommand::OpenVehicleTrunk { token },
        };
        let base = bridge.lock().vehicles[&token].trunk_base.unwrap();
        bridge.apply_actions(&[open(own.clone(), token)]);
        world.run_system_once(post_physics_vehicles).unwrap();
        assert!(bridge.test_trunk_id(token).is_none());
        assert!(!bridge.lock().vehicles[&token].trunk_initialized);
        assert_eq!(bridge.build_save_section(world.resource::<crate::sim::SimState>()).unwrap().vehicles[0].trunk_items[0].count, 7);
        assert!(world.resource::<crate::sim::SimState>().forms.get(FormId(base)).is_none());
        assert_eq!(world.resource::<Messages<crate::OpenContainer>>().len(), 0);

        let ordinary = {
        let mut sim = world.resource_mut::<crate::sim::SimState>();
        sim.forms.upsert_runtime_base(BaseForm {
            id: item_id, sig: *b"MISC", edid: None, name: None, script: None, prompt: None, voice_filter: false,
            data: BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5),
                slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
                armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None,
                weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false,
                thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None,
                cant_be_taken: false, modulates_voice: false, weapon_traits: None }),
        });
        // An ordinary dynamic container must remain in generic snapshots.
        let ordinary_base = FormId(0x1235);
        sim.forms.upsert_runtime_base(BaseForm {
            id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
            voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        });
        sim.world.place(ordinary_base, None, [0.0; 3], [0.0; 3], 1).unwrap()
        };
        bridge.apply_actions(&[open(own.clone(), token), open(other.clone(), other_token)]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let first = FormId(bridge.test_trunk_id(token).unwrap());
        let second = FormId(bridge.test_trunk_id(other_token).unwrap());
        assert_ne!(first, second);
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            sim.world.set_carry_bonus(first, 4.0);
            sim.world.set_carry_bonus(ordinary, 5.0);
        }
        let sim = world.resource::<crate::sim::SimState>();
        assert_eq!(sim.world.inspect_inventory(first).unwrap().iter().collect::<Vec<_>>(), vec![(item_id, 7)]);
        let snapshot = sim.world.snapshot();
        assert!(snapshot.refs.contains_key(&ordinary));
        assert!(!snapshot.refs.contains_key(&first) && !snapshot.refs.contains_key(&second));
        assert_eq!(snapshot.carry_bonus.get(&ordinary), Some(&5.0));
        assert!(!snapshot.carry_bonus.contains_key(&first));
        let saved = bridge.build_save_section(sim).unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
        assert_eq!(saved.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().pos, [1.0, 2.0, 3.0]);
        bridge.apply_actions(&[Phase2dAction::Scope(fnv_codemod::ScopeEvent::OwnerRetired {
            owner: own.clone(), reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let sim = world.resource::<crate::sim::SimState>();
        assert!(sim.world.snapshot().refs.contains_key(&ordinary));
        assert!(!sim.world.snapshot().deleted_created.contains_key(&first));
        assert!(sim.world.inspect_inventory(second).is_ok());
        let encoded = serde_json::to_vec(&saved).unwrap();
        let decoded: CodemodVehiclesSection = serde_json::from_slice(&encoded).unwrap();
        bridge.restore_from_save(Some(decoded));
        assert_eq!(bridge.lock().saved_vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
        world.run_system_once(post_physics_vehicles).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            open(own, token),
        ]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let restored = FormId(bridge.test_trunk_id(token).unwrap());
        assert_ne!(restored, first);
        let sim = world.resource::<crate::sim::SimState>();
        assert_eq!(sim.world.inspect_inventory(restored).unwrap().iter().collect::<Vec<_>>(), vec![(item_id, 7)]);
        let section = bridge.build_save_section(sim).unwrap();
        assert_eq!(section.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
    }

    #[test]
    fn mount_validation_rejects_occupied_seat_oob_and_missing_trunk() {
        let bridge = Phase2dBridge::new();
        let own = owner("test-mod");
        let tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(false),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Out-of-bounds seat index rejected.
        assert!(bridge.validate_mount(&own, tok, 1, 0x14).is_err());
        // Missing trunk rejected.
        assert!(bridge.validate_open_trunk(&own, tok).is_err());
        // Seat 0 valid initially, then occupied by 0x14 -> another actor 0x99 rejected.
        assert!(bridge.validate_mount(&own, tok, 0, 0x14).is_ok());
        bridge.lock().vehicles.get_mut(&tok).unwrap().seats[0] = Some(0x14);
        assert!(bridge.validate_mount(&own, tok, 0, 0x99).is_err());
        assert!(bridge.validate_mount(&own, tok, 0, 0x14).is_ok());
    }

    #[test]
    fn save_reload_resave_without_opening_trunk_preserves_items_and_clears_prior_session() {
        let bridge = Phase2dBridge::new();
        let own = owner("wasteland-buggy");
        let tok1 = HandleToken::new(1).unwrap();
        // Restore saved vehicle with trunk items.
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            version: 1,
            vehicles: vec![SavedCodemodVehicle {
                mod_id: "wasteland-buggy".into(),
                vehicle_key: "buggy".into(),
                pos: [10.0, 20.0, 30.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: vec![SavedVehicleTrunkItem { item: 0x00015169, count: 7 }],
            }],
        }));
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(true),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok1,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Trunk was NEVER opened (`trunk_initialized == false`), yet restored_trunk_items must survive!
        let st = bridge.lock();
        let v = st.vehicles.get(&tok1).unwrap();
        assert_eq!(v.last_state.pos, [10.0, 20.0, 30.0]);
        assert!(!v.trunk_initialized);
        assert_eq!(v.restored_trunk_items.len(), 1);
        assert_eq!(v.restored_trunk_items[0].count, 7);
        drop(st);

        // Restoring a new save retires prior-session vehicles cleanly.
        bridge.restore_from_save(None);
        assert!(bridge.lock().vehicles.is_empty());
    }

    #[test]
    fn retire_vehicle_queues_npc_dismount_and_load_failure_reclaims_handle() {
        let bridge = Phase2dBridge::new();
        let own = owner("test-mod");
        let tok = HandleToken::new(42).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(true),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok,
                    vehicle_key: "buggy".into(),
                    pos: [5.0, 6.0, 7.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Seat an NPC (non-player actor 0x104E83).
        bridge.lock().vehicles.get_mut(&tok).unwrap().seats[0] = Some(0x0010_4E83);
        bridge.report_load_failed(tok);
        let finished = bridge.drain_finished_handles();
        assert_eq!(finished, vec![(own, tok)]);
        let st = bridge.lock();
        assert!(st.vehicles.is_empty());
        assert_eq!(st.pending_dismount_actors.len(), 1);
        assert_eq!(st.pending_dismount_actors[0].actor, 0x0010_4E83);
    }

    #[test]
    fn build_save_section_bounds_vehicles_and_trunk_items_for_save_roundtrip() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();

        // Pre-load 100 tombstones (some with >256 trunk items) plus 80 live vehicles => 180 > 128.
        let mut tombstones = Vec::new();
        for i in 0..100u32 {
            tombstones.push(SavedCodemodVehicle {
                mod_id: "uninstalled-mod".into(),
                vehicle_key: format!("tomb-{i}"),
                pos: [0.0, 0.0, 0.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: (1..=300u32)
                    .map(|item| SavedVehicleTrunkItem { item, count: 1 })
                    .collect(),
            });
        }
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            version: 1,
            vehicles: tombstones,
        }));

        let mut actions = Vec::new();
        for i in 0..80u32 {
            let mod_owner = owner(&format!("overflow-mod-{}", i / 8));
            let mut spec = sample_spec(true);
            spec.vehicle_key = format!("live-{i}");
            actions.push(Phase2dAction::Command {
                owner: mod_owner.clone(),
                command: Phase2dCommand::DefineVehicle { spec },
            });
            actions.push(Phase2dAction::Command {
                owner: mod_owner,
                command: Phase2dCommand::SpawnVehicle {
                    token: HandleToken::new(i as u64 + 1).unwrap(),
                    vehicle_key: format!("live-{i}"),
                    pos: [i as f32, 0.0, 10.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            });
        }
        bridge.apply_actions(&actions);
        // Give the first live vehicle >256 restored trunk items.
        {
            let mut st = bridge.lock();
            let first = st.vehicles.get_mut(&HandleToken::new(1).unwrap()).unwrap();
            first.restored_trunk_items = (1..=300u32)
                .map(|item| SavedVehicleTrunkItem { item, count: 2 })
                .collect();
        }

        let section = bridge.build_save_section(&sim).expect("save section");
        assert_eq!(section.vehicles.len(), fnv_save::MAX_CODEMOD_SAVED_VEHICLES);
        // All 80 live vehicles must be emitted before tombstones.
        let live_count = section
            .vehicles
            .iter()
            .filter(|v| v.mod_id.starts_with("overflow-mod-"))
            .count();
        assert_eq!(live_count, 80);
        for v in &section.vehicles {
            assert!(v.trunk_items.len() <= fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
        }

        let mut body = fnv_save::SaveBody::new((), fnv_save::EngineSnapshot::default());
        body.codemod_vehicles_v1 = Some(section);
        let bytes = serde_json::to_vec(&body).expect("serialize SaveBody");
        let parsed: fnv_save::SaveBody<()> =
            serde_json::from_slice(&bytes).expect("round-trip SaveBody must succeed within bounds");
        let rt = parsed.codemod_vehicles_v1.expect("vehicles section present");
        assert_eq!(rt.vehicles.len(), fnv_save::MAX_CODEMOD_SAVED_VEHICLES);
    }

    #[test]
    fn per_tick_command_queues_are_bounded() {
        let bridge = Phase2dBridge::new();
        let own = owner("spam-mod");
        let tok = HandleToken::new(1).unwrap();
        let mut actions = Vec::new();
        for i in 0..200u32 {
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::MountActor {
                    token: tok,
                    seat_index: 0,
                    actor: i + 1,
                },
            });
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DismountActor {
                    token: tok,
                    actor: i + 1,
                },
            });
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::OpenVehicleTrunk { token: tok },
            });
        }
        bridge.apply_actions(&actions);
        let st = bridge.lock();
        assert_eq!(st.pending_mount.len(), MAX_PENDING_MOUNTS);
        assert_eq!(st.pending_dismount.len(), MAX_PENDING_DISMOUNTS);
        assert_eq!(st.pending_trunk_open.len(), MAX_PENDING_TRUNK_OPENS);
    }

    #[test]
    fn retire_vehicle_tears_down_coupled_joints_and_validates_winch_kind() {
        let bridge = Phase2dBridge::new();
        let own = owner("convoy-mod");
        let tractor = HandleToken::new(10).unwrap();
        let trailer = HandleToken::new(11).unwrap();
        let hitch = HandleToken::new(12).unwrap();
        let winch = HandleToken::new(13).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(false),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tractor,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 200.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: trailer,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::AttachVehicleJoint {
                    token: hitch,
                    spec: VehicleJointSpec {
                        kind: VehicleJointKind::Hitch,
                        vehicle_a: tractor,
                        target: VehicleJointTarget::Vehicle(trailer),
                        anchor_a: [0.0, -90.0, 0.0],
                        anchor_b: [0.0, 90.0, 0.0],
                        rest_length: 0.0,
                        break_force: 0.0,
                        winch_speed: 0.0,
                    },
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::AttachVehicleJoint {
                    token: winch,
                    spec: VehicleJointSpec {
                        kind: VehicleJointKind::Winch,
                        vehicle_a: tractor,
                        target: VehicleJointTarget::Vehicle(trailer),
                        anchor_a: [0.0, -90.0, 0.0],
                        anchor_b: [0.0, 90.0, 0.0],
                        rest_length: 120.0,
                        break_force: 50_000.0,
                        winch_speed: 60.0,
                    },
                },
            },
        ]);
        // Hitch rejects set_winch_length; winch accepts it.
        assert!(bridge.validate_winch_joint(&own, hitch).is_err());
        assert!(bridge.validate_winch_joint(&own, winch).is_ok());

        // Retiring the trailer tears down both coupled joints, emits broken events, and reclaims both handles.
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner: own.clone(),
            released: vec![(
                trailer,
                fnv_codemod::owned_handles::OwnedResource::new(
                    fnv_codemod::owned_handles::HandleKind::Vehicle,
                    0,
                ),
            )],
        })]);
        let finished = bridge.drain_finished_handles();
        assert_eq!(finished, vec![(own.clone(), hitch), (own, winch)]);
        let st = bridge.lock();
        assert!(st.joints.is_empty());
        assert_eq!(st.pending_joint_broken_events.len(), 2);
    }

    #[test]
    fn build_save_section_omits_non_finite_poses_and_preserves_valid_vehicles() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();
        let own = owner("pose-mod");
        let bad_lin = HandleToken::new(1).unwrap();
        let bad_ang = HandleToken::new(2).unwrap();
        let overflow_ang = HandleToken::new(3).unwrap();
        let good = HandleToken::new(4).unwrap();

        let mut spec_bad_lin = sample_spec(false);
        spec_bad_lin.vehicle_key = "bad-lin".into();
        let mut spec_bad_ang = sample_spec(false);
        spec_bad_ang.vehicle_key = "bad-ang".into();
        let mut spec_overflow_ang = sample_spec(false);
        spec_overflow_ang.vehicle_key = "overflow-ang".into();
        let mut spec_good = sample_spec(false);
        spec_good.vehicle_key = "good".into();

        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_bad_lin },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: bad_lin,
                    vehicle_key: "bad-lin".into(),
                    pos: [f32::NAN, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_bad_ang },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: bad_ang,
                    vehicle_key: "bad-ang".into(),
                    pos: [10.0, 20.0, 30.0],
                    rot: [0.0, f32::INFINITY, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_overflow_ang },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: overflow_ang,
                    vehicle_key: "overflow-ang".into(),
                    pos: [10.0, 20.0, 30.0],
                    rot: [1e20_f32, 0.0, 0.0, 0.0],
                },
            },
        ]);

        // When only invalid-pose vehicles exist, the entire section is cleanly omitted.
        assert!(bridge.build_save_section(&sim).is_none());

        // Add one valid sibling vehicle: only the valid vehicle is serialized and round-trips cleanly.
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_good },
            },
            Phase2dAction::Command {
                owner: own,
                command: Phase2dCommand::SpawnVehicle {
                    token: good,
                    vehicle_key: "good".into(),
                    pos: [100.0, 200.0, 50.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);

        let section = bridge
            .build_save_section(&sim)
            .expect("valid sibling vehicle must survive omission of invalid poses");
        assert_eq!(section.vehicles.len(), 1);
        assert_eq!(section.vehicles[0].vehicle_key, "good");
        assert_eq!(section.vehicles[0].pos, [100.0, 200.0, 50.0]);

        let mut body = fnv_save::SaveBody::new((), fnv_save::EngineSnapshot::default());
        body.codemod_vehicles_v1 = Some(section);
        let bytes = serde_json::to_vec(&body).expect("serialize SaveBody");
        // Only the emitted vehicle poses are inspected: `game` and the default
        // engine snapshot legitimately serialize `null` elsewhere in the body.
        let doc: serde_json::Value = serde_json::from_slice(&bytes).expect("serialize SaveBody shape");
        assert!(doc["game"].is_null(), "control: base nulls stay outside the vehicle check");
        let vehicles = doc["codemod_vehicles_v1"]["vehicles"]
            .as_array()
            .expect("vehicle entries present");
        assert_eq!(vehicles.len(), 1);
        for vehicle in vehicles {
            let pos = vehicle["pos"].as_array().expect("vehicle pos array");
            let rot = vehicle["rot"].as_array().expect("vehicle rot array");
            assert_eq!(pos.len(), 3, "vehicle pos must have 3 components: {pos:?}");
            assert_eq!(rot.len(), 4, "vehicle rot must have 4 components: {rot:?}");
            assert!(
                pos.iter().all(|c| c.is_number()) && rot.iter().all(|c| c.is_number()),
                "serialized vehicle poses must not emit null floats: pos={pos:?} rot={rot:?}"
            );
        }
        let parsed: fnv_save::SaveBody<()> =
            serde_json::from_slice(&bytes).expect("round-trip SaveBody must succeed");
        let rt = parsed.codemod_vehicles_v1.expect("valid vehicle preserved");
        assert_eq!(rt.vehicles.len(), 1);
        assert_eq!(rt.vehicles[0].vehicle_key, "good");
    }
}
