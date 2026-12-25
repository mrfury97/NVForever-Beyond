//! Code Mods API 0.4 — Cut 4A Visual/Physics Consumer (`nvforever`):
//! Consumes `Phase4bBridge` debris spawns (backed by real Rapier dynamic rigid bodies in
//! `PhysState`), `AnchoredDir`-confined glTF stage replacement meshes placed at the target's
//! full live Bevy `Transform` (translation + rotation + scale) while hiding and restoring
//! original `WorldRef` / `PropHandle` geometry cleanly, real `PhysWorld::remove_ref` collider
//! disable and real `NavGraph::remove_runtime_region` navmesh invalidation for both target
//! kinds, and owner/handle-scoped retirement cleanup.

use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p4b::{DestructTarget, Phase4bBridge};
use nvf_play::phys::PhysState;
use nvf_play::sim::SimState;
use nvf_play::RefVisual;
use std::collections::BTreeMap;

#[derive(Component)]
pub struct CodemodDebrisChunk {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: u64,
    pub phys_body_id: Option<u64>,
    pub remaining_secs: f32,
}

#[derive(Component)]
pub struct CodemodDestructReplacement {
    pub owner_mod_id: String,
    pub owner_generation: u64,
    pub handle: u64,
}

/// Synthetic FormID base for static Rapier colliders allocated for destructible `PropHandle` targets.
/// Distinct from `HandleToken` raw values and `world-builder` collider ranges (`0x7F00_0000+`).
const DESTRUCT_PROP_COLLIDER_BASE: u32 = 0x7E80_0000;

/// Margin (game units) when matching a destructible target's position against runtime navmesh region bounds.
const NAV_REGION_MATCH_MARGIN: f32 = 64.0;

/// Metadata for a distinct static Rapier collider allocated by `codemod_destruct`
/// for an unbreached `PropHandle`, enabling cleanup on release or owner retirement.
#[derive(Clone, Debug)]
struct AllocatedPropCollider {
    owner_mod_id: String,
    owner_generation: u64,
    destruct_handle: u64,
    collider_id: u32,
}

#[derive(Resource, Default)]
pub struct CodemodDestructAssets {
    shard_mesh: Option<Handle<Mesh>>,
    shard_material: Option<Handle<StandardMaterial>>,
    /// Active stage replacement root entities keyed by destructible handle token.
    replacements: BTreeMap<u64, Entity>,
    /// Original `WorldRef` / `PropHandle` visual entities hidden during stage replacement,
    /// keyed by destructible handle token so they are restored on release or owner retirement.
    hidden_originals: BTreeMap<u64, Vec<Entity>>,
    /// Monotonic sequence for allocating distinct synthetic Rapier collider FormIDs for `PropHandle`s.
    next_prop_collider_seq: u32,
    /// Distinct static Rapier colliders allocated for unbreached `PropHandle` destructibles,
    /// tracked with owner scope so release/retirement never leaks invisible colliders.
    allocated_prop_colliders: Vec<AllocatedPropCollider>,
    /// Registered physics collider FormID per destructible target (supports `PropHandle` & `WorldRef`).
    pub registered_collider_ids: BTreeMap<DestructTargetKey, u32>,
    /// Live runtime navmesh regions `(space, bounds_min, bounds_max)` registered by
    /// `codemod_world_builder`, keyed by their distinct `region_form_id`.
    pub runtime_nav_regions: BTreeMap<u32, (fnv_nav::Space, [f32; 3], [f32; 3])>,
    /// Explicit runtime navmesh region FormID per destructible target (optional override).
    pub registered_nav_regions: BTreeMap<DestructTargetKey, u32>,
    /// Targets whose Rapier collider was removed on breach.
    pub disabled_colliders: Vec<(String, u64, u64, DestructTarget)>,
    /// Targets whose navmesh region was removed on breach.
    pub invalidated_navmesh: Vec<(String, u64, u64, DestructTarget)>,
}

impl CodemodDestructAssets {
    /// Allocate a distinct synthetic Rapier collider FormID for a destructible `PropHandle`.
    pub fn alloc_prop_collider_id(&mut self) -> u32 {
        let id = DESTRUCT_PROP_COLLIDER_BASE.wrapping_add(self.next_prop_collider_seq);
        self.next_prop_collider_seq = self.next_prop_collider_seq.wrapping_add(1);
        id
    }

    /// Associate a destructible target (`WorldRef` or `PropHandle`) with its live physics collider FormID.
    pub fn register_target_collider_id(&mut self, target: DestructTarget, collider_form_id: u32) {
        self.registered_collider_ids
            .insert(DestructTargetKey::from(target), collider_form_id);
    }

    /// Remove any tracked physics collider mapping for a specific collider FormID.
    pub fn unregister_collider_id_value(&mut self, collider_form_id: u32) {
        self.registered_collider_ids
            .retain(|_, fid| *fid != collider_form_id);
        self.allocated_prop_colliders
            .retain(|c| c.collider_id != collider_form_id);
    }

    /// Record a live runtime navmesh region's navigation space and spatial bounds
    /// (`codemod_world_builder` live producer).
    pub fn register_runtime_nav_region_bounds(
        &mut self,
        region_form_id: u32,
        space: fnv_nav::Space,
        bounds_min: [f32; 3],
        bounds_max: [f32; 3],
    ) {
        self.runtime_nav_regions
            .insert(region_form_id, (space, bounds_min, bounds_max));
    }

    /// Remove a live runtime navmesh region's spatial bounds on removal/invalidation.
    pub fn unregister_runtime_nav_region_bounds(&mut self, region_form_id: u32) {
        self.runtime_nav_regions.remove(&region_form_id);
        self.registered_nav_regions
            .retain(|_, fid| *fid != region_form_id);
    }

    /// Associate a destructible target (`WorldRef` or `PropHandle`) with an explicit runtime navmesh region ID.
    #[cfg(test)]
    pub fn register_target_nav_region(&mut self, target: DestructTarget, region_form_id: u32) {
        self.registered_nav_regions
            .insert(DestructTargetKey::from(target), region_form_id);
    }

    pub fn resolve_collider_id(&self, target: DestructTarget) -> Option<u32> {
        let key = DestructTargetKey::from(target);
        if let Some(&id) = self.registered_collider_ids.get(&key) {
            return Some(id);
        }
        match target {
            DestructTarget::WorldRef(r) => Some(r),
            DestructTarget::PropHandle(_) => None,
        }
    }

    /// Resolve the live runtime navmesh region FormID associated with `target`, using explicit
    /// bindings first and then space-scoped, unambiguous spatial containment against
    /// `runtime_nav_regions`. Rejects ambiguous overlaps (`> 1` matching region) and never
    /// falls back to an unverified `WorldRef` self-ID.
    pub fn resolve_nav_region_id_at(
        &self,
        target: DestructTarget,
        active_space: Option<fnv_nav::Space>,
        world_pos: Option<[f32; 3]>,
    ) -> Option<u32> {
        let key = DestructTargetKey::from(target);
        if let Some(&id) = self.registered_nav_regions.get(&key) {
            return Some(id);
        }
        if let (Some(space), Some(pos)) = (active_space, world_pos) {
            let mut matched: Option<u32> = None;
            for (&region_id, &(reg_space, min, max)) in &self.runtime_nav_regions {
                if reg_space != space {
                    continue;
                }
                if pos[0] >= min[0] - NAV_REGION_MATCH_MARGIN
                    && pos[0] <= max[0] + NAV_REGION_MATCH_MARGIN
                    && pos[1] >= min[1] - NAV_REGION_MATCH_MARGIN
                    && pos[1] <= max[1] + NAV_REGION_MATCH_MARGIN
                    && pos[2] >= min[2] - NAV_REGION_MATCH_MARGIN
                    && pos[2] <= max[2] + NAV_REGION_MATCH_MARGIN
                {
                    if matched.is_some() {
                        warn!(
                            "codemod_destruct: ambiguous overlapping navmesh regions at {:?} in {:?}; skipping invalidation",
                            pos, space
                        );
                        return None;
                    }
                    matched = Some(region_id);
                }
            }
            return matched;
        }
        None
    }

    #[cfg(test)]
    pub fn resolve_nav_region_id(&self, target: DestructTarget) -> Option<u32> {
        self.resolve_nav_region_id_at(target, None, None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DestructTargetKey {
    WorldRef(u32),
    PropHandle(u64),
}

impl From<DestructTarget> for DestructTargetKey {
    fn from(t: DestructTarget) -> Self {
        match t {
            DestructTarget::WorldRef(r) => Self::WorldRef(r),
            DestructTarget::PropHandle(h) => Self::PropHandle(h.get()),
        }
    }
}

pub struct CodemodDestructPlugin;

impl Plugin for CodemodDestructPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodDestructAssets>().add_systems(
            Update,
            (
                retire_owner_destructibles,
                spawn_and_sync_destructibles,
                step_debris_chunks,
            )
                .chain(),
        );
    }
}

fn ensure_shard_assets(
    state: &mut CodemodDestructAssets,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> (Handle<Mesh>, Handle<StandardMaterial>) {
    let mesh = state
        .shard_mesh
        .get_or_insert_with(|| meshes.add(Cuboid::new(0.18, 0.14, 0.10)))
        .clone();
    let mat = state
        .shard_material
        .get_or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(0.42, 0.36, 0.30),
                perceptual_roughness: 0.85,
                ..default()
            })
        })
        .clone();
    (mesh, mat)
}

/// Resolve the full Bevy `Transform` (translation + rotation + scale) AND original
/// visual entities for a `WorldRef` or `PropHandle`, hiding originals so replacement
/// geometry never overlaps with intact geometry.
fn resolve_and_hide_target_visuals(
    target: DestructTarget,
    sim: Option<&SimState>,
    vfx: Option<&crate::codemod_vfx::CodemodVfxState>,
    ref_visuals: &mut Query<(Entity, &RefVisual, &GlobalTransform, &mut Visibility)>,
    prop_visuals: &mut Query<(&Transform, &mut Visibility), Without<RefVisual>>,
) -> Option<(Transform, Vec<Entity>)> {
    match target {
        DestructTarget::WorldRef(ref_id) => {
            let mut found_transform: Option<Transform> = None;
            let mut hidden = Vec::new();
            for (entity, rv, gt, mut vis) in ref_visuals.iter_mut() {
                if rv.0 == ref_id {
                    if found_transform.is_none() {
                        let (scale, rot, translation) = gt.to_scale_rotation_translation();
                        // `RefVisual` sits under the -90° X world root; apply +90° X so glTF stands upright.
                        let upright_rot = rot * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                        found_transform = Some(Transform {
                            translation,
                            rotation: upright_rot,
                            scale,
                        });
                    }
                    *vis = Visibility::Hidden;
                    hidden.push(entity);
                }
            }
            if let Some(t) = found_transform {
                return Some((t, hidden));
            }
            // Fallback to SimState full pos + Euler rot + scale if RefVisual is not yet streamed.
            let sim = sim?;
            let id = FormId(ref_id);
            let st = sim.world.peek(id)?;
            let pos = nvf_play::space::to_bevy(st.pos);
            let rot = Quat::from_euler(EulerRot::YXZ, -st.rot[2], -st.rot[0], st.rot[1]);
            let scale = Vec3::splat(st.scale.filter(|s| *s > 0.0).unwrap_or(1.0));
            Some((
                Transform {
                    translation: pos,
                    rotation: rot,
                    scale,
                },
                hidden,
            ))
        }
        DestructTarget::PropHandle(prop_tok) => {
            let entity = vfx?.mesh_root_by_token(prop_tok)?;
            let (tf, mut vis) = prop_visuals.get_mut(entity).ok()?;
            let full_transform = *tf;
            *vis = Visibility::Hidden;
            Some((full_transform, vec![entity]))
        }
    }
}

fn restore_hidden_entities(
    entities: Vec<Entity>,
    ref_visuals: &mut Query<(Entity, &RefVisual, &GlobalTransform, &mut Visibility)>,
    prop_visuals: &mut Query<(&Transform, &mut Visibility), Without<RefVisual>>,
) {
    for entity in entities {
        if let Ok((_, _, _, mut vis)) = ref_visuals.get_mut(entity) {
            *vis = Visibility::Inherited;
        } else if let Ok((_, mut vis)) = prop_visuals.get_mut(entity) {
            *vis = Visibility::Inherited;
        }
    }
}

/// Immediately despawn released or retired destructibles, restore hidden original
/// target visuals, remove Rapier rigid bodies from `PhysState`, and reclaim debris budget.
#[allow(clippy::too_many_arguments)]
fn retire_owner_destructibles(
    mut commands: Commands,
    bridge: Option<Res<Phase4bBridge>>,
    mut phys: Option<ResMut<PhysState>>,
    mut state: ResMut<CodemodDestructAssets>,
    debris_q: Query<(Entity, &CodemodDebrisChunk)>,
    repl_q: Query<(Entity, &CodemodDestructReplacement)>,
    mut ref_visuals: Query<(Entity, &RefVisual, &GlobalTransform, &mut Visibility)>,
    mut prop_visuals: Query<(&Transform, &mut Visibility), Without<RefVisual>>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let mut reclaimed = 0usize;
    let mut despawned_debris = std::collections::HashSet::new();
    let mut despawned_repls = std::collections::HashSet::new();

    // 1. Individual handle releases: clean up ONLY the specific released handle(s).
    for (_owner_id, _owner_gen, tok) in bridge.drain_released_destruct_handles() {
        let raw = tok.get();
        if let Some(repl_entity) = state.replacements.remove(&raw) {
            if despawned_repls.insert(repl_entity) {
                commands.entity(repl_entity).despawn();
            }
        }
        if let Some(hidden) = state.hidden_originals.remove(&raw) {
            restore_hidden_entities(hidden, &mut ref_visuals, &mut prop_visuals);
        }
        for (entity, chunk) in &debris_q {
            if chunk.handle == raw && despawned_debris.insert(entity) {
                if let (Some(body_id), Some(phys)) = (chunk.phys_body_id, phys.as_deref_mut()) {
                    phys.world.remove_debris_body(body_id);
                }
                commands.entity(entity).despawn();
                reclaimed += 1;
            }
        }
        state.disabled_colliders.retain(|(_, _, h, _)| *h != raw);
        state.invalidated_navmesh.retain(|(_, _, h, _)| *h != raw);
        // Remove any unbreached prop static Rapier collider allocated for this handle.
        let mut removed_cids = Vec::new();
        state.allocated_prop_colliders.retain(|c| {
            if c.destruct_handle == raw {
                removed_cids.push(c.collider_id);
                false
            } else {
                true
            }
        });
        for cid in removed_cids {
            if let Some(phys) = phys.as_deref_mut() {
                phys.world.remove_ref(cid);
            }
            state.unregister_collider_id_value(cid);
        }
    }

    // 2. Full owner-generation retirements (mod unload/reload/trap).
    // Deduplicate against `despawned_debris` / `despawned_repls` because `ownership.rs`
    // emits BOTH `ReleaseHandles` and `RetireOwner` in the same frame while Bevy
    // entity despawns are deferred until command flush.
    let retired = bridge.drain_retired_owners();
    for (owner_id, owner_gen) in &retired {
        for (entity, chunk) in &debris_q {
            if chunk.owner_mod_id == *owner_id
                && chunk.owner_generation == *owner_gen
                && despawned_debris.insert(entity)
            {
                if let (Some(body_id), Some(phys)) = (chunk.phys_body_id, phys.as_deref_mut()) {
                    phys.world.remove_debris_body(body_id);
                }
                commands.entity(entity).despawn();
                reclaimed += 1;
            }
        }
        for (entity, repl) in &repl_q {
            if repl.owner_mod_id == *owner_id && repl.owner_generation == *owner_gen {
                if despawned_repls.insert(entity) {
                    commands.entity(entity).despawn();
                }
                state.replacements.remove(&repl.handle);
                if let Some(hidden) = state.hidden_originals.remove(&repl.handle) {
                    restore_hidden_entities(hidden, &mut ref_visuals, &mut prop_visuals);
                }
            }
        }
        state
            .disabled_colliders
            .retain(|(id, gen, _, _)| !(id == owner_id && gen == owner_gen));
        state
            .invalidated_navmesh
            .retain(|(id, gen, _, _)| !(id == owner_id && gen == owner_gen));
        // Remove any unbreached prop static Rapier colliders belonging to the retired owner.
        let mut removed_cids = Vec::new();
        state.allocated_prop_colliders.retain(|c| {
            if c.owner_mod_id == *owner_id && c.owner_generation == *owner_gen {
                removed_cids.push(c.collider_id);
                false
            } else {
                true
            }
        });
        for cid in removed_cids {
            if let Some(phys) = phys.as_deref_mut() {
                phys.world.remove_ref(cid);
            }
            state.unregister_collider_id_value(cid);
        }
    }
    if reclaimed > 0 {
        bridge.release_debris_budget(reclaimed);
    }
}

/// Resolve the live game-space world position `[x, y, z]` of a destructible target
/// (`WorldRef` or `PropHandle`) without modifying visibility.
fn resolve_target_world_pos(
    target: DestructTarget,
    sim: Option<&SimState>,
    vfx: Option<&crate::codemod_vfx::CodemodVfxState>,
    ref_visuals: &Query<(Entity, &RefVisual, &GlobalTransform, &mut Visibility)>,
    prop_visuals: &Query<(&Transform, &mut Visibility), Without<RefVisual>>,
) -> Option<[f32; 3]> {
    match target {
        DestructTarget::WorldRef(ref_id) => {
            for (_, rv, gt, _) in ref_visuals.iter() {
                if rv.0 == ref_id {
                    return Some(nvf_play::space::to_game(gt.translation()));
                }
            }
            sim?.world.peek(FormId(ref_id)).map(|st| st.pos)
        }
        DestructTarget::PropHandle(prop_tok) => {
            let entity = vfx?.mesh_root_by_token(prop_tok)?;
            let (tf, _) = prop_visuals.get(entity).ok()?;
            Some(nvf_play::space::to_game(tf.translation))
        }
    }
}

/// Build an 8-vertex, 12-triangle static box trimesh in game space for a destructible prop collider.
fn static_prop_box_trimesh(center: [f32; 3], half: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let [hx, hy, hz] = half;
    let verts = vec![
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], // bottom
        [4, 6, 5], [4, 7, 6], // top
        [0, 5, 1], [0, 4, 5], // front
        [2, 7, 3], [2, 6, 7], // back
        [0, 3, 7], [0, 7, 4], // left
        [1, 5, 6], [1, 6, 2], // right
    ];
    (verts, indices)
}

#[allow(clippy::too_many_arguments)]
fn spawn_and_sync_destructibles(
    mut commands: Commands,
    bridge: Option<Res<Phase4bBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    (sim, location): (Option<Res<SimState>>, Option<Res<nvf_play::Location>>),
    vfx: Option<Res<crate::codemod_vfx::CodemodVfxState>>,
    mut phys: Option<ResMut<PhysState>>,
    mut nav: Option<ResMut<crate::nav::NavState>>,
    mut state: ResMut<CodemodDestructAssets>,
    mut asset_cache: Option<ResMut<crate::codemod_gltf_pbr::CodemodAssetCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut pbr_materials: Option<ResMut<Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    mut ref_visuals: Query<(Entity, &RefVisual, &GlobalTransform, &mut Visibility)>,
    mut prop_visuals: Query<(&Transform, &mut Visibility), Without<RefVisual>>,
) {
    let Some(bridge) = bridge else {
        return;
    };

    // 0. Ensure every live destructible `PropHandle` with `disable_collision_on_breach`
    // has a real, distinct static Rapier collider registered in `PhysState`.
    if let (Some(vfx_ref), Some(phys_mut)) = (vfx.as_deref(), phys.as_deref_mut()) {
        for (owner_mod_id, owner_generation, destruct_tok, target, wants_collision) in
            bridge.active_destructible_targets()
        {
            if !wants_collision {
                continue;
            }
            let DestructTarget::PropHandle(prop_tok) = target else {
                continue;
            };
            let key = DestructTargetKey::from(target);
            if state.registered_collider_ids.contains_key(&key) {
                continue;
            }
            let Some(entity) = vfx_ref.mesh_root_by_token(prop_tok) else {
                continue;
            };
            let Ok((tf, _)) = prop_visuals.get(entity) else {
                continue;
            };
            let center = nvf_play::space::to_game(tf.translation);
            let half = [
                (tf.scale.x.abs() * 32.0).max(8.0),
                (tf.scale.z.abs() * 32.0).max(8.0),
                (tf.scale.y.abs() * 32.0).max(8.0),
            ];
            let (verts, indices) = static_prop_box_trimesh(center, half);
            let collider_id = state.alloc_prop_collider_id();
            if phys_mut.world.add_static_trimesh(collider_id, &verts, &indices) {
                state.register_target_collider_id(target, collider_id);
                state.allocated_prop_colliders.push(AllocatedPropCollider {
                    owner_mod_id,
                    owner_generation,
                    destruct_handle: destruct_tok.get(),
                    collider_id,
                });
            }
        }
    }

    // 1. Real stage replacement mesh decoding & placement at the target's full Transform,
    //    hiding the original target entity so intact and fractured meshes never overlap.
    for swap in bridge.drain_mesh_swaps() {
        let handle_raw = swap.handle.get();
        let Some((transform, hidden)) = resolve_and_hide_target_visuals(
            swap.target,
            sim.as_deref(),
            vfx.as_deref(),
            &mut ref_visuals,
            &mut prop_visuals,
        ) else {
            warn!(
                "codemod_destruct: target {:?} has no live transform for stage swap {:?}",
                swap.target, swap.replacement_asset
            );
            continue;
        };
        if let Some(prev) = state.replacements.remove(&handle_raw) {
            commands.entity(prev).despawn();
        }
        if !hidden.is_empty() {
            state
                .hidden_originals
                .entry(handle_raw)
                .or_default()
                .extend(hidden);
        }
        let spawned_root = if let Some(p2a) = p2a.as_deref() {
            match crate::codemod_gltf::load_and_spawn_gltf(
                &mut commands,
                p2a,
                &swap.owner_mod_id,
                &swap.replacement_asset,
                None,
                transform,
                Visibility::Inherited,
                asset_cache.as_deref_mut(),
                &mut meshes,
                &mut materials,
                pbr_materials.as_deref_mut(),
                &mut images,
                Some(&mut inverse_bindposes),
            ) {
                Ok((root, _)) => Some(root),
                Err(err) => {
                    warn!(
                        "codemod_destruct: failed to load replacement glTF {:?} for {}: {}",
                        swap.replacement_asset, swap.owner_mod_id, err
                    );
                    // Restore original visibility if replacement failed to decode!
                    if let Some(origs) = state.hidden_originals.remove(&handle_raw) {
                        restore_hidden_entities(origs, &mut ref_visuals, &mut prop_visuals);
                    }
                    None
                }
            }
        } else {
            None
        };
        if let Some(root) = spawned_root {
            commands.entity(root).insert(CodemodDestructReplacement {
                owner_mod_id: swap.owner_mod_id,
                owner_generation: swap.owner_generation,
                handle: handle_raw,
            });
            state.replacements.insert(handle_raw, root);
        }
    }

    // 2. Real Rapier collider removal on breach for BOTH WorldRef and registered PropHandle.
    for op in bridge.drain_collision_disables() {
        if let (Some(collider_id), Some(phys)) =
            (state.resolve_collider_id(op.target), phys.as_deref_mut())
        {
            phys.world.remove_ref(collider_id);
            state.unregister_collider_id_value(collider_id);
        }
        state.disabled_colliders.push((
            op.owner_mod_id,
            op.owner_generation,
            op.handle.get(),
            op.target,
        ));
    }

    // 3. Real runtime navmesh region removal on breach for BOTH WorldRef and registered PropHandle.
    let active_space = Some(match location.as_deref().and_then(|l| l.interior) {
        Some(cid) => fnv_nav::Space::Interior(cid),
        None => fnv_nav::Space::World(location.as_deref().map_or(0x000D_A726, |l| l.world)),
    });
    for op in bridge.drain_navmesh_invalidations() {
        let world_pos = resolve_target_world_pos(
            op.target,
            sim.as_deref(),
            vfx.as_deref(),
            &ref_visuals,
            &prop_visuals,
        );
        if let (Some(region_id), Some(nav)) = (
            state.resolve_nav_region_id_at(op.target, active_space, world_pos),
            nav.as_deref_mut(),
        ) {
            if let Some(graph) = nav.graph_mut() {
                graph.remove_runtime_region(region_id);
            }
            state.unregister_runtime_nav_region_bounds(region_id);
        }
        state.invalidated_navmesh.push((
            op.owner_mod_id,
            op.owner_generation,
            op.handle.get(),
            op.target,
        ));
    }

    // 4. Bounded visible debris chunks backed by real Rapier dynamic rigid bodies.
    for spawn in bridge.drain_pending_debris() {
        let (mesh, mat) = ensure_shard_assets(&mut state, &mut meshes, &mut materials);
        let count = spawn.debris.chunk_count;
        let base_pos = Vec3::from_array(spawn.impact_point);
        let base_imp = Vec3::from_array(spawn.impulse) * spawn.debris.impulse_scale;
        for i in 0..count {
            let angle = (i as f32 / count.max(1) as f32) * std::f32::consts::TAU;
            let scatter = Vec3::new(angle.cos() * 48.0, angle.sin() * 48.0, 96.0);
            let linvel = base_imp + scatter;
            let phys_body_id = phys.as_deref_mut().and_then(|p| {
                p.world
                    .spawn_debris_box(base_pos.to_array(), [6.0, 5.0, 4.0], linvel.to_array())
            });
            commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(nvf_play::space::to_bevy(base_pos.to_array())),
                CodemodDebrisChunk {
                    owner_mod_id: spawn.owner_mod_id.clone(),
                    owner_generation: spawn.owner_generation,
                    handle: spawn.handle.get(),
                    phys_body_id,
                    remaining_secs: spawn.debris.lifetime_secs,
                },
            ));
        }
    }
}

/// Sync debris entity transforms from live Rapier rigid bodies and remove expired
/// bodies from `PhysState` + Bevy ECS, releasing debris quota cleanly.
fn step_debris_chunks(
    mut commands: Commands,
    time: Res<Time>,
    bridge: Option<Res<Phase4bBridge>>,
    mut phys: Option<ResMut<PhysState>>,
    mut query: Query<(Entity, &mut Transform, &mut CodemodDebrisChunk)>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let mut despawned = 0usize;
    for (entity, mut transform, mut chunk) in &mut query {
        chunk.remaining_secs -= dt;
        if chunk.remaining_secs <= 0.0 {
            if let (Some(body_id), Some(phys)) = (chunk.phys_body_id, phys.as_deref_mut()) {
                phys.world.remove_debris_body(body_id);
            }
            commands.entity(entity).despawn();
            despawned += 1;
            continue;
        }
        if let (Some(body_id), Some(phys)) = (chunk.phys_body_id, phys.as_deref()) {
            if let Some((pos, q)) = phys.world.debris_pose(body_id) {
                transform.translation = nvf_play::space::to_bevy(pos);
                transform.rotation = Quat::from_xyzw(q[0], q[2], -q[1], q[3]).normalize();
            }
        }
    }
    if despawned > 0 {
        if let Some(bridge) = bridge {
            bridge.release_debris_budget(despawned);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    use fnv_nav::{NavGraph, RuntimeNavRegion, Space};
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;

    #[test]
    fn world_ref_full_transform_hide_and_restore_on_release() {
        let mut world = World::new();
        let orig_scale = Vec3::new(1.5, 2.0, 1.25);
        let orig_rot = Quat::from_rotation_y(0.75);
        let orig_pos = Vec3::new(10.0, 20.0, 30.0);
        let gt = GlobalTransform::from(Transform {
            translation: orig_pos,
            rotation: orig_rot,
            scale: orig_scale,
        });
        let entity = world
            .spawn((RefVisual(0x4242), gt, Visibility::Inherited))
            .id();

        type RefVisualQuery<'w, 's> = Query<
            'w,
            's,
            (
                Entity,
                &'static RefVisual,
                &'static GlobalTransform,
                &'static mut Visibility,
            ),
        >;
        type PlainVisualQuery<'w, 's> =
            Query<'w, 's, (&'static Transform, &'static mut Visibility), Without<RefVisual>>;
        let mut sys_state: SystemState<(RefVisualQuery<'_, '_>, PlainVisualQuery<'_, '_>)> =
            SystemState::new(&mut world);

        let (tf, hidden) = {
            let (mut r, mut p) = sys_state.get_mut(&mut world).unwrap();
            resolve_and_hide_target_visuals(
                DestructTarget::WorldRef(0x4242),
                None,
                None,
                &mut r,
                &mut p,
            )
            .expect("WorldRef visual resolved")
        };
        assert_eq!(hidden, vec![entity]);
        assert!((tf.translation - orig_pos).length() < 1e-4);
        assert!((tf.scale - orig_scale).length() < 1e-4);
        assert_eq!(*world.get::<Visibility>(entity).unwrap(), Visibility::Hidden);

        {
            let (mut r, mut p) = sys_state.get_mut(&mut world).unwrap();
            restore_hidden_entities(hidden, &mut r, &mut p);
        }
        assert_eq!(
            *world.get::<Visibility>(entity).unwrap(),
            Visibility::Inherited
        );
    }

    #[test]
    fn tracked_navmesh_region_and_prop_collider_ids_remove_cleanly() {
        let mut assets = CodemodDestructAssets::default();
        let prop_target = DestructTarget::PropHandle(HandleToken::new(99).unwrap());
        assets.register_target_collider_id(prop_target, 0x7F00_0001);
        assets.register_target_nav_region(prop_target, 0x7F00_0002);
        assert_eq!(assets.resolve_collider_id(prop_target), Some(0x7F00_0001));
        assert_eq!(assets.resolve_nav_region_id(prop_target), Some(0x7F00_0002));

        let mut graph = NavGraph::default();
        let added = graph.upsert_runtime_region(&RuntimeNavRegion {
            form_id: 0x7F00_0002,
            space: Space::Interior(0),
            triangles: vec![[[0.0, 0.0, 0.0], [64.0, 0.0, 0.0], [0.0, 64.0, 0.0]]],
        });
        assert_eq!(added, 1);
        assert!(graph.remove_runtime_region(assets.resolve_nav_region_id(prop_target).unwrap()));
        assert!(!graph.remove_runtime_region(0x7F00_0002));
    }

    #[test]
    fn same_frame_release_and_retire_deduplicates_debris_reclamation() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, OwnedResource};
        use nvf_play::codemod_p2a::fnv_codemod::phase4b::{
            DebrisSpec, DestructibleSpec, Phase4bCommand, Phase4bHost,
        };

        let bridge = Phase4bBridge::new();
        let owner_a = OwnerScope::new(
            SessionEpoch(1),
            "mod-a",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let owner_b = OwnerScope::new(
            SessionEpoch(1),
            "mod-b",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok_a = HandleToken::new(101).unwrap();
        let tok_b = HandleToken::new(202).unwrap();

        let make_spec = |chunks| DestructibleSpec {
            max_hp: 10.0,
            stages: vec![],
            debris: Some(DebrisSpec {
                chunk_count: chunks,
                chunk_asset: None,
                impulse_scale: 1.0,
                lifetime_secs: 5.0,
            }),
            disable_collision_on_breach: false,
            invalidate_navmesh: false,
        };

        bridge
            .execute(Phase4bCommand::RegisterDestructible {
                owner: owner_a.clone(),
                token: tok_a,
                target: DestructTarget::WorldRef(0x1001),
                spec: make_spec(3),
            })
            .unwrap();
        bridge
            .execute(Phase4bCommand::RegisterDestructible {
                owner: owner_b.clone(),
                token: tok_b,
                target: DestructTarget::WorldRef(0x1002),
                spec: make_spec(2),
            })
            .unwrap();
        // Fracture both so 3 + 2 = 5 debris chunks are reserved in budget and drained as spawned.
        bridge
            .execute(Phase4bCommand::FractureProp {
                owner: owner_a.clone(),
                token: tok_a,
                impact_point: [0.0; 3],
                impulse: [0.0; 3],
                damage: 50.0,
            })
            .unwrap();
        bridge
            .execute(Phase4bCommand::FractureProp {
                owner: owner_b.clone(),
                token: tok_b,
                impact_point: [0.0; 3],
                impulse: [0.0; 3],
                damage: 50.0,
            })
            .unwrap();
        let drained = bridge.drain_pending_debris();
        assert_eq!(drained.len(), 2);
        assert_eq!(bridge.active_debris_budget_used(), 5);

        let mut app = App::new();
        app.insert_resource(bridge.clone());
        app.init_resource::<CodemodDestructAssets>();
        app.add_systems(Update, retire_owner_destructibles);

        // Spawn 3 debris entities for mod-a and 2 for mod-b.
        for _ in 0..3 {
            app.world_mut().spawn(CodemodDebrisChunk {
                owner_mod_id: "mod-a".into(),
                owner_generation: 1,
                handle: tok_a.get(),
                phys_body_id: None,
                remaining_secs: 5.0,
            });
        }
        for _ in 0..2 {
            app.world_mut().spawn(CodemodDebrisChunk {
                owner_mod_id: "mod-b".into(),
                owner_generation: 1,
                handle: tok_b.get(),
                phys_body_id: None,
                remaining_secs: 5.0,
            });
        }

        // Emit BOTH ReleaseHandles AND RetireOwner for mod-a in the SAME frame (exact ownership.rs behavior).
        bridge
            .execute(Phase4bCommand::ReleaseHandles {
                owner: owner_a.clone(),
                released: vec![(tok_a, OwnedResource::new(HandleKind::Destructible, 0))],
            })
            .unwrap();
        bridge
            .execute(Phase4bCommand::RetireOwner { owner: owner_a })
            .unwrap();

        app.update();

        // Exact single reclamation: 5 - 3 = 2 (NOT 5 - 6 = 0!), and mod-b's 2 entities remain alive.
        assert_eq!(
            bridge.active_debris_budget_used(),
            2,
            "same-frame ReleaseHandles + RetireOwner must not double-reclaim debris budget"
        );
        let remaining: Vec<String> = app
            .world_mut()
            .query::<&CodemodDebrisChunk>()
            .iter(app.world())
            .map(|c| c.owner_mod_id.clone())
            .collect();
        assert_eq!(remaining, vec!["mod-b".to_string(), "mod-b".to_string()]);
    }

    #[test]
    fn prop_destructible_production_collider_and_distinct_nav_region_removal() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::phase3b::{
            NavmeshQuad, NavmeshRegionSpec, Phase3bAction, Phase3bCommand, Phase3bHost,
        };
        use nvf_play::codemod_p2a::fnv_codemod::phase4b::{
            DestructibleSpec, Phase4bCommand, Phase4bHost,
        };
        use nvf_play::codemod_p3b::Phase3bBridge;

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "destruct-e2e-mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let prop_tok = HandleToken::new(42).unwrap();
        let destruct_tok = HandleToken::new(43).unwrap();
        let nav_tok = HandleToken::new(44).unwrap();

        let p3b = Phase3bBridge::new();
        p3b.apply_actions(&[Phase3bAction::Command {
            owner: owner.clone(),
            command: Phase3bCommand::BakeNavmeshRegion {
                token: nav_tok,
                spec: NavmeshRegionSpec {
                    region_key: "barricade_lane".into(),
                    cell: None,
                    bounds_min: [0.0, 0.0, -50.0],
                    bounds_max: [200.0, 200.0, 150.0],
                    surfaces: vec![NavmeshQuad {
                        p0: [0.0, 0.0, 0.0],
                        p1: [200.0, 0.0, 0.0],
                        p2: [200.0, 200.0, 0.0],
                        p3: [0.0, 200.0, 0.0],
                    }],
                },
            },
        }]);

        let p4b = Phase4bBridge::new();
        p4b.execute(Phase4bCommand::RegisterDestructible {
            owner: owner.clone(),
            token: destruct_tok,
            target: DestructTarget::PropHandle(prop_tok),
            spec: DestructibleSpec {
                max_hp: 25.0,
                stages: vec![],
                debris: None,
                disable_collision_on_breach: true,
                invalidate_navmesh: true,
            },
        })
        .unwrap();

        let mut app = App::new();
        app.insert_resource(p3b);
        app.insert_resource(p4b.clone());
        app.init_resource::<PhysState>();
        app.insert_resource(crate::nav::NavState::from_graph(std::sync::Arc::new(
            NavGraph::default(),
        )));
        app.init_resource::<CodemodDestructAssets>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<SkinnedMeshInverseBindposes>>();

        let prop_bevy_pos = nvf_play::space::to_bevy([100.0, 100.0, 20.0]);
        let prop_entity = app
            .world_mut()
            .spawn((Transform::from_translation(prop_bevy_pos), Visibility::Inherited))
            .id();
        let mut vfx = crate::codemod_vfx::CodemodVfxState::default();
        vfx.insert_test_mesh_root(owner.clone(), prop_tok, prop_entity);
        app.insert_resource(vfx);

        app.add_systems(
            Update,
            (
                crate::codemod_world_builder::sync_runtime_navmesh_regions,
                spawn_and_sync_destructibles,
            )
                .chain(),
        );

        // Frame 1: production systems install the runtime navmesh region AND allocate a distinct Rapier collider for PropHandle(42).
        app.update();
        let (collider_id, region_id) = {
            let assets = app.world().resource::<CodemodDestructAssets>();
            let cid = assets
                .resolve_collider_id(DestructTarget::PropHandle(prop_tok))
                .expect("production system must bind a static collider for PropHandle");
            assert_ne!(
                cid,
                prop_tok.get() as u32,
                "PropHandle collider FormID must be distinct from the raw HandleToken"
            );
            let (&rid, _) = assets
                .runtime_nav_regions
                .iter()
                .next()
                .expect("sync_runtime_navmesh_regions must register live navmesh region bounds");
            assert_ne!(
                rid,
                prop_tok.get() as u32,
                "navmesh region FormID must be distinct from the destructible target ID"
            );
            (cid, rid)
        };

        // Frame 2: breach the destructible prop through Phase4bCommand::FractureProp.
        p4b.execute(Phase4bCommand::FractureProp {
            owner,
            token: destruct_tok,
            impact_point: [100.0, 100.0, 20.0],
            impulse: [0.0; 3],
            damage: 50.0,
        })
        .unwrap();
        app.update();

        // Both the distinct Rapier collider AND the distinct runtime navmesh region must ALREADY be removed!
        let removed_again_phys = app
            .world_mut()
            .resource_mut::<PhysState>()
            .world
            .remove_ref(collider_id);
        assert!(
            !removed_again_phys,
            "production breach handler must have removed PropHandle's distinct Rapier collider"
        );
        let removed_again_nav = app
            .world_mut()
            .resource_mut::<crate::nav::NavState>()
            .graph_mut()
            .unwrap()
            .remove_runtime_region(region_id);
        assert!(
            !removed_again_nav,
            "production breach handler must have removed the covering distinct runtime navmesh region"
        );
    }

    #[test]
    fn unbreached_prop_collider_removed_on_release_and_owner_retire() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, OwnedResource};
        use nvf_play::codemod_p2a::fnv_codemod::phase4b::{
            DestructibleSpec, Phase4bCommand, Phase4bHost,
        };

        let owner_a = OwnerScope::new(
            SessionEpoch(1),
            "unbreached-a",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let owner_b = OwnerScope::new(
            SessionEpoch(1),
            "unbreached-b",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let prop_a = HandleToken::new(501).unwrap();
        let dest_a = HandleToken::new(502).unwrap();
        let prop_b = HandleToken::new(601).unwrap();
        let dest_b = HandleToken::new(602).unwrap();

        let p4b = Phase4bBridge::new();
        for (owner, dtok, ptok) in [
            (owner_a.clone(), dest_a, prop_a),
            (owner_b.clone(), dest_b, prop_b),
        ] {
            p4b.execute(Phase4bCommand::RegisterDestructible {
                owner,
                token: dtok,
                target: DestructTarget::PropHandle(ptok),
                spec: DestructibleSpec {
                    max_hp: 100.0,
                    stages: vec![],
                    debris: None,
                    disable_collision_on_breach: true,
                    invalidate_navmesh: false,
                },
            })
            .unwrap();
        }

        let mut app = App::new();
        app.insert_resource(p4b.clone());
        app.init_resource::<PhysState>();
        app.init_resource::<CodemodDestructAssets>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<SkinnedMeshInverseBindposes>>();

        let ent_a = app
            .world_mut()
            .spawn((Transform::from_translation(nvf_play::space::to_bevy([10.0, 20.0, 30.0])), Visibility::Inherited))
            .id();
        let ent_b = app
            .world_mut()
            .spawn((Transform::from_translation(nvf_play::space::to_bevy([80.0, 90.0, 30.0])), Visibility::Inherited))
            .id();
        let mut vfx = crate::codemod_vfx::CodemodVfxState::default();
        vfx.insert_test_mesh_root(owner_a.clone(), prop_a, ent_a);
        vfx.insert_test_mesh_root(owner_b.clone(), prop_b, ent_b);
        app.insert_resource(vfx);
        app.add_systems(
            Update,
            (retire_owner_destructibles, spawn_and_sync_destructibles).chain(),
        );

        // Frame 1: both unbreached props receive distinct Rapier colliders.
        app.update();
        let (cid_a, cid_b) = {
            let assets = app.world().resource::<CodemodDestructAssets>();
            (
                assets.resolve_collider_id(DestructTarget::PropHandle(prop_a)).unwrap(),
                assets.resolve_collider_id(DestructTarget::PropHandle(prop_b)).unwrap(),
            )
        };

        // Release intact prop A by handle, retire intact owner B completely (neither was breached!).
        p4b.execute(Phase4bCommand::ReleaseHandles {
            owner: owner_a,
            released: vec![(dest_a, OwnedResource::new(HandleKind::Destructible, 0))],
        })
        .unwrap();
        p4b.execute(Phase4bCommand::RetireOwner { owner: owner_b })
            .unwrap();
        app.update();

        let assets = app.world().resource::<CodemodDestructAssets>();
        assert!(assets.resolve_collider_id(DestructTarget::PropHandle(prop_a)).is_none());
        assert!(assets.resolve_collider_id(DestructTarget::PropHandle(prop_b)).is_none());
        let mut phys = app.world_mut().resource_mut::<PhysState>();
        assert!(!phys.world.remove_ref(cid_a), "released intact prop collider must be removed from PhysWorld");
        assert!(!phys.world.remove_ref(cid_b), "retired intact prop collider must be removed from PhysWorld");
    }

    #[test]
    fn nav_region_matching_is_space_scoped_and_rejects_ambiguous_overlaps() {
        let mut assets = CodemodDestructAssets::default();
        let space_a = Space::Interior(0xA001);
        let space_b = Space::Interior(0xA002);
        let pos = [100.0, 100.0, 20.0];
        let target = DestructTarget::WorldRef(0x9999);

        // (a) Identical coordinates in two different interiors: only the matching space resolves.
        assets.register_runtime_nav_region_bounds(0x7F00_0010, space_a, [0.0, 0.0, -10.0], [200.0, 200.0, 100.0]);
        assets.register_runtime_nav_region_bounds(0x7F00_0020, space_b, [0.0, 0.0, -10.0], [200.0, 200.0, 100.0]);
        assert_eq!(
            assets.resolve_nav_region_id_at(target, Some(space_a), Some(pos)),
            Some(0x7F00_0010)
        );
        assert_eq!(
            assets.resolve_nav_region_id_at(target, Some(space_b), Some(pos)),
            Some(0x7F00_0020)
        );
        // Unrelated space with no region must NOT fall back to WorldRef self-ID (0x9999).
        assert_eq!(
            assets.resolve_nav_region_id_at(target, Some(Space::Interior(0xA003)), Some(pos)),
            None
        );

        // (b) Two overlapping regions in the SAME space -> ambiguous -> returns None cleanly.
        assets.register_runtime_nav_region_bounds(0x7F00_0011, space_a, [50.0, 50.0, -10.0], [150.0, 150.0, 100.0]);
        assert_eq!(
            assets.resolve_nav_region_id_at(target, Some(space_a), Some(pos)),
            None
        );
    }
}
