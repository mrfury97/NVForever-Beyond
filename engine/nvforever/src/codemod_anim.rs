//! Owned animation clip layers, bone-attached props, and quantized weather-tick observer
//! for Code Mods 0.2 Phase 2B (`animations` + `weather-tick` hook).
//!
//! - Owned `.kf` clip layers ([`CodemodAnimState::play_anim`] / [`CodemodAnimState::stop_anim`])
//!   advance cleanly and publish via [`BlendPlayer::script_layers`] strictly in
//!   [`BoneOverrideSystems::BeforeRecord`] (before [`BoneOverrideSystems::Record`]), so M4c
//!   `visual-bones` layers right on top without breaking pose restoration.
//! - Bone-attached props ([`CodemodAnimState::attach_prop_to_bone`] / [`CodemodAnimState::detach_prop`])
//!   follow [`crate::anim_objects`] conventions, parenting spawned mesh roots to resolved live
//!   bone entities with automatic rebind on rig replacement and auto-despawn on detach or
//!   owner retirement. A prop's mesh is the mod's own `assets/....nif`, read from the
//!   mod's registered package root through [`Phase2aBridge::read_mod_asset`] (never from
//!   the game's archives; #7980, docs/design/code-mods-0.2.md "Bone-attached prop meshes")
//!   and prepared once per (owner, path) ([`CodemodAnimState::prop_meshes`]).

// Stage 1 engine subsystem: public API entry points are consumed by Stage 2 WIT bindings.
#![allow(dead_code)]

use crate::limbs::ActorRig;
use crate::player_body::{PlayerBody, PlayerThirdLayer};
use crate::sky::SkyState;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::actor::{ActorCtx, ActorParts, PreparedSkeleton, bind_clip};
use nvf_assets::anim_play::{BlendPlayer, BoundClip, Clip, ScriptLayer};
use nvf_assets::bone_overrides::BoneOverrideSystems;
use nvf_assets::model::{ModelCtx, PreparedModel};
use nvf_play::codemod_p2a::{Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p2b::{Phase2bEventQueue, Phase2bHook};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Maximum clip playback speed multiplier [design].
pub const MAX_ANIM_SPEED: f32 = 10.0;
/// Maximum simultaneous active animation clips per owner [design].
pub const MAX_ANIMS_PER_OWNER: usize = 32;
/// Maximum simultaneous attached bone props per owner [design].
pub const MAX_PROPS_PER_OWNER: usize = 32;

/// Why an animation or bone-prop request was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimError {
    EmptyOwner,
    EmptyAsset,
    EmptyBone,
    InvalidParameter,
    OwnerQuota,
}

/// Request parameters for playing an owned `.kf` animation clip layer.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayAnimRequest {
    pub owner: String,
    pub target_ref: FormId,
    pub asset_path: String,
    /// Blend priority layer (higher wins over lower-priority tracks).
    pub layer: i32,
    /// Blend-in duration in seconds (`0.0` = immediate full weight).
    pub blend_in: f32,
    /// Playback speed multiplier (`> 0.0`, finite).
    pub speed: f32,
    pub looping: bool,
}

/// One active owned animation clip instance.
#[derive(Debug, Clone)]
pub struct ActiveAnim {
    #[allow(dead_code)]
    pub handle: u64,
    pub owner: String,
    pub target_ref: FormId,
    pub asset_path: String,
    pub layer: i32,
    pub blend_in: f32,
    pub speed: f32,
    pub looping: bool,
    /// Sequence playback time in seconds (from `clip.start`).
    pub time: f32,
    /// Current effective blend weight in `[0.0, 1.0]`.
    pub weight: f32,
    /// Elapsed wall time since clip started (for blend-in).
    pub elapsed: f32,
    /// Blend-out state when `stop_anim` was called with `blend_out > 0`.
    pub stopping: Option<BlendOut>,
    /// Loaded raw clip cache (optional for headless tests without VFS).
    pub loaded_clip: Option<Arc<Clip>>,
    /// Set once if VFS failed to load `asset_path` so we never retry every frame.
    pub load_failed: bool,
    /// Bound clip cached against the target rig entity `(rig_entity, bound)`.
    pub bound: Option<(Entity, Arc<BoundClip>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendOut {
    pub start_weight: f32,
    pub elapsed: f32,
    pub duration: f32,
}

impl ActiveAnim {
    /// Advance clip time and blend-in/out weight by `dt` seconds.
    /// Returns `false` when the clip has finished and should be removed.
    pub fn advance(&mut self, dt: f32, clip_duration: Option<f32>) -> bool {
        if !(dt.is_finite() && dt >= 0.0) {
            return true;
        }
        self.elapsed += dt;
        self.time += dt * self.speed;

        if let Some(dur) = clip_duration.filter(|&d| d > 1e-4) {
            if self.looping {
                self.time = self.time.rem_euclid(dur);
            } else if self.time >= dur {
                self.time = dur;
                if self.stopping.is_none() {
                    return false;
                }
            }
        }

        if let Some(out) = self.stopping.as_mut() {
            out.elapsed += dt;
            if out.duration <= 1e-4 || out.elapsed >= out.duration {
                self.weight = 0.0;
                return false;
            }
            let frac = 1.0 - (out.elapsed / out.duration).clamp(0.0, 1.0);
            self.weight = (out.start_weight * frac).clamp(0.0, 1.0);
        } else if self.blend_in <= 1e-4 {
            self.weight = 1.0;
        } else {
            self.weight = (self.elapsed / self.blend_in).clamp(0.0, 1.0);
        }
        true
    }
}

/// Request parameters for attaching a mesh prop to a live actor skeleton bone.
#[derive(Debug, Clone, PartialEq)]
pub struct AttachPropRequest {
    pub owner: String,
    /// The owning mod's id: whose registered package root the mesh is read from.
    pub mod_id: String,
    pub target_ref: FormId,
    pub first_person: bool,
    pub bone_name: String,
    pub mesh_asset: String,
    pub local_transform: Transform,
}

/// One active owned bone-attached prop.
#[derive(Debug, Clone)]
pub struct AttachedProp {
    #[allow(dead_code)]
    pub handle: u64,
    pub owner: String,
    /// The owning mod's id (its package root holds `mesh_asset`).
    pub mod_id: String,
    pub target_ref: FormId,
    pub first_person: bool,
    pub bone_name: String,
    pub mesh_asset: String,
    pub local_transform: Transform,
    /// Live rig entity and parent bone entity currently hosting `spawned_root`.
    pub bound_rig: Option<(Entity, Entity)>,
    /// Spawned prop root entity (parented under the resolved bone entity).
    pub spawned_root: Option<Entity>,
    /// Resolved bone name (case-matched from skeleton, or `<root>` fallback).
    pub resolved_bone: Option<String>,
}

/// Resolve a bone index in `skel` case-insensitively, falling back to root index `0`.
pub fn resolve_bone_index(skel: &PreparedSkeleton, bone_name: &str) -> usize {
    skel.by_name
        .get(bone_name)
        .or_else(|| {
            skel.by_name
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(bone_name))
                .map(|(_, v)| v)
        })
        .copied()
        .unwrap_or(0)
}

/// Owner-scoped Phase 2B animation clip layer & bone-prop state.
#[derive(Resource, Debug, Default)]
pub struct CodemodAnimState {
    next_handle: u64,
    /// Active owned clip layers keyed by monotonic handle ID.
    pub anims: BTreeMap<u64, ActiveAnim>,
    /// Active owned bone-attached props keyed by monotonic handle ID.
    pub props: BTreeMap<u64, AttachedProp>,
    /// Entities queued for despawn on next drive pass (from detach/retire/rig replacement).
    pub pending_despawns: Vec<Entity>,
    /// Exact `Arc<BoundClip>` pointers pushed by `codemod_anim` onto each rig's
    /// `BlendPlayer::script_layers` on the previous frame, so cleanup removes ONLY
    /// codemod-owned layers by pointer identity without ever touching vanilla
    /// `ActivateAnim` / `idles::play_npc_sequences` layers.
    pub touched_rigs: HashMap<Entity, Vec<Arc<BoundClip>>>,
    /// Prop meshes read from the mods' packages, by (owner key, `assets/...` path):
    /// prepared once, `None` remembering a failure (warned once, never read again for that
    /// owner; a reloaded mod is a new owner and reads it afresh). Dropped with the owner.
    pub prop_meshes: HashMap<(String, String), Option<Arc<PreparedModel>>>,
}

impl CodemodAnimState {
    fn alloc_handle(&mut self) -> u64 {
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        self.next_handle
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.anims.is_empty() && self.props.is_empty() && self.pending_despawns.is_empty()
    }

    /// Start an owned `.kf` animation clip layer on `target_ref`.
    pub fn play_anim(&mut self, req: PlayAnimRequest) -> Result<u64, AnimError> {
        if req.owner.is_empty() {
            return Err(AnimError::EmptyOwner);
        }
        if req.asset_path.is_empty() {
            return Err(AnimError::EmptyAsset);
        }
        if !req.blend_in.is_finite()
            || req.blend_in < 0.0
            || !req.speed.is_finite()
            || req.speed <= 0.0
            || req.speed > MAX_ANIM_SPEED
        {
            return Err(AnimError::InvalidParameter);
        }
        let owner_count = self.anims.values().filter(|a| a.owner == req.owner).count();
        if owner_count >= MAX_ANIMS_PER_OWNER {
            return Err(AnimError::OwnerQuota);
        }
        let handle = self.alloc_handle();
        let initial_weight = if req.blend_in <= 1e-4 { 1.0 } else { 0.0 };
        self.anims.insert(
            handle,
            ActiveAnim {
                handle,
                owner: req.owner,
                target_ref: req.target_ref,
                asset_path: req.asset_path,
                layer: req.layer,
                blend_in: req.blend_in,
                speed: req.speed,
                looping: req.looping,
                time: 0.0,
                weight: initial_weight,
                elapsed: 0.0,
                stopping: None,
                loaded_clip: None,
                load_failed: false,
                bound: None,
            },
        );
        Ok(handle)
    }

    /// Stop an owned animation clip layer (immediately when `blend_out <= 0`, else smooth fade-out).
    pub fn stop_anim(&mut self, owner: &str, handle: u64, blend_out: f32) -> bool {
        if !blend_out.is_finite() || blend_out < 0.0 {
            return false;
        }
        let Some(anim) = self.anims.get_mut(&handle) else {
            return false;
        };
        if anim.owner != owner {
            return false;
        }
        if blend_out <= 1e-4 {
            self.anims.remove(&handle);
        } else {
            anim.stopping = Some(BlendOut {
                start_weight: anim.weight,
                elapsed: 0.0,
                duration: blend_out,
            });
        }
        true
    }

    /// Register an owned bone-attached prop on `target_ref`.
    pub fn attach_prop_to_bone(&mut self, req: AttachPropRequest) -> Result<u64, AnimError> {
        if req.owner.is_empty() {
            return Err(AnimError::EmptyOwner);
        }
        if req.bone_name.is_empty() {
            return Err(AnimError::EmptyBone);
        }
        if req.mesh_asset.is_empty() {
            return Err(AnimError::EmptyAsset);
        }
        let t = req.local_transform;
        if !t.translation.is_finite() || !t.rotation.is_finite() || !t.scale.is_finite() {
            return Err(AnimError::InvalidParameter);
        }
        let owner_count = self.props.values().filter(|p| p.owner == req.owner).count();
        if owner_count >= MAX_PROPS_PER_OWNER {
            return Err(AnimError::OwnerQuota);
        }
        let handle = self.alloc_handle();
        self.props.insert(
            handle,
            AttachedProp {
                handle,
                owner: req.owner,
                mod_id: req.mod_id,
                target_ref: req.target_ref,
                first_person: req.first_person,
                bone_name: req.bone_name,
                mesh_asset: req.mesh_asset,
                local_transform: req.local_transform,
                bound_rig: None,
                spawned_root: None,
                resolved_bone: None,
            },
        );
        Ok(handle)
    }

    /// Detach an owned bone-attached prop and queue its spawned entity for despawn.
    #[allow(dead_code)]
    pub fn detach_prop(&mut self, owner: &str, handle: u64) -> bool {
        let Some(prop) = self.props.get(&handle) else {
            return false;
        };
        if prop.owner != owner {
            return false;
        }
        if let Some(removed) = self.props.remove(&handle) {
            if let Some(root) = removed.spawned_root {
                self.pending_despawns.push(root);
            }
            return true;
        }
        false
    }

    /// Retire every active clip layer and attached bone prop belonging to `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before_anims = self.anims.len();
        self.anims.retain(|_, a| a.owner != owner);
        let mut removed = before_anims - self.anims.len();

        let prop_handles: Vec<u64> = self
            .props
            .iter()
            .filter(|(_, p)| p.owner == owner)
            .map(|(&h, _)| h)
            .collect();
        for h in prop_handles {
            if let Some(p) = self.props.remove(&h) {
                if let Some(root) = p.spawned_root {
                    self.pending_despawns.push(root);
                }
                removed += 1;
            }
        }
        self.prop_meshes.retain(|(o, _), _| o != owner);
        removed
    }
}

/// Resolve a live `(rig_entity, ActorRig, is_player_third)` for `target_ref`.
fn resolve_live_rig(
    target_ref: FormId,
    rigs: &Query<(Entity, &ActorRig)>,
    player_body: Option<&PlayerBody>,
) -> Option<(Entity, ActorRig, bool)> {
    let t0 = crate::codemod_probe::start();
    crate::codemod_probe::add(crate::codemod_probe::K::Resolves, 1);
    if target_ref == FormId::PLAYER_REF {
        if let Some((e, rig)) = player_body.and_then(PlayerBody::third_rig) {
            crate::codemod_probe::time(crate::codemod_probe::K::ResolveNs, t0);
            return Some((e, rig, true));
        }
    }
    let mut compared = 0u64;
    let found = rigs
        .iter()
        .find(|(_, r)| {
            compared += 1;
            r.reference == target_ref.0
        })
        .map(|(e, r)| (e, r.clone(), false));
    if t0.is_some() {
        crate::codemod_probe::add(crate::codemod_probe::K::RigCompares, compared);
        crate::codemod_probe::add(crate::codemod_probe::K::RigsLive, rigs.iter().count() as u64);
        if found.is_none() {
            crate::codemod_probe::add(crate::codemod_probe::K::ResolveMisses, 1);
        }
        crate::codemod_probe::time(crate::codemod_probe::K::ResolveNs, t0);
    }
    found
}

/// Core animation layer driver (shared by [`drive_codemod_anims`] and headless tests).
#[allow(clippy::too_many_arguments)]
pub fn apply_codemod_anim_layers(
    dt: f32,
    state: &mut CodemodAnimState,
    player_body: Option<&PlayerBody>,
    rigs: &Query<(Entity, &ActorRig)>,
    players: &mut Query<&mut BlendPlayer>,
    transforms: &mut Query<&mut Transform>,
    scratch: &mut Vec<(usize, Transform)>,
    mut load_clip: impl FnMut(&str) -> Option<Arc<Clip>>,
) {
    // 1. Cleanly strip ONLY codemod-owned layers pushed on the previous frame by `Arc::ptr_eq`
    //    identity so vanilla `script_layers` (e.g. `ActivateAnim` / `play_npc_sequences`) are
    //    never clobbered even when rebuilt between frames.
    let previously_touched: Vec<(Entity, Vec<Arc<BoundClip>>)> = state.touched_rigs.drain().collect();
    let mut needs_repose: Vec<Entity> = Vec::new();
    for (rig_entity, owned_clips) in previously_touched {
        if owned_clips.is_empty() {
            continue;
        }
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            let before = bp.script_layers.len();
            bp.script_layers
                .retain(|l| !owned_clips.iter().any(|p| Arc::ptr_eq(&l.clip, p)));
            if bp.script_layers.len() != before {
                needs_repose.push(rig_entity);
            }
        }
    }

    if state.anims.is_empty() {
        for rig_entity in needs_repose {
            if let Ok(mut bp) = players.get_mut(rig_entity) {
                bp.pose(scratch, transforms);
            }
        }
        return;
    }

    let _timed = crate::codemod_probe::Timed::new(crate::codemod_probe::K::AnimNs);
    crate::codemod_probe::add(crate::codemod_probe::K::AnimPasses, 1);
    crate::codemod_probe::add(crate::codemod_probe::K::AnimHandles, state.anims.len() as u64);
    let dt = dt.max(0.0);
    let mut finished = Vec::new();
    let mut newly_touched: HashMap<Entity, Vec<Arc<BoundClip>>> = HashMap::new();

    for (&handle, anim) in &mut state.anims {
        // Lazily load `.kf` clip once from VFS; mark failed loads so we never retry every frame.
        if anim.loaded_clip.is_none() && !anim.load_failed {
            match load_clip(&anim.asset_path) {
                Some(clip) => anim.loaded_clip = Some(clip),
                None => {
                    anim.load_failed = true;
                    finished.push(handle);
                    continue;
                }
            }
        }
        let duration = anim.loaded_clip.as_ref().map(|c| c.length());
        if !anim.advance(dt, duration) {
            finished.push(handle);
            continue;
        }
        let Some(clip) = anim.loaded_clip.as_ref() else {
            continue;
        };
        let Some((rig_entity, rig, _)) = resolve_live_rig(anim.target_ref, rigs, player_body) else {
            anim.bound = None;
            continue;
        };
        let bound = match anim.bound.as_ref() {
            Some((cached_entity, b)) if *cached_entity == rig_entity => {
                crate::codemod_probe::add(crate::codemod_probe::K::AnimReuse, 1);
                b.clone()
            }
            _ => {
                crate::codemod_probe::add(crate::codemod_probe::K::AnimBinds, 1);
                let b = Arc::new(bind_clip(&rig.skel, Arc::clone(clip)));
                anim.bound = Some((rig_entity, Arc::clone(&b)));
                b
            }
        };
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            bp.script_layers.push(ScriptLayer {
                clip: Arc::clone(&bound),
                time: anim.time,
                weight: anim.weight,
                priority: anim.layer,
                additive: None,
            });
            newly_touched.entry(rig_entity).or_default().push(bound);
        }
    }

    for h in finished {
        state.anims.remove(&h);
    }

    // Re-pose every touched rig (including rigs whose last codemod clip just ended) BEFORE Record!
    let mut to_pose: Vec<Entity> = newly_touched.keys().copied().collect();
    for e in needs_repose {
        if !newly_touched.contains_key(&e) {
            to_pose.push(e);
        }
    }
    for rig_entity in to_pose {
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            bp.pose(scratch, transforms);
        }
    }
    state.touched_rigs = newly_touched;
}

/// Advance owned `.kf` clip layers and publish them onto `BlendPlayer::script_layers`
/// strictly before `BoneOverrideSystems::Record` so M4c `visual-bones` layers right on top.
#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_anims(
    time: Res<Time>,
    mut state: ResMut<CodemodAnimState>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    player_body: Option<Res<PlayerBody>>,
    rigs: Query<(Entity, &ActorRig)>,
    mut players: Query<&mut BlendPlayer>,
    mut transforms: Query<&mut Transform>,
    mut scratch: Local<Vec<(usize, Transform)>>,
) {
    let mut actor_ctx = ActorCtx { cache: &mut parts, models: &mut models };
    apply_codemod_anim_layers(
        time.delta_secs(),
        &mut state,
        player_body.as_deref(),
        &rigs,
        &mut players,
        &mut transforms,
        &mut scratch,
        |path| actor_ctx.clip(path),
    );
}

/// Synchronize owned bone-attached props onto live resolved bone entities (modeled on
/// `anim_objects::attach_model`), auto-despawning on detach, owner retirement, or rig swap.
#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_props(
    mut commands: Commands,
    mut state: ResMut<CodemodAnimState>,
    mut models: ModelCtx,
    bridge: Option<Res<Phase2aBridge>>,
    player_body: Option<Res<PlayerBody>>,
    rigs: Query<(Entity, &ActorRig)>,
    mut prop_transforms: Query<&mut Transform>,
) {
    sync_codemod_props(
        &mut commands,
        &mut state,
        Some(&mut models),
        bridge.as_deref(),
        player_body.as_deref(),
        &rigs,
        &mut prop_transforms,
    );
}

#[allow(clippy::too_many_arguments)]
fn sync_codemod_props(
    commands: &mut Commands,
    state: &mut CodemodAnimState,
    mut models: Option<&mut ModelCtx>,
    bridge: Option<&Phase2aBridge>,
    player_body: Option<&PlayerBody>,
    rigs: &Query<(Entity, &ActorRig)>,
    prop_transforms: &mut Query<&mut Transform>,
) {
    // 1. Flush queued despawns from detach/retire.
    for entity in state.pending_despawns.drain(..) {
        if let Ok(mut ec) = commands.get_entity(entity) {
            ec.despawn();
        }
    }
    if state.props.is_empty() {
        return;
    }
    crate::codemod_probe::add(crate::codemod_probe::K::PropPasses, 1);
    crate::codemod_probe::add(crate::codemod_probe::K::PropHandles, state.props.len() as u64);

    let third_layer = player_body.map(PlayerBody::third_person_layer);

    let CodemodAnimState { props, prop_meshes, .. } = state;
    for prop in props.values_mut() {
        let Some((rig_entity, rig, is_player_third)) =
            (if prop.first_person {
                player_body.filter(|b| b.first_person_drawn())
                    .and_then(|b| b.script_rig(true)).map(|(e, r)| (e, r, false))
            } else {
                resolve_live_rig(prop.target_ref, rigs, player_body)
            })
        else {
            if let Some(old_root) = prop.spawned_root.take() {
                if let Ok(mut ec) = commands.get_entity(old_root) {
                    ec.despawn();
                }
            }
            prop.bound_rig = None;
            continue;
        };

        let bone_idx = resolve_bone_index(&rig.skel, &prop.bone_name);
        let mount = if prop.first_person {
            player_body.and_then(|b| b.first_person_mount(&prop.bone_name))
                .or_else(|| rig.skel.names.get(bone_idx)?.as_ref()?.eq_ignore_ascii_case(&prop.bone_name)
                    .then(|| rig.nodes.get(bone_idx).copied()).flatten())
        } else {
            rig.nodes.get(bone_idx).copied()
        };
        let Some(bone_entity) = mount else {
            if let Some(old) = prop.spawned_root.take() {
                commands.entity(old).try_despawn();
            }
            prop.bound_rig = None;
            continue;
        };

        // Already attached to this exact rig + bone entity: just sync local_transform if edited.
        if prop.bound_rig == Some((rig_entity, bone_entity)) {
            if let Some(root) = prop.spawned_root {
                if let Ok(mut t) = prop_transforms.get_mut(root) {
                    if *t != prop.local_transform {
                        *t = prop.local_transform;
                    }
                }
            }
            continue;
        }

        // Rig replaced or bone changed: despawn stale attachment before re-attaching.
        if let Some(old_root) = prop.spawned_root.take() {
            if let Ok(mut ec) = commands.get_entity(old_root) {
                ec.despawn();
            }
        }

        let resolved_name = rig
            .skel
            .names
            .get(bone_idx)
            .and_then(|n| n.clone())
            .unwrap_or_else(|| "<root>".to_string());

        let prepared = models
            .as_deref_mut()
            .and_then(|m| prop_model(prop_meshes, m, bridge, prop));
        let (spawned_root, drawn) = match prepared.as_deref() {
            Some(prepared) => spawn_prop(commands, bone_entity, prop.local_transform, &prop.mesh_asset, prepared),
            // A procedural mesh, a mesh that failed (warned once), or headless without
            // models: a bare node still follows the bone.
            None => {
                let root = commands
                    .spawn((prop.local_transform, Visibility::Inherited, ChildOf(bone_entity)))
                    .id();
                (root, Vec::new())
            }
        };
        if is_player_third {
            if let Some(ref layer) = third_layer {
                for &e in drawn.iter().chain(std::iter::once(&spawned_root)) {
                    commands.entity(e).insert((layer.clone(), PlayerThirdLayer));
                }
            }
        }

        if prop.first_person {
            // [design] The rig and loose shapes both spawn deferred. Apply the
            // arm depth policy to their private copies, leaving shared assets alone.
            commands.queue(move |world: &mut World| {
                use nvf_assets::nif_material::NifMaterial;
                for e in drawn {
                    let Some(handle) = world.get::<MeshMaterial3d<NifMaterial>>(e).map(|m| m.0.clone()) else {
                        continue;
                    };
                    let copy = crate::player_body::arms_material(
                        &mut world.resource_mut::<Assets<NifMaterial>>(), &handle,
                    );
                    world.entity_mut(e).insert((
                        MeshMaterial3d(copy),
                        bevy::camera::visibility::RenderLayers::layer(crate::sky::ARMS_LAYER),
                    ));
                }
            });
        }

        prop.bound_rig = Some((rig_entity, bone_entity));
        prop.spawned_root = Some(spawned_root);
        prop.resolved_bone = Some(resolved_name);
    }
}

/// The prepared mesh of `prop`: the owning mod's own `assets/....nif`, read through its
/// registered package root with [`Phase2aBridge::read_mod_asset`]'s confinement (the `.nif`
/// extension only, at most [`MAX_MOD_ASSET_BYTES`], no `..`, no way out of the folder) and
/// prepared as a model of the game's archives is ([`ModelCtx::model_from_bytes`]). Never
/// looked up in the game's archives [design, #7980]. Cached per (owner, path): a mesh
/// that fails is warned about once and not read again. `procedural:` meshes have no file.
fn prop_model(
    cache: &mut HashMap<(String, String), Option<Arc<PreparedModel>>>,
    models: &mut ModelCtx,
    bridge: Option<&Phase2aBridge>,
    prop: &AttachedProp,
) -> Option<Arc<PreparedModel>> {
    if prop.mesh_asset.starts_with("procedural:") {
        return None;
    }
    let key = (prop.owner.clone(), prop.mesh_asset.clone());
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let loaded = bridge
        .ok_or_else(|| "no code-mod package bridge".to_string())
        .and_then(|b| b.read_mod_asset(&prop.mod_id, &prop.mesh_asset, &[".nif"], MAX_MOD_ASSET_BYTES))
        .and_then(|bytes| models.model_from_bytes(&format!("codemod[{}]:{}", prop.mod_id, prop.mesh_asset), &bytes));
    let model = match loaded {
        Ok(m) => Some(Arc::new(m)),
        Err(e) => {
            warn!("codemod[{}]: bone prop mesh {} not loaded: {e}", prop.mod_id, prop.mesh_asset);
            None
        }
    };
    cache.insert(key, model.clone());
    model
}

/// Spawn `prepared` under `bone` at `local`: its rig, playing its idle clip, when it has
/// one (`anim_objects::attach_model`), else its node tree with its shapes. Returns the
/// root and every entity spawned.
fn spawn_prop(
    commands: &mut Commands,
    bone: Entity,
    local: Transform,
    source: &str,
    prepared: &PreparedModel,
) -> (Entity, Vec<Entity>) {
    if let Some(part) = prepared.rig.as_ref() {
        let (root, _, _, all) = part.spawn_indexed(commands, bone, local, source, 0.0, part.idle.as_ref());
        return (root, all);
    }
    let root = commands.spawn((local, Visibility::Inherited, ChildOf(bone))).id();
    let to_t = |a: &bevy::math::Affine3A| Transform::from_matrix(Mat4::from(*a));
    // The file's root node (not among `nodes`, which are below it), at its transform.
    let file_root = commands.spawn((to_t(&prepared.root), Visibility::Inherited, ChildOf(root))).id();
    let nodes: Vec<Entity> = prepared
        .nodes
        .iter()
        .map(|n| commands.spawn((to_t(&n.local), Visibility::Inherited)).id())
        .collect();
    for (n, &e) in prepared.nodes.iter().zip(&nodes) {
        commands.entity(n.parent.map_or(file_root, |p| nodes[p])).add_child(e);
    }
    let mut all = vec![root, file_root];
    all.extend(&nodes);
    for shape in &prepared.shapes {
        let e = commands
            .spawn((Mesh3d(shape.mesh.clone()), MeshMaterial3d(shape.material.clone()), to_t(&shape.own), Visibility::Inherited))
            .id();
        commands.entity(shape.node.map_or(file_root, |n| nodes[n])).add_child(e);
        all.push(e);
    }
    (root, all)
}

/// The whole game minute of the clock `game_hours` (`SkyState::clock_hours`, which runs on
/// through noon and midnight: in a played game the calendar's day count times 24 plus the
/// hour) for a deterministic `weather-tick`; a clock below 0 counts as 0 [design, #7924].
pub fn weather_clock_quantum(game_hours: f64) -> u64 {
    (game_hours.max(0.0) * 60.0 + 1e-4).floor() as u64
}

/// Observe effective sky weather at quantized game-minute boundaries without editing `sky.rs`.
pub fn observe_weather_tick(
    sky: Option<Res<SkyState>>,
    location: Option<Res<nvf_play::Location>>,
    queue: Option<ResMut<Phase2bEventQueue>>,
) {
    let (Some(sky), Some(mut queue)) = (sky, queue) else {
        return;
    };
    if !queue.wants(Phase2bHook::WeatherTick) {
        return;
    }
    let worldspace = location.as_deref().map_or(0, |l| l.world);
    let real_hour = sky.real_hour();
    let quantum = weather_clock_quantum(sky.clock_hours());
    queue.record_weather_quantum(
        worldspace,
        sky.weather.form_id,
        sky.prev.as_ref().map(|w| w.form_id),
        sky.fade,
        real_hour,
        quantum,
    );
}

/// Maps `(OwnerScope, HandleToken)` from `Phase2bBridge` to `CodemodAnimState` handles.
#[derive(Resource, Default)]
pub struct CodemodAnimBridgeMap {
    anims: BTreeMap<(nvf_play::codemod_p2a::fnv_codemod::modifiers::OwnerScope, nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken), u64>,
    props: BTreeMap<(nvf_play::codemod_p2a::fnv_codemod::modifiers::OwnerScope, nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken), u64>,
}

/// Drain `Phase2bBridge::drain_anim()` into `CodemodAnimState` and report finished
/// non-looping animation handles back to the host for quota reclamation.
pub fn sync_phase2b_anim_bridge(
    bridge: Option<Res<nvf_play::codemod_p2b::Phase2bBridge>>,
    mut state: ResMut<CodemodAnimState>,
    mut map: ResMut<CodemodAnimBridgeMap>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleKind;
    use nvf_play::codemod_p2a::fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand};
    use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

    for action in bridge.drain_anim() {
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::PlayAnim {
                    owner,
                    token,
                    target,
                    asset_or_kf,
                    layer,
                    blend_in,
                    speed,
                    loop_anim,
                } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    if let Ok(h) = state.play_anim(PlayAnimRequest {
                        owner: okey,
                        target_ref: FormId(target),
                        asset_path: asset_or_kf,
                        layer: i32::from(layer),
                        blend_in,
                        speed,
                        looping: loop_anim,
                    }) {
                        map.anims.insert((owner, token), h);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::StopAnim {
                    owner,
                    token,
                    blend_out,
                } => {
                    if let Some(h) = map.anims.remove(&(owner.clone(), token)) {
                        let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                        state.stop_anim(&okey, h, blend_out);
                    }
                }
                Phase2bCommand::AttachPropToBone {
                    owner,
                    token,
                    target,
                    first_person,
                    bone_name,
                    mesh_asset,
                    local_transform,
                } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    let raw_q = Quat::from_array(local_transform.rotation);
                    let rotation = if raw_q.length_squared() > 1e-12 {
                        raw_q.normalize()
                    } else {
                        Quat::IDENTITY
                    };
                    let tf = Transform {
                        translation: Vec3::from_array(local_transform.translation),
                        rotation,
                        scale: Vec3::splat(local_transform.scale),
                    };
                    if let Ok(h) = state.attach_prop_to_bone(AttachPropRequest {
                        owner: okey,
                        mod_id: owner.mod_id.to_string(),
                        target_ref: FormId(target),
                        first_person,
                        bone_name,
                        mesh_asset,
                        local_transform: tf,
                    }) {
                        map.props.insert((owner, token), h);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                _ => {}
            },
            Phase2bAction::Scope(event) => match event {
                ScopeEvent::HandlesReleased { owner, released } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    for (token, res) in released {
                        match res.kind {
                            HandleKind::Animation => {
                                if let Some(h) = map.anims.remove(&(owner.clone(), token)) {
                                    state.stop_anim(&okey, h, 0.0);
                                }
                            }
                            HandleKind::AttachedProp => {
                                if let Some(h) = map.props.remove(&(owner.clone(), token)) {
                                    state.detach_prop(&okey, h);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    map.anims.retain(|(o, _), _| o != &owner);
                    map.props.retain(|(o, _), _| o != &owner);
                    state.retire_owner(&okey);
                }
                ScopeEvent::LayersCleared { .. } => {}
            },
        }
    }

    // Reclaim finished non-looping animation handles back to OwnedHandleRegistry.
    let mut finished = Vec::new();
    map.anims.retain(|(owner, token), h| {
        if state.anims.contains_key(h) {
            true
        } else {
            finished.push((owner.clone(), *token));
            false
        }
    });
    for (owner, token) in finished {
        bridge.report_finished_handle(owner, token);
    }
}

pub struct CodemodAnimPlugin;

impl Plugin for CodemodAnimPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(
                PostUpdate,
                (sync_phase2b_anim_bridge, drive_codemod_anims, drive_codemod_props)
                    .chain()
                    .in_set(BoneOverrideSystems::BeforeRecord)
                    .run_if(resource_exists::<ActorParts>)
                    .run_if(resource_exists::<nvf_assets::GameData>),
            )
            .add_systems(
                Update,
                observe_weather_tick.after(crate::sky::update_sky),
            );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use nvf_assets::bone_overrides::BoneOverridePlugin;

    #[test]
    fn codemod_anim_schedules_strictly_before_bone_override_record_and_visual() {
        #[derive(Resource, Default)]
        struct Trace(Vec<&'static str>);

        fn mark_anim(mut t: ResMut<Trace>) {
            t.0.push("codemod_anim");
        }
        fn mark_record(mut t: ResMut<Trace>) {
            t.0.push("record");
        }
        fn mark_visual(mut t: ResMut<Trace>) {
            t.0.push("visual");
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(BoneOverridePlugin);
        app.init_resource::<Trace>();
        app.init_resource::<CodemodAnimState>();
        app.add_systems(
            PostUpdate,
            (
                mark_anim.in_set(BoneOverrideSystems::BeforeRecord),
                mark_record.in_set(BoneOverrideSystems::Record),
                mark_visual.in_set(BoneOverrideSystems::Visual),
            ),
        );
        app.update();

        let trace = &app.world().resource::<Trace>().0;
        let idx_anim = trace.iter().position(|&s| s == "codemod_anim").unwrap();
        let idx_rec = trace.iter().position(|&s| s == "record").unwrap();
        let idx_vis = trace.iter().position(|&s| s == "visual").unwrap();
        assert!(idx_anim < idx_rec && idx_rec < idx_vis, "unexpected order: {trace:?}");
    }

    #[test]
    fn anim_clip_lifecycle_blend_in_loop_blend_out_and_owner_retire() {
        let mut st = CodemodAnimState::default();
        assert_eq!(
            st.play_anim(PlayAnimRequest {
                owner: String::new(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/anim.kf".into(),
                layer: 10,
                blend_in: 0.2,
                speed: 1.0,
                looping: false,
            }),
            Err(AnimError::EmptyOwner)
        );

        let h1 = st
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/swing.kf".into(),
                layer: 5,
                blend_in: 0.2,
                speed: 2.0,
                looping: true,
            })
            .unwrap();
        let anim = st.anims.get_mut(&h1).unwrap();
        assert_eq!(anim.weight, 0.0);
        // Halfway through 0.2s blend-in -> weight 0.5, time advances at 2.0x speed.
        assert!(anim.advance(0.1, Some(1.0)));
        assert!((anim.weight - 0.5).abs() < 1e-4);
        assert!((anim.time - 0.2).abs() < 1e-4);
        // Complete blend-in and wrap around looping duration 1.0.
        assert!(anim.advance(0.5, Some(1.0)));
        assert!((anim.weight - 1.0).abs() < 1e-4);
        assert!((anim.time - 0.2).abs() < 1e-4);

        // Wrong owner cannot stop h1.
        assert!(!st.stop_anim("other_mod", h1, 0.2));
        // Right owner starts 0.2s blend-out.
        assert!(st.stop_anim("web_mod", h1, 0.2));
        assert!(st.anims.get_mut(&h1).unwrap().advance(0.1, Some(1.0)));
        assert!((st.anims.get(&h1).unwrap().weight - 0.5).abs() < 1e-4);
        assert!(!st.anims.get_mut(&h1).unwrap().advance(0.15, Some(1.0)));

        // Owner retirement removes remaining animations.
        let h2 = st
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/wallrun.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: false,
            })
            .unwrap();
        assert!(st.anims.contains_key(&h2));
        assert_eq!(st.retire_owner("web_mod"), 2);
        assert!(st.anims.is_empty());
    }

    #[test]
    fn bone_prop_attaches_to_resolved_bone_rebinds_on_rig_swap_and_despawns_on_retire() {
        use bevy::math::Affine3A;

        fn drive_props_headless(
            mut commands: Commands,
            mut state: ResMut<CodemodAnimState>,
            rigs: Query<(Entity, &ActorRig)>,
            mut prop_transforms: Query<&mut Transform>,
        ) {
            sync_codemod_props(&mut commands, &mut state, None, None, None, &rigs, &mut prop_transforms);
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<CodemodAnimState>();
        app.add_systems(Update, drive_props_headless);

        // Spawn mock ActorRig with 2 bones: index 0 = Root, index 1 = Bip01 R Hand.
        let root_bone = app.world_mut().spawn(Transform::IDENTITY).id();
        let hand_bone = app.world_mut().spawn(Transform::from_xyz(1.0, 2.0, 3.0)).id();
        let mut by_name = HashMap::new();
        by_name.insert("Root".to_string(), 0usize);
        by_name.insert("Bip01 R Hand".to_string(), 1usize);
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".to_string()), Some("Bip01 R Hand".to_string())],
            parents: vec![None, Some(0)],
            locals: vec![Transform::IDENTITY, Transform::from_xyz(1.0, 2.0, 3.0)],
            bind_world: vec![Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(1.0, 2.0, 3.0))],
            by_name,
            bbx_half_width: None,
        });
        let rig_entity = app
            .world_mut()
            .spawn(ActorRig {
                reference: 0x14,
                base: 0x07,
                body: 0x07,
                skeleton: "skeleton.nif".into(),
                skel: skel.clone(),
                nodes: vec![root_bone, hand_bone],
                base_scale: 1.0,
            })
            .id();

        let local = Transform::from_xyz(0.0, 5.0, 0.0);
        let handle = app
            .world_mut()
            .resource_mut::<CodemodAnimState>()
            .attach_prop_to_bone(AttachPropRequest {
                first_person: false,
                owner: "web_mod".into(),
                mod_id: "web_mod".into(),
                target_ref: FormId(0x14),
                bone_name: "bip01 r hand".into(), // case-insensitive lookup!
                mesh_asset: "meshes/web_shooter.nif".into(),
                local_transform: local,
            })
            .unwrap();

        app.update();

        let prop_entity = {
            let st = app.world().resource::<CodemodAnimState>();
            let p = st.props.get(&handle).unwrap();
            assert_eq!(p.bound_rig, Some((rig_entity, hand_bone)));
            assert_eq!(p.resolved_bone.as_deref(), Some("Bip01 R Hand"));
            p.spawned_root.expect("prop entity spawned")
        };
        assert_eq!(app.world().get::<ChildOf>(prop_entity).map(|c| c.parent()), Some(hand_bone));
        assert_eq!(app.world().get::<Transform>(prop_entity).copied(), Some(local));

        // Replace rig with a new rig entity -> old prop despawns and rebinds to new hand bone!
        app.world_mut().entity_mut(rig_entity).despawn();
        let new_hand = app.world_mut().spawn(Transform::IDENTITY).id();
        let new_rig = app
            .world_mut()
            .spawn(ActorRig {
                reference: 0x14,
                base: 0x07,
                body: 0x07,
                skeleton: "skeleton.nif".into(),
                skel,
                nodes: vec![root_bone, new_hand],
                base_scale: 1.0,
            })
            .id();
        app.update();

        assert!(app.world().get_entity(prop_entity).is_err(), "stale prop must despawn on rig swap");
        let rebound_entity = {
            let st = app.world().resource::<CodemodAnimState>();
            let p = st.props.get(&handle).unwrap();
            assert_eq!(p.bound_rig, Some((new_rig, new_hand)));
            p.spawned_root.expect("prop rebound to new rig")
        };
        assert_eq!(app.world().get::<ChildOf>(rebound_entity).map(|c| c.parent()), Some(new_hand));

        // Owner retirement despawns prop cleanly!
        assert!(!app.world().resource::<CodemodAnimState>().is_empty());
        assert!(!app.world_mut().resource_mut::<CodemodAnimState>().detach_prop("other_mod", handle));
        assert_eq!(app.world_mut().resource_mut::<CodemodAnimState>().retire_owner("web_mod"), 1);
        app.update();
        assert!(app.world().get_entity(rebound_entity).is_err(), "retired owner's prop must despawn");
        assert!(app.world().resource::<CodemodAnimState>().is_empty());
    }

    /// A minimal valid NIF 20.2.0.7 holding one named `NiNode` (the shape of
    /// `nvf_play::chargen::vigor`'s test file): a synthetic mesh, no game data.
    pub(crate) fn minimal_nif(node_name: &str) -> Vec<u8> {
        let words = |out: &mut Vec<u8>, xs: &[u32]| {
            for &x in xs {
                out.extend(x.to_le_bytes());
            }
        };
        let string = |out: &mut Vec<u8>, s: &str| {
            words(out, &[s.len() as u32]);
            out.extend(s.as_bytes());
        };
        let mut node = Vec::new();
        words(&mut node, &[0, 0, u32::MAX, 14]);
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0] {
            node.extend(f.to_le_bytes());
        }
        words(&mut node, &[0, u32::MAX, 0, 0]);
        let mut out = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
        words(&mut out, &[0x1402_0007]);
        out.push(1);
        words(&mut out, &[11, 1, 34]);
        out.extend([1, 0, 1, 0, 1, 0]);
        out.extend(1u16.to_le_bytes());
        string(&mut out, "NiNode");
        out.extend(0u16.to_le_bytes());
        words(&mut out, &[node.len() as u32]);
        words(&mut out, &[1, node_name.len() as u32]);
        string(&mut out, node_name);
        words(&mut out, &[0]);
        out.extend(&node);
        words(&mut out, &[1, 0]);
        out
    }

    /// An app driving props with real models (`ModelCtx` over an empty game data folder)
    /// and a `Phase2aBridge` with `package` registered as mod `prop_mod`; a rig with a
    /// `Bip01 R Hand` bone. Returns the app, the rig and its hand bone.
    pub(crate) fn prop_app(package: &std::path::Path, game: &std::path::Path) -> (App, Entity, Entity) {
        use bevy::math::Affine3A;
        use bevy::mesh::skinning::SkinnedMeshInverseBindposes;

        fn drive(
            mut commands: Commands,
            mut state: ResMut<CodemodAnimState>,
            mut models: ModelCtx,
            bridge: Res<Phase2aBridge>,
            rigs: Query<(Entity, &ActorRig)>,
            mut prop_transforms: Query<&mut Transform>,
        ) {
            sync_codemod_props(&mut commands, &mut state, Some(&mut models), Some(&bridge), None, &rigs, &mut prop_transforms);
        }

        let schema = fnv_nif::Schema::load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap();
        let vfs = fnv_vfs::Vfs::open(game, &[]).unwrap();
        let bridge = Phase2aBridge::default();
        bridge.register_package_root("prop_mod", package.to_path_buf());
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(nvf_assets::GameData::new(Arc::new(vfs), Arc::new(schema)))
            .insert_resource(bridge)
            .init_resource::<nvf_assets::model::ModelCache>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<nvf_assets::NifMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
            .init_resource::<nvf_assets::TextureCache>()
            .init_resource::<CodemodAnimState>()
            .add_systems(Update, drive);
        let root_bone = app.world_mut().spawn(Transform::IDENTITY).id();
        let hand = app.world_mut().spawn(Transform::IDENTITY).id();
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".into()), Some("Bip01 R Hand".into())],
            parents: vec![None, Some(0)],
            locals: vec![Transform::IDENTITY; 2],
            bind_world: vec![Affine3A::IDENTITY; 2],
            by_name: HashMap::from([("Root".to_string(), 0), ("Bip01 R Hand".to_string(), 1)]),
            bbx_half_width: None,
        });
        let rig = app
            .world_mut()
            .spawn(ActorRig {
                reference: 0x14,
                base: 0x07,
                body: 0x07,
                skeleton: "skeleton.nif".into(),
                skel,
                nodes: vec![root_bone, hand],
                base_scale: 1.0,
            })
            .id();
        (app, rig, hand)
    }

    pub(crate) fn attach(app: &mut App, mesh: &str) -> u64 {
        app.world_mut()
            .resource_mut::<CodemodAnimState>()
            .attach_prop_to_bone(AttachPropRequest {
                first_person: false,
                owner: "prop_mod#1".into(),
                mod_id: "prop_mod".into(),
                target_ref: FormId(0x14),
                bone_name: "Bip01 R Hand".into(),
                mesh_asset: mesh.into(),
                local_transform: Transform::from_xyz(0.0, 5.0, 0.0),
            })
            .unwrap()
    }

    /// #7980: a prop's mesh is the mod's own `assets/....nif`, read from its package root
    /// (not the game's archives) and drawn under the bone as its node tree.
    #[test]
    fn bone_prop_mesh_loads_from_the_mods_package() {
        let package = tempfile::tempdir().unwrap();
        let game = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(package.path().join("assets")).unwrap();
        std::fs::write(package.path().join("assets/x.nif"), minimal_nif("PropRoot")).unwrap();
        let (mut app, _rig, hand) = prop_app(package.path(), game.path());
        let handle = attach(&mut app, "assets/x.nif");
        app.update();

        let st = app.world().resource::<CodemodAnimState>();
        let model = st.prop_meshes.get(&("prop_mod#1".to_string(), "assets/x.nif".to_string()));
        let model = model.expect("read once").as_ref().expect("prepared from the package");
        assert!(model.rig.is_none() && model.nodes.is_empty(), "one root NiNode, nothing below it");
        let root = st.props[&handle].spawned_root.expect("prop root spawned");
        assert_eq!(app.world().get::<ChildOf>(root).map(|c| c.parent()), Some(hand));
        let children = app.world().get::<Children>(root).map(|c| c.len()).unwrap_or(0);
        assert_eq!(children, 1, "the file's root node hangs under the prop root");
    }

    /// #7980: a missing mesh is warned about once and not read again (a later rebind
    /// keeps the remembered failure even once the file exists), and still gets a bare
    /// root on the bone; the owner's retirement drops the remembered failure.
    #[test]
    fn missing_bone_prop_mesh_fails_once_and_is_not_retried() {
        let package = tempfile::tempdir().unwrap();
        let game = tempfile::tempdir().unwrap();
        let (mut app, rig, hand) = prop_app(package.path(), game.path());
        let handle = attach(&mut app, "assets/missing.nif");
        app.update();

        let key = ("prop_mod#1".to_string(), "assets/missing.nif".to_string());
        {
            let st = app.world().resource::<CodemodAnimState>();
            assert!(matches!(st.prop_meshes.get(&key), Some(None)), "the failure is remembered");
            let root = st.props[&handle].spawned_root.expect("a bare root still follows the bone");
            assert_eq!(app.world().get::<ChildOf>(root).map(|c| c.parent()), Some(hand));
        }

        // The file appears and the rig is replaced (a rebind): the failure is not retried.
        std::fs::create_dir_all(package.path().join("assets")).unwrap();
        std::fs::write(package.path().join("assets/missing.nif"), minimal_nif("Late")).unwrap();
        let nodes = app.world().get::<ActorRig>(rig).unwrap().clone();
        app.world_mut().entity_mut(rig).despawn();
        let new_hand = app.world_mut().spawn(Transform::IDENTITY).id();
        app.world_mut().spawn(ActorRig { nodes: vec![nodes.nodes[0], new_hand], ..nodes });
        app.update();
        {
            let st = app.world().resource::<CodemodAnimState>();
            assert!(matches!(st.prop_meshes.get(&key), Some(None)), "not read again");
            let root = st.props[&handle].spawned_root.unwrap();
            assert_eq!(app.world().get::<ChildOf>(root).map(|c| c.parent()), Some(new_hand));
        }

        assert_eq!(app.world_mut().resource_mut::<CodemodAnimState>().retire_owner("prop_mod#1"), 1);
        assert!(app.world().resource::<CodemodAnimState>().prop_meshes.is_empty());
    }

    /// #7980: confinement is `read_mod_asset`'s: only `.nif`, nothing outside the package.
    #[test]
    fn bone_prop_mesh_reads_are_confined_to_the_package() {
        let outer = tempfile::tempdir().unwrap();
        let package = outer.path().join("pkg");
        std::fs::create_dir_all(package.join("assets")).unwrap();
        std::fs::write(outer.path().join("secret.nif"), minimal_nif("Secret")).unwrap();
        std::fs::write(package.join("assets/x.dds"), minimal_nif("NotAMesh")).unwrap();
        let game = tempfile::tempdir().unwrap();
        let (mut app, _, _) = prop_app(&package, game.path());
        let escape = attach(&mut app, "assets/../../secret.nif");
        let wrong_ext = attach(&mut app, "assets/x.dds");
        app.update();
        let st = app.world().resource::<CodemodAnimState>();
        for (h, path) in [(escape, "assets/../../secret.nif"), (wrong_ext, "assets/x.dds")] {
            assert!(matches!(st.prop_meshes.get(&("prop_mod#1".to_string(), path.to_string())), Some(None)), "{path}");
            assert!(st.props[&h].spawned_root.is_some());
        }
    }

    #[test]
    fn weather_clock_quantum_is_deterministic_per_game_minute() {
        assert_eq!(weather_clock_quantum(12.0), 720);
        assert_eq!(weather_clock_quantum(12.0 + 0.4 / 60.0), 720);
        assert_eq!(weather_clock_quantum(12.0 + 1.0 / 60.0), 721);
        assert_eq!(weather_clock_quantum(48.0), 2880);
        assert_eq!(weather_clock_quantum(-3.0), 0);
    }

    #[test]
    fn codemod_anim_layer_removal_preserves_vanilla_script_layers_across_frames() {
        use bevy::math::Affine3A;

        #[derive(Resource, Default)]
        struct ClipBank {
            clips: HashMap<String, Arc<Clip>>,
            load_calls: usize,
        }

        fn drive_anims_headless(
            mut state: ResMut<CodemodAnimState>,
            mut bank: ResMut<ClipBank>,
            rigs: Query<(Entity, &ActorRig)>,
            mut players: Query<&mut BlendPlayer>,
            mut transforms: Query<&mut Transform>,
            mut scratch: Local<Vec<(usize, Transform)>>,
        ) {
            apply_codemod_anim_layers(
                1.0 / 60.0,
                &mut state,
                None,
                &rigs,
                &mut players,
                &mut transforms,
                &mut scratch,
                |path| {
                    bank.load_calls += 1;
                    bank.clips.get(path).cloned()
                },
            );
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<CodemodAnimState>();
        app.init_resource::<ClipBank>();
        app.add_systems(Update, drive_anims_headless);

        let root_bone = app.world_mut().spawn(Transform::IDENTITY).id();
        let mut by_name = HashMap::new();
        by_name.insert("Root".to_string(), 0usize);
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".to_string())],
            parents: vec![None],
            locals: vec![Transform::IDENTITY],
            bind_world: vec![Affine3A::IDENTITY],
            by_name,
            bbx_half_width: None,
        });
        let dummy_clip = |name: &str| {
            Arc::new(Clip {
                name: name.to_string(),
                start: 0.0,
                stop: 2.0,
                frequency: 1.0,
                cycle_type: 0,
                tracks: Vec::new(),
                priorities: Vec::new(),
                skipped: 0,
                accum_root: None,
                text_keys: Vec::new(),
                visibility: Vec::new(),
                emitters: Vec::new(),
                materials: Vec::new(),
                free: Vec::new(),
                free_visibility: Vec::new(),
                lights: Vec::new(),
            })
        };
        let vanilla_bound = Arc::new(bind_clip(&skel, dummy_clip("vanilla_activate")));
        let mod_clip = dummy_clip("codemod_swing");
        app.world_mut()
            .resource_mut::<ClipBank>()
            .clips
            .insert("meshes/swing.kf".into(), mod_clip);

        let mut bp = BlendPlayer::new(vec![root_bone], Arc::new(vec![Transform::IDENTITY]));
        bp.script_layers.push(ScriptLayer {
            clip: Arc::clone(&vanilla_bound),
            time: 0.1,
            weight: 1.0,
            priority: 1,
            additive: None,
        });
        let rig_entity = app
            .world_mut()
            .spawn((
                ActorRig {
                    reference: 0x14,
                    base: 0x07,
                    body: 0x07,
                    skeleton: "skeleton.nif".into(),
                    skel: skel.clone(),
                    nodes: vec![root_bone],
                    base_scale: 1.0,
                },
                bp,
            ))
            .id();

        let h = app
            .world_mut()
            .resource_mut::<CodemodAnimState>()
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId(0x14),
                asset_path: "meshes/swing.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: true,
            })
            .unwrap();

        // Frame 1: both vanilla and codemod layers coexist on `script_layers`.
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 2);
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Simulate `idles::play_npc_sequences` clearing & rebuilding vanilla `script_layers`
        // between frames — old `truncate(len - count)` would have deleted `vanilla_bound`!
        {
            let mut bp = app.world_mut().get_mut::<BlendPlayer>(rig_entity).unwrap();
            bp.script_layers.clear();
            bp.script_layers.push(ScriptLayer {
                clip: Arc::clone(&vanilla_bound),
                time: 0.2,
                weight: 1.0,
                priority: 1,
                additive: None,
            });
        }
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 2, "vanilla layer must survive rebuild + codemod refresh");
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Stopping codemod layer removes ONLY the codemod clip, preserving vanilla `ActivateAnim`.
        assert!(app.world_mut().resource_mut::<CodemodAnimState>().stop_anim("web_mod", h, 0.0));
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 1, "only codemod layer should be removed");
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Missing `.kf` load fails once and is never retried on subsequent frames.
        let calls_before = app.world().resource::<ClipBank>().load_calls;
        app.world_mut()
            .resource_mut::<CodemodAnimState>()
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId(0x14),
                asset_path: "meshes/missing_does_not_exist.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: true,
            })
            .unwrap();
        app.update();
        app.update();
        app.update();
        assert_eq!(
            app.world().resource::<ClipBank>().load_calls,
            calls_before + 1,
            "failed .kf load must not retry on subsequent frames"
        );
        assert!(app.world().resource::<CodemodAnimState>().anims.is_empty());
    }

    #[test]
    fn failed_play_anim_and_attach_prop_report_finished_handles() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
        use nvf_play::codemod_p2a::fnv_codemod::phase2a::MeshTransform;
        use nvf_play::codemod_p2a::fnv_codemod::phase2b::{
            Phase2bAction, Phase2bCommand, Phase2bHost,
        };

        let mut app = App::new();
        app.init_resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(Update, sync_phase2b_anim_bridge);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "anim_mod",
            InstanceGeneration(1),
            TierKind::Visual,
        );
        let tok_anim = HandleToken::new(11).unwrap();
        let tok_prop = HandleToken::new(12).unwrap();
        {
            let bridge = app.world().resource::<nvf_play::codemod_p2b::Phase2bBridge>();
            // Invalid empty asset path -> `play_anim` returns Err -> must report finished handle.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::PlayAnim {
                owner: owner.clone(),
                token: tok_anim,
                target: 0x14,
                asset_or_kf: String::new(),
                layer: 1,
                blend_in: 0.1,
                speed: 1.0,
                loop_anim: false,
            }));
            // Invalid empty bone name -> `attach_prop_to_bone` returns Err -> must report finished handle.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::AttachPropToBone {
                first_person: false,
                owner: owner.clone(),
                token: tok_prop,
                target: 0x14,
                bone_name: String::new(),
                mesh_asset: "meshes/prop.nif".to_string(),
                local_transform: MeshTransform {
                    translation: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                },
            }));
        }

        app.update();
        let finished = app
            .world()
            .resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .drain_finished_handles();
        assert_eq!(
            finished,
            vec![(owner.clone(), tok_anim), (owner, tok_prop)],
            "failed PlayAnim and AttachPropToBone must reclaim handles immediately"
        );
    }

    #[test]
    fn stop_anim_before_handles_released_preserves_blend_out() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{
            HandleKind, HandleToken, OwnedResource,
        };
        use nvf_play::codemod_p2a::fnv_codemod::phase2b::{
            Phase2bAction, Phase2bCommand, Phase2bHost,
        };
        use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

        let mut app = App::new();
        app.init_resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(Update, sync_phase2b_anim_bridge);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "anim_mod",
            InstanceGeneration(1),
            TierKind::Visual,
        );
        let tok = HandleToken::new(77).unwrap();

        app.world()
            .resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .apply_action(Phase2bAction::Command(Phase2bCommand::PlayAnim {
                owner: owner.clone(),
                token: tok,
                target: 0x14,
                asset_or_kf: "meshes/characters/_male/specialanims/test.kf".to_string(),
                layer: 2,
                blend_in: 0.0,
                speed: 1.0,
                loop_anim: true,
            }));
        app.update();
        assert_eq!(app.world().resource::<CodemodAnimBridgeMap>().anims.len(), 1);
        assert_eq!(app.world().resource::<CodemodAnimState>().anims.len(), 1);

        // Drain StopAnim(blend_out=0.5) followed immediately by HandlesReleased in the same tick.
        {
            let bridge = app.world().resource::<nvf_play::codemod_p2b::Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::StopAnim {
                owner: owner.clone(),
                token: tok,
                blend_out: 0.5,
            }));
            bridge.apply_action(Phase2bAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(tok, OwnedResource::new(HandleKind::Animation, 0))],
            }));
        }
        app.update();

        assert!(
            app.world().resource::<CodemodAnimBridgeMap>().anims.is_empty(),
            "StopAnim + HandlesReleased must detach the bridge handle mapping"
        );
        let anims = &app.world().resource::<CodemodAnimState>().anims;
        assert_eq!(
            anims.len(),
            1,
            "StopAnim(blend_out > 0) before HandlesReleased must keep the blend-out tail alive"
        );
        let anim = anims.values().next().unwrap();
        let stopping = anim.stopping.as_ref().expect("blend-out state must be active");
        assert!((stopping.duration - 0.5).abs() < 1e-6);
    }
}
