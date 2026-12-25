//! Code Mods 0.3 Pillar 2 (`world-builder` / `world.build`) engine bridge (`nvf-play`).
//!
//! Manages Zero-ESP interior cells (`0xFE7F_B000..0xFE7F_C000`), `[E]` door portals
//! (`0xFE7F_C000..0xFE7F_D000`), runtime local navmesh bake regions
//! (`0xFE7F_D000..0xFE7F_E000`), and scoped layered terrain sculpting with
//! deterministic folding, safe exterior player return on mod unload/reload, and
//! zero vanilla impact when no `world.build` mod is active.

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
pub use fnv_codemod::phase3_1_world::{
    Arrival, EnvironmentKind, EnvironmentSpec, ExtensionEvent, FailureReason, TravelState,
};
use fnv_codemod::phase3a::EventV03;
use fnv_codemod::phase3b::{
    DoorPortalSpec, InteriorCellSpec, NavmeshRegionSpec, Phase3bAction, Phase3bCommand,
    Phase3bHost, TerrainBrushKind, TerrainSculptSpec, CODEMOD_DOOR_PORTAL_FORM_BASE,
    CODEMOD_DOOR_PORTAL_FORM_END, CODEMOD_INTERIOR_CELL_FORM_BASE,
    CODEMOD_INTERIOR_CELL_FORM_END, CODEMOD_NAVMESH_REGION_FORM_BASE,
    CODEMOD_NAVMESH_REGION_FORM_END,
};
use fnv_codemod::ScopeEvent;
use fnv_sim::FormId;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::{Location, Travel};
mod scene;
use fnv_codemod::phase3b::{FacialVoice, Interaction, MotionState};

/// Saved exterior position so exiting a Zero-ESP interior (or unloading the mod
/// while the player is inside) always returns the player to valid exterior ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExteriorReturnPoint {
    pub world: u32,
    pub feet: [f32; 3],
    pub heading_deg: f32,
}

/// Dedicated synthetic collider FormID for the active Zero-ESP interior shell mesh.
pub const INTERIOR_SHELL_COLLIDER_FORM_ID: u32 = 0xFE7F_BFF0;

/// Terminal travel tickets remain queryable for up to 30 seconds unless released earlier.
const TRAVEL_TERMINAL_RETENTION: std::time::Duration = std::time::Duration::from_secs(30);

/// Pre-extracted static trimesh collision data prepared off-thread for a Zero-ESP shell asset.
#[derive(Clone, Debug)]
pub struct PreparedShellCollision {
    pub verts: Arc<Vec<[f32; 3]>>,
    pub indices: Arc<Vec<[u32; 3]>>,
}

/// Engine callback allowing `nvf-play::phys::travel` and staged travels to prepare
/// Zero-ESP shell glTFs + trimesh colliders in `nvforever` before `arrive_player` snaps feet.
pub trait WorldShellPrepBackend: Send + Sync {
    fn prepare_shell(
        &self,
        mod_id: &str,
        shell_asset: &str,
        blocking: bool,
    ) -> Result<Option<PreparedShellCollision>, String>;
}

/// Active Zero-ESP interior cell definition with its allocated synthetic FormID.
#[derive(Clone, Debug)]
pub struct InteriorCellRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub spec: InteriorCellSpec,
    pub env: EnvironmentSpec,
}

/// Active `[E]` door portal definition with its allocated synthetic FormID.
#[derive(Clone, Debug)]
pub struct DoorPortalRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub spec: DoorPortalSpec,
}

/// Active runtime navmesh region with its allocated synthetic NAVM FormID.
#[derive(Clone, Debug)]
pub struct NavmeshRegionRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub form_id: u32,
    pub cell_form_id: Option<u32>,
    pub spec: NavmeshRegionSpec,
}

/// Active scoped terrain sculpt layer.
#[derive(Clone, Debug)]
pub struct TerrainSculptRecord {
    pub owner: OwnerScope,
    pub layer: String,
    pub spec: TerrainSculptSpec,
}

/// Queued navmesh patch operation consumed by `nvforever::codemod_world_builder`.
#[derive(Clone, Debug)]
pub enum NavmeshPatchOp {
    Upsert {
        form_id: u32,
        owner_mod: String,
        cell_form_id: Option<u32>,
        spec: NavmeshRegionSpec,
    },
    Remove {
        form_id: u32,
    },
}

/// Queued travel transition requested by `teleport-to-interior`, `exit-interior`,
/// `[E]` door portal activation, `request-travel`, or safe player return on `OwnerRetired`.
#[derive(Clone, Debug)]
pub struct PendingWorldTravel {
    pub travel: Travel,
    pub portal_event: Option<EventV03>,
    pub travel_ticket: Option<u64>,
    pub shell_source: Option<(String, String)>,
}

#[derive(Clone, Debug)]
struct TravelTicketRecord {
    owner: OwnerScope,
    cell_token: HandleToken,
    cell_form_id: u32,
    state: TravelState,
    dispatched: bool,
    completed_at: Option<std::time::Instant>,
}

/// Result of targeting a Zero-ESP door portal in `activate::find_target`.
#[derive(Clone, Debug)]
pub struct TargetedPortal {
    pub form_id: u32,
    pub prompt_text: String,
    pub distance: f32,
}

#[derive(Default)]
struct Phase3bState {
    scene: scene::Scene,
    next_interior_offset: u32,
    next_portal_offset: u32,
    next_navmesh_offset: u32,

    interior_cells: BTreeMap<(String, String), InteriorCellRecord>,
    interior_by_form: BTreeMap<u32, (String, String)>,
    interior_by_token: BTreeMap<HandleToken, (String, String)>,

    door_portals: BTreeMap<(String, String), DoorPortalRecord>,
    portal_by_form: BTreeMap<u32, (String, String)>,
    portal_by_token: BTreeMap<HandleToken, (String, String)>,

    navmesh_regions: BTreeMap<(String, String), NavmeshRegionRecord>,
    navmesh_by_form: BTreeMap<u32, (String, String)>,
    navmesh_by_token: BTreeMap<HandleToken, (String, String)>,

    sculpt_layers: BTreeMap<(String, String), TerrainSculptRecord>,

    /// Last known exterior player location (updated continuously while outdoors).
    last_exterior: Option<ExteriorReturnPoint>,
    /// Return point saved when entering a Zero-ESP interior cell.
    saved_exterior_return: Option<ExteriorReturnPoint>,
    /// Currently occupied Zero-ESP interior cell, if any.
    active_interior: Option<(String, String)>,

    pending_travels: VecDeque<PendingWorldTravel>,
    deferred_portal_events: BTreeMap<u32, VecDeque<EventV03>>,
    next_travel_ticket: u64,
    travel_tickets: BTreeMap<u64, TravelTicketRecord>,
    in_flight_ticket_by_form: BTreeMap<u32, u64>,
    pending_navmesh_ops: VecDeque<NavmeshPatchOp>,
    pending_events: VecDeque<EventV03>,
    pending_v031_events: VecDeque<(OwnerScope, ExtensionEvent)>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,

    visual_generation: u64,
    sculpt_generation: u64,
    shell_backend: Option<Arc<dyn WorldShellPrepBackend>>,
}

impl Phase3bState {
    fn alloc_interior_form_id(&mut self) -> Option<u32> {
        let span = CODEMOD_INTERIOR_CELL_FORM_END - CODEMOD_INTERIOR_CELL_FORM_BASE;
        for _ in 0..span {
            let id = CODEMOD_INTERIOR_CELL_FORM_BASE + (self.next_interior_offset % span);
            self.next_interior_offset = self.next_interior_offset.wrapping_add(1);
            if !self.interior_by_form.contains_key(&id) {
                return Some(id);
            }
        }
        None
    }

    fn alloc_portal_form_id(&mut self) -> Option<u32> {
        let span = CODEMOD_DOOR_PORTAL_FORM_END - CODEMOD_DOOR_PORTAL_FORM_BASE;
        for _ in 0..span {
            let id = CODEMOD_DOOR_PORTAL_FORM_BASE + (self.next_portal_offset % span);
            self.next_portal_offset = self.next_portal_offset.wrapping_add(1);
            if !self.portal_by_form.contains_key(&id) && !self.scene.occupied(id) {
                return Some(id);
            }
        }
        None
    }

    fn alloc_navmesh_form_id(&mut self) -> Option<u32> {
        let span = CODEMOD_NAVMESH_REGION_FORM_END - CODEMOD_NAVMESH_REGION_FORM_BASE;
        for _ in 0..span {
            let id = CODEMOD_NAVMESH_REGION_FORM_BASE + (self.next_navmesh_offset % span);
            self.next_navmesh_offset = self.next_navmesh_offset.wrapping_add(1);
            if !self.navmesh_by_form.contains_key(&id) {
                return Some(id);
            }
        }
        None
    }

    fn enqueue_safe_exterior_return(&mut self) {
        let ret = self
            .saved_exterior_return
            .or(self.last_exterior)
            .unwrap_or(ExteriorReturnPoint {
                world: 0x000D_A726, // WastelandNV
                feet: [-94_750.0, -14_550.0, 2_120.0],
                heading_deg: 0.0,
            });
        self.active_interior = None;
        self.saved_exterior_return = None;
        self.pending_travels.push_back(PendingWorldTravel {
            travel: Travel {
                world: Some(ret.world),
                interior: None,
                feet: ret.feet,
                heading_deg: ret.heading_deg,
                pitch_deg: None,
            },
            portal_event: None,
            travel_ticket: None,
            shell_source: None,
        });
    }

    fn sweep_expired_travels(&mut self, now: std::time::Instant) {
        self.travel_tickets.retain(|_, rec| {
            rec.completed_at
                .is_none_or(|done| now.saturating_duration_since(done) < TRAVEL_TERMINAL_RETENTION)
        });
    }

    fn finish_travel_ticket(&mut self, ticket: u64, state: TravelState) {
        let now = std::time::Instant::now();
        if let Some(rec) = self.travel_tickets.get_mut(&ticket) {
            if !matches!(rec.state, TravelState::Pending) {
                return;
            }
            rec.state = state;
            rec.completed_at = Some(now);
            let form_id = rec.cell_form_id;
            if self.in_flight_ticket_by_form.get(&form_id) == Some(&ticket) {
                self.in_flight_ticket_by_form.remove(&form_id);
            }
            self.pending_v031_events.push_back((rec.owner.clone(), ExtensionEvent::TravelFinished {
                owner_mod_id: rec.owner.mod_id.to_string(),
                ticket,
                state,
            }));
        }
    }

    fn apply_command(&mut self, owner: &OwnerScope, command: &Phase3bCommand) {
        match command {
            Phase3bCommand::DefineInteriorCell { token, spec } => {
                let Some(form_id) = self.alloc_interior_form_id() else {
                    self.finished_handles.push((owner.clone(), *token));
                    return;
                };
                let key = (owner.mod_id.to_string(), spec.cell_key.clone());
                self.interior_cells.insert(
                    key.clone(),
                    InteriorCellRecord {
                        owner: owner.clone(),
                        token: *token,
                        form_id,
                        spec: spec.clone(),
                        env: EnvironmentSpec::default(),
                    },
                );
                self.interior_by_form.insert(form_id, key.clone());
                self.interior_by_token.insert(*token, key);
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
            Phase3bCommand::RegisterDoorPortal { token, spec } => {
                let Some(form_id) = self.alloc_portal_form_id() else {
                    self.finished_handles.push((owner.clone(), *token));
                    return;
                };
                let key = (owner.mod_id.to_string(), spec.portal_key.clone());
                self.door_portals.insert(
                    key.clone(),
                    DoorPortalRecord {
                        owner: owner.clone(),
                        token: *token,
                        form_id,
                        spec: spec.clone(),
                    },
                );
                self.portal_by_form.insert(form_id, key.clone());
                self.portal_by_token.insert(*token, key);
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
            Phase3bCommand::TeleportToInterior { cell_key, pos, yaw } => {
                let key = (owner.mod_id.to_string(), cell_key.clone());
                let Some(cell) = self.interior_cells.get(&key).cloned() else {
                    return;
                };
                if self.active_interior.is_none() {
                    self.saved_exterior_return = self.last_exterior;
                }
                self.active_interior = Some(key);
                let feet = pos.unwrap_or(cell.spec.default_spawn.pos);
                let heading_deg = yaw.unwrap_or(cell.spec.default_spawn.yaw);
                self.pending_travels.push_back(PendingWorldTravel {
                    travel: Travel {
                        world: None,
                        interior: Some(cell.form_id),
                        feet,
                        heading_deg,
                        pitch_deg: None,
                    },
                    portal_event: None,
                    travel_ticket: None,
                    shell_source: cell
                        .spec
                        .shell_asset
                        .clone()
                        .map(|s| (owner.mod_id.to_string(), s)),
                });
            }
            Phase3bCommand::ExitInterior => {
                if self
                    .active_interior
                    .as_ref()
                    .is_some_and(|(m, _)| m == owner.mod_id.as_ref())
                {
                    self.enqueue_safe_exterior_return();
                }
            }
            Phase3bCommand::BakeNavmeshRegion { token, spec } => {
                let Some(form_id) = self.alloc_navmesh_form_id() else {
                    self.finished_handles.push((owner.clone(), *token));
                    return;
                };
                let cell_form_id = spec.cell.as_ref().and_then(|c| {
                    self.interior_cells
                        .get(&(owner.mod_id.to_string(), c.clone()))
                        .map(|r| r.form_id)
                });
                let key = (owner.mod_id.to_string(), spec.region_key.clone());
                self.navmesh_regions.insert(
                    key.clone(),
                    NavmeshRegionRecord {
                        owner: owner.clone(),
                        token: *token,
                        form_id,
                        cell_form_id,
                        spec: spec.clone(),
                    },
                );
                self.navmesh_by_form.insert(form_id, key.clone());
                self.navmesh_by_token.insert(*token, key);
                self.pending_navmesh_ops.push_back(NavmeshPatchOp::Upsert {
                    form_id,
                    owner_mod: owner.mod_id.to_string(),
                    cell_form_id,
                    spec: spec.clone(),
                });
            }
            Phase3bCommand::ClearNavmeshRegion { token } => {
                self.remove_navmesh_by_token(*token);
            }
            Phase3bCommand::SetTerrainSculptLayer { layer, spec } => {
                let key = (owner.mod_id.to_string(), layer.as_str().to_owned());
                self.sculpt_layers.insert(
                    key,
                    TerrainSculptRecord {
                        owner: owner.clone(),
                        layer: layer.as_str().to_owned(),
                        spec: spec.clone(),
                    },
                );
                self.sculpt_generation = self.sculpt_generation.wrapping_add(1);
            }
            Phase3bCommand::ClearTerrainSculptLayer { layer } => {
                let key = (owner.mod_id.to_string(), layer.as_str().to_owned());
                if self.sculpt_layers.remove(&key).is_some() {
                    self.sculpt_generation = self.sculpt_generation.wrapping_add(1);
                }
            }
        }
    }

    fn remove_navmesh_by_token(&mut self, token: HandleToken) {
        if let Some(key) = self.navmesh_by_token.remove(&token) {
            if let Some(rec) = self.navmesh_regions.remove(&key) {
                self.navmesh_by_form.remove(&rec.form_id);
                self.pending_navmesh_ops.push_back(NavmeshPatchOp::Remove {
                    form_id: rec.form_id,
                });
            }
        }
    }

    fn remove_handle(&mut self, token: HandleToken) {
        self.scene.remove(token);
        if let Some(key) = self.interior_by_token.remove(&token) {
            if let Some(rec) = self.interior_cells.remove(&key) {
                self.interior_by_form.remove(&rec.form_id);
                if self.active_interior.as_ref() == Some(&key) {
                    self.enqueue_safe_exterior_return();
                }
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
        }
        if let Some(key) = self.portal_by_token.remove(&token) {
            if let Some(rec) = self.door_portals.remove(&key) {
                self.portal_by_form.remove(&rec.form_id);
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
        }
        self.remove_navmesh_by_token(token);
    }

    fn retire_owner(&mut self, owner: &OwnerScope) {
        let mod_id = owner.mod_id.as_ref();
        self.scene.retire(owner);

        // If player is currently inside a Zero-ESP interior cell owned by this retiring mod,
        // immediately schedule a safe return to exterior ground!
        if self
            .active_interior
            .as_ref()
            .is_some_and(|(m, _)| m == mod_id)
        {
            self.enqueue_safe_exterior_return();
        }

        let cell_keys: Vec<_> = self
            .interior_cells
            .iter()
            .filter(|(_, r)| r.owner == *owner)
            .map(|(k, _)| k.clone())
            .collect();
        for k in cell_keys {
            if let Some(rec) = self.interior_cells.remove(&k) {
                self.interior_by_form.remove(&rec.form_id);
                self.interior_by_token.remove(&rec.token);
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
        }

        let portal_keys: Vec<_> = self
            .door_portals
            .iter()
            .filter(|(_, r)| r.owner == *owner)
            .map(|(k, _)| k.clone())
            .collect();
        for k in portal_keys {
            if let Some(rec) = self.door_portals.remove(&k) {
                self.portal_by_form.remove(&rec.form_id);
                self.portal_by_token.remove(&rec.token);
                self.visual_generation = self.visual_generation.wrapping_add(1);
            }
        }

        let nav_keys: Vec<_> = self
            .navmesh_regions
            .iter()
            .filter(|(_, r)| r.owner == *owner)
            .map(|(k, _)| k.clone())
            .collect();
        for k in nav_keys {
            if let Some(rec) = self.navmesh_regions.remove(&k) {
                self.navmesh_by_form.remove(&rec.form_id);
                self.navmesh_by_token.remove(&rec.token);
                self.pending_navmesh_ops.push_back(NavmeshPatchOp::Remove {
                    form_id: rec.form_id,
                });
            }
        }

        let sculpt_keys: Vec<_> = self
            .sculpt_layers
            .iter()
            .filter(|(_, r)| r.owner == *owner)
            .map(|(k, _)| k.clone())
            .collect();
        if !sculpt_keys.is_empty() {
            for k in sculpt_keys {
                self.sculpt_layers.remove(&k);
            }
            self.sculpt_generation = self.sculpt_generation.wrapping_add(1);
        }

        // Fail any pending staged travel tickets owned by the retiring mod and purge queued travels.
        let pending_tids: Vec<u64> = self
            .travel_tickets
            .iter()
            .filter(|(_, r)| &r.owner == owner && r.state == TravelState::Pending)
            .map(|(id, _)| *id)
            .collect();
        for tid in pending_tids {
            self.finish_travel_ticket(tid, TravelState::Failed(FailureReason::Retired));
        }
        self.pending_travels.retain(|p| {
            p.travel_ticket
                .is_none_or(|tid| self.travel_tickets.get(&tid).is_some_and(|r| &r.owner != owner))
        });
        self.pending_v031_events.retain(|(scope, _)| scope != owner);
    }
}

/// Thread-safe engine bridge for API 0.3 Pillar 2 (`world-builder`).
#[derive(Resource, Clone, Default)]
pub struct Phase3bBridge {
    state: Arc<Mutex<Phase3bState>>,
}

impl Phase3bBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Phase3bState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Record the player's latest valid exterior coordinates so entering a Zero-ESP
    /// interior or retiring its mod always has a safe exterior return point.
    pub fn record_exterior_position(&self, world: u32, feet: [f32; 3], heading_deg: f32) {
        if feet.iter().all(|v| v.is_finite()) && heading_deg.is_finite() {
            self.lock().last_exterior = Some(ExteriorReturnPoint {
                world,
                feet,
                heading_deg,
            });
        }
    }

    /// Sync active interior tracking whenever a `Travel` moves the player.
    pub fn on_travel(&self, destination: Location) {
        let mut s = self.lock();
        match destination.interior {
            Some(id) => {
                s.active_interior = s.interior_by_form.get(&id).cloned();
            }
            None => {
                s.active_interior = None;
                s.saved_exterior_return = None;
            }
        }
    }

    /// Whether `form_id` is an active Zero-ESP interior cell (`0xFE7F_B000..0xFE7F_C000`).
    pub fn interior_cell_by_form(&self, form_id: u32) -> Option<InteriorCellRecord> {
        let s = self.lock();
        let key = s.interior_by_form.get(&form_id)?;
        s.interior_cells.get(key).cloned()
    }

    /// Build a canonical persistent `PlaceKey` from the active engine `Location`
    /// and any occupied Zero-ESP interior cell.
    pub fn active_place_key(
        &self,
        location: &Location,
        chunk_key: Option<String>,
    ) -> fnv_codemod::phase4c_world::PlaceKey {
        if let Some(cell_id) = location.interior {
            if let Some(rec) = self.interior_cell_by_form(cell_id) {
                return fnv_codemod::phase4c_world::PlaceKey {
                    mod_id: rec.owner.mod_id.to_string(),
                    world_key: "interior".to_owned(),
                    cell_key: rec.spec.cell_key,
                    chunk_key,
                };
            }
            return fnv_codemod::phase4c_world::PlaceKey {
                mod_id: "vanilla".to_owned(),
                world_key: "interior".to_owned(),
                cell_key: format!("{cell_id:#010x}"),
                chunk_key,
            };
        }
        fnv_codemod::phase4c_world::PlaceKey {
            mod_id: "vanilla".to_owned(),
            world_key: format!("{:#010x}", location.world),
            cell_key: "exterior".to_owned(),
            chunk_key,
        }
    }

    /// Return the explicit environment/sky policy configured on `cell_form_id` (`A4`).
    pub fn environment_of(&self, cell_form_id: u32) -> EnvironmentSpec {
        let s = self.lock();
        s.interior_by_form
            .get(&cell_form_id)
            .and_then(|k| s.interior_cells.get(k))
            .map(|r| r.env)
            .unwrap_or_default()
    }

    /// Register engine backend used to prepare Zero-ESP shell glTFs & trimesh colliders (`A3`).
    pub fn set_shell_prep_backend(&self, backend: Arc<dyn WorldShellPrepBackend>) {
        self.lock().shell_backend = Some(backend);
    }

    /// Resolve pre-extracted shell collision trimesh (blocking only as fallback inside `phys::travel`).
    pub fn get_prepared_shell_collision(
        &self,
        mod_id: &str,
        shell_asset: &str,
    ) -> Result<Option<PreparedShellCollision>, String> {
        let backend = self.lock().shell_backend.clone();
        match backend {
            Some(b) => b.prepare_shell(mod_id, shell_asset, true),
            None => Ok(None),
        }
    }

    /// Confirm that `phys::travel` has committed destination arrival (after colliders & `arrive_player`).
    pub fn confirm_travel_committed(&self, destination: Location, feet: [f32; 3], heading_deg: f32) {
        let mut s = self.lock();
        let key_id = destination.interior.unwrap_or(0);
        if let Some(mut deferred) = s.deferred_portal_events.remove(&key_id) {
            while let Some(ev) = deferred.pop_front() {
                s.pending_events.push_back(ev);
            }
        }
        if let Some(int_id) = destination.interior {
            if let Some(ticket) = s.in_flight_ticket_by_form.remove(&int_id) {
                if let Some(cell_tok) = s.travel_tickets.get(&ticket).map(|r| r.cell_token) {
                    s.finish_travel_ticket(
                        ticket,
                        TravelState::Committed(Arrival {
                            cell: cell_tok,
                            feet,
                            heading_deg,
                        }),
                    );
                }
            }
        }
    }

    /// Cancel or fail an in-flight travel for `cell_form_id` if collider installation failed.
    pub fn fail_travel_for_cell(&self, cell_form_id: u32, reason: FailureReason) {
        let mut s = self.lock();
        s.deferred_portal_events.remove(&cell_form_id);
        if let Some(ticket) = s.in_flight_ticket_by_form.remove(&cell_form_id) {
            s.finish_travel_ticket(ticket, TravelState::Failed(reason));
        }
    }

    /// Snapshot all currently registered door portals for rendering.
    pub fn snapshot_portals(&self) -> (u64, Vec<DoorPortalRecord>) {
        let s = self.lock();
        (s.visual_generation, s.door_portals.values().cloned().collect())
    }

    /// Snapshot all currently registered interior cells.
    pub fn snapshot_interiors(&self) -> (u64, Vec<InteriorCellRecord>) {
        let s = self.lock();
        (s.visual_generation, s.interior_cells.values().cloned().collect())
    }

    /// Snapshot all currently registered runtime baked navmesh regions for DevTools gizmos.
    pub fn snapshot_navmesh_regions(&self) -> Vec<NavmeshRegionRecord> {
        self.lock().navmesh_regions.values().cloned().collect()
    }

    /// Snapshot all active terrain sculpt layers in deterministic ascending `(mod_id, layer)` order.
    pub fn snapshot_sculpt_layers(&self) -> (u64, Vec<TerrainSculptRecord>) {
        let s = self.lock();
        (s.sculpt_generation, s.sculpt_layers.values().cloned().collect())
    }

    /// Evaluate the folded terrain height at `(x, y)` starting from `base_z`.
    /// Empty-layer fast path returns `base_z` immediately.
    pub fn evaluate_terrain_sculpt(&self, x: f32, y: f32, base_z: f32) -> f32 {
        let s = self.lock();
        if s.sculpt_layers.is_empty() {
            return base_z;
        }
        fold_terrain_sculpt_layers(s.sculpt_layers.values(), x, y, base_z)
    }

    /// Whether any terrain sculpt layer is currently active.
    pub fn has_sculpt_layers(&self) -> bool {
        !self.lock().sculpt_layers.is_empty()
    }

    /// Find a targeted `[E]` door portal in the player's current space.
    pub fn find_targeted_portal(
        &self,
        current_interior: Option<u32>,
        eye: [f32; 3],
        look_dir: [f32; 3],
        feet: [f32; 3],
        picked_ref: Option<u32>,
        picked_bridge_ref: Option<u32>,
    ) -> Option<TargetedPortal> {
        let s = self.lock();
        if s.door_portals.is_empty() {
            return None;
        }
        let current_cell_key = current_interior.and_then(|id| s.interior_by_form.get(&id));
        let mut best: Option<TargetedPortal> = None;
        for portal in s.door_portals.values() {
            // Check source space matches current space.
            let space_matches = match (&portal.spec.src_cell, current_cell_key) {
                (None, None) => true,
                (Some(src), Some((m, k))) => m == portal.owner.mod_id.as_ref() && k == src,
                _ => false,
            };
            if !space_matches {
                continue;
            }
            // Match via explicit src_ref first (supporting both raw world FormID and Phase 2C bridge ref ID).
            if let Some(want_ref) = portal.spec.src_ref {
                if picked_ref == Some(want_ref) || picked_bridge_ref == Some(want_ref) {
                    return Some(TargetedPortal {
                        form_id: portal.form_id,
                        prompt_text: portal.spec.prompt_text.clone(),
                        distance: dist3(eye, portal.spec.src_pos),
                    });
                }
            }
            // Ray-sphere intersection or close proximity within src_radius.
            let to_portal = [
                portal.spec.src_pos[0] - eye[0],
                portal.spec.src_pos[1] - eye[1],
                portal.spec.src_pos[2] - eye[2],
            ];
            let dist = (to_portal[0] * to_portal[0]
                + to_portal[1] * to_portal[1]
                + to_portal[2] * to_portal[2])
                .sqrt();
            let max_reach = (portal.spec.src_radius * 2.5).max(160.0);
            if dist > max_reach {
                continue;
            }
            let feet_dist = dist3(feet, portal.spec.src_pos);
            let proj = to_portal[0] * look_dir[0]
                + to_portal[1] * look_dir[1]
                + to_portal[2] * look_dir[2];
            let ray_hit = if proj > 0.0 {
                let perp_sq = (dist * dist - proj * proj).max(0.0);
                perp_sq <= portal.spec.src_radius * portal.spec.src_radius
            } else {
                false
            };
            if (ray_hit || feet_dist <= portal.spec.src_radius)
                && best.as_ref().is_none_or(|b| dist < b.distance)
            {
                best = Some(TargetedPortal {
                    form_id: portal.form_id,
                    prompt_text: portal.spec.prompt_text.clone(),
                    distance: dist,
                });
            }
        }
        best
    }

    /// Activate a Zero-ESP door portal by its synthetic FormID (`0xFE7F_C000..0xFE7F_D000`).
    /// Defers `events-v03::portal-traversed` until `confirm_travel_committed` succeeds (`A3`).
    pub fn activate_portal(
        &self,
        portal_form_id: u32,
        current_location: Location,
        player_feet: [f32; 3],
        player_heading_deg: f32,
    ) -> Option<Travel> {
        let mut s = self.lock();
        let key = s.portal_by_form.get(&portal_form_id)?.clone();
        let portal = s.door_portals.get(&key)?.clone();

        let travel = match &portal.spec.dst_cell {
            Some(dst_cell_key) => {
                let dst_key = (portal.owner.mod_id.to_string(), dst_cell_key.clone());
                let dst_cell = s.interior_cells.get(&dst_key)?.clone();
                if current_location.interior.is_none() {
                    s.saved_exterior_return = Some(ExteriorReturnPoint {
                        world: current_location.world,
                        feet: player_feet,
                        heading_deg: player_heading_deg,
                    });
                }
                s.active_interior = Some(dst_key);
                Travel {
                    world: None,
                    interior: Some(dst_cell.form_id),
                    feet: portal.spec.dst_pos,
                    heading_deg: portal.spec.dst_yaw,
                    pitch_deg: None,
                }
            }
            None => {
                let world = s
                    .saved_exterior_return
                    .or(s.last_exterior)
                    .map(|r| r.world)
                    .unwrap_or(current_location.world);
                s.active_interior = None;
                s.saved_exterior_return = None;
                Travel {
                    world: Some(world),
                    interior: None,
                    feet: portal.spec.dst_pos,
                    heading_deg: portal.spec.dst_yaw,
                    pitch_deg: None,
                }
            }
        };

        let event = EventV03::PortalTraversed {
            target_mod_id: Some(portal.owner.mod_id.to_string()),
            portal_handle: portal.token.get(),
            actor: FormId::PLAYER_REF.0,
            dst_cell: portal.spec.dst_cell.clone(),
        };
        s.deferred_portal_events
            .entry(travel.interior.unwrap_or(0))
            .or_default()
            .push_back(event);
        Some(travel)
    }

    /// Drain queued travel transitions synchronously (test/no-backend helper).
    pub fn drain_pending_travels(&self) -> Vec<PendingWorldTravel> {
        self.lock().pending_travels.drain(..).collect()
    }

    /// Drain staged travel transitions whose shell assets have finished background prep (`A3`).
    pub fn drain_ready_travels(&self) -> Vec<PendingWorldTravel> {
        let backend = { self.lock().shell_backend.clone() };
        let mut ready = Vec::new();
        loop {
            let next = {
                let mut s = self.lock();
                s.sweep_expired_travels(std::time::Instant::now());
                s.pending_travels.front().cloned()
            };
            let Some(item) = next else {
                break;
            };
            // Drop any cancelled or superseded ticket without dispatching Travel.
            if let Some(tid) = item.travel_ticket {
                let mut s = self.lock();
                let is_pending = s
                    .travel_tickets
                    .get(&tid)
                    .is_some_and(|r| r.state == TravelState::Pending);
                if !is_pending {
                    s.pending_travels.pop_front();
                    continue;
                }
            }

            if let (Some((ref mod_id, ref shell)), Some(ref b)) = (&item.shell_source, &backend) {
                match b.prepare_shell(mod_id, shell, false) {
                    Ok(None) => {
                        // Still preparing off-thread; hold queue head until ready.
                        break;
                    }
                    Ok(Some(_)) => {}
                    Err(err) => {
                        let mut s = self.lock();
                        s.pending_travels.pop_front();
                        let reason = if err.contains("budget") || err.contains("exceeds") {
                            FailureReason::Budget
                        } else if err.contains("unsupported") {
                            FailureReason::UnsupportedFormat
                        } else {
                            FailureReason::InvalidAsset
                        };
                        if let Some(tid) = item.travel_ticket {
                            s.finish_travel_ticket(tid, TravelState::Failed(reason));
                        }
                        if let Some(int_id) = item.travel.interior {
                            s.deferred_portal_events.remove(&int_id);
                        }
                        continue;
                    }
                }
            }

            let mut s = self.lock();
            if let Some(popped) = s.pending_travels.pop_front() {
                if let Some(tid) = popped.travel_ticket {
                    let cell_form_id = s
                        .travel_tickets
                        .get_mut(&tid)
                        .and_then(|rec| {
                            if rec.state == TravelState::Pending {
                                rec.dispatched = true;
                                Some(rec.cell_form_id)
                            } else {
                                None
                            }
                        });
                    let Some(cell_form_id) = cell_form_id else {
                        continue;
                    };
                    s.in_flight_ticket_by_form.insert(cell_form_id, tid);
                    if let Some(key) = popped
                        .travel
                        .interior
                        .and_then(|fid| s.interior_by_form.get(&fid).cloned())
                    {
                        if s.active_interior.is_none() {
                            s.saved_exterior_return = s.last_exterior;
                        }
                        s.active_interior = Some(key);
                    }
                }
                ready.push(popped);
            }
        }
        ready
    }

    /// Whether any runtime navmesh patch operations are queued.
    pub fn has_pending_navmesh_ops(&self) -> bool {
        !self.lock().pending_navmesh_ops.is_empty()
    }

    /// Drain queued runtime navmesh patch operations.
    pub fn drain_navmesh_ops(&self) -> Vec<NavmeshPatchOp> {
        self.lock().pending_navmesh_ops.drain(..).collect()
    }

    /// Report that a `.glb` visual/shell asset failed to load for `token` so the
    /// failed portal or interior cell record is removed and its quota handle reclaimed.
    pub fn report_load_failed(&self, token: HandleToken) {
        let mut s = self.lock();
        if let Some(key) = s.portal_by_token.remove(&token) {
            if let Some(rec) = s.door_portals.remove(&key) {
                s.portal_by_form.remove(&rec.form_id);
                s.finished_handles.push((rec.owner, token));
                s.visual_generation = s.visual_generation.wrapping_add(1);
            }
        }
        if let Some(key) = s.interior_by_token.remove(&token) {
            if let Some(rec) = s.interior_cells.remove(&key) {
                s.interior_by_form.remove(&rec.form_id);
                if s.active_interior.as_ref() == Some(&key) {
                    s.enqueue_safe_exterior_return();
                }
                s.finished_handles.push((rec.owner, token));
                s.visual_generation = s.visual_generation.wrapping_add(1);
            }
        }
    }

    /// Queue a `portal-traversed` event for dispatch on the next codemod tick.
    pub fn push_event(&self, event: EventV03) {
        self.lock().pending_events.push_back(event);
    }

    /// Drain queued `events-v03` payloads.
    pub fn drain_events(&self) -> Vec<EventV03> {
        self.lock().pending_events.drain(..).collect()
    }
}

impl Phase3bHost for Phase3bBridge {
    fn register_interactable(&self, owner: &OwnerScope, spec: Interaction) -> Result<u32, String> {
        self.lock().register(owner, spec)
    }
    fn unregister_interactable(&self, owner: &OwnerScope, id: u32) -> bool {
        self.lock().scene.unregister(owner, id)
    }
    fn direct_transform(&self, owner: &OwnerScope, rig: HandleToken) {
        self.lock().scene.cancel(owner, rig);
    }
    fn move_rig_to(
        &self,
        owner: &OwnerScope,
        rig: HandleToken,
        goal: [f32; 3],
        speed: f32,
        ground: bool,
    ) -> Result<u32, String> {
        self.lock().scene.start(owner, rig, goal, speed, ground)
    }
    fn motion(&self, owner: &OwnerScope, id: u32, cancel: bool) -> Result<MotionState, String> {
        self.lock().scene.status(owner, id, cancel)
    }
    fn morph(
        &self,
        owner: &OwnerScope,
        rig: HandleToken,
        name: String,
        weight: Option<f32>,
    ) -> Result<(), String> {
        self.lock().scene.morph(owner, rig, name, weight)
    }
    fn prepare_voice(
        &self,
        owner: &OwnerScope,
        rig: HandleToken,
        spec: &FacialVoice,
    ) -> Result<(), String> {
        self.lock().scene.validate_voice(owner, rig, spec)
    }
    fn bind_voice(
        &self,
        owner: &OwnerScope,
        rig: HandleToken,
        sound: HandleToken,
        spec: FacialVoice,
    ) -> Result<(), String> {
        self.lock().scene.bind(owner, rig, sound, spec);
        Ok(())
    }
    fn apply_actions(&self, actions: &[Phase3bAction]) {
        let mut s = self.lock();
        for action in actions {
            match action {
                Phase3bAction::Command { owner, command } => s.apply_command(owner, command),
                Phase3bAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    s.retire_owner(owner);
                }
                Phase3bAction::Scope(ScopeEvent::HandlesReleased { released, .. }) => {
                    for (token, _) in released {
                        s.remove_handle(*token);
                    }
                }
                Phase3bAction::Scope(_) => {}
            }
        }
    }

    fn has_interior_cell(&self, mod_id: &str, cell_key: &str) -> bool {
        self.lock()
            .interior_cells
            .contains_key(&(mod_id.to_owned(), cell_key.to_owned()))
    }

    fn has_door_portal(&self, mod_id: &str, portal_key: &str) -> bool {
        self.lock()
            .door_portals
            .contains_key(&(mod_id.to_owned(), portal_key.to_owned()))
    }

    fn has_navmesh_region(&self, mod_id: &str, region_key: &str) -> bool {
        self.lock()
            .navmesh_regions
            .contains_key(&(mod_id.to_owned(), region_key.to_owned()))
    }

    fn committed_sculpt_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .sculpt_layers
            .keys()
            .filter(|(m, _)| m == mod_id)
            .count()
    }

    fn has_sculpt_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .sculpt_layers
            .contains_key(&(mod_id.to_owned(), layer.to_owned()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }

    fn set_cell_environment(
        &self,
        owner: &OwnerScope,
        cell_token: HandleToken,
        spec: EnvironmentSpec,
    ) -> Result<(), String> {
        let mut s = self.lock();
        let key = s
            .interior_by_token
            .get(&cell_token)
            .cloned()
            .ok_or_else(|| "interior cell handle not found".to_owned())?;
        let cell = s
            .interior_cells
            .get_mut(&key)
            .ok_or_else(|| "interior cell record not found".to_owned())?;
        if &cell.owner != owner {
            return Err("cannot configure environment of another mod's cell".into());
        }
        cell.env = spec;
        s.visual_generation = s.visual_generation.wrapping_add(1);
        Ok(())
    }

    fn request_travel(
        &self,
        owner: &OwnerScope,
        cell_token: HandleToken,
        feet: Option<[f32; 3]>,
        heading_deg: Option<f32>,
    ) -> Result<u64, String> {
        let mut s = self.lock();
        s.sweep_expired_travels(std::time::Instant::now());
        let key = s
            .interior_by_token
            .get(&cell_token)
            .cloned()
            .ok_or_else(|| "destination cell handle not found".to_owned())?;
        let cell = s
            .interior_cells
            .get(&key)
            .ok_or_else(|| "destination cell record not found".to_owned())?
            .clone();
        if &cell.owner != owner {
            return Err("cannot travel to another mod's unshared cell handle".into());
        }

        // Supersede any existing un-dispatched pending staged travels cleanly.
        let supersede_ids: Vec<u64> = s
            .travel_tickets
            .iter()
            .filter(|(_, r)| r.state == TravelState::Pending && !r.dispatched)
            .map(|(id, _)| *id)
            .collect();
        for old_id in supersede_ids {
            s.finish_travel_ticket(old_id, TravelState::Superseded);
        }

        s.next_travel_ticket = s.next_travel_ticket.wrapping_add(1).max(1);
        let ticket = s.next_travel_ticket;
        let dest_feet = feet.unwrap_or(cell.spec.default_spawn.pos);
        let dest_yaw = heading_deg.unwrap_or(cell.spec.default_spawn.yaw);
        s.travel_tickets.insert(
            ticket,
            TravelTicketRecord {
                owner: owner.clone(),
                cell_token,
                cell_form_id: cell.form_id,
                state: TravelState::Pending,
                dispatched: false,
                completed_at: None,
            },
        );
        s.pending_travels.push_back(PendingWorldTravel {
            travel: Travel {
                world: None,
                interior: Some(cell.form_id),
                feet: dest_feet,
                heading_deg: dest_yaw,
                pitch_deg: None,
            },
            portal_event: None,
            travel_ticket: Some(ticket),
            shell_source: cell
                .spec
                .shell_asset
                .map(|path| (owner.mod_id.to_string(), path)),
        });
        Ok(ticket)
    }

    fn travel_status(&self, owner: &OwnerScope, ticket: u64) -> Result<TravelState, String> {
        let mut s = self.lock();
        s.sweep_expired_travels(std::time::Instant::now());
        let rec = s
            .travel_tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired travel ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("travel ticket {ticket} belongs to another mod"));
        }
        Ok(rec.state)
    }

    fn cancel_travel(&self, owner: &OwnerScope, ticket: u64) -> Result<bool, String> {
        let mut s = self.lock();
        s.sweep_expired_travels(std::time::Instant::now());
        let rec = s
            .travel_tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired travel ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("travel ticket {ticket} belongs to another mod"));
        }
        if rec.state == TravelState::Pending && !rec.dispatched {
            s.finish_travel_ticket(ticket, TravelState::Cancelled);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn release_travel(&self, owner: &OwnerScope, ticket: u64) -> Result<(), String> {
        let mut s = self.lock();
        s.sweep_expired_travels(std::time::Instant::now());
        let rec = s
            .travel_tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired travel ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("travel ticket {ticket} belongs to another mod"));
        }
        if matches!(rec.state, TravelState::Pending) {
            return Err("cannot release active travel ticket before completion or cancellation".into());
        }
        s.travel_tickets.remove(&ticket);
        Ok(())
    }

    fn drain_v031_events(&self) -> Vec<ExtensionEvent> {
        self.lock().pending_v031_events.drain(..).map(|(_, ev)| ev).collect()
    }
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Deterministic smooth-falloff weight in `[0.0, 1.0]` for a circular terrain sculpt brush.
pub fn sculpt_brush_weight(dist: f32, radius: f32, falloff: f32) -> f32 {
    if dist >= radius || radius <= 0.0 {
        return 0.0;
    }
    let inner = radius * (1.0 - falloff.clamp(0.0, 1.0));
    if dist <= inner {
        return 1.0;
    }
    let span = (radius - inner).max(1e-4);
    let t = ((radius - dist) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Fold an ordered sequence of terrain sculpt layers over `base_z` at `(x, y)`.
pub fn fold_terrain_sculpt_layers<'a>(
    layers: impl Iterator<Item = &'a TerrainSculptRecord>,
    x: f32,
    y: f32,
    base_z: f32,
) -> f32 {
    let mut z = base_z;
    for rec in layers {
        let dx = x - rec.spec.center[0];
        let dy = y - rec.spec.center[1];
        let d = dx.hypot(dy);
        let w = sculpt_brush_weight(d, rec.spec.radius, rec.spec.falloff);
        if w <= 0.0 {
            continue;
        }
        match rec.spec.brush {
            TerrainBrushKind::Raise => {
                z += rec.spec.delta_height * w;
            }
            TerrainBrushKind::Lower => {
                z -= rec.spec.delta_height.abs() * w;
            }
            TerrainBrushKind::Flatten => {
                let target = rec.spec.center[2] + rec.spec.delta_height;
                z += (target - z) * w;
            }
            TerrainBrushKind::Smooth => {
                let target = rec.spec.center[2] + rec.spec.delta_height;
                z += (target - z) * (w * 0.5);
            }
        }
    }
    z
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, LayerName, SessionEpoch, TierKind};
    use fnv_codemod::phase2b1::Rgba;
    use fnv_codemod::phase3b::{SpawnPoint, TerrainBrushKind};
    use fnv_codemod::RetireReason;

    fn test_owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch(1),
            mod_id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn moving_interaction_is_scoped_occluded_and_retired() {
        let b = Phase3bBridge::new();
        let o = test_owner("alice");
        let other = test_owner("bob");
        let rig = HandleToken::new(7).unwrap();
        let id = b
            .register_interactable(
                &o,
                Interaction {
                    key: "friend".into(),
                    label: "Guide".into(),
                    action: "Talk".into(),
                    world: 1,
                    interior: None,
                    rig: Some(rig),
                    position: [0.; 3],
                    radius: 2.,
                },
            )
            .unwrap();
        let loc = Location {
            world: 1,
            interior: None,
        };
        let pick = |visible| b.pick_interaction(loc, [0.; 3], [1., 0., 0.], 100., |_| visible);
        assert!(pick(true).is_none());
        b.rig_ready(&o, rig, [10., 0., 0.], vec![]);
        assert!(pick(false).is_none());
        assert_eq!(pick(true).unwrap().0, id);
        assert!(!b.unregister_interactable(&other, id));
        assert!(b.activate_interaction(id, loc, [0.; 3], 100.));
        assert!(
            matches!(b.drain_v031_events().as_slice(),[ExtensionEvent::InteractableActivated{owner_mod_id,handle,..}] if owner_mod_id=="alice" && *handle==id)
        );
        b.lock().remove_handle(rig);
        assert!(pick(true).is_none());
        assert!(!b.activate_interaction(id, loc, [0.; 3], 100.));
    }
    #[test]
    fn luau_motion_order_survives_deferred_transform_delivery() {
        use crate::codemod_p3e::{Phase3eBridge, Phase3eEngineOp};
        use crate::codemods::{Session, m3b_tests};
        let temp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(temp.path());
        let dir = home.root.join("codemods").join("rig-order");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("codemod.toml"), r#"
id = "rig-order"
name = "Rig order"
version = "0.1.0"
api = "0.3.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Same-tick rig motion"
permissions = ["anim.rig"]
function-prefix = "RigOrder_"
"#).unwrap();
        std::fs::write(dir.join("main.luau"), r#"
function on_init()
    local p = { x = 0, y = 0, z = 0 }
    local q = { x = 0, y = 0, z = 0, w = 1 }
    local target = { x = 100, y = 0, z = 0 }
    local rig = assert(anim_ik.spawn_skinned_rig({asset_path = "assets/rig.glb", pos = p, rot = q, scale = 1, looping = false, speed = 1}))
    local before = assert(anim_ik.move_rig_to(rig, target, 100, false))
    assert(anim_ik.set_rig_transform(rig, p, q, 1))
    assert(anim_ik.motion_status(before) == "cancelled")
    local after = assert(anim_ik.move_rig_to(rig, target, 100, false))
    assert(anim_ik.motion_status(after) == "moving")
end
"#).unwrap();
        let scene = Phase3bBridge::new();
        let rigs = Phase3eBridge::new();
        let mut launch = m3b_tests::discover(&home);
        launch.set_enabled("rig-order", Some("anim.rig")).unwrap();
        launch.set_phase3b_bridge(scene.clone());
        launch.set_phase3e_bridge(rigs.clone());
        let mut script = crate::script::ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        rt.codemods = Session::start(Some(&launch), Default::default(), &mut rt.game);
        let ops = rigs.drain_engine_ops();
        let (owner, token, pos) = ops.iter().find_map(|op| match op {
            Phase3eEngineOp::SetRigTransform { owner, token, pos, .. } => Some((owner, *token, *pos)),
            _ => None,
        }).expect("guest must commit the transform and both motion checks");
        assert!(scene.advance_rig(owner, token, pos, 0.1, None)[0] > 0.0);
    }

    #[test]
    fn retiring_an_older_generation_keeps_new_interaction_events() {
        let b = Phase3bBridge::new();
        let old = test_owner("guide");
        let new = OwnerScope::new(SessionEpoch(1), "guide", InstanceGeneration(2), TierKind::Gameplay);
        let loc = Location { world: 1, interior: None };
        let mut handles = Vec::new();
        for (owner, key) in [(&old, "old"), (&new, "new")] {
            let id = b.register_interactable(owner, Interaction {
                key: key.into(), label: "Guide".into(), action: "Talk".into(), world: 1,
                interior: None, rig: None, position: [1.0, 0.0, 0.0], radius: 2.0,
            }).unwrap();
            assert!(b.activate_interaction(id, loc, [0.; 3], 100.));
            handles.push(id);
        }
        b.lock().retire_owner(&old);
        assert!(matches!(b.drain_v031_events().as_slice(),
            [ExtensionEvent::InteractableActivated { handle, .. }] if *handle == handles[1]));
    }

    #[test]
    fn motion_arrival_replacement_cancellation_and_missing_ground() {
        let b = Phase3bBridge::new();
        let o = test_owner("alice");
        let rig = HandleToken::new(7).unwrap();
        let go = |ground| {
            b.move_rig_to(&o, rig, [1000., 0., 0.], 100., ground)
                .unwrap()
        };
        let id = go(false);
        let mut p = [0.; 3];
        for _ in 0..100 {
            p = b.advance_rig(&o, rig, p, 0.1, None);
        }
        assert_eq!(p, [1000., 0., 0.]);
        assert_eq!(b.motion(&o, id, false).unwrap(), MotionState::Arrived);
        let prev = go(false);
        let id = go(true);
        assert_eq!(b.motion(&o, prev, false).unwrap(), MotionState::Cancelled);
        assert!(b.motion(&test_owner("bob"), id, true).is_err());
        assert_eq!(b.advance_rig(&o, rig, [0.; 3], 0.1, None), [0.; 3]);
        assert_eq!(b.motion(&o, id, false).unwrap(), MotionState::NoSupport);
        let id = go(false);
        b.direct_transform(&o, rig);
        assert_eq!(b.motion(&o, id, false).unwrap(), MotionState::Cancelled);
    }
    #[test]
    fn facial_layers_restore_voice_then_default_and_reject_ambiguous_names() {
        let b = Phase3bBridge::new();
        let o = test_owner("alice");
        let rig = HandleToken::new(7).unwrap();
        let sound = HandleToken::new(8).unwrap();
        let names = vec!["face/jaw".to_string(), "mask/jaw".to_string()];
        b.rig_ready(&o, rig, [0.; 3], names.clone());
        assert!(b.morph(&o, rig, "jaw".into(), Some(0.5)).is_err());
        assert!(b.morph(&o, rig, names[0].clone(), Some(f32::NAN)).is_err());
        b.bind_voice(
            &o,
            rig,
            sound,
            FacialVoice {
                audio: "voice.wav".into(),
                lip: None,
                jaw: Some(names[0].clone()),
                channels: vec![],
                fade_ms: 0,
            },
        )
        .unwrap();
        assert!(b.drive_voice(&(o.clone(), sound), &[(names[0].clone(), 0.4)]));
        let sample = || {
            let mut w = [0.2, 0.3];
            b.mix_face(&o, rig, &names, &mut w);
            w
        };
        b.morph(&o, rig, names[0].clone(), Some(0.9)).unwrap();
        assert_eq!(sample(), [0.9, 0.3]);
        b.morph(&o, rig, names[0].clone(), None).unwrap();
        assert_eq!(sample(), [0.4, 0.3]);
        b.drive_voice(&(o.clone(), sound), &[]);
        assert_eq!(sample(), [0.2, 0.3]);
    }

    #[test]
    fn terrain_sculpt_folds_deterministically_and_reverts_on_retire() {
        let bridge = Phase3bBridge::new();
        let owner = test_owner("mod.sculpt");
        bridge.apply_actions(&[Phase3bAction::Command {
            owner: owner.clone(),
            command: Phase3bCommand::SetTerrainSculptLayer {
                layer: LayerName::new("pad").unwrap(),
                spec: TerrainSculptSpec {
                    brush: TerrainBrushKind::Raise,
                    center: [100.0, 100.0, 50.0],
                    radius: 200.0,
                    delta_height: 40.0,
                    falloff: 0.5,
                    splat_color: Some(Rgba { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }),
                },
            },
        }]);
        assert!((bridge.evaluate_terrain_sculpt(100.0, 100.0, 50.0) - 90.0).abs() < 1e-3);
        assert!((bridge.evaluate_terrain_sculpt(500.0, 500.0, 50.0) - 50.0).abs() < 1e-3);

        // Retire owner -> 100% auto-reverts to base_z.
        bridge.apply_actions(&[Phase3bAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert!((bridge.evaluate_terrain_sculpt(100.0, 100.0, 50.0) - 50.0).abs() < 1e-3);
        assert!(!bridge.has_sculpt_layers());
    }

    #[test]
    fn named_interaction_tracks_only_its_owners_live_interior() {
        let bridge = Phase3bBridge::new();
        let owner = test_owner("mod.bunker");
        let prompt = || Interaction {
            key: "@cell/bunker/switch".into(),
            label: "Switch".into(),
            action: "Use".into(),
            world: 0,
            interior: Some(0),
            rig: None,
            position: [4., 0., 0.],
            radius: 2.,
        };
        let foreign = bridge.register_interactable(&test_owner("other"), prompt()).unwrap();
        let id = bridge.register_interactable(&owner, prompt()).unwrap();
        let location = |interior| Location { world: 0, interior };
        let pick = |cell| bridge.pick_interaction(location(cell), [0.; 3], [1., 0., 0.], 10., |_| true).map(|p| p.0);
        assert_eq!(pick(None), None);
        assert_eq!(pick(Some(CODEMOD_INTERIOR_CELL_FORM_BASE)), None);
        let cell_tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: cell_tok,
                    spec: InteriorCellSpec {
                        cell_key: "bunker".into(),
                        name: "Vault Bunker".into(),
                        bounds_min: [-256.0, -256.0, -64.0],
                        bounds_max: [256.0, 256.0, 256.0],
                        ambient_color: Rgba { r: 0.2, g: 0.3, b: 0.4, a: 1.0 },
                        ambient_intensity: 1.0,
                        fog_color: Rgba { r: 0.05, g: 0.08, b: 0.1, a: 1.0 },
                        fog_near: 64.0,
                        fog_far: 512.0,
                        ambient_audio: None,
                        default_spawn: SpawnPoint { pos: [0.0, 0.0, 4.0], yaw: 45.0 },
                        shell_asset: None,
                        allow_fast_travel: false,
                    },
                },
            },
        ]);
        let cell = bridge.snapshot_interiors().1[0].form_id;
        assert_eq!(pick(Some(cell)), Some(id));
        assert_eq!(pick(Some(cell + 1)), None);
        bridge.activate_interaction(foreign, location(Some(cell)), [0.; 3], 10.);
        bridge.activate_interaction(id, location(None), [0.; 3], 10.);
        assert!(bridge.drain_v031_events().is_empty());
        bridge.activate_interaction(id, location(Some(cell)), [0.; 3], 10.);
        assert!(matches!(bridge.drain_v031_events().as_slice(),
            [ExtensionEvent::InteractableActivated { handle, .. }] if *handle == id));
        bridge.lock().remove_handle(cell_tok);
        assert_eq!(pick(Some(cell)), None);
    }

    #[test]
    fn safe_player_return_on_owner_retired_while_inside_zero_esp_interior() {
        let bridge = Phase3bBridge::new();
        let owner = test_owner("mod.bunker");
        bridge.record_exterior_position(0x000D_A726, [-94750.0, -14550.0, 2120.0], 90.0);

        let cell_tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: cell_tok,
                    spec: InteriorCellSpec {
                        cell_key: "bunker".into(),
                        name: "Vault Bunker".into(),
                        bounds_min: [-256.0, -256.0, -64.0],
                        bounds_max: [256.0, 256.0, 256.0],
                        ambient_color: Rgba { r: 0.2, g: 0.3, b: 0.4, a: 1.0 },
                        ambient_intensity: 1.0,
                        fog_color: Rgba { r: 0.05, g: 0.08, b: 0.1, a: 1.0 },
                        fog_near: 64.0,
                        fog_far: 512.0,
                        ambient_audio: None,
                        default_spawn: SpawnPoint { pos: [0.0, 0.0, 4.0], yaw: 45.0 },
                        shell_asset: None,
                        allow_fast_travel: false,
                    },
                },
            },
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::TeleportToInterior {
                    cell_key: "bunker".into(),
                    pos: None,
                    yaw: None,
                },
            },
        ]);

        let travels = bridge.drain_pending_travels();
        assert_eq!(travels.len(), 1);
        let interior_id = travels[0].travel.interior.expect("should enter synthetic interior");
        assert!((CODEMOD_INTERIOR_CELL_FORM_BASE..CODEMOD_INTERIOR_CELL_FORM_END).contains(&interior_id));

        // Now unload/retire the mod while the player is inside -> must emit safe exterior return!
        bridge.apply_actions(&[Phase3bAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        let returns = bridge.drain_pending_travels();
        assert_eq!(returns.len(), 1);
        assert_eq!(returns[0].travel.interior, None);
        assert_eq!(returns[0].travel.feet, [-94750.0, -14550.0, 2120.0]);
    }

    #[test]
    fn cross_mod_exit_interior_is_blocked_and_load_failure_reclaims_handle() {
        let bridge = Phase3bBridge::new();
        let mod_a = test_owner("mod.alpha");
        let mod_b = test_owner("mod.beta");
        bridge.record_exterior_position(0x000D_A726, [-67200.0, 3000.0, 8344.0], 300.0);

        let cell_tok = HandleToken::new(10).unwrap();
        let portal_tok = HandleToken::new(11).unwrap();
        bridge.apply_actions(&[
            Phase3bAction::Command {
                owner: mod_a.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: cell_tok,
                    spec: InteriorCellSpec {
                        cell_key: "alpha_room".into(),
                        name: "Alpha Room".into(),
                        bounds_min: [-256.0, -256.0, -64.0],
                        bounds_max: [256.0, 256.0, 256.0],
                        ambient_color: Rgba { r: 0.2, g: 0.3, b: 0.4, a: 1.0 },
                        ambient_intensity: 1.0,
                        fog_color: Rgba { r: 0.05, g: 0.08, b: 0.1, a: 1.0 },
                        fog_near: 64.0,
                        fog_far: 512.0,
                        ambient_audio: None,
                        default_spawn: SpawnPoint { pos: [0.0, 0.0, 4.0], yaw: 0.0 },
                        shell_asset: None,
                        allow_fast_travel: false,
                    },
                },
            },
            Phase3bAction::Command {
                owner: mod_a.clone(),
                command: Phase3bCommand::RegisterDoorPortal {
                    token: portal_tok,
                    spec: fnv_codemod::phase3b::DoorPortalSpec {
                        portal_key: "alpha_door".into(),
                        src_cell: None,
                        src_pos: [100.0, 200.0, 0.0],
                        src_radius: 64.0,
                        src_ref: Some(0xFE7F_8042),
                        dst_cell: Some("alpha_room".into()),
                        dst_pos: [0.0, 0.0, 4.0],
                        dst_yaw: 0.0,
                        prompt_text: "Enter Alpha".into(),
                        visual_asset: Some("assets/missing.glb".into()),
                    },
                },
            },
            Phase3bAction::Command {
                owner: mod_a.clone(),
                command: Phase3bCommand::TeleportToInterior {
                    cell_key: "alpha_room".into(),
                    pos: None,
                    yaw: None,
                },
            },
        ]);
        assert_eq!(bridge.drain_pending_travels().len(), 1);

        // src_ref matches via picked_bridge_ref (Phase 2C spawned ref resolution).
        let targeted = bridge
            .find_targeted_portal(
                None,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                Some(0xFF00_0001),
                Some(0xFE7F_8042),
            )
            .expect("src_ref must match via picked_bridge_ref");
        assert_eq!(targeted.prompt_text, "Enter Alpha");

        // Mod B calling ExitInterior must NOT eject the player from Mod A's interior!
        bridge.apply_actions(&[Phase3bAction::Command {
            owner: mod_b,
            command: Phase3bCommand::ExitInterior,
        }]);
        assert!(
            bridge.drain_pending_travels().is_empty(),
            "Mod B must not be able to exit Mod A's Zero-ESP interior"
        );

        // Mod A calling ExitInterior succeeds.
        bridge.apply_actions(&[Phase3bAction::Command {
            owner: mod_a.clone(),
            command: Phase3bCommand::ExitInterior,
        }]);
        assert_eq!(bridge.drain_pending_travels().len(), 1);

        // report_load_failed removes the broken portal and queues (owner, token) for handle reclaim.
        bridge.report_load_failed(portal_tok);
        assert!(!bridge.has_door_portal("mod.alpha", "alpha_door"));
        assert_eq!(bridge.drain_finished_handles(), vec![(mod_a, portal_tok)]);
    }

    struct StubShellBackend {
        ready: Mutex<bool>,
        fail: Mutex<bool>,
    }

    impl WorldShellPrepBackend for StubShellBackend {
        fn prepare_shell(
            &self,
            _mod_id: &str,
            _shell_asset: &str,
            _blocking: bool,
        ) -> Result<Option<PreparedShellCollision>, String> {
            if *self.fail.lock().unwrap() {
                return Err("corrupt shell glTF budget exceeded".into());
            }
            if *self.ready.lock().unwrap() {
                Ok(Some(PreparedShellCollision {
                    verts: Arc::new(vec![
                        [-100.0, -100.0, 200.0],
                        [100.0, -100.0, 200.0],
                        [0.0, 100.0, 200.0],
                    ]),
                    indices: Arc::new(vec![[0, 1, 2]]),
                }))
            } else {
                Ok(None)
            }
        }
    }

    #[test]
    fn environment_and_staged_travel_cancel_supersede_and_commit_confirm() {
        let bridge = Phase3bBridge::new();
        let owner = test_owner("mod.staged");
        let cell_tok = HandleToken::new(51).unwrap();
        let cell_tok_b = HandleToken::new(52).unwrap();
        let portal_tok = HandleToken::new(53).unwrap();

        let make_spec = |key: &str, shell: Option<&str>| InteriorCellSpec {
            cell_key: key.into(),
            name: key.into(),
            bounds_min: [-512.0, -512.0, -64.0],
            bounds_max: [512.0, 512.0, 512.0],
            ambient_color: Rgba { r: 0.4, g: 0.4, b: 0.4, a: 1.0 },
            ambient_intensity: 1.0,
            fog_color: Rgba { r: 0.2, g: 0.2, b: 0.2, a: 1.0 },
            fog_near: 100.0,
            fog_far: 8000.0,
            ambient_audio: None,
            default_spawn: SpawnPoint { pos: [0.0, 0.0, 205.0], yaw: 45.0 },
            shell_asset: shell.map(str::to_owned),
            allow_fast_travel: false,
        };
        bridge.apply_actions(&[
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: cell_tok,
                    spec: make_spec("sky_arena", Some("assets/arena.glb")),
                },
            },
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: cell_tok_b,
                    spec: make_spec("cover_arena", None),
                },
            },
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::RegisterDoorPortal {
                    token: portal_tok,
                    spec: fnv_codemod::phase3b::DoorPortalSpec {
                        portal_key: "arena_door".into(),
                        src_cell: None,
                        src_pos: [0.0, 0.0, 0.0],
                        src_radius: 64.0,
                        src_ref: None,
                        dst_cell: Some("sky_arena".into()),
                        dst_pos: [0.0, 0.0, 205.0],
                        dst_yaw: 45.0,
                        prompt_text: "Enter Arena".into(),
                        visual_asset: None,
                    },
                },
            },
        ]);

        // Set explicit environment policy (`A4`).
        bridge
            .set_cell_environment(
                &owner,
                cell_tok,
                EnvironmentSpec {
                    kind: EnvironmentKind::Exterior,
                    climate: Some(0x0003_64A8),
                },
            )
            .unwrap();
        bridge
            .set_cell_environment(
                &owner,
                cell_tok_b,
                EnvironmentSpec {
                    kind: EnvironmentKind::ShelteredExterior,
                    climate: None,
                },
            )
            .unwrap();
        let arena_form = bridge
            .snapshot_interiors()
            .1
            .into_iter()
            .find(|c| c.spec.cell_key == "sky_arena")
            .unwrap()
            .form_id;
        assert_eq!(bridge.environment_of(arena_form).kind, EnvironmentKind::Exterior);
        assert_eq!(bridge.environment_of(arena_form).climate, Some(0x0003_64A8));

        // Portal activation defers `portal-traversed` until `confirm_travel_committed` (`A3`).
        let loc = Location {
            world: 0x000D_A726,
            interior: None,
        };
        let portal_form = bridge
            .snapshot_portals()
            .1
            .into_iter()
            .find(|p| p.spec.portal_key == "arena_door")
            .unwrap()
            .form_id;
        let p_travel = bridge
            .activate_portal(portal_form, loc, [0.0; 3], 0.0)
            .expect("activate_portal travel");
        assert!(bridge.drain_events().is_empty(), "portal event must not fire before commit");
        bridge.confirm_travel_committed(
            Location {
                world: 0x000D_A726,
                interior: p_travel.interior,
            },
            p_travel.feet,
            p_travel.heading_deg,
        );
        assert_eq!(bridge.drain_events().len(), 1);

        // Staged travel with shell prep pending -> Ready -> Committed + Supersede + Failure rollback.
        let backend = Arc::new(StubShellBackend {
            ready: Mutex::new(false),
            fail: Mutex::new(false),
        });
        bridge.set_shell_prep_backend(backend.clone());

        let t1 = bridge.request_travel(&owner, cell_tok, None, None).unwrap();
        assert_eq!(bridge.travel_status(&owner, t1).unwrap(), TravelState::Pending);
        assert!(
            bridge.drain_ready_travels().is_empty(),
            "travel must wait while shell prep is still in progress"
        );

        let t2 = bridge
            .request_travel(&owner, cell_tok, Some([10.0, 20.0, 205.0]), Some(90.0))
            .unwrap();
        assert_eq!(bridge.travel_status(&owner, t1).unwrap(), TravelState::Superseded);
        assert!(bridge.cancel_travel(&owner, t2).unwrap());
        assert_eq!(bridge.travel_status(&owner, t2).unwrap(), TravelState::Cancelled);

        // Failure case triggers Failed(Budget) and does not emit Travel.
        *backend.fail.lock().unwrap() = true;
        let t3 = bridge.request_travel(&owner, cell_tok, None, None).unwrap();
        assert!(bridge.drain_ready_travels().is_empty());
        assert_eq!(
            bridge.travel_status(&owner, t3).unwrap(),
            TravelState::Failed(FailureReason::Budget)
        );

        // Ready case dispatches Travel and confirms committed Arrival on commit.
        *backend.fail.lock().unwrap() = false;
        *backend.ready.lock().unwrap() = true;
        let t4 = bridge
            .request_travel(&owner, cell_tok, Some([5.0, 5.0, 205.0]), Some(15.0))
            .unwrap();
        let ready = bridge.drain_ready_travels();
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].travel_ticket, Some(t4));
        bridge.confirm_travel_committed(
            Location {
                world: 0x000D_A726,
                interior: Some(arena_form),
            },
            [5.0, 5.0, 205.0],
            15.0,
        );
        assert_eq!(
            bridge.travel_status(&owner, t4).unwrap(),
            TravelState::Committed(Arrival {
                cell: cell_tok,
                feet: [5.0, 5.0, 205.0],
                heading_deg: 15.0,
            })
        );
        assert_eq!(bridge.drain_v031_events().len(), 4);
    }
}
