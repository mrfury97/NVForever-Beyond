//! Live engine bridge for Code Mods 0.4 Cut 4C (`world-builder-v04`,
//! `vfx-render-v04`, `anim-ik-v04`, and `dialogue-v04`).
//!
//! Strictly separates individual `ReleaseHandles` from full `RetireOwner`
//! (filtering by both `owner.mod_id` and `owner.generation`), deduplicates
//! engine teardown ops, and purges pending queues before early returns.

use bevy::prelude::Resource;
use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken, OwnedResource};
use fnv_codemod::phase2a::Rgb;
use fnv_codemod::phase4b::{DialogueCloseReason, EventV04};
use fnv_codemod::phase4c_world::{
    heightfield_shared_edge_compatible, CellDefSpec, DialogueSceneSpec, DialogueStageSpec,
    HeightfieldSpec, LightingVolumeSpec, Phase4cWorldCommand, Phase4cWorldHost,
    Phase4cWorldResult, PlaceKey, ReflectionProbeSpec, RigProxySpec, StaticBatchSpec,
    StaticChunkSpec, TextureCaps, WorldspaceSpec, MAX_RIG_PROXIES_PER_RIG,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Per-mod collision memory budget for tiled heightfields (32 MiB).
pub const MAX_HEIGHTFIELD_COLLISION_BYTES_PER_MOD: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct WorldspaceRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: WorldspaceSpec,
}

#[derive(Clone, Debug)]
pub struct CellDefRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: CellDefSpec,
}

#[derive(Clone, Debug)]
pub struct StaticChunkRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: StaticChunkSpec,
}

#[derive(Clone, Debug)]
pub struct HeightfieldRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: HeightfieldSpec,
    pub collision_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct LightingVolumeRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: LightingVolumeSpec,
}

#[derive(Clone, Debug)]
pub struct StaticBatchRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: StaticBatchSpec,
}

#[derive(Clone, Debug)]
pub struct ReflectionProbeRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: ReflectionProbeSpec,
}

#[derive(Clone, Debug)]
pub struct RigProxyRecord {
    pub owner: OwnerScope,
    pub rig: HandleToken,
    pub token: HandleToken,
    pub spec: RigProxySpec,
    /// Live world-space center synced each frame from the rig's joint transform.
    pub world_center: [f32; 3],
    pub current_hp: f32,
}

#[derive(Clone, Debug)]
pub struct ActiveDialogueSceneRecord {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub spec: DialogueSceneSpec,
    pub stage_revision: u64,
}

/// Blended lighting/fog/probe override evaluated from active `LightingVolumeSpec`s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlendedLightingOverride {
    pub weight: f32,
    pub ambient_color: Option<Rgb>,
    pub ambient_intensity: Option<f32>,
    pub fog_color: Option<Rgb>,
    pub fog_near: Option<f32>,
    pub fog_far: Option<f32>,
    pub probe_tint: Option<Rgb>,
    pub probe_intensity: Option<f32>,
}

/// Blended reflection-probe override evaluated for `reflection_sky.rs`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlendedReflectionProbe {
    pub weight: f32,
    pub sky_tint: Rgb,
    pub ground_tint: Rgb,
    pub intensity: f32,
}

/// Optional voice lip-sync cue requested when a `dialogue-v04` stage opens/updates.
/// Tagged with `(scene, owner_mod_id, owner_gen)` so closing the scene or retiring
/// the owner purges queued cues before they can reach `Phase2cBridge`.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogueVoiceCue {
    pub scene: HandleToken,
    pub owner_mod_id: String,
    pub owner_gen: InstanceGeneration,
    pub actor: u32,
    pub text: String,
    pub voice_asset: String,
    pub duration_secs: f32,
}

/// Queued ops consumed by `engine/nvforever/src/codemod_world_builder.rs`.
#[derive(Clone, Debug)]
pub enum WorldV04EngineOp {
    UpsertStaticChunk {
        owner: OwnerScope,
        token: HandleToken,
        spec: StaticChunkSpec,
    },
    RemoveStaticChunk {
        token: HandleToken,
    },
    UpsertHeightfield {
        owner: OwnerScope,
        token: HandleToken,
        spec: HeightfieldSpec,
    },
    RemoveHeightfield {
        token: HandleToken,
    },
    SpawnStaticBatch {
        owner: OwnerScope,
        token: HandleToken,
        spec: StaticBatchSpec,
    },
    RemoveStaticBatch {
        token: HandleToken,
    },
    RetireOwner {
        mod_id: String,
        owner_gen: InstanceGeneration,
    },
}

/// Queued ops consumed by `engine/nvforever/src/codemod_anim_ik.rs`.
#[derive(Clone, Debug)]
pub enum AnimV04EngineOp {
    MoveRigToNavmesh {
        owner: OwnerScope,
        rig: HandleToken,
        goal: [f32; 3],
        speed: f32,
        max_replans: u32,
    },
    StopRigLocomotion {
        owner: OwnerScope,
        rig: HandleToken,
    },
    AttachRigProxy {
        owner: OwnerScope,
        rig: HandleToken,
        token: HandleToken,
        spec: RigProxySpec,
    },
    RemoveRigProxy {
        token: HandleToken,
    },
    RemoveRig {
        rig: HandleToken,
    },
    RetireOwner {
        mod_id: String,
        owner_gen: InstanceGeneration,
    },
}

#[derive(Default)]
struct Phase4cWorldState {
    worldspaces: BTreeMap<HandleToken, WorldspaceRecord>,
    cells: BTreeMap<HandleToken, CellDefRecord>,
    cell_aliases: BTreeMap<(String, String, String), String>,
    static_chunks: BTreeMap<HandleToken, StaticChunkRecord>,
    heightfields: BTreeMap<HandleToken, HeightfieldRecord>,
    heightfield_collision_bytes_by_mod: BTreeMap<String, usize>,
    lighting_volumes: BTreeMap<HandleToken, LightingVolumeRecord>,
    static_batches: BTreeMap<HandleToken, StaticBatchRecord>,
    reflection_probes: BTreeMap<HandleToken, ReflectionProbeRecord>,
    rig_proxies: BTreeMap<HandleToken, RigProxyRecord>,
    dialogue_scenes: BTreeMap<HandleToken, ActiveDialogueSceneRecord>,
    dialogue_order: VecDeque<HandleToken>,

    current_place: PlaceKey,
    /// Save-restored or co-op-synced authoritative `PlaceKey` pinned until a
    /// genuine subsequent engine location transition occurs.
    authoritative_place: Option<PlaceKey>,
    texture_caps: TextureCaps,
    world_ops: VecDeque<WorldV04EngineOp>,
    anim_ops: VecDeque<AnimV04EngineOp>,
    voice_cues: VecDeque<DialogueVoiceCue>,
    events: VecDeque<EventV04>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    dialogue_revision: u64,
}

impl Phase4cWorldState {
    fn queue_voice_cue_if_any(
        &mut self,
        scene: HandleToken,
        owner: &OwnerScope,
        stage: &DialogueStageSpec,
    ) {
        if let Some(asset) = &stage.voice_asset {
            let text = stage.lines.join(" ");
            let duration = stage
                .voice_duration_secs
                .unwrap_or_else(|| ((text.len() as f32) * 0.055).clamp(1.5, 12.0));
            self.voice_cues.push_back(DialogueVoiceCue {
                scene,
                owner_mod_id: owner.mod_id.to_string(),
                owner_gen: owner.generation,
                actor: stage.voice_actor.unwrap_or(0),
                text,
                voice_asset: asset.clone(),
                duration_secs: duration,
            });
        }
    }

    fn remove_static_chunk_token(&mut self, token: HandleToken) {
        if self.static_chunks.remove(&token).is_some() {
            self.world_ops
                .retain(|op| !matches!(op, WorldV04EngineOp::UpsertStaticChunk { token: t, .. } if *t == token));
            if !self
                .world_ops
                .iter()
                .any(|op| matches!(op, WorldV04EngineOp::RemoveStaticChunk { token: t } if *t == token))
            {
                self.world_ops
                    .push_back(WorldV04EngineOp::RemoveStaticChunk { token });
            }
        }
    }

    fn remove_heightfield_token(&mut self, token: HandleToken) {
        if let Some(rec) = self.heightfields.remove(&token) {
            if rec.collision_bytes > 0 {
                if let Some(used) = self
                    .heightfield_collision_bytes_by_mod
                    .get_mut(rec.owner.mod_id.as_ref())
                {
                    *used = used.saturating_sub(rec.collision_bytes);
                }
            }
            self.world_ops
                .retain(|op| !matches!(op, WorldV04EngineOp::UpsertHeightfield { token: t, .. } if *t == token));
            if !self
                .world_ops
                .iter()
                .any(|op| matches!(op, WorldV04EngineOp::RemoveHeightfield { token: t } if *t == token))
            {
                self.world_ops
                    .push_back(WorldV04EngineOp::RemoveHeightfield { token });
            }
        }
    }

    fn remove_static_batch_token(&mut self, token: HandleToken) {
        if self.static_batches.remove(&token).is_some() {
            self.world_ops
                .retain(|op| !matches!(op, WorldV04EngineOp::SpawnStaticBatch { token: t, .. } if *t == token));
            if !self
                .world_ops
                .iter()
                .any(|op| matches!(op, WorldV04EngineOp::RemoveStaticBatch { token: t } if *t == token))
            {
                self.world_ops
                    .push_back(WorldV04EngineOp::RemoveStaticBatch { token });
            }
        }
    }

    fn remove_rig_proxy_token(&mut self, token: HandleToken) {
        if self.rig_proxies.remove(&token).is_some() {
            self.anim_ops
                .retain(|op| !matches!(op, AnimV04EngineOp::AttachRigProxy { token: t, .. } if *t == token));
            if !self
                .anim_ops
                .iter()
                .any(|op| matches!(op, AnimV04EngineOp::RemoveRigProxy { token: t } if *t == token))
            {
                self.anim_ops
                    .push_back(AnimV04EngineOp::RemoveRigProxy { token });
            }
        }
    }

    fn remove_rig_token(&mut self, rig: HandleToken) {
        let proxy_tokens: Vec<HandleToken> = self
            .rig_proxies
            .iter()
            .filter_map(|(&t, rec)| (rec.rig == rig).then_some(t))
            .collect();
        for pt in proxy_tokens {
            self.remove_rig_proxy_token(pt);
        }
        self.anim_ops.retain(|op| {
            !matches!(
                op,
                AnimV04EngineOp::MoveRigToNavmesh { rig: r, .. }
                    | AnimV04EngineOp::StopRigLocomotion { rig: r, .. }
                    if *r == rig
            )
        });
        if !self
            .anim_ops
            .iter()
            .any(|op| matches!(op, AnimV04EngineOp::RemoveRig { rig: r } if *r == rig))
        {
            self.anim_ops.push_back(AnimV04EngineOp::RemoveRig { rig });
        }
    }

    fn close_dialogue_scene_inner(&mut self, scene: HandleToken, reason: DialogueCloseReason) -> bool {
        let Some(rec) = self.dialogue_scenes.remove(&scene) else {
            return false;
        };
        self.dialogue_order.retain(|&t| t != scene);
        // Purge any queued voice cues for this scene so closed scenes never speak later.
        self.voice_cues.retain(|c| c.scene != scene);
        self.dialogue_revision = self.dialogue_revision.wrapping_add(1);
        // Reconcile automatically closed scenes (Esc / closing choice / interrupted)
        // with the runtime's OwnedHandleRegistry exactly once so quota never leaks.
        if !matches!(
            reason,
            DialogueCloseReason::ModClosed | DialogueCloseReason::OwnerRetired
        ) && !self
            .finished_handles
            .iter()
            .any(|(o, t)| o == &rec.owner && *t == scene)
        {
            self.finished_handles.push((rec.owner.clone(), scene));
        }
        self.events.push_back(EventV04::DialogueClosed {
            owner_mod_id: rec.owner.mod_id.to_string(),
            scene,
            reason,
        });
        true
    }

    fn release_handles(&mut self, owner: &OwnerScope, handles: &[(HandleToken, OwnedResource)]) {
        let mut seen = BTreeSet::new();
        for &(token, res) in handles {
            if !seen.insert(token) {
                continue;
            }
            match res.kind {
                HandleKind::Worldspace => {
                    if self.worldspaces.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.worldspaces.remove(&token);
                    }
                }
                HandleKind::WorldCell => {
                    if self.cells.get(&token).is_some_and(|r| &r.owner == owner) {
                        if let Some(rec) = self.cells.remove(&token) {
                            for alias in &rec.spec.aliases {
                                self.cell_aliases.remove(&(
                                    rec.owner.mod_id.to_string(),
                                    rec.spec.world_key.clone(),
                                    alias.clone(),
                                ));
                            }
                        }
                    }
                }
                HandleKind::StaticChunk => {
                    if self.static_chunks.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.remove_static_chunk_token(token);
                    }
                }
                HandleKind::Heightfield => {
                    if self.heightfields.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.remove_heightfield_token(token);
                    }
                }
                HandleKind::LightingVolume => {
                    if self.lighting_volumes.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.lighting_volumes.remove(&token);
                    }
                }
                HandleKind::StaticBatch => {
                    if self.static_batches.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.remove_static_batch_token(token);
                    }
                }
                HandleKind::ReflectionProbe => {
                    if self.reflection_probes.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.reflection_probes.remove(&token);
                    }
                }
                HandleKind::RigHitProxy => {
                    if self.rig_proxies.get(&token).is_some_and(|r| &r.owner == owner) {
                        self.remove_rig_proxy_token(token);
                    }
                }
                HandleKind::SkinnedRig => {
                    self.remove_rig_token(token);
                }
                HandleKind::DialogueScene
                    if self.dialogue_scenes.get(&token).is_some_and(|r| &r.owner == owner) =>
                {
                    self.close_dialogue_scene_inner(token, DialogueCloseReason::ModClosed);
                }
                _ => {}
            }
        }
    }

    fn retire_owner(&mut self, owner: &OwnerScope) {
        let same_owner = |o: &OwnerScope| o.mod_id == owner.mod_id && o.generation == owner.generation;

        // Purge pending world/anim ops for this exact (mod_id, generation) BEFORE emitting RetireOwner.
        self.world_ops.retain(|op| match op {
            WorldV04EngineOp::UpsertStaticChunk { owner: o, .. }
            | WorldV04EngineOp::UpsertHeightfield { owner: o, .. }
            | WorldV04EngineOp::SpawnStaticBatch { owner: o, .. } => !same_owner(o),
            _ => true,
        });
        self.anim_ops.retain(|op| match op {
            AnimV04EngineOp::MoveRigToNavmesh { owner: o, .. }
            | AnimV04EngineOp::StopRigLocomotion { owner: o, .. }
            | AnimV04EngineOp::AttachRigProxy { owner: o, .. } => !same_owner(o),
            _ => true,
        });

        self.worldspaces.retain(|_, r| !same_owner(&r.owner));
        let removed_cells: Vec<HandleToken> = self
            .cells
            .iter()
            .filter_map(|(&t, r)| same_owner(&r.owner).then_some(t))
            .collect();
        for t in removed_cells {
            if let Some(rec) = self.cells.remove(&t) {
                for alias in &rec.spec.aliases {
                    self.cell_aliases.remove(&(
                        rec.owner.mod_id.to_string(),
                        rec.spec.world_key.clone(),
                        alias.clone(),
                    ));
                }
            }
        }
        let chunk_tokens: Vec<HandleToken> = self
            .static_chunks
            .iter()
            .filter_map(|(&t, r)| same_owner(&r.owner).then_some(t))
            .collect();
        for t in chunk_tokens {
            self.static_chunks.remove(&t);
        }
        let hf_tokens: Vec<HandleToken> = self
            .heightfields
            .iter()
            .filter_map(|(&t, r)| same_owner(&r.owner).then_some(t))
            .collect();
        for t in hf_tokens {
            if let Some(rec) = self.heightfields.remove(&t) {
                if rec.collision_bytes > 0 {
                    if let Some(used) = self
                        .heightfield_collision_bytes_by_mod
                        .get_mut(rec.owner.mod_id.as_ref())
                    {
                        *used = used.saturating_sub(rec.collision_bytes);
                    }
                }
            }
        }
        self.lighting_volumes.retain(|_, r| !same_owner(&r.owner));
        self.static_batches.retain(|_, r| !same_owner(&r.owner));
        self.reflection_probes.retain(|_, r| !same_owner(&r.owner));
        self.rig_proxies.retain(|_, r| !same_owner(&r.owner));

        let scene_tokens: Vec<HandleToken> = self
            .dialogue_scenes
            .iter()
            .filter_map(|(&t, r)| same_owner(&r.owner).then_some(t))
            .collect();
        for t in scene_tokens {
            self.close_dialogue_scene_inner(t, DialogueCloseReason::OwnerRetired);
        }
        // Also purge any residual queued voice cues belonging to this (mod_id, generation).
        self.voice_cues.retain(|c| {
            !(c.owner_mod_id.as_str() == owner.mod_id.as_ref() && c.owner_gen == owner.generation)
        });
        self.finished_handles.retain(|(o, _)| !same_owner(o));

        if !self.world_ops.iter().any(|op| {
            matches!(
                op,
                WorldV04EngineOp::RetireOwner { mod_id, owner_gen }
                    if mod_id.as_str() == owner.mod_id.as_ref() && *owner_gen == owner.generation
            )
        }) {
            self.world_ops.push_back(WorldV04EngineOp::RetireOwner {
                mod_id: owner.mod_id.to_string(),
                owner_gen: owner.generation,
            });
        }
        if !self.anim_ops.iter().any(|op| {
            matches!(
                op,
                AnimV04EngineOp::RetireOwner { mod_id, owner_gen }
                    if mod_id.as_str() == owner.mod_id.as_ref() && *owner_gen == owner.generation
            )
        }) {
            self.anim_ops.push_back(AnimV04EngineOp::RetireOwner {
                mod_id: owner.mod_id.to_string(),
                owner_gen: owner.generation,
            });
        }
    }
}

/// Shared Bevy resource & `fnv_codemod::phase4c_world::Phase4cWorldHost` bridge.
#[derive(Resource, Clone, Default)]
pub struct Phase4cWorldBridge {
    inner: Arc<Mutex<Phase4cWorldState>>,
}

impl Phase4cWorldBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Phase4cWorldState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_current_place(&self, place: PlaceKey) {
        self.lock().current_place = place;
    }

    /// Pin an authoritative `PlaceKey` (e.g. from save restore)
    /// so subsequent ticks do not overwrite it with local vanilla location derivation.
    pub fn set_authoritative_place(&self, mut place: PlaceKey) {
        let mut state = self.lock();
        if let Some(canonical) = state.cell_aliases.get(&(
            place.mod_id.clone(),
            place.world_key.clone(),
            place.cell_key.clone(),
        )) {
            place.cell_key = canonical.clone();
        }
        state.current_place = place.clone();
        state.authoritative_place = Some(place);
    }

    pub fn has_authoritative_place(&self) -> bool {
        self.lock().authoritative_place.is_some()
    }

    pub fn clear_authoritative_place(&self) {
        self.lock().authoritative_place = None;
    }

    pub fn update_place_chunk_key(&self, chunk_key: Option<String>) {
        let mut state = self.lock();
        state.current_place.chunk_key = chunk_key.clone();
        if let Some(auth) = state.authoritative_place.as_mut() {
            auth.chunk_key = chunk_key;
        }
    }

    /// Resolve a `PlaceKey` derived from engine `Location` / `Phase3bBridge` through
    /// registered v04 `DefineWorldspace` and `DefineCell` definitions (including aliases),
    /// strictly constrained to the matching worldspace and owner so identically named
    /// cells in different worlds never bleed across worldspaces.
    pub fn resolve_place_for_location(&self, fallback: &PlaceKey) -> PlaceKey {
        let state = self.lock();
        if let Some(auth) = &state.authoritative_place {
            let mut resolved = auth.clone();
            if let Some(canonical) = state.cell_aliases.get(&(
                resolved.mod_id.clone(),
                resolved.world_key.clone(),
                resolved.cell_key.clone(),
            )) {
                resolved.cell_key = canonical.clone();
            }
            return resolved;
        }

        // 1. Identify matching worldspace first, strictly respecting owner when non-vanilla.
        let matched_ws = state.worldspaces.values().find(|ws| {
            let owner_ok = fallback.mod_id == "vanilla"
                || ws.owner.mod_id.as_ref() == fallback.mod_id;
            if !owner_ok {
                return false;
            }
            ws.spec.key == fallback.world_key
                || ws
                    .spec
                    .parent_world_key
                    .as_deref()
                    .is_some_and(|p| p == fallback.world_key)
        });

        if let Some(ws) = matched_ws {
            let ws_mod = ws.owner.mod_id.as_ref();
            let ws_key = ws.spec.key.as_str();
            // Constrain cell/alias lookup strictly to (ws_mod, ws_key).
            if let Some(cell) = state.cells.values().find(|rec| {
                rec.owner.mod_id.as_ref() == ws_mod
                    && rec.spec.world_key == ws_key
                    && (rec.spec.key == fallback.cell_key
                        || rec.spec.aliases.iter().any(|a| a == &fallback.cell_key))
            }) {
                return PlaceKey {
                    mod_id: ws_mod.to_owned(),
                    world_key: ws_key.to_owned(),
                    cell_key: cell.spec.key.clone(),
                    chunk_key: fallback.chunk_key.clone(),
                };
            }
            let default_cell = ws
                .spec
                .default_cell_key
                .clone()
                .unwrap_or_else(|| fallback.cell_key.clone());
            let canonical = state
                .cell_aliases
                .get(&(ws_mod.to_owned(), ws_key.to_owned(), default_cell.clone()))
                .cloned()
                .unwrap_or(default_cell);
            return PlaceKey {
                mod_id: ws_mod.to_owned(),
                world_key: ws_key.to_owned(),
                cell_key: canonical,
                chunk_key: fallback.chunk_key.clone(),
            };
        }

        // 2. Without a worldspace definition, require BOTH exact owner AND exact world_key
        //    (never allow vanilla fallback to match an arbitrary mod's cell across worlds).
        if fallback.mod_id != "vanilla" {
            if let Some(cell) = state.cells.values().find(|rec| {
                rec.owner.mod_id.as_ref() == fallback.mod_id
                    && rec.spec.world_key == fallback.world_key
                    && (rec.spec.key == fallback.cell_key
                        || rec.spec.aliases.iter().any(|a| a == &fallback.cell_key))
            }) {
                return PlaceKey {
                    mod_id: cell.owner.mod_id.to_string(),
                    world_key: cell.spec.world_key.clone(),
                    cell_key: cell.spec.key.clone(),
                    chunk_key: fallback.chunk_key.clone(),
                };
            }
        }

        fallback.clone()
    }

    /// Return whether a static chunk belonging to `(owner_mod, world_key, cell_key)`
    /// belongs to the currently active `PlaceKey` (resolving cell aliases).
    pub fn chunk_matches_active_place(
        &self,
        owner_mod: &str,
        world_key: &str,
        cell_key: &str,
    ) -> bool {
        let state = self.lock();
        let active = &state.current_place;
        if active.world_key.is_empty() {
            return false;
        }
        if active.mod_id != "vanilla" && active.mod_id != owner_mod {
            return false;
        }
        if active.world_key != world_key {
            return false;
        }
        if active.cell_key.is_empty() || active.cell_key == "exterior" {
            return true;
        }
        let canonical_chunk_cell = state
            .cell_aliases
            .get(&(
                owner_mod.to_owned(),
                world_key.to_owned(),
                cell_key.to_owned(),
            ))
            .map(String::as_str)
            .unwrap_or(cell_key);
        let canonical_active_cell = state
            .cell_aliases
            .get(&(
                active.mod_id.clone(),
                active.world_key.clone(),
                active.cell_key.clone(),
            ))
            .map(String::as_str)
            .unwrap_or(active.cell_key.as_str());
        canonical_chunk_cell == canonical_active_cell
    }

    pub fn current_place_snapshot(&self) -> PlaceKey {
        self.lock().current_place.clone()
    }

    /// Encode current persistent `PlaceKey` (`v1`) for save/co-op persistence.
    pub fn encode_place_state_v1(&self) -> Vec<u8> {
        self.lock().current_place.encode_v1()
    }

    /// Restore a versioned `PlaceKey` (`v1`) from save/co-op payload, resolving
    /// registered cell aliases if the cell was renamed, and pinning it as the
    /// authoritative active place until the next genuine location transition.
    pub fn restore_place_state_v1(&self, bytes: &[u8]) -> Result<PlaceKey, String> {
        let mut key = PlaceKey::decode_v1(bytes)?;
        let mut state = self.lock();
        if let Some(canonical) = state.cell_aliases.get(&(
            key.mod_id.clone(),
            key.world_key.clone(),
            key.cell_key.clone(),
        )) {
            key.cell_key = canonical.clone();
        }
        state.current_place = key.clone();
        state.authoritative_place = Some(key.clone());
        Ok(key)
    }

    pub fn resolve_cell_alias(&self, mod_id: &str, world_key: &str, key_or_alias: &str) -> String {
        let state = self.lock();
        state
            .cell_aliases
            .get(&(
                mod_id.to_owned(),
                world_key.to_owned(),
                key_or_alias.to_owned(),
            ))
            .cloned()
            .unwrap_or_else(|| key_or_alias.to_owned())
    }

    pub fn set_texture_capabilities(&self, caps: TextureCaps) {
        self.lock().texture_caps = caps;
    }

    pub fn texture_capabilities_snapshot(&self) -> TextureCaps {
        self.lock().texture_caps
    }

    pub fn drain_world_ops(&self) -> Vec<WorldV04EngineOp> {
        self.lock().world_ops.drain(..).collect()
    }

    pub fn drain_anim_ops(&self) -> Vec<AnimV04EngineOp> {
        self.lock().anim_ops.drain(..).collect()
    }

    pub fn drain_voice_cues(&self) -> Vec<DialogueVoiceCue> {
        self.lock().voice_cues.drain(..).collect()
    }

    pub fn drain_v04_events(&self) -> Vec<EventV04> {
        self.lock().events.drain(..).collect()
    }

    pub fn active_static_chunks(&self) -> Vec<StaticChunkRecord> {
        self.lock().static_chunks.values().cloned().collect()
    }

    /// Evaluate blended `LightingVolumeSpec` override at `pos` (game space).
    /// Higher `priority` volumes blend on top of lower `priority` volumes using
    /// smoothstep feather weights.
    pub fn sample_lighting_override(&self, pos: [f32; 3]) -> Option<BlendedLightingOverride> {
        let state = self.lock();
        let mut active: Vec<(i32, &str, f32, &LightingVolumeSpec)> = state
            .lighting_volumes
            .values()
            .filter_map(|rec| {
                let w = rec.spec.weight_at(pos);
                (w > 1e-4).then_some((rec.spec.priority, rec.spec.key.as_str(), w, &rec.spec))
            })
            .collect();
        if active.is_empty() {
            return None;
        }
        active.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        let mut out = BlendedLightingOverride::default();
        for (_, _, w, spec) in active {
            out.weight = out.weight.max(w);
            if let Some(c) = spec.ambient_color {
                out.ambient_color = Some(match out.ambient_color {
                    Some(prev) => lerp_rgb(prev, c, w),
                    None => c,
                });
            }
            if let Some(v) = spec.ambient_intensity {
                out.ambient_intensity = Some(match out.ambient_intensity {
                    Some(prev) => prev + (v - prev) * w,
                    None => v,
                });
            }
            if let Some(c) = spec.fog_color {
                out.fog_color = Some(match out.fog_color {
                    Some(prev) => lerp_rgb(prev, c, w),
                    None => c,
                });
            }
            if let Some(v) = spec.fog_near {
                out.fog_near = Some(match out.fog_near {
                    Some(prev) => prev + (v - prev) * w,
                    None => v,
                });
            }
            if let Some(v) = spec.fog_far {
                out.fog_far = Some(match out.fog_far {
                    Some(prev) => prev + (v - prev) * w,
                    None => v,
                });
            }
            if let Some(c) = spec.probe_tint {
                out.probe_tint = Some(match out.probe_tint {
                    Some(prev) => lerp_rgb(prev, c, w),
                    None => c,
                });
            }
            if let Some(v) = spec.probe_intensity {
                out.probe_intensity = Some(match out.probe_intensity {
                    Some(prev) => prev + (v - prev) * w,
                    None => v,
                });
            }
        }
        Some(out)
    }

    /// Evaluate blended `ReflectionProbeSpec` override at `pos` (game space) for
    /// `engine/nvforever/src/reflection_sky.rs`.
    pub fn sample_reflection_probe(&self, pos: [f32; 3]) -> Option<BlendedReflectionProbe> {
        let state = self.lock();
        let mut active: Vec<(i32, &str, f32, &ReflectionProbeSpec)> = state
            .reflection_probes
            .values()
            .filter_map(|rec| {
                let w = rec.spec.weight_at(pos);
                (w > 1e-4).then_some((rec.spec.priority, rec.spec.key.as_str(), w, &rec.spec))
            })
            .collect();
        if active.is_empty() {
            return None;
        }
        active.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        let mut sky = Rgb { r: 1.0, g: 1.0, b: 1.0 };
        let mut ground = Rgb { r: 1.0, g: 1.0, b: 1.0 };
        let mut intensity = 1.0f32;
        let mut max_w = 0.0f32;
        let mut first = true;
        for (_, _, w, spec) in active {
            max_w = max_w.max(w);
            if first {
                sky = spec.sky_tint;
                ground = spec.ground_tint;
                intensity = spec.intensity;
                first = false;
            } else {
                sky = lerp_rgb(sky, spec.sky_tint, w);
                ground = lerp_rgb(ground, spec.ground_tint, w);
                intensity += (spec.intensity - intensity) * w;
            }
        }
        Some(BlendedReflectionProbe {
            weight: max_w,
            sky_tint: sky,
            ground_tint: ground,
            intensity,
        })
    }

    /// Update a live joint-bound rig proxy's world position (called each frame by `codemod_anim_ik`).
    pub fn update_rig_proxy_world_center(&self, token: HandleToken, world_center: [f32; 3]) {
        if let Some(rec) = self.lock().rig_proxies.get_mut(&token) {
            rec.world_center = world_center;
        }
    }

    /// Apply projectile/combat hit damage against a rig hit proxy if `hit_point` falls inside it.
    /// Returns `Some((scaled_damage, part_id))` when a proxy was hit.
    pub fn apply_hit_to_rig_proxy(
        &self,
        hit_point: [f32; 3],
        base_damage: f32,
    ) -> Option<(f32, String)> {
        let mut state = self.lock();
        let mut best: Option<(HandleToken, f32)> = None;
        for (&token, rec) in &state.rig_proxies {
            if rec.current_hp <= 0.0 {
                continue;
            }
            let dx = hit_point[0] - rec.world_center[0];
            let dy = hit_point[1] - rec.world_center[1];
            let dz = hit_point[2] - rec.world_center[2];
            let hit = match rec.spec.shape {
                fnv_codemod::phase4c_world::ProxyShape::BoxShape => {
                    dx.abs() <= rec.spec.half_extents[0]
                        && dy.abs() <= rec.spec.half_extents[1]
                        && dz.abs() <= rec.spec.half_extents[2]
                }
                fnv_codemod::phase4c_world::ProxyShape::CapsuleShape => {
                    let clamped_z = dz.clamp(-rec.spec.half_height, rec.spec.half_height);
                    let rz = dz - clamped_z;
                    dx * dx + dy * dy + rz * rz <= rec.spec.radius * rec.spec.radius
                }
            };
            if hit {
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if best.is_none_or(|(_, b_dist)| dist_sq < b_dist) {
                    best = Some((token, dist_sq));
                }
            }
        }
        let (token, _) = best?;
        let rec = state.rig_proxies.get_mut(&token)?;
        let scaled = (base_damage * rec.spec.damage_mult).max(0.0);
        rec.current_hp = (rec.current_hp - scaled).max(0.0);
        Some((scaled, rec.spec.part_id.clone()))
    }

    pub fn active_dialogue_scene(&self) -> Option<ActiveDialogueSceneRecord> {
        let state = self.lock();
        let top = *state.dialogue_order.back()?;
        state.dialogue_scenes.get(&top).cloned()
    }

    pub fn dialogue_revision(&self) -> u64 {
        self.lock().dialogue_revision
    }

    pub fn has_modal_dialogue_open(&self) -> bool {
        let state = self.lock();
        state
            .dialogue_order
            .back()
            .and_then(|t| state.dialogue_scenes.get(t))
            .is_some_and(|s| s.spec.modal_input)
    }

    pub fn select_dialogue_choice(&self, scene: HandleToken, choice_id: &str) -> bool {
        let mut state = self.lock();
        let Some(rec) = state.dialogue_scenes.get(&scene) else {
            return false;
        };
        let Some(choice) = rec.spec.stage.choices.iter().find(|c| c.id == choice_id && c.enabled)
        else {
            return false;
        };
        let closes = choice.closes_scene;
        let owner_mod_id = rec.owner.mod_id.to_string();
        state.events.push_back(EventV04::DialogueChoice {
            owner_mod_id,
            scene,
            choice_id: choice_id.to_owned(),
        });
        if closes {
            state.close_dialogue_scene_inner(scene, DialogueCloseReason::ChoiceClosed);
        }
        true
    }

    pub fn close_dialogue_scene_with_reason(
        &self,
        scene: HandleToken,
        reason: DialogueCloseReason,
    ) -> bool {
        self.lock().close_dialogue_scene_inner(scene, reason)
    }
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    Rgb {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
    }
}

impl Phase4cWorldHost for Phase4cWorldBridge {
    fn execute(&self, cmd: Phase4cWorldCommand) -> Result<Phase4cWorldResult, String> {
        let mut state = self.lock();
        match cmd {
            Phase4cWorldCommand::DefineWorldspace { owner, token, spec } => {
                state
                    .worldspaces
                    .insert(token, WorldspaceRecord { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::DefineCell { owner, token, spec } => {
                for alias in &spec.aliases {
                    state.cell_aliases.insert(
                        (owner.mod_id.to_string(), spec.world_key.clone(), alias.clone()),
                        spec.key.clone(),
                    );
                }
                state
                    .cells
                    .insert(token, CellDefRecord { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::RegisterStaticChunk { owner, token, spec } => {
                state.static_chunks.insert(
                    token,
                    StaticChunkRecord {
                        owner: owner.clone(),
                        token,
                        spec: spec.clone(),
                    },
                );
                state
                    .world_ops
                    .push_back(WorldV04EngineOp::UpsertStaticChunk { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::RegisterHeightfield { owner, token, spec } => {
                for existing in state.heightfields.values() {
                    if existing.owner.mod_id == owner.mod_id {
                        heightfield_shared_edge_compatible(&existing.spec, &spec)?;
                    }
                }
                let collision_bytes = if spec.register_collision {
                    spec.estimated_bytes()
                } else {
                    0
                };
                let used = state
                    .heightfield_collision_bytes_by_mod
                    .get(owner.mod_id.as_ref())
                    .copied()
                    .unwrap_or(0);
                if used.saturating_add(collision_bytes) > MAX_HEIGHTFIELD_COLLISION_BYTES_PER_MOD {
                    return Err(format!(
                        "heightfield collision budget exceeded for mod '{}' (max {} MiB)",
                        owner.mod_id,
                        MAX_HEIGHTFIELD_COLLISION_BYTES_PER_MOD / (1024 * 1024)
                    ));
                }
                if collision_bytes > 0 {
                    *state
                        .heightfield_collision_bytes_by_mod
                        .entry(owner.mod_id.to_string())
                        .or_insert(0) += collision_bytes;
                }
                state.heightfields.insert(
                    token,
                    HeightfieldRecord {
                        owner: owner.clone(),
                        token,
                        spec: spec.clone(),
                        collision_bytes,
                    },
                );
                state
                    .world_ops
                    .push_back(WorldV04EngineOp::UpsertHeightfield { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::RegisterLightingVolume { owner, token, spec } => {
                state
                    .lighting_volumes
                    .insert(token, LightingVolumeRecord { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::SpawnStaticBatch { owner, token, spec } => {
                state.static_batches.insert(
                    token,
                    StaticBatchRecord {
                        owner: owner.clone(),
                        token,
                        spec: spec.clone(),
                    },
                );
                state
                    .world_ops
                    .push_back(WorldV04EngineOp::SpawnStaticBatch { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::RegisterReflectionProbe { owner, token, spec } => {
                state
                    .reflection_probes
                    .insert(token, ReflectionProbeRecord { owner, token, spec });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::MoveRigToNavmesh {
                owner,
                rig,
                goal,
                speed,
                max_replans,
            } => {
                state.anim_ops.push_back(AnimV04EngineOp::MoveRigToNavmesh {
                    owner,
                    rig,
                    goal,
                    speed,
                    max_replans,
                });
                Ok(Phase4cWorldResult::Bool(true))
            }
            Phase4cWorldCommand::StopRigLocomotion { owner, rig } => {
                state
                    .anim_ops
                    .push_back(AnimV04EngineOp::StopRigLocomotion { owner, rig });
                Ok(Phase4cWorldResult::Bool(true))
            }
            Phase4cWorldCommand::AttachRigProxy {
                owner,
                rig,
                token,
                spec,
            } => {
                let per_rig = state.rig_proxies.values().filter(|r| r.rig == rig).count();
                if per_rig >= MAX_RIG_PROXIES_PER_RIG {
                    return Err(format!(
                        "rig proxy quota exceeded (max {MAX_RIG_PROXIES_PER_RIG} per rig)"
                    ));
                }
                let max_hp = spec.max_hp;
                state.rig_proxies.insert(
                    token,
                    RigProxyRecord {
                        owner: owner.clone(),
                        rig,
                        token,
                        spec: spec.clone(),
                        world_center: [0.0; 3],
                        current_hp: max_hp,
                    },
                );
                state.anim_ops.push_back(AnimV04EngineOp::AttachRigProxy {
                    owner,
                    rig,
                    token,
                    spec,
                });
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::OpenDialogueScene { owner, token, spec } => {
                state.queue_voice_cue_if_any(token, &owner, &spec.stage);
                state.dialogue_revision = state.dialogue_revision.wrapping_add(1);
                let rev = state.dialogue_revision;
                state.dialogue_scenes.insert(
                    token,
                    ActiveDialogueSceneRecord {
                        owner,
                        token,
                        spec,
                        stage_revision: rev,
                    },
                );
                state.dialogue_order.push_back(token);
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::SetDialogueStage {
                owner,
                scene,
                stage,
            } => {
                let Some(rec) = state.dialogue_scenes.get(&scene) else {
                    return Ok(Phase4cWorldResult::Bool(false));
                };
                if rec.owner != owner {
                    return Ok(Phase4cWorldResult::Bool(false));
                }
                state.queue_voice_cue_if_any(scene, &owner, &stage);
                state.dialogue_revision = state.dialogue_revision.wrapping_add(1);
                let rev = state.dialogue_revision;
                if let Some(rec) = state.dialogue_scenes.get_mut(&scene) {
                    rec.spec.stage = stage;
                    rec.stage_revision = rev;
                }
                Ok(Phase4cWorldResult::Bool(true))
            }
            Phase4cWorldCommand::CloseDialogueScene { owner, scene } => {
                let owned = state
                    .dialogue_scenes
                    .get(&scene)
                    .is_some_and(|r| r.owner == owner);
                if !owned {
                    return Ok(Phase4cWorldResult::Bool(false));
                }
                Ok(Phase4cWorldResult::Bool(
                    state.close_dialogue_scene_inner(scene, DialogueCloseReason::ModClosed),
                ))
            }
            Phase4cWorldCommand::ReleaseHandles { owner, handles } => {
                state.release_handles(&owner, &handles);
                Ok(Phase4cWorldResult::Unit)
            }
            Phase4cWorldCommand::RetireOwner { owner } => {
                state.retire_owner(&owner);
                Ok(Phase4cWorldResult::Unit)
            }
        }
    }

    fn current_place(&self) -> PlaceKey {
        self.current_place_snapshot()
    }

    fn texture_capabilities(&self) -> TextureCaps {
        self.texture_capabilities_snapshot()
    }

    fn drain_events(&self) -> Vec<EventV04> {
        self.drain_v04_events()
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase4c_world::{
        DialogueChoiceSpec, DialogueLayout, LightingVolumeShape, ProxyShape,
    };

    fn owner(mod_id: &str, gen_n: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            mod_id,
            InstanceGeneration(gen_n),
            TierKind::Gameplay,
        )
    }

    fn tok(n: u64) -> HandleToken {
        HandleToken::new(n).unwrap()
    }

    #[test]
    fn retire_owner_filters_by_both_mod_id_and_generation_and_cleans_modal_dialogue() {
        let bridge = Phase4cWorldBridge::new();
        let o1 = owner("m", 1);
        let o2 = owner("m", 2);

        bridge
            .execute(Phase4cWorldCommand::OpenDialogueScene {
                owner: o1.clone(),
                token: tok(10),
                spec: DialogueSceneSpec {
                    key: "intro".into(),
                    stage: DialogueStageSpec {
                        speaker: "Doc".into(),
                        lines: vec!["Hello".into()],
                        layout: DialogueLayout::List,
                        choices: vec![DialogueChoiceSpec {
                            id: "bye".into(),
                            label: "Bye".into(),
                            enabled: true,
                            closes_scene: true,
                        }],
                        voice_asset: Some("audio/doc.ogg".into()),
                        voice_actor: Some(0x14),
                        voice_duration_secs: Some(2.0),
                    },
                    modal_input: true,
                    allow_escape: true,
                },
            })
            .unwrap();
        assert!(bridge.has_modal_dialogue_open());
        assert_eq!(bridge.drain_voice_cues().len(), 1);

        // Retiring generation 2 must NOT retire generation 1's scene!
        bridge
            .execute(Phase4cWorldCommand::RetireOwner { owner: o2 })
            .unwrap();
        assert!(bridge.has_modal_dialogue_open());

        // Retiring generation 1 closes the modal scene and emits OwnerRetired.
        bridge
            .execute(Phase4cWorldCommand::RetireOwner { owner: o1 })
            .unwrap();
        assert!(!bridge.has_modal_dialogue_open());
        let events = bridge.drain_v04_events();
        assert!(matches!(
            events.as_slice(),
            [EventV04::DialogueClosed {
                reason: DialogueCloseReason::OwnerRetired,
                ..
            }]
        ));
    }

    #[test]
    fn place_key_restore_resolves_registered_cell_aliases() {
        let bridge = Phase4cWorldBridge::new();
        let o = owner("frontier", 1);
        bridge
            .execute(Phase4cWorldCommand::DefineCell {
                owner: o,
                token: tok(1),
                spec: CellDefSpec {
                    world_key: "mojave_new".into(),
                    key: "vault_99_v2".into(),
                    aliases: vec!["vault_99_old".into()],
                    name: "Vault 99".into(),
                    grid_x: 0,
                    grid_y: 0,
                    is_interior: true,
                    spawn_pos: [0.0, 0.0, 0.0],
                    spawn_yaw_deg: 0.0,
                },
            })
            .unwrap();

        let old = PlaceKey {
            mod_id: "frontier".into(),
            world_key: "mojave_new".into(),
            cell_key: "vault_99_old".into(),
            chunk_key: Some("entry".into()),
        };
        let restored = bridge.restore_place_state_v1(&old.encode_v1()).unwrap();
        assert_eq!(restored.cell_key, "vault_99_v2");
        assert_eq!(bridge.current_place_snapshot(), restored);
    }

    #[test]
    fn rig_proxy_hit_scales_damage_and_respects_hp() {
        let bridge = Phase4cWorldBridge::new();
        let o = owner("boss", 1);
        bridge
            .execute(Phase4cWorldCommand::AttachRigProxy {
                owner: o,
                rig: tok(50),
                token: tok(51),
                spec: RigProxySpec {
                    part_id: "core".into(),
                    display_name: "Reactor Core".into(),
                    joint: "Spine".into(),
                    shape: ProxyShape::CapsuleShape,
                    local_offset: [0.0; 3],
                    half_extents: [0.0; 3],
                    radius: 20.0,
                    half_height: 10.0,
                    damage_mult: 2.5,
                    hit_chance_mod: 0.1,
                    max_hp: 100.0,
                    vats_part: true,
                },
            })
            .unwrap();
        bridge.update_rig_proxy_world_center(tok(51), [100.0, 200.0, 50.0]);
        let hit = bridge.apply_hit_to_rig_proxy([105.0, 200.0, 55.0], 20.0);
        assert_eq!(hit, Some((50.0, "core".into())));
        // Miss far away
        assert_eq!(bridge.apply_hit_to_rig_proxy([500.0, 200.0, 55.0], 20.0), None);
    }

    #[test]
    fn lighting_volume_and_reflection_probe_blending_respects_priority() {
        let bridge = Phase4cWorldBridge::new();
        let o = owner("env", 1);
        bridge
            .execute(Phase4cWorldCommand::RegisterLightingVolume {
                owner: o.clone(),
                token: tok(1),
                spec: LightingVolumeSpec {
                    key: "base".into(),
                    shape: LightingVolumeShape::BoxVolume,
                    center: [0.0, 0.0, 0.0],
                    half_extents: [100.0, 100.0, 100.0],
                    radius: 0.0,
                    priority: 1,
                    feather: 0.0,
                    ambient_color: Some(Rgb { r: 0.2, g: 0.2, b: 0.2 }),
                    ambient_intensity: Some(1.0),
                    fog_color: None,
                    fog_near: None,
                    fog_far: None,
                    probe_tint: None,
                    probe_intensity: None,
                },
            })
            .unwrap();
        bridge
            .execute(Phase4cWorldCommand::RegisterReflectionProbe {
                owner: o,
                token: tok(2),
                spec: ReflectionProbeSpec {
                    key: "lab".into(),
                    center: [0.0, 0.0, 0.0],
                    half_extents: [50.0, 50.0, 50.0],
                    priority: 5,
                    feather: 0.0,
                    sky_tint: Rgb { r: 0.4, g: 0.8, b: 1.0 },
                    ground_tint: Rgb { r: 0.1, g: 0.2, b: 0.3 },
                    intensity: 1.5,
                },
            })
            .unwrap();
        let l = bridge.sample_lighting_override([0.0, 0.0, 0.0]).unwrap();
        assert_eq!(l.ambient_intensity, Some(1.0));
        let p = bridge.sample_reflection_probe([0.0, 0.0, 0.0]).unwrap();
        assert!((p.intensity - 1.5).abs() < 1e-5);
    }

    #[test]
    fn auto_closed_dialogue_scenes_reconcile_handles_and_never_exhaust_quota() {
        use fnv_codemod::owned_handles::{HandleKind, OwnedHandleRegistry, OwnedResource};
        use fnv_codemod::phase4c_world::MAX_DIALOGUE_SCENES_PER_MOD;

        let bridge = Phase4cWorldBridge::new();
        let mut registry = OwnedHandleRegistry::default();
        let o = owner("dlg_mod", 1);

        // Open and auto-close 6 sequential scenes (> MAX_DIALOGUE_SCENES_PER_MOD = 4)
        // alternating Esc and closing choices, without any explicit guest `close` call.
        for i in 0..6u32 {
            for (finished_owner, finished_tok) in bridge.drain_finished_handles() {
                registry.release_any(&finished_owner, finished_tok);
            }
            assert!(
                registry
                    .owner_kind_backends(&o, HandleKind::DialogueScene)
                    .len()
                    < MAX_DIALOGUE_SCENES_PER_MOD,
                "quota leaked before scene {i}"
            );
            let token = registry
                .insert(&o, OwnedResource::new(HandleKind::DialogueScene, 0), Default::default())
                .unwrap();
            bridge
                .execute(Phase4cWorldCommand::OpenDialogueScene {
                    owner: o.clone(),
                    token,
                    spec: DialogueSceneSpec {
                        key: format!("scene_{i}"),
                        stage: DialogueStageSpec {
                            speaker: "Guide".into(),
                            lines: vec!["Choose".into()],
                            layout: DialogueLayout::List,
                            choices: vec![DialogueChoiceSpec {
                                id: "end".into(),
                                label: "End".into(),
                                enabled: true,
                                closes_scene: true,
                            }],
                            voice_asset: None,
                            voice_actor: None,
                            voice_duration_secs: None,
                        },
                        modal_input: true,
                        allow_escape: true,
                    },
                })
                .unwrap();
            if i % 2 == 0 {
                assert!(bridge.close_dialogue_scene_with_reason(token, DialogueCloseReason::Escaped));
            } else {
                assert!(bridge.select_dialogue_choice(token, "end"));
            }
            // Explicit guest close afterward is safe & idempotent (returns Ok(Bool(false))).
            let res = bridge
                .execute(Phase4cWorldCommand::CloseDialogueScene {
                    owner: o.clone(),
                    scene: token,
                })
                .unwrap();
            assert_eq!(res, Phase4cWorldResult::Bool(false));
        }
        for (finished_owner, finished_tok) in bridge.drain_finished_handles() {
            registry.release_any(&finished_owner, finished_tok);
        }
        assert_eq!(
            registry
                .owner_kind_backends(&o, HandleKind::DialogueScene)
                .len(),
            0
        );
    }

    #[test]
    fn closing_or_retiring_dialogue_purges_queued_voice_cues() {
        let bridge = Phase4cWorldBridge::new();
        let o1 = owner("voice_mod", 1);
        let o2 = owner("voice_mod", 2);

        let make_spec = |key: &str| DialogueSceneSpec {
            key: key.into(),
            stage: DialogueStageSpec {
                speaker: "Speaker".into(),
                lines: vec!["Queued line".into()],
                layout: DialogueLayout::List,
                choices: vec![],
                voice_asset: Some("audio/line.ogg".into()),
                voice_actor: Some(0x14),
                voice_duration_secs: Some(3.0),
            },
            modal_input: true,
            allow_escape: true,
        };

        // Case 1: Close scene before voice cues are drained -> 0 cues survive.
        bridge
            .execute(Phase4cWorldCommand::OpenDialogueScene {
                owner: o1.clone(),
                token: tok(100),
                spec: make_spec("s1"),
            })
            .unwrap();
        assert!(bridge.close_dialogue_scene_with_reason(tok(100), DialogueCloseReason::Escaped));
        assert!(bridge.drain_voice_cues().is_empty());

        // Case 2: Retire owner gen 1 before drain -> gen 1's cue purged, gen 2's cue kept.
        bridge
            .execute(Phase4cWorldCommand::OpenDialogueScene {
                owner: o1.clone(),
                token: tok(101),
                spec: make_spec("s2_g1"),
            })
            .unwrap();
        bridge
            .execute(Phase4cWorldCommand::OpenDialogueScene {
                owner: o2,
                token: tok(102),
                spec: make_spec("s2_g2"),
            })
            .unwrap();
        bridge
            .execute(Phase4cWorldCommand::RetireOwner { owner: o1 })
            .unwrap();
        let remaining = bridge.drain_voice_cues();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].scene, tok(102));
    }
}
