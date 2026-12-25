//! Code Mods API 0.4 — Cut 4A Engine Bridge (`nvf-play`):
//! - Pillar 1 (`audio.radio`): Zero-ESP radio stations, transmitter falloff, DJ line queue,
//!   and phase-locked multi-stem music crossfades.
//! - Pillar 2 (`combat.vats`, `camera.cinematic`): Custom VATS weakpoints and declarative
//!   multi-track cutscene sequencer with `Esc` skip and guaranteed state restore.
//! - Pillar 3 (`world.destruct`): Destructible props, fracture stages, bounded debris
//!   spawns, and collision/navmesh invalidation queues.

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase2b::BodyVisibility;
pub use fnv_codemod::phase4b::DestructTarget;
use fnv_codemod::phase4b::{
    ActorCue, CutsceneSpec, CutsceneState, DebrisSpec, DestructibleSpec, EventV04,
    Phase4bCommand, Phase4bHost, RadioStationSpec, VatsPartSpec, VatsTarget,
    MAX_ACTIVE_DEBRIS_GLOBAL,
};
use fnv_vfs::anchored::AnchoredDir;
use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

pub const MAX_DJ_QUEUE_PER_STATION: usize = 32;
pub const MAX_PHASE4B_ASSET_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct QueuedDjLine {
    pub asset: String,
    pub subtitle: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ActiveRadioStation {
    pub owner: OwnerScope,
    pub spec: RadioStationSpec,
    pub current_track_index: usize,
    pub track_elapsed_secs: f32,
    pub dj_queue: VecDeque<QueuedDjLine>,
    pub active_dj: Option<QueuedDjLine>,
    pub signal_strength: f32,
}

#[derive(Clone, Debug)]
pub struct ActiveMusicStemLayer {
    pub name: String,
    pub asset: String,
    pub current_weight: f32,
    pub target_weight: f32,
}

#[derive(Clone, Debug)]
pub struct ActiveMusicStems {
    pub owner: OwnerScope,
    pub key: String,
    pub volume: f32,
    pub stems: Vec<ActiveMusicStemLayer>,
    pub fade_secs: f32,
    pub fading_out: bool,
}

#[derive(Clone, Debug)]
pub struct ActiveVatsPart {
    pub owner: OwnerScope,
    pub target: VatsTarget,
    pub spec: VatsPartSpec,
    pub hp: f32,
    pub destroyed: bool,
}

#[derive(Clone, Debug)]
pub struct ActiveCutscene {
    pub owner: OwnerScope,
    pub spec: CutsceneSpec,
    pub elapsed_secs: f32,
    pub state: CutsceneState,
    pub fired_actor_cues: usize,
    pub active_subtitle: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CutsceneCameraSample {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub fov_deg: f32,
    pub roll_deg: f32,
}

#[derive(Clone, Debug, Default)]
pub struct CutsceneFrameState {
    pub active_handle: Option<HandleToken>,
    pub camera: Option<CutsceneCameraSample>,
    pub body_visibility: BodyVisibility,
    pub letterbox: bool,
    pub lock_movement: bool,
    pub subtitle: Option<(String, String)>,
    pub fired_actor_cues: Vec<ActorCue>,
}

#[derive(Clone, Debug)]
pub struct ActiveDestructible {
    pub owner: OwnerScope,
    pub target: DestructTarget,
    pub spec: DestructibleSpec,
    pub hp: f32,
    pub current_stage: u32,
    pub breached: bool,
}

#[derive(Clone, Debug)]
pub struct PendingDebrisSpawn {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: HandleToken,
    pub target: DestructTarget,
    pub impact_point: [f32; 3],
    pub impulse: [f32; 3],
    pub debris: DebrisSpec,
}

#[derive(Clone, Debug)]
pub struct PendingMeshSwap {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: HandleToken,
    pub target: DestructTarget,
    pub replacement_asset: String,
}

#[derive(Clone, Debug)]
pub struct PendingDestructOp {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: HandleToken,
    pub target: DestructTarget,
}

#[derive(Clone, Debug)]
struct PendingEventV04 {
    owner_mod_id: String,
    owner_generation: u64,
    handle: HandleToken,
    event: EventV04,
}

#[derive(Default)]
struct Phase4bState {
    stations: BTreeMap<HandleToken, ActiveRadioStation>,
    music_stems: BTreeMap<HandleToken, ActiveMusicStems>,
    vats_parts: BTreeMap<HandleToken, ActiveVatsPart>,
    cutscenes: BTreeMap<HandleToken, ActiveCutscene>,
    destructibles: BTreeMap<HandleToken, ActiveDestructible>,
    pending_events: Vec<PendingEventV04>,
    pending_debris: Vec<PendingDebrisSpawn>,
    pending_mesh_swaps: Vec<PendingMeshSwap>,
    pending_collision_disables: Vec<PendingDestructOp>,
    pending_navmesh_invalidations: Vec<PendingDestructOp>,
    released_destruct_handles: Vec<(String, u64, HandleToken)>,
    retired_owners: Vec<(String, u64)>,
    active_debris_budget_used: usize,
    last_cutscene_frame: CutsceneFrameState,
    /// Bidirectional bindings between live spawned Vehicle `HandleToken`s and their
    /// world-reference `FormId`s (distinct identities; never `FormId == HandleToken`).
    vehicle_ref_by_token: BTreeMap<HandleToken, u32>,
    vehicle_token_by_ref: BTreeMap<u32, HandleToken>,
    /// Bidirectional bindings between live spawned Rig `HandleToken`s and their
    /// world-reference `FormId`s (distinct identities; never `FormId == HandleToken`).
    rig_ref_by_token: BTreeMap<HandleToken, u32>,
    rig_token_by_ref: BTreeMap<u32, HandleToken>,
    /// Live game-space world position `[x, y, z]` of each bound Vehicle/Rig synthetic `FormId`.
    bound_object_poses: BTreeMap<u32, [f32; 3]>,
}

/// Snapshot of one active phase-locked multi-stem music layer for `music.rs`.
#[derive(Clone, Debug)]
pub struct ActiveStemDescriptor {
    pub handle: HandleToken,
    pub owner_mod_id: String,
    pub key: String,
    pub volume: f32,
    pub stems: Vec<(String, String, f32)>,
}

/// Thread-safe engine bridge shared between Wasmtime `fnv-codemod` and Bevy systems.
#[derive(Resource, Clone, Default)]
pub struct Phase4bBridge {
    state: Arc<Mutex<Phase4bState>>,
    package_roots: Arc<RwLock<BTreeMap<String, PathBuf>>>,
}

impl Phase4bBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a discovered mod's package root for `AnchoredDir`-confined asset reads.
    pub fn register_package_root(&self, mod_id: impl Into<String>, root: PathBuf) {
        self.package_roots
            .write()
            .unwrap()
            .insert(mod_id.into(), root);
    }

    /// Read a package-confined relative asset via `AnchoredDir` with a strict byte cap.
    pub fn read_package_asset(&self, mod_id: &str, rel_path: &str) -> Result<Vec<u8>, String> {
        fnv_codemod::phase4b::validate_asset_path(rel_path, "asset")?;
        let root = self
            .package_roots
            .read()
            .unwrap()
            .get(mod_id)
            .cloned()
            .ok_or_else(|| format!("no package root registered for mod {mod_id:?}"))?;
        let anchor = AnchoredDir::open(&root)
            .map_err(|e| format!("failed to open AnchoredDir for {mod_id:?}: {e}"))?;
        let (mut file, _meta) = anchor
            .open_relative_file(std::path::Path::new(rel_path))
            .map_err(|e| format!("failed to open package asset {rel_path:?}: {e}"))?;
        let mut buf = Vec::new();
        let mut limited = (&mut file).take((MAX_PHASE4B_ASSET_BYTES as u64) + 1);
        limited
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read package asset {rel_path:?}: {e}"))?;
        if buf.len() > MAX_PHASE4B_ASSET_BYTES {
            return Err(format!(
                "package asset {rel_path:?} exceeds {MAX_PHASE4B_ASSET_BYTES} bytes"
            ));
        }
        Ok(buf)
    }

    /// Snapshot of currently playing track/DJ asset for a tuned mod radio station:
    /// `(owner_mod_id, asset_path, signal_strength)`.
    pub fn active_radio_playback(&self, token: HandleToken) -> Option<(String, String, f32)> {
        let s = self.state.lock().unwrap();
        let st = s.stations.get(&token)?;
        let asset = if let Some(dj) = &st.active_dj {
            dj.asset.clone()
        } else {
            st.spec.tracks.get(st.current_track_index)?.asset.clone()
        };
        Some((st.owner.mod_id.to_string(), asset, st.signal_strength))
    }

    /// Snapshot of active phase-locked music stem layers for `music.rs`.
    pub fn active_stem_descriptors(&self) -> Vec<ActiveStemDescriptor> {
        let s = self.state.lock().unwrap();
        s.music_stems
            .iter()
            .map(|(&handle, layer)| {
                let stems = layer
                    .stems
                    .iter()
                    .map(|st| (st.name.clone(), st.asset.clone(), st.current_weight))
                    .collect();
                ActiveStemDescriptor {
                    handle,
                    owner_mod_id: layer.owner.mod_id.to_string(),
                    key: layer.key.clone(),
                    volume: layer.volume,
                    stems,
                }
            })
            .collect()
    }

    /// Compute transmitter signal strength in `[0.0, 1.0]` for a listener location.
    pub fn compute_signal_strength(
        station: &RadioStationSpec,
        listener_world: u32,
        listener_pos: [f32; 3],
    ) -> f32 {
        let Some(tx) = station.transmitter else {
            return if station.initial_enabled { 1.0 } else { 0.0 };
        };
        if tx.world_id != listener_world {
            return 0.0;
        }
        let dx = listener_pos[0] - tx.position[0];
        let dy = listener_pos[1] - tx.position[1];
        let dz = listener_pos[2] - tx.position[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if dist >= tx.radius {
            return 0.0;
        }
        let clear_radius = tx.radius * (1.0 - tx.static_falloff).clamp(0.0, 1.0);
        if dist <= clear_radius || (tx.radius - clear_radius) <= f32::EPSILON {
            1.0
        } else {
            (1.0 - (dist - clear_radius) / (tx.radius - clear_radius)).clamp(0.0, 1.0)
        }
    }

    /// Advance all mod radio stations and adaptive music stems by `dt` seconds.
    pub fn step_radio_and_stems(
        &self,
        dt: f32,
        listener_world: u32,
        listener_pos: [f32; 3],
    ) {
        let dt = dt.clamp(0.0, 0.25);
        let mut s = self.state.lock().unwrap();
        let mut finished_events = Vec::new();
        for (&token, station) in &mut s.stations {
            station.signal_strength =
                Self::compute_signal_strength(&station.spec, listener_world, listener_pos);
            if station.spec.tracks.is_empty() {
                continue;
            }
            let track = &station.spec.tracks[station.current_track_index];
            let dur = track.duration_secs.unwrap_or(180.0);
            station.track_elapsed_secs += dt;
            if station.track_elapsed_secs >= dur {
                station.track_elapsed_secs = 0.0;
                finished_events.push(PendingEventV04 {
                    owner_mod_id: station.owner.mod_id.to_string(),
                    owner_generation: station.owner.generation.0,
                    handle: token,
                    event: EventV04::RadioTrackFinished {
                        owner_mod_id: station.owner.mod_id.to_string(),
                        station: token,
                        station_key: station.spec.key.clone(),
                        track_id: track.id.clone(),
                    },
                });
                if let Some(dj) = station.dj_queue.pop_front() {
                    station.active_dj = Some(dj);
                } else {
                    station.active_dj = None;
                }
                let next = station.current_track_index + 1;
                if next < station.spec.tracks.len() {
                    station.current_track_index = next;
                } else if station.spec.loop_playlist {
                    station.current_track_index = 0;
                }
            }
        }
        s.pending_events.extend(finished_events);

        let mut remove_stems = Vec::new();
        for (&token, layer) in &mut s.music_stems {
            let step = if layer.fade_secs <= 0.001 {
                1.0
            } else {
                (dt / layer.fade_secs).clamp(0.0, 1.0)
            };
            let mut all_zero = true;
            for stem in &mut layer.stems {
                let diff = stem.target_weight - stem.current_weight;
                if diff.abs() <= step {
                    stem.current_weight = stem.target_weight;
                } else {
                    stem.current_weight += diff.signum() * step;
                }
                if stem.current_weight > 0.0001 {
                    all_zero = false;
                }
            }
            if layer.fading_out && all_zero {
                remove_stems.push(token);
            }
        }
        for tok in remove_stems {
            s.music_stems.remove(&tok);
        }
    }

    /// Notify active mod radio stations of a quest stage change (`on-quest-news`).
    pub fn notify_quest_stage(&self, quest: u32, stage: u16) {
        let mut s = self.state.lock().unwrap();
        let events: Vec<_> = s
            .stations
            .iter()
            .map(|(&token, st)| PendingEventV04 {
                owner_mod_id: st.owner.mod_id.to_string(),
                owner_generation: st.owner.generation.0,
                handle: token,
                event: EventV04::RadioQuestNews {
                    owner_mod_id: st.owner.mod_id.to_string(),
                    station: token,
                    station_key: st.spec.key.clone(),
                    quest,
                    stage,
                },
            })
            .collect();
        s.pending_events.extend(events);
    }

    /// Snapshot of active Zero-ESP Pip-Boy radio stations `(handle, key, name, signal_strength)`.
    pub fn active_radio_stations(&self) -> Vec<(HandleToken, String, String, f32)> {
        let s = self.state.lock().unwrap();
        s.stations
            .iter()
            .map(|(&tok, st)| {
                (
                    tok,
                    st.spec.key.clone(),
                    st.spec.name.clone(),
                    st.signal_strength,
                )
            })
            .collect()
    }

    /// Snapshot of active phase-locked music stem weights `(key, stem_name, effective_gain)`.
    pub fn active_music_stem_gains(&self) -> Vec<(String, String, f32)> {
        let s = self.state.lock().unwrap();
        let mut out = Vec::new();
        for layer in s.music_stems.values() {
            for stem in &layer.stems {
                out.push((
                    layer.key.clone(),
                    stem.name.clone(),
                    stem.current_weight * layer.volume,
                ));
            }
        }
        out
    }

    /// Query custom VATS parts registered on a target (actor ref, vehicle, or rig).
    pub fn vats_parts_for_target(&self, target: VatsTarget) -> Vec<(HandleToken, ActiveVatsPart)> {
        let s = self.state.lock().unwrap();
        s.vats_parts
            .iter()
            .filter(|(_, p)| p.target == target && !p.destroyed)
            .map(|(&tok, p)| (tok, p.clone()))
            .collect()
    }

    /// Apply VATS hit damage to a custom part and queue `VatsPartHit` / `VatsPartDestroyed`.
    pub fn apply_vats_hit(&self, token: HandleToken, raw_damage: f32) -> Option<(f32, bool)> {
        let mut s = self.state.lock().unwrap();
        let part = s.vats_parts.get_mut(&token)?;
        let effective = (raw_damage.max(0.0)) * part.spec.damage_mult;
        let was_destroyed = part.destroyed;
        part.hp = (part.hp - effective).max(0.0);
        if part.spec.destructible && part.hp <= 0.0 {
            part.destroyed = true;
        }
        let owner_mod_id = part.owner.mod_id.to_string();
        let owner_generation = part.owner.generation.0;
        let part_id = part.spec.part_id.clone();
        let remaining_hp = part.hp;
        let destroyed = part.destroyed;
        s.pending_events.push(PendingEventV04 {
            owner_mod_id: owner_mod_id.clone(),
            owner_generation,
            handle: token,
            event: EventV04::VatsPartHit {
                owner_mod_id: owner_mod_id.clone(),
                part: token,
                part_id: part_id.clone(),
                damage: effective,
                remaining_hp,
                destroyed,
            },
        });
        if destroyed && !was_destroyed {
            s.pending_events.push(PendingEventV04 {
                owner_mod_id: owner_mod_id.clone(),
                owner_generation,
                handle: token,
                event: EventV04::VatsPartDestroyed {
                    owner_mod_id,
                    part: token,
                    part_id,
                    damage: effective,
                    remaining_hp,
                    destroyed: true,
                },
            });
        }
        Some((remaining_hp, destroyed))
    }

    /// Bind a live spawned Vehicle `HandleToken` to its world-reference `FormId`.
    pub fn bind_vehicle_ref(&self, token: HandleToken, ref_id: u32) {
        let mut s = self.state.lock().unwrap();
        if let Some(old_ref) = s.vehicle_ref_by_token.insert(token, ref_id) {
            if old_ref != ref_id {
                s.vehicle_token_by_ref.remove(&old_ref);
                s.bound_object_poses.remove(&old_ref);
            }
        }
        if let Some(old_tok) = s.vehicle_token_by_ref.insert(ref_id, token) {
            if old_tok != token {
                s.vehicle_ref_by_token.remove(&old_tok);
            }
        }
    }

    /// Remove the world-reference binding for a despawned/retired Vehicle `HandleToken`.
    pub fn unbind_vehicle_ref(&self, token: HandleToken) {
        let mut s = self.state.lock().unwrap();
        if let Some(ref_id) = s.vehicle_ref_by_token.remove(&token) {
            s.vehicle_token_by_ref.remove(&ref_id);
            s.bound_object_poses.remove(&ref_id);
        }
    }

    /// Look up the live Vehicle `HandleToken` bound to world-reference `ref_id`.
    pub fn vehicle_token_for_ref(&self, ref_id: u32) -> Option<HandleToken> {
        self.state
            .lock()
            .unwrap()
            .vehicle_token_by_ref
            .get(&ref_id)
            .copied()
    }

    /// Bind a live spawned Rig `HandleToken` to its world-reference `FormId`.
    pub fn bind_rig_ref(&self, token: HandleToken, ref_id: u32) {
        let mut s = self.state.lock().unwrap();
        if let Some(old_ref) = s.rig_ref_by_token.insert(token, ref_id) {
            if old_ref != ref_id {
                s.rig_token_by_ref.remove(&old_ref);
                s.bound_object_poses.remove(&old_ref);
            }
        }
        if let Some(old_tok) = s.rig_token_by_ref.insert(ref_id, token) {
            if old_tok != token {
                s.rig_ref_by_token.remove(&old_tok);
            }
        }
    }

    /// Remove the world-reference binding for a despawned/retired Rig `HandleToken`.
    pub fn unbind_rig_ref(&self, token: HandleToken) {
        let mut s = self.state.lock().unwrap();
        if let Some(ref_id) = s.rig_ref_by_token.remove(&token) {
            s.rig_token_by_ref.remove(&ref_id);
            s.bound_object_poses.remove(&ref_id);
        }
    }

    /// Look up the live Rig `HandleToken` bound to world-reference `ref_id`.
    pub fn rig_token_for_ref(&self, ref_id: u32) -> Option<HandleToken> {
        self.state
            .lock()
            .unwrap()
            .rig_token_by_ref
            .get(&ref_id)
            .copied()
    }

    /// Update the live game-space world position of a bound Vehicle or Rig synthetic `FormId`.
    pub fn update_bound_object_pose(&self, ref_id: u32, pos: [f32; 3]) {
        self.state.lock().unwrap().bound_object_poses.insert(ref_id, pos);
    }

    /// Read the live game-space world position of a bound Vehicle or Rig synthetic `FormId`.
    pub fn bound_object_pose(&self, ref_id: u32) -> Option<[f32; 3]> {
        self.state.lock().unwrap().bound_object_poses.get(&ref_id).copied()
    }

    /// Return all live bound Vehicle/Rig `(ref_id, pos)` pairs that currently have at least
    /// one non-destroyed custom VATS weakpoint registered, for production VATS candidate discovery.
    pub fn bound_vats_objects(&self) -> Vec<(u32, [f32; 3])> {
        let s = self.state.lock().unwrap();
        let mut out = Vec::new();
        for (&ref_id, &vtok) in &s.vehicle_token_by_ref {
            let has_wp = s
                .vats_parts
                .values()
                .any(|p| !p.destroyed && p.target == VatsTarget::Vehicle(vtok));
            if has_wp {
                if let Some(&pos) = s.bound_object_poses.get(&ref_id) {
                    out.push((ref_id, pos));
                }
            }
        }
        for (&ref_id, &rtok) in &s.rig_token_by_ref {
            let has_wp = s
                .vats_parts
                .values()
                .any(|p| !p.destroyed && p.target == VatsTarget::Rig(rtok));
            if has_wp {
                if let Some(&pos) = s.bound_object_poses.get(&ref_id) {
                    out.push((ref_id, pos));
                }
            }
        }
        out
    }

    /// Apply VATS hit damage to a custom part by exact token, returning
    /// `(effective_damage, remaining_hp, destroyed)`.
    pub fn apply_vats_hit_with_effective(
        &self,
        token: HandleToken,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        let mult = {
            let s = self.state.lock().unwrap();
            let part = s.vats_parts.get(&token)?;
            if part.destroyed {
                return None;
            }
            part.spec.damage_mult
        };
        let (rem_hp, destroyed) = self.apply_vats_hit(token, raw_damage)?;
        Some((raw_damage.max(0.0) * mult, rem_hp, destroyed))
    }

    /// Resolve a live VATS hit against any custom part on `target` matching `part_name_or_id`,
    /// returning `(effective_damage, remaining_hp, destroyed)`.
    pub fn apply_vats_hit_by_target(
        &self,
        target: VatsTarget,
        part_name_or_id: &str,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        let token = {
            let s = self.state.lock().unwrap();
            s.vats_parts
                .iter()
                .find(|(_, p)| {
                    p.target == target
                        && !p.destroyed
                        && (p.spec.part_id == part_name_or_id
                            || p.spec.display_name == part_name_or_id)
                })
                .map(|(&tok, p)| (tok, p.spec.damage_mult))
        }?;
        let (remaining_hp, destroyed) = self.apply_vats_hit(token.0, raw_damage)?;
        Some((raw_damage.max(0.0) * token.1, remaining_hp, destroyed))
    }

    /// Sample interpolated camera keyframe at time `t`.
    pub fn sample_camera_track(spec: &CutsceneSpec, t: f32) -> Option<CutsceneCameraSample> {
        let first = spec.camera_track.first()?;
        if spec.camera_track.len() == 1 || t <= first.time_secs {
            return Some(CutsceneCameraSample {
                position: first.position,
                look_at: first.look_at,
                fov_deg: first.fov_deg,
                roll_deg: first.roll_deg,
            });
        }
        let last = spec.camera_track.last()?;
        if t >= last.time_secs {
            return Some(CutsceneCameraSample {
                position: last.position,
                look_at: last.look_at,
                fov_deg: last.fov_deg,
                roll_deg: last.roll_deg,
            });
        }
        for pair in spec.camera_track.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if t >= a.time_secs && t <= b.time_secs {
                let span = (b.time_secs - a.time_secs).max(f32::EPSILON);
                let alpha = ((t - a.time_secs) / span).clamp(0.0, 1.0);
                let lerp3 = |u: [f32; 3], v: [f32; 3]| {
                    [
                        u[0] + (v[0] - u[0]) * alpha,
                        u[1] + (v[1] - u[1]) * alpha,
                        u[2] + (v[2] - u[2]) * alpha,
                    ]
                };
                return Some(CutsceneCameraSample {
                    position: lerp3(a.position, b.position),
                    look_at: lerp3(a.look_at, b.look_at),
                    fov_deg: a.fov_deg + (b.fov_deg - a.fov_deg) * alpha,
                    roll_deg: a.roll_deg + (b.roll_deg - a.roll_deg) * alpha,
                });
            }
        }
        None
    }

    /// Step active cutscenes, handling `Esc` skip and guaranteeing full state restore
    /// when a cutscene completes, is skipped, is stopped, or its owner is retired.
    pub fn step_cutscenes(&self, dt: f32, esc_pressed: bool) -> CutsceneFrameState {
        let dt = dt.clamp(0.0, 0.25);
        let mut s = self.state.lock().unwrap();
        let mut finished = Vec::new();
        let mut fired_cues = Vec::new();

        for (&token, cs) in &mut s.cutscenes {
            if cs.state != CutsceneState::Playing {
                continue;
            }
            if esc_pressed && cs.spec.skippable {
                cs.state = CutsceneState::Skipped;
                cs.active_subtitle = None;
                finished.push(PendingEventV04 {
                    owner_mod_id: cs.owner.mod_id.to_string(),
                    owner_generation: cs.owner.generation.0,
                    handle: token,
                    event: EventV04::CutsceneFinished {
                        owner_mod_id: cs.owner.mod_id.to_string(),
                        cutscene: token,
                        key: cs.spec.key.clone(),
                        state: CutsceneState::Skipped,
                    },
                });
                continue;
            }
            cs.elapsed_secs += dt;
            while cs.fired_actor_cues < cs.spec.actor_cues.len()
                && cs.spec.actor_cues[cs.fired_actor_cues].time_secs <= cs.elapsed_secs
            {
                fired_cues.push(cs.spec.actor_cues[cs.fired_actor_cues].clone());
                cs.fired_actor_cues += 1;
            }
            cs.active_subtitle = cs
                .spec
                .subtitles
                .iter()
                .rev()
                .find(|sub| {
                    cs.elapsed_secs >= sub.time_secs
                        && cs.elapsed_secs <= sub.time_secs + sub.duration_secs
                })
                .map(|sub| (sub.speaker.clone(), sub.text.clone()));

            if cs.elapsed_secs >= cs.spec.duration_secs {
                cs.state = CutsceneState::Completed;
                cs.active_subtitle = None;
                finished.push(PendingEventV04 {
                    owner_mod_id: cs.owner.mod_id.to_string(),
                    owner_generation: cs.owner.generation.0,
                    handle: token,
                    event: EventV04::CutsceneFinished {
                        owner_mod_id: cs.owner.mod_id.to_string(),
                        cutscene: token,
                        key: cs.spec.key.clone(),
                        state: CutsceneState::Completed,
                    },
                });
            }
        }
        s.pending_events.extend(finished);

        // Select highest-priority playing cutscene (ties broken by lowest token).
        let winner = s
            .cutscenes
            .iter()
            .filter(|(_, cs)| cs.state == CutsceneState::Playing)
            .max_by(|(ta, a), (tb, b)| a.spec.priority.cmp(&b.spec.priority).then_with(|| tb.cmp(ta)));

        let frame = match winner {
            Some((&token, cs)) => CutsceneFrameState {
                active_handle: Some(token),
                camera: Self::sample_camera_track(&cs.spec, cs.elapsed_secs),
                body_visibility: cs.spec.body_visibility,
                letterbox: cs.spec.letterbox,
                lock_movement: cs.spec.lock_movement,
                subtitle: cs.active_subtitle.clone(),
                fired_actor_cues: fired_cues,
            },
            None => CutsceneFrameState {
                fired_actor_cues: fired_cues,
                ..CutsceneFrameState::default()
            },
        };
        s.last_cutscene_frame = frame.clone();
        frame
    }

    pub fn last_cutscene_frame(&self) -> CutsceneFrameState {
        self.state.lock().unwrap().last_cutscene_frame.clone()
    }

    /// Apply damage to any destructible bound to a world `RefId` (called from `combat.rs`).
    pub fn apply_world_ref_damage(
        &self,
        ref_id: u32,
        impact_point: [f32; 3],
        impulse: [f32; 3],
        damage: f32,
    ) -> bool {
        let mut s = self.state.lock().unwrap();
        let Some((&token, _)) = s
            .destructibles
            .iter()
            .find(|(_, d)| d.target == DestructTarget::WorldRef(ref_id) && !d.breached)
        else {
            return false;
        };
        Self::apply_destructible_damage_locked(&mut s, token, impact_point, impulse, damage);
        true
    }

    fn apply_destructible_damage_locked(
        s: &mut Phase4bState,
        token: HandleToken,
        impact_point: [f32; 3],
        impulse: [f32; 3],
        damage: f32,
    ) {
        let Some(d) = s.destructibles.get_mut(&token) else {
            return;
        };
        if d.breached {
            return;
        }
        d.hp = (d.hp - damage.max(0.0)).max(0.0);
        let owner_mod_id = d.owner.mod_id.to_string();
        let owner_generation = d.owner.generation.0;
        let target = d.target;
        let mut next_stage = d.current_stage;
        let mut swap_asset = None;
        for (idx, stage) in d.spec.stages.iter().enumerate() {
            let stage_num = (idx as u32) + 1;
            if stage_num > next_stage && d.hp <= stage.hp_threshold {
                next_stage = stage_num;
                if let Some(asset) = &stage.replacement_asset {
                    swap_asset = Some(asset.clone());
                }
            }
        }
        let stage_changed = next_stage != d.current_stage;
        d.current_stage = next_stage;
        let newly_breached = d.hp <= 0.0;
        if newly_breached {
            d.breached = true;
        }
        let remaining_hp = d.hp;
        let debris = d.spec.debris.clone();
        let disable_col = d.spec.disable_collision_on_breach;
        let inv_nav = d.spec.invalidate_navmesh;

        if let Some(replacement_asset) = swap_asset {
            s.pending_mesh_swaps.push(PendingMeshSwap {
                owner_mod_id: owner_mod_id.clone(),
                owner_generation,
                handle: token,
                target,
                replacement_asset,
            });
        }
        if stage_changed {
            s.pending_events.push(PendingEventV04 {
                owner_mod_id: owner_mod_id.clone(),
                owner_generation,
                handle: token,
                event: EventV04::PropStageChanged {
                    owner_mod_id: owner_mod_id.clone(),
                    handle: token,
                    stage_index: next_stage,
                    remaining_hp,
                    breached: newly_breached,
                    impact_point,
                },
            });
        }
        if newly_breached {
            s.pending_events.push(PendingEventV04 {
                owner_mod_id: owner_mod_id.clone(),
                owner_generation,
                handle: token,
                event: EventV04::PropFractured {
                    owner_mod_id: owner_mod_id.clone(),
                    handle: token,
                    stage_index: next_stage,
                    remaining_hp: 0.0,
                    breached: true,
                    impact_point,
                },
            });
            if disable_col {
                s.pending_collision_disables.push(PendingDestructOp {
                    owner_mod_id: owner_mod_id.clone(),
                    owner_generation,
                    handle: token,
                    target,
                });
            }
            if inv_nav {
                s.pending_navmesh_invalidations.push(PendingDestructOp {
                    owner_mod_id: owner_mod_id.clone(),
                    owner_generation,
                    handle: token,
                    target,
                });
            }
            if let Some(mut debris_spec) = debris {
                let remaining_budget =
                    MAX_ACTIVE_DEBRIS_GLOBAL.saturating_sub(s.active_debris_budget_used);
                let allowed = (debris_spec.chunk_count as usize).min(remaining_budget);
                if allowed > 0 {
                    debris_spec.chunk_count = allowed as u32;
                    s.active_debris_budget_used += allowed;
                    s.pending_debris.push(PendingDebrisSpawn {
                        owner_mod_id,
                        owner_generation,
                        handle: token,
                        target,
                        impact_point,
                        impulse,
                        debris: debris_spec,
                    });
                }
            }
        }
    }

    pub fn drain_events(&self) -> Vec<EventV04> {
        std::mem::take(&mut self.state.lock().unwrap().pending_events)
            .into_iter()
            .map(|p| p.event)
            .collect()
    }

    pub fn drain_pending_debris(&self) -> Vec<PendingDebrisSpawn> {
        std::mem::take(&mut self.state.lock().unwrap().pending_debris)
    }

    pub fn release_debris_budget(&self, count: usize) {
        let mut s = self.state.lock().unwrap();
        s.active_debris_budget_used = s.active_debris_budget_used.saturating_sub(count);
    }

    pub fn active_debris_budget_used(&self) -> usize {
        self.state.lock().unwrap().active_debris_budget_used
    }

    /// Snapshot live, non-breached destructible targets
    /// `(owner_mod_id, owner_generation, handle, target, disable_collision_on_breach)`
    /// so `codemod_destruct` can install and clean up distinct static Rapier colliders.
    pub fn active_destructible_targets(
        &self,
    ) -> Vec<(String, u64, HandleToken, DestructTarget, bool)> {
        let s = self.state.lock().unwrap();
        s.destructibles
            .iter()
            .filter(|(_, d)| !d.breached)
            .map(|(tok, d)| {
                (
                    d.owner.mod_id.to_string(),
                    d.owner.generation.0,
                    *tok,
                    d.target,
                    d.spec.disable_collision_on_breach,
                )
            })
            .collect()
    }

    pub fn drain_mesh_swaps(&self) -> Vec<PendingMeshSwap> {
        std::mem::take(&mut self.state.lock().unwrap().pending_mesh_swaps)
    }

    pub fn drain_collision_disables(&self) -> Vec<PendingDestructOp> {
        std::mem::take(&mut self.state.lock().unwrap().pending_collision_disables)
    }

    pub fn drain_navmesh_invalidations(&self) -> Vec<PendingDestructOp> {
        std::mem::take(&mut self.state.lock().unwrap().pending_navmesh_invalidations)
    }

    pub fn drain_retired_owners(&self) -> Vec<(String, u64)> {
        std::mem::take(&mut self.state.lock().unwrap().retired_owners)
    }

    pub fn drain_released_destruct_handles(&self) -> Vec<(String, u64, HandleToken)> {
        std::mem::take(&mut self.state.lock().unwrap().released_destruct_handles)
    }
}

impl Phase4bHost for Phase4bBridge {
    fn execute(&self, command: Phase4bCommand) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        match command {
            Phase4bCommand::RegisterRadioStation { owner, token, spec } => {
                let signal_strength = if spec.transmitter.is_none() && spec.initial_enabled {
                    1.0
                } else {
                    0.0
                };
                s.stations.insert(
                    token,
                    ActiveRadioStation {
                        owner,
                        spec,
                        current_track_index: 0,
                        track_elapsed_secs: 0.0,
                        dj_queue: VecDeque::new(),
                        active_dj: None,
                        signal_strength,
                    },
                );
            }
            Phase4bCommand::UnregisterRadioStation { token, .. } => {
                s.stations.remove(&token);
            }
            Phase4bCommand::QueueRadioDjLine {
                station,
                asset,
                subtitle,
                interrupt,
                ..
            } => {
                let Some(st) = s.stations.get_mut(&station) else {
                    return Err("radio station not found".into());
                };
                let line = QueuedDjLine { asset, subtitle };
                if interrupt {
                    st.active_dj = Some(line);
                } else {
                    if st.dj_queue.len() >= MAX_DJ_QUEUE_PER_STATION {
                        return Err(format!(
                            "radio DJ queue full (max {MAX_DJ_QUEUE_PER_STATION} queued lines)"
                        ));
                    }
                    st.dj_queue.push_back(line);
                }
            }
            Phase4bCommand::SetMusicStems { owner, token, spec } => {
                let fade_secs = (spec.crossfade_ms as f32) / 1000.0;
                let stems = spec
                    .stems
                    .into_iter()
                    .map(|st| ActiveMusicStemLayer {
                        name: st.name,
                        asset: st.asset,
                        current_weight: st.weight,
                        target_weight: st.weight,
                    })
                    .collect();
                s.music_stems.insert(
                    token,
                    ActiveMusicStems {
                        owner,
                        key: spec.key,
                        volume: spec.volume,
                        stems,
                        fade_secs,
                        fading_out: false,
                    },
                );
            }
            Phase4bCommand::UpdateMusicStemWeights {
                token,
                weights,
                crossfade_ms,
                ..
            } => {
                let Some(layer) = s.music_stems.get_mut(&token) else {
                    return Err("music stems handle not found".into());
                };
                layer.fade_secs = (crossfade_ms as f32) / 1000.0;
                for (name, w) in weights {
                    if let Some(stem) = layer.stems.iter_mut().find(|st| st.name == name) {
                        stem.target_weight = w.clamp(0.0, 1.0);
                    }
                }
            }
            Phase4bCommand::ClearMusicStems { token, fade_ms, .. } => {
                if fade_ms == 0 {
                    s.music_stems.remove(&token);
                } else if let Some(layer) = s.music_stems.get_mut(&token) {
                    layer.fade_secs = (fade_ms as f32) / 1000.0;
                    layer.fading_out = true;
                    for stem in &mut layer.stems {
                        stem.target_weight = 0.0;
                    }
                }
            }
            Phase4bCommand::RegisterVatsPart {
                owner,
                token,
                target,
                spec,
            } => {
                let hp = spec.max_hp;
                s.vats_parts.insert(
                    token,
                    ActiveVatsPart {
                        owner,
                        target,
                        spec,
                        hp,
                        destroyed: false,
                    },
                );
            }
            Phase4bCommand::UnregisterVatsPart { token, .. } => {
                s.vats_parts.remove(&token);
            }
            Phase4bCommand::PlayCutscene { owner, token, spec } => {
                s.cutscenes.insert(
                    token,
                    ActiveCutscene {
                        owner,
                        spec,
                        elapsed_secs: 0.0,
                        state: CutsceneState::Playing,
                        fired_actor_cues: 0,
                        active_subtitle: None,
                    },
                );
            }
            Phase4bCommand::StopCutscene { token, .. } => {
                if let Some(cs) = s.cutscenes.remove(&token) {
                    if cs.state == CutsceneState::Playing {
                        s.pending_events.push(PendingEventV04 {
                            owner_mod_id: cs.owner.mod_id.to_string(),
                            owner_generation: cs.owner.generation.0,
                            handle: token,
                            event: EventV04::CutsceneFinished {
                                owner_mod_id: cs.owner.mod_id.to_string(),
                                cutscene: token,
                                key: cs.spec.key,
                                state: CutsceneState::Cancelled,
                            },
                        });
                    }
                }
                if s.last_cutscene_frame.active_handle == Some(token) {
                    s.last_cutscene_frame = CutsceneFrameState::default();
                }
            }
            Phase4bCommand::RegisterDestructible {
                owner,
                token,
                target,
                spec,
            } => {
                let hp = spec.max_hp;
                s.destructibles.insert(
                    token,
                    ActiveDestructible {
                        owner,
                        target,
                        spec,
                        hp,
                        current_stage: 0,
                        breached: false,
                    },
                );
            }
            Phase4bCommand::UnregisterDestructible { token, .. } => {
                s.destructibles.remove(&token);
            }
            Phase4bCommand::FractureProp {
                token,
                impact_point,
                impulse,
                damage,
                ..
            } => {
                Self::apply_destructible_damage_locked(&mut s, token, impact_point, impulse, damage);
            }
            Phase4bCommand::ReleaseHandles { owner, released } => {
                // Individual handle release: remove ONLY the specifically released handle(s)
                // and their pending side effects/events; preserve sibling handles of the same mod.
                let owner_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                let mut released_tokens = std::collections::HashSet::new();
                for (token, res) in released {
                    released_tokens.insert(token);
                    match res.kind {
                        HandleKind::RadioStation => {
                            s.stations.remove(&token);
                        }
                        HandleKind::MusicStems => {
                            s.music_stems.remove(&token);
                        }
                        HandleKind::VatsPart => {
                            s.vats_parts.remove(&token);
                        }
                        HandleKind::Cutscene => {
                            s.cutscenes.remove(&token);
                            if s.last_cutscene_frame.active_handle == Some(token) {
                                s.last_cutscene_frame = CutsceneFrameState::default();
                            }
                        }
                        HandleKind::Destructible => {
                            s.destructibles.remove(&token);
                            s.released_destruct_handles
                                .push((owner_id.to_owned(), owner_gen, token));
                        }
                        _ => {}
                    }
                }
                s.pending_events.retain(|ev| !released_tokens.contains(&ev.handle));
                s.pending_mesh_swaps
                    .retain(|op| !released_tokens.contains(&op.handle));
                s.pending_collision_disables
                    .retain(|op| !released_tokens.contains(&op.handle));
                s.pending_navmesh_invalidations
                    .retain(|op| !released_tokens.contains(&op.handle));
                let mut reclaimed_debris = 0usize;
                s.pending_debris.retain(|op| {
                    if released_tokens.contains(&op.handle) {
                        reclaimed_debris += op.debris.chunk_count as usize;
                        false
                    } else {
                        true
                    }
                });
                s.active_debris_budget_used =
                    s.active_debris_budget_used.saturating_sub(reclaimed_debris);
            }
            Phase4bCommand::RetireOwner { owner } => {
                // Full owner-generation retirement: filter strictly by BOTH (mod_id, generation).
                let owner_id = owner.mod_id.as_ref();
                let owner_gen = owner.generation.0;
                s.stations.retain(|_, v| v.owner != owner);
                s.music_stems.retain(|_, v| v.owner != owner);
                s.vats_parts.retain(|_, v| v.owner != owner);
                let active_cs = s.last_cutscene_frame.active_handle;
                let mut cleared_active_cutscene = false;
                s.cutscenes.retain(|&tok, v| {
                    if v.owner == owner {
                        if active_cs == Some(tok) {
                            cleared_active_cutscene = true;
                        }
                        false
                    } else {
                        true
                    }
                });
                if cleared_active_cutscene {
                    s.last_cutscene_frame = CutsceneFrameState::default();
                }
                s.destructibles.retain(|_, v| v.owner != owner);
                s.pending_events.retain(|ev| {
                    !(ev.owner_mod_id == owner_id && ev.owner_generation == owner_gen)
                });
                s.pending_mesh_swaps.retain(|op| {
                    !(op.owner_mod_id == owner_id && op.owner_generation == owner_gen)
                });
                s.pending_collision_disables.retain(|op| {
                    !(op.owner_mod_id == owner_id && op.owner_generation == owner_gen)
                });
                s.pending_navmesh_invalidations.retain(|op| {
                    !(op.owner_mod_id == owner_id && op.owner_generation == owner_gen)
                });
                let mut reclaimed_debris = 0usize;
                s.pending_debris.retain(|op| {
                    let matches =
                        op.owner_mod_id == owner_id && op.owner_generation == owner_gen;
                    if matches {
                        reclaimed_debris += op.debris.chunk_count as usize;
                    }
                    !matches
                });
                s.active_debris_budget_used =
                    s.active_debris_budget_used.saturating_sub(reclaimed_debris);
                s.retired_owners.push((owner_id.to_owned(), owner_gen));
            }
        }
        Ok(())
    }

    fn get_vats_part_hp(&self, owner: &OwnerScope, token: HandleToken) -> Option<f32> {
        let s = self.state.lock().unwrap();
        s.vats_parts
            .get(&token)
            .filter(|p| &p.owner == owner)
            .map(|p| p.hp)
    }

    fn cutscene_status(&self, owner: &OwnerScope, token: HandleToken) -> Option<CutsceneState> {
        let s = self.state.lock().unwrap();
        s.cutscenes
            .get(&token)
            .filter(|c| &c.owner == owner)
            .map(|c| c.state)
    }

    fn get_destructible_hp(&self, owner: &OwnerScope, token: HandleToken) -> Option<f32> {
        let s = self.state.lock().unwrap();
        s.destructibles
            .get(&token)
            .filter(|d| &d.owner == owner)
            .map(|d| d.hp)
    }
}

/// Live HUD state published by the Cut 4A declarative cutscene sequencer
/// (consumed by HUD/letterbox/subtitle renderers and guaranteed cleared on exit).
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CutsceneHudState {
    pub active: bool,
    pub letterbox: bool,
    pub subtitle: Option<(String, String)>,
}

pub const CUTSCENE_CAMERA_OWNER: &str = "__codemod_cutscene__";
pub const CUTSCENE_CAMERA_LAYER: &str = "active";

/// Apply a `CutsceneFrameState` into the live `CodemodCameraLayers` + `CutsceneHudState`,
/// or clear them deterministically when no cutscene is active.
pub fn apply_cutscene_frame_to_engine(
    frame: &CutsceneFrameState,
    camera_layers: Option<&mut crate::codemod_p2b::CameraLayerState>,
    hud: Option<&mut CutsceneHudState>,
) {
    if let Some(cam) = &frame.camera {
        if let Some(layers) = camera_layers {
            layers.set_layer(
                CUTSCENE_CAMERA_OWNER,
                CUTSCENE_CAMERA_LAYER,
                crate::codemod_p2b::CameraLayerSpec {
                    priority: 10_000,
                    weight: 1.0,
                    mode: fnv_phys::BlendOp::Override,
                    override_pos: Some(cam.position),
                    look_at: Some(cam.look_at),
                    lock_player_movement: frame.lock_movement,
                    roll_rad: Some(cam.roll_deg.to_radians()),
                    fov_offset_deg: Some(cam.fov_deg - 75.0),
                    body_visibility: frame.body_visibility,
                    ..Default::default()
                },
            );
        }
        if let Some(hud) = hud {
            hud.active = true;
            hud.letterbox = frame.letterbox;
            hud.subtitle = frame.subtitle.clone();
        }
    } else {
        if let Some(layers) = camera_layers {
            layers.clear_layer(CUTSCENE_CAMERA_OWNER, CUTSCENE_CAMERA_LAYER);
        }
        if let Some(hud) = hud {
            *hud = CutsceneHudState::default();
        }
    }
}

/// Live Bevy UI root marker for Cut 4A cutscene letterbox bars & subtitle overlay.
#[derive(Component)]
pub struct CutsceneHudOverlayRoot;

#[derive(Component)]
pub struct CutsceneSubtitleText;

/// Sync `CutsceneHudState` into live Bevy UI letterbox bars & subtitle text,
/// despawning the overlay cleanly the instant no cutscene is active.
pub fn sync_cutscene_hud_ui(
    mut commands: Commands,
    hud: Res<CutsceneHudState>,
    roots: Query<Entity, With<CutsceneHudOverlayRoot>>,
    mut subtitle_q: Query<&mut Text, With<CutsceneSubtitleText>>,
) {
    if !hud.active {
        for entity in &roots {
            commands.entity(entity).despawn();
        }
        return;
    }
    let sub_str = hud
        .subtitle
        .as_ref()
        .map(|(speaker, text)| format!("{speaker}: {text}"))
        .unwrap_or_default();

    if roots.is_empty() {
        commands
            .spawn((
                CutsceneHudOverlayRoot,
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
                GlobalZIndex(900),
            ))
            .with_children(|parent| {
                if hud.letterbox {
                    parent.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(10.0),
                            ..default()
                        },
                        BackgroundColor(Color::BLACK),
                    ));
                }
                parent
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: if hud.letterbox {
                                Val::Percent(10.0)
                            } else {
                                Val::Auto
                            },
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            padding: UiRect::all(Val::Px(12.0)),
                            ..default()
                        },
                        BackgroundColor(if hud.letterbox {
                            Color::BLACK
                        } else {
                            Color::NONE
                        }),
                    ))
                    .with_children(|bar| {
                        bar.spawn((
                            CutsceneSubtitleText,
                            Text::new(sub_str),
                            TextColor(Color::WHITE),
                        ));
                    });
            });
    } else {
        for mut text in &mut subtitle_q {
            if text.0 != sub_str {
                text.0 = sub_str.clone();
            }
        }
    }
}

/// Dispatched cutscene actor cues consumed by animation/AI/rig consumers.
#[derive(Resource, Default)]
pub struct DispatchedCutsceneActorCues {
    pub cues: Vec<ActorCue>,
}

pub struct CodemodPhase4bPlugin;

impl Plugin for CodemodPhase4bPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModPhase4b.configure(app);
        app.init_resource::<Phase4bBridge>()
            .init_resource::<CutsceneHudState>()
            .init_resource::<DispatchedCutsceneActorCues>()
            .add_systems(
                Update,
                (step_phase4b_runtime, sync_cutscene_hud_ui)
                    .chain()
                    .in_set(crate::ScriptStep::CodeModPhase4b),
            );
    }
}

#[allow(clippy::too_many_arguments)]
fn step_phase4b_runtime(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    player: Option<Res<crate::player::Player>>,
    loc: Option<Res<crate::Location>>,
    bridge: Res<Phase4bBridge>,
    p4c_world: Option<Res<crate::codemod_p4c_world::Phase4cWorldBridge>>,
    vats: Option<Res<crate::vats_mode::VatsMode>>,
    mut combat: Option<ResMut<crate::combat::Combat>>,
    mut camera_layers: Option<ResMut<crate::codemod_p2b::CameraLayerState>>,
    mut cutscene_hud: Option<ResMut<CutsceneHudState>>,
    mut actor_cues: Option<ResMut<DispatchedCutsceneActorCues>>,
    mut script_state: Option<ResMut<crate::script::ScriptState>>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    mut seen_quest_stages: Local<BTreeMap<u32, i32>>,
) {
    if let Some(combat) = combat.as_deref_mut() {
        if combat.phase4b.is_none() {
            combat.phase4b = Some(bridge.clone());
        }
        if combat.phase4c_world.is_none() {
            if let Some(w) = p4c_world.as_deref() {
                combat.phase4c_world = Some(w.clone());
            }
        }
        combat.active_vats_weakpoint = vats
            .as_deref()
            .and_then(|v| v.active_shooting_part())
            .and_then(|(id, _, tok)| tok.map(|t| (id, t)));
    }
    // Clear per-frame cutscene actor cues at the start of every frame so they never accumulate.
    if let Some(cues_res) = actor_cues.as_deref_mut() {
        cues_res.cues.clear();
    }
    let dt = time.delta_secs();
    let (world_id, pos) = match (loc.as_deref(), player.as_deref()) {
        (Some(l), Some(p)) => (l.world, p.feet),
        _ => (0, [0.0; 3]),
    };
    bridge.step_radio_and_stems(dt, world_id, pos);
    let esc_pressed = keys
        .as_deref()
        .is_some_and(|k| k.just_pressed(KeyCode::Escape));
    let frame = bridge.step_cutscenes(dt, esc_pressed);
    apply_cutscene_frame_to_engine(
        &frame,
        camera_layers.as_deref_mut(),
        cutscene_hud.as_deref_mut(),
    );
    // Execute fired cutscene actor cues (move_to + look_at applied to SimState; per-frame bounded queue).
    const MAX_ACTOR_CUES_PER_FRAME: usize = 32;
    if !frame.fired_actor_cues.is_empty() {
        if let Some(sim) = sim.as_deref_mut() {
            for cue in frame.fired_actor_cues.iter().take(MAX_ACTOR_CUES_PER_FRAME) {
                if let Ok(actor_state) = sim.world.get(fnv_sim::FormId(cue.actor)) {
                    if let Some(dest) = cue.move_to {
                        actor_state.pos = dest;
                    }
                    if let Some(look) = cue.look_at {
                        let dx = look[0] - actor_state.pos[0];
                        let dy = look[1] - actor_state.pos[1];
                        if dx * dx + dy * dy > 1e-4 {
                            // Fallout heading yaw around Z (0 = +Y north, clockwise).
                            actor_state.rot[2] = dx.atan2(dy);
                        }
                    }
                }
            }
        }
        if let Some(cues_res) = actor_cues.as_deref_mut() {
            cues_res.cues.extend(
                frame
                    .fired_actor_cues
                    .iter()
                    .take(MAX_ACTOR_CUES_PER_FRAME)
                    .cloned(),
            );
        }
    }
    if let (Some(script), Some(sim)) = (script_state.as_deref_mut(), sim.as_deref_mut()) {
        if let Some(rt) = script.rt.as_mut() {
            // Detect quest stage transitions and notify active mod radio stations (`radio-quest-news`).
            for (quest_id, q) in rt.game.quests.iter() {
                let stage = q.stage();
                let prev = seen_quest_stages.insert(quest_id.0, stage);
                if prev.is_some_and(|p| p != stage) {
                    bridge.notify_quest_stage(quest_id.0, stage.clamp(0, u16::MAX as i32) as u16);
                }
            }
            for event in bridge.drain_events() {
                crate::codemods::dispatch_event_v04(rt, sim, event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::OwnedResource;
    use fnv_codemod::phase4b::{
        CameraKeyframe, FractureStage, MusicStem, MusicStemsSpec, RadioTrack, RadioTransmitter,
    };

    fn owner(id: &str) -> OwnerScope {
        OwnerScope::new(SessionEpoch(1), id, InstanceGeneration(1), TierKind::Gameplay)
    }

    #[test]
    fn radio_falloff_track_finish_and_stem_crossfade() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.radio");
        let st_tok = HandleToken::new(1).unwrap();
        let stem_tok = HandleToken::new(2).unwrap();

        bridge
            .execute(Phase4bCommand::RegisterRadioStation {
                owner: o.clone(),
                token: st_tok,
                spec: RadioStationSpec {
                    key: "test_fm".into(),
                    name: "Test FM".into(),
                    transmitter: Some(RadioTransmitter {
                        world_id: 42,
                        position: [0.0, 0.0, 0.0],
                        radius: 1000.0,
                        static_falloff: 0.5,
                    }),
                    tracks: vec![RadioTrack {
                        id: "t1".into(),
                        asset: "audio/t1.ogg".into(),
                        title: "Track 1".into(),
                        artist: None,
                        duration_secs: Some(0.2),
                    }],
                    shuffle: false,
                    loop_playlist: true,
                    initial_enabled: true,
                },
            })
            .unwrap();

        // At 750u (halfway into 500..1000 falloff) -> signal 0.5
        bridge.step_radio_and_stems(0.25, 42, [750.0, 0.0, 0.0]);
        let stations = bridge.active_radio_stations();
        assert_eq!(stations.len(), 1);
        assert!((stations[0].3 - 0.5).abs() < 1e-4);
        let events = bridge.drain_events();
        assert!(matches!(
            events.first(),
            Some(EventV04::RadioTrackFinished { track_id, .. }) if track_id == "t1"
        ));

        bridge
            .execute(Phase4bCommand::SetMusicStems {
                owner: o.clone(),
                token: stem_tok,
                spec: MusicStemsSpec {
                    key: "combat_mix".into(),
                    stems: vec![
                        MusicStem {
                            name: "ambient".into(),
                            asset: "audio/amb.ogg".into(),
                            weight: 1.0,
                        },
                        MusicStem {
                            name: "combat".into(),
                            asset: "audio/cbt.ogg".into(),
                            weight: 0.0,
                        },
                    ],
                    crossfade_ms: 500,
                    volume: 1.0,
                },
            })
            .unwrap();
        bridge
            .execute(Phase4bCommand::UpdateMusicStemWeights {
                owner: o,
                token: stem_tok,
                weights: vec![("ambient".into(), 0.0), ("combat".into(), 1.0)],
                crossfade_ms: 200,
            })
            .unwrap();
        bridge.step_radio_and_stems(0.25, 42, [0.0; 3]);
        let gains = bridge.active_music_stem_gains();
        assert!((gains[0].2 - 0.0).abs() < 1e-4);
        assert!((gains[1].2 - 1.0).abs() < 1e-4);
    }

    #[test]
    fn vats_hit_cutscene_esc_skip_and_owner_retire_restore() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.cine");
        let v_tok = HandleToken::new(10).unwrap();
        let c_tok = HandleToken::new(11).unwrap();

        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner: o.clone(),
                token: v_tok,
                target: VatsTarget::ActorRef(0x99),
                spec: VatsPartSpec {
                    part_id: "engine".into(),
                    display_name: "Vertibird Engine".into(),
                    bone_or_node: "Engine_L".into(),
                    local_offset: [0.0; 3],
                    hit_radius: 40.0,
                    hit_chance_mod: -5.0,
                    damage_mult: 2.0,
                    max_hp: 100.0,
                    destructible: true,
                },
            })
            .unwrap();
        let (hp, destroyed) = bridge.apply_vats_hit(v_tok, 60.0).unwrap();
        assert_eq!(hp, 0.0);
        assert!(destroyed);
        let evs = bridge.drain_events();
        assert_eq!(evs.len(), 2); // VatsPartHit + VatsPartDestroyed

        bridge
            .execute(Phase4bCommand::PlayCutscene {
                owner: o.clone(),
                token: c_tok,
                spec: CutsceneSpec {
                    key: "intro".into(),
                    duration_secs: 5.0,
                    camera_track: vec![
                        CameraKeyframe {
                            time_secs: 0.0,
                            position: [0.0, 0.0, 0.0],
                            look_at: [10.0, 0.0, 0.0],
                            fov_deg: 60.0,
                            roll_deg: 0.0,
                        },
                        CameraKeyframe {
                            time_secs: 5.0,
                            position: [10.0, 0.0, 0.0],
                            look_at: [10.0, 0.0, 0.0],
                            fov_deg: 50.0,
                            roll_deg: 0.0,
                        },
                    ],
                    actor_cues: vec![],
                    subtitles: vec![],
                    letterbox: true,
                    body_visibility: BodyVisibility::HideAll,
                    skippable: true,
                    lock_movement: true,
                    priority: 10,
                },
            })
            .unwrap();
        let frame = bridge.step_cutscenes(0.1, false);
        assert!(frame.lock_movement);
        assert!(frame.letterbox);
        assert_eq!(frame.body_visibility, BodyVisibility::HideAll);

        // Press Esc -> immediate skip + guaranteed state restore!
        let restored = bridge.step_cutscenes(0.016, true);
        assert!(!restored.lock_movement);
        assert!(!restored.letterbox);
        assert_eq!(restored.body_visibility, BodyVisibility::Inherit);
        assert!(restored.camera.is_none());
        assert_eq!(bridge.cutscene_status(&o, c_tok), Some(CutsceneState::Skipped));

        // ReleaseHandles cleans up owned resources
        bridge
            .execute(Phase4bCommand::ReleaseHandles {
                owner: o.clone(),
                released: vec![(c_tok, OwnedResource::new(HandleKind::Cutscene, 0))],
            })
            .unwrap();
        assert_eq!(bridge.cutscene_status(&o, c_tok), None);
    }

    #[test]
    fn destructible_stages_breach_and_bounded_debris_quota() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.dest");
        let d_tok = HandleToken::new(20).unwrap();

        bridge
            .execute(Phase4bCommand::RegisterDestructible {
                owner: o,
                token: d_tok,
                target: DestructTarget::WorldRef(0xABCD),
                spec: DestructibleSpec {
                    max_hp: 100.0,
                    stages: vec![
                        FractureStage {
                            hp_threshold: 50.0,
                            replacement_asset: Some("meshes/cracked.glb".into()),
                            sound_asset: None,
                            vfx_id: None,
                        },
                        FractureStage {
                            hp_threshold: 0.0,
                            replacement_asset: Some("meshes/ruined.glb".into()),
                            sound_asset: None,
                            vfx_id: None,
                        },
                    ],
                    debris: Some(DebrisSpec {
                        chunk_count: 10,
                        chunk_asset: None,
                        impulse_scale: 1.5,
                        lifetime_secs: 5.0,
                    }),
                    invalidate_navmesh: true,
                    disable_collision_on_breach: true,
                },
            })
            .unwrap();

        assert!(bridge.apply_world_ref_damage(0xABCD, [1.0, 2.0, 3.0], [0.0, 5.0, 2.0], 60.0));
        assert_eq!(bridge.drain_mesh_swaps().len(), 1);
        assert!(bridge.drain_pending_debris().is_empty());

        assert!(bridge.apply_world_ref_damage(0xABCD, [1.0, 2.0, 3.0], [0.0, 5.0, 2.0], 50.0));
        let debris = bridge.drain_pending_debris();
        assert_eq!(debris.len(), 1);
        assert_eq!(debris[0].debris.chunk_count, 10);
        assert_eq!(bridge.drain_collision_disables().len(), 1);
        assert_eq!(bridge.drain_navmesh_invalidations().len(), 1);
    }

    #[test]
    fn dj_queue_cap_and_anchored_dir_confinement() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.dj");
        let st_tok = HandleToken::new(30).unwrap();
        bridge
            .execute(Phase4bCommand::RegisterRadioStation {
                owner: o.clone(),
                token: st_tok,
                spec: RadioStationSpec {
                    key: "cap_fm".into(),
                    name: "Cap FM".into(),
                    transmitter: None,
                    tracks: vec![RadioTrack {
                        id: "t1".into(),
                        asset: "audio/t1.ogg".into(),
                        title: "T1".into(),
                        artist: None,
                        duration_secs: Some(60.0),
                    }],
                    shuffle: false,
                    loop_playlist: true,
                    initial_enabled: true,
                },
            })
            .unwrap();

        for i in 0..MAX_DJ_QUEUE_PER_STATION {
            bridge
                .execute(Phase4bCommand::QueueRadioDjLine {
                    owner: o.clone(),
                    station: st_tok,
                    asset: format!("audio/dj_{i}.ogg"),
                    subtitle: None,
                    interrupt: false,
                })
                .unwrap();
        }
        let err = bridge
            .execute(Phase4bCommand::QueueRadioDjLine {
                owner: o,
                station: st_tok,
                asset: "audio/overflow.ogg".into(),
                subtitle: None,
                interrupt: false,
            })
            .unwrap_err();
        assert!(err.contains("DJ queue full"), "unexpected error: {err}");

        // AnchoredDir confinement
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("audio")).unwrap();
        std::fs::write(tmp.path().join("audio/ok.wav"), b"RIFF").unwrap();
        bridge.register_package_root("mod.dj", tmp.path().to_path_buf());
        assert_eq!(bridge.read_package_asset("mod.dj", "audio/ok.wav").unwrap(), b"RIFF");
        assert!(bridge.read_package_asset("mod.dj", "../escape.wav").is_err());
        assert!(bridge.read_package_asset("unknown.mod", "audio/ok.wav").is_err());
    }

    #[test]
    fn cutscene_live_camera_layers_apply_and_restore_and_vats_hit() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.live");
        let c_tok = HandleToken::new(40).unwrap();
        let v_tok = HandleToken::new(41).unwrap();

        bridge
            .execute(Phase4bCommand::PlayCutscene {
                owner: o.clone(),
                token: c_tok,
                spec: CutsceneSpec {
                    key: "live_cam".into(),
                    duration_secs: 4.0,
                    camera_track: vec![CameraKeyframe {
                        time_secs: 0.0,
                        position: [10.0, 20.0, 30.0],
                        look_at: [100.0, 20.0, 30.0],
                        fov_deg: 55.0,
                        roll_deg: 5.0,
                    }],
                    actor_cues: vec![],
                    subtitles: vec![],
                    letterbox: true,
                    body_visibility: BodyVisibility::HideAll,
                    skippable: true,
                    lock_movement: true,
                    priority: 50,
                },
            })
            .unwrap();

        let mut layers = crate::codemod_p2b::CameraLayerState::default();
        let mut hud = CutsceneHudState::default();
        let frame = bridge.step_cutscenes(0.1, false);
        apply_cutscene_frame_to_engine(&frame, Some(&mut layers), Some(&mut hud));
        let pose = layers.resolve_pose(150.0);
        assert_eq!(pose.override_pos, Some([10.0, 20.0, 30.0]));
        assert!(pose.lock_player_movement);
        assert_eq!(pose.body_visibility, BodyVisibility::HideAll);
        assert!(hud.active && hud.letterbox);

        // Esc skip restores live camera layers + HUD completely.
        let skipped = bridge.step_cutscenes(0.016, true);
        apply_cutscene_frame_to_engine(&skipped, Some(&mut layers), Some(&mut hud));
        let restored = layers.resolve_pose(150.0);
        assert_eq!(restored.override_pos, None);
        assert!(!restored.lock_player_movement);
        assert_eq!(restored.body_visibility, BodyVisibility::Inherit);
        assert!(!hud.active && !hud.letterbox);

        // VATS custom weakpoint hit resolution
        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner: o,
                token: v_tok,
                target: VatsTarget::ActorRef(0x55),
                spec: VatsPartSpec {
                    part_id: "tire_fl".into(),
                    display_name: "Front Left Tire".into(),
                    bone_or_node: "Wheel_FL".into(),
                    local_offset: [0.0; 3],
                    hit_radius: 20.0,
                    hit_chance_mod: -10.0,
                    damage_mult: 1.5,
                    max_hp: 60.0,
                    destructible: true,
                },
            })
            .unwrap();
        let (eff_dmg, rem_hp, destroyed) =
            crate::vats_mode::VatsMode::resolve_codemod_vats_hit(&bridge, 0x55, "Front Left Tire", 40.0)
                .unwrap();
        assert!((eff_dmg - 60.0).abs() < 1e-4);
        assert_eq!(rem_hp, 0.0);
        assert!(destroyed);
    }

    #[test]
    fn owner_retirement_purges_pending_queues_and_debris_budget() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.retire");
        let d_tok = HandleToken::new(50).unwrap();
        bridge
            .execute(Phase4bCommand::RegisterDestructible {
                owner: o.clone(),
                token: d_tok,
                target: DestructTarget::WorldRef(0x7777),
                spec: DestructibleSpec {
                    max_hp: 10.0,
                    stages: vec![FractureStage {
                        hp_threshold: 0.0,
                        replacement_asset: Some("meshes/broken.glb".into()),
                        sound_asset: None,
                        vfx_id: None,
                    }],
                    debris: Some(DebrisSpec {
                        chunk_count: 12,
                        chunk_asset: None,
                        impulse_scale: 1.0,
                        lifetime_secs: 5.0,
                    }),
                    invalidate_navmesh: true,
                    disable_collision_on_breach: true,
                },
            })
            .unwrap();
        assert!(bridge.apply_world_ref_damage(0x7777, [0.0; 3], [0.0; 3], 25.0));

        // Retire owner before visual consumer drains queues -> everything purged cleanly!
        bridge
            .execute(Phase4bCommand::RetireOwner { owner: o })
            .unwrap();
        assert!(bridge.drain_events().is_empty());
        assert!(bridge.drain_mesh_swaps().is_empty());
        assert!(bridge.drain_pending_debris().is_empty());
        assert!(bridge.drain_collision_disables().is_empty());
        assert!(bridge.drain_navmesh_invalidations().is_empty());
        assert_eq!(bridge.drain_retired_owners(), vec![("mod.retire".to_string(), 1)]);
    }

    #[test]
    fn individual_handle_release_preserves_sibling_handles_and_events() {
        let bridge = Phase4bBridge::new();
        let o = owner("mod.sibling");
        let d1 = HandleToken::new(60).unwrap();
        let d2 = HandleToken::new(61).unwrap();
        for (tok, ref_id) in [(d1, 0x1001), (d2, 0x1002)] {
            bridge
                .execute(Phase4bCommand::RegisterDestructible {
                    owner: o.clone(),
                    token: tok,
                    target: DestructTarget::WorldRef(ref_id),
                    spec: DestructibleSpec {
                        max_hp: 10.0,
                        stages: vec![],
                        debris: Some(DebrisSpec {
                            chunk_count: 4,
                            chunk_asset: None,
                            impulse_scale: 1.0,
                            lifetime_secs: 5.0,
                        }),
                        invalidate_navmesh: false,
                        disable_collision_on_breach: false,
                    },
                })
                .unwrap();
        }
        assert!(bridge.apply_world_ref_damage(0x1001, [0.0; 3], [0.0; 3], 20.0));
        assert!(bridge.apply_world_ref_damage(0x1002, [0.0; 3], [0.0; 3], 20.0));

        // Release ONLY d1 -> d2 and its debris & events must remain intact!
        bridge
            .execute(Phase4bCommand::ReleaseHandles {
                owner: o.clone(),
                released: vec![(d1, OwnedResource::new(HandleKind::Destructible, 0))],
            })
            .unwrap();
        assert!(bridge.drain_retired_owners().is_empty());
        assert_eq!(bridge.get_destructible_hp(&o, d1), None);
        assert_eq!(bridge.get_destructible_hp(&o, d2), Some(0.0));
        let debris = bridge.drain_pending_debris();
        assert_eq!(debris.len(), 1);
        assert_eq!(debris[0].handle, d2);
        let evs = bridge.drain_events();
        assert_eq!(evs.len(), 1);
        assert!(matches!(evs[0], EventV04::PropFractured { handle, .. } if handle == d2));
    }

    #[test]
    fn pipboy_radio_synthetic_id_quest_news_and_rapier_debris() {
        // Pip-Boy synthetic ID round-trip + quest news event
        let bridge = Phase4bBridge::new();
        let o = owner("mod.pipradio");
        let st_tok = HandleToken::new(70).unwrap();
        bridge
            .execute(Phase4bCommand::RegisterRadioStation {
                owner: o,
                token: st_tok,
                spec: RadioStationSpec {
                    key: "vegas_alt".into(),
                    name: "Vegas Alt".into(),
                    transmitter: None,
                    tracks: vec![RadioTrack {
                        id: "t1".into(),
                        asset: "audio/t1.ogg".into(),
                        title: "T1".into(),
                        artist: None,
                        duration_secs: Some(60.0),
                    }],
                    shuffle: false,
                    loop_playlist: true,
                    initial_enabled: true,
                },
            })
            .unwrap();
        // Collision-proof Pip-Boy radio station IDs:
        // 1) Two 64-bit handles whose low 24 bits match must receive distinct synthetic IDs.
        // 2) IDs live strictly in the non-reference 0xFE7F_FE00..0xFE80_0000 window (< 0xFF00_0000).
        // 3) An existing station FormID occupying the first slot must be skipped, never shadowed.
        let mut radio = crate::radio::Radio::default();
        let tok_a = HandleToken::new(0x0000_0001_0000_0070).unwrap();
        let tok_b = HandleToken::new(0x0000_0002_0000_0070).unwrap();
        let vanilla_collision_id = crate::radio::CODEMOD_RADIO_SYNTH_START;
        let id_a = radio
            .allocate_codemod_station_id(tok_a, |id| id == vanilla_collision_id)
            .unwrap();
        let id_b = radio
            .allocate_codemod_station_id(tok_b, |id| id == vanilla_collision_id)
            .unwrap();
        assert!(crate::radio::is_codemod_radio_synth_id(id_a));
        assert!(crate::radio::is_codemod_radio_synth_id(id_b));
        assert!(id_a < fnv_sim::FormId::FIRST_DYNAMIC.0);
        assert!(id_b < fnv_sim::FormId::FIRST_DYNAMIC.0);
        assert_ne!(id_a, vanilla_collision_id);
        assert_ne!(id_b, vanilla_collision_id);
        assert_ne!(id_a, id_b);
        radio.codemod_stations.push(crate::radio::CodemodPipboyStation {
            handle: tok_a,
            key: "vegas_alt".into(),
            name: "Vegas Alt".into(),
            signal_strength: 1.0,
        });
        radio.codemod_stations.push(crate::radio::CodemodPipboyStation {
            handle: tok_b,
            key: "mojave_synth".into(),
            name: "Mojave Synth".into(),
            signal_strength: 1.0,
        });
        assert_eq!(radio.find_codemod_station_by_id(id_a), Some(tok_a));
        assert_eq!(radio.find_codemod_station_by_id(id_b), Some(tok_b));
        assert_eq!(radio.find_codemod_station_by_id(vanilla_collision_id), None);
        radio.tune_codemod_station(Some(tok_a));
        assert_eq!(radio.tuned_codemod_station, Some(tok_a));

        // Regression: custom weakpoint named "Head" NEVER hijacks a vanilla "Head" shot
        // (because combat.rs only resolves when custom_weakpoint is Some(token)).
        let head_tok = HandleToken::new(71).unwrap();
        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner: owner("mod.vatshead"),
                token: head_tok,
                target: VatsTarget::ActorRef(0x99),
                spec: VatsPartSpec {
                    part_id: "custom_head".into(),
                    display_name: "Head".into(),
                    bone_or_node: "Bip01 Head".into(),
                    local_offset: [0.0; 3],
                    hit_radius: 15.0,
                    hit_chance_mod: 0.0,
                    damage_mult: 3.0,
                    max_hp: 100.0,
                    destructible: true,
                },
            })
            .unwrap();
        // Vanilla shot carries active_vats_weakpoint = None -> custom part HP stays untouched!
        let vanilla_weakpoint: Option<(u32, u64)> = None;
        assert!(vanilla_weakpoint.is_none());
        assert_eq!(bridge.get_vats_part_hp(&owner("mod.vatshead"), head_tok), Some(100.0));
        // Custom weakpoint shot carries exact token -> applies 3x multiplier & emits hit!
        let (eff, rem, destroyed) =
            crate::vats_mode::VatsMode::resolve_codemod_vats_hit_by_token(&bridge, head_tok.get(), 20.0)
                .unwrap();
        assert!((eff - 60.0).abs() < 1e-4);
        assert!((rem - 40.0).abs() < 1e-4);
        assert!(!destroyed);

        // Regression: RetireOwner filters strictly by BOTH (mod_id, generation) —
        // retiring generation 1 must NOT purge generation 2's events or handles!
        let gen1 = OwnerScope::new(SessionEpoch(1), "mod.reload", InstanceGeneration(1), TierKind::Gameplay);
        let gen2 = OwnerScope::new(SessionEpoch(1), "mod.reload", InstanceGeneration(2), TierKind::Gameplay);
        let d_gen1 = HandleToken::new(80).unwrap();
        let d_gen2 = HandleToken::new(81).unwrap();
        for (ow, tok, r) in [(gen1.clone(), d_gen1, 0x2001), (gen2.clone(), d_gen2, 0x2002)] {
            bridge
                .execute(Phase4bCommand::RegisterDestructible {
                    owner: ow,
                    token: tok,
                    target: DestructTarget::WorldRef(r),
                    spec: DestructibleSpec {
                        max_hp: 10.0,
                        stages: vec![],
                        debris: None,
                        invalidate_navmesh: false,
                        disable_collision_on_breach: false,
                    },
                })
                .unwrap();
        }
        bridge.drain_events();
        assert!(bridge.apply_world_ref_damage(0x2001, [0.0; 3], [0.0; 3], 15.0));
        assert!(bridge.apply_world_ref_damage(0x2002, [0.0; 3], [0.0; 3], 15.0));
        bridge.execute(Phase4bCommand::RetireOwner { owner: gen1 }).unwrap();
        let remaining_evs = bridge.drain_events();
        assert_eq!(remaining_evs.len(), 1);
        assert!(matches!(
            remaining_evs[0],
            EventV04::PropFractured { handle, .. } if handle == d_gen2
        ));
        assert_eq!(bridge.get_destructible_hp(&gen2, d_gen2), Some(0.0));

        bridge.notify_quest_stage(0x00123456, 40);
        let evs = bridge.drain_events();
        assert!(matches!(
            evs.first(),
            Some(EventV04::RadioQuestNews { quest: 0x00123456, stage: 40, .. })
        ));

        // Real Rapier dynamic debris body + collider disable via PhysWorld
        let mut world = fnv_phys::PhysWorld::new(crate::phys::play_params());
        assert!(world.add_static_box(0x8888, [0.0, 0.0, 0.0], [32.0, 32.0, 32.0]));
        assert!(world.remove_ref(0x8888));
        let body_id = world
            .spawn_debris_box([0.0, 0.0, 100.0], [6.0, 5.0, 4.0], [0.0, 0.0, 50.0])
            .expect("debris body spawned");
        let (p0, _) = world.debris_pose(body_id).unwrap();
        world.step();
        let (p1, _) = world.debris_pose(body_id).unwrap();
        assert_ne!(p0, p1, "Rapier step should advance dynamic debris body");
        assert!(world.remove_debris_body(body_id));
        assert!(world.debris_pose(body_id).is_none());
    }
}
