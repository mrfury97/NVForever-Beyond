//! Code Mods 0.3 Pillar 2 (`world-builder` / `world.build`) engine adapter (`engine/nvforever`).
//!
//! Connects `nvf_play::codemod_p3b::Phase3bBridge` to:
//! - `NavState::graph_mut()` for runtime local navmesh region baking & clean removal
//! - `codemod_gltf` for Zero-ESP interior `.glb` shells (with static Rapier trimesh colliders) and `[E]` door portal visuals
//! - `AudioOut` / `PcmSound` for looping Zero-ESP interior `ambient_audio`
//! - `SkyState` interior `CellLighting` (ambient + fog) for synthetic interior cells
//! - `Travel` + `events-v03::portal-traversed` dispatch (including safe player return on unload)
//! - Conforming sculpted terrain visual + static Rapier ground collider patches (auto-reverts on clear/unload & rebuilds across exterior travels)

use bevy::asset::RenderAssetUsages;
use bevy::audio::{AudioPlayer, PlaybackMode, PlaybackSettings, Volume};
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use fnv_nav::{RuntimeNavRegion, Space, MAX_RUNTIME_REGION_TRIS};
use fnv_world::lighting::CellLighting;
use nvf_play::audio_out::{stop_sound, SoundCategory, StopReason};
use nvf_play::sfx::PcmSound;
use nvf_play::codemod_p2a::{decode_asset_bytes, Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p3b::{
    EnvironmentKind, NavmeshPatchOp, Phase3bBridge, INTERIOR_SHELL_COLLIDER_FORM_ID,
};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::{Location, PlaySet, Travel};

use crate::codemod_gltf::{
    load_and_spawn_gltf, load_mod_gltf, spawn_cached_gltf_pbr, spawn_parsed_gltf_named_pbr,
    ParsedGltfAsset, ParsedGltfNode,
};
use crate::nav::NavState;
use crate::world::WorldData;

/// System set grouping `WorldBuilderPlugin` systems so `CodemodAssetPrepPlugin` runs strictly before them.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldBuilderSystems;

/// Synthetic physics collider ID window for active terrain sculpt ground patches
/// (`0xFE7F_E000..0xFE7F_EFFF`), leaving the last slot `0xFE7F_EFFF` for the active
/// Zero-ESP interior `.glb` shell static trimesh collider.
const SCULPT_COLLIDER_FORM_BASE: u32 =
    nvf_play::codemods::host_api::phase3b::CODEMOD_SCULPT_COLLIDER_FORM_BASE;
const MAX_SCULPT_COLLIDERS: usize = (nvf_play::codemods::host_api::phase3b::CODEMOD_SCULPT_COLLIDER_FORM_END
    - nvf_play::codemods::host_api::phase3b::CODEMOD_SCULPT_COLLIDER_FORM_BASE
    - 1) as usize;

/// Grid resolution per side for each conforming terrain sculpt pad visual & collider.
const SCULPT_GRID_STEPS: usize = 20;

#[derive(Resource, Default)]
struct WorldBuilderVisuals {
    last_visual_gen: u64,
    last_interior: Option<u32>,
    spawned_interior_root: Option<Entity>,
    spawned_interior_collider: Option<u32>,
    spawned_interior_collider_key: Option<(u32, String)>,
    spawned_interior_audio: Option<Entity>,
    spawned_portal_roots: Vec<Entity>,

    last_sculpt_gen: u64,
    last_sculpt_exterior: bool,
    last_travel_serial: u64,
    spawned_sculpt_roots: Vec<Entity>,
    sculpt_collider_ids: Vec<u32>,
}

/// Build [`CellLighting`] for a Zero-ESP cell (`0xFE7F_B000..0xFE7F_C000`) using its
/// explicit [`EnvironmentKind`] policy (`A4`):
/// - `EnvironmentKind::Interior`: returns interior `CellLighting`
/// - `EnvironmentKind::Exterior` / `EnvironmentKind::ShelteredExterior`: returns `None`
///   so NVForever's exterior sky dome, sun disc, volumetric clouds, directional sun, and
///   cascading shadows illuminate the custom worldspace while `streamer.interior` stays set.
pub(crate) fn zero_esp_cell_lighting(p3b: &Phase3bBridge, cell_id: u32) -> Option<CellLighting> {
    let rec = p3b.interior_cell_by_form(cell_id)?;
    if rec.env.kind != EnvironmentKind::Interior {
        return None;
    }
    let scale = rec.spec.ambient_intensity.clamp(0.0, 8.0);
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let amb = [
        to_u8(rec.spec.ambient_color.r * scale),
        to_u8(rec.spec.ambient_color.g * scale),
        to_u8(rec.spec.ambient_color.b * scale),
    ];
    let fog = [
        to_u8(rec.spec.fog_color.r),
        to_u8(rec.spec.fog_color.g),
        to_u8(rec.spec.fog_color.b),
    ];
    Some(CellLighting {
        ambient: amb,
        directional: [
            to_u8((rec.spec.ambient_color.r * 0.65 + 0.15) * scale),
            to_u8((rec.spec.ambient_color.g * 0.65 + 0.15) * scale),
            to_u8((rec.spec.ambient_color.b * 0.65 + 0.15) * scale),
        ],
        fog_color: fog,
        fog_near: rec.spec.fog_near,
        fog_far: rec.spec.fog_far.max(rec.spec.fog_near + 1.0),
        directional_rotation_xy: 35,
        directional_rotation_z: 65,
        directional_fade: 1.0,
        fog_clip_dist: rec.spec.fog_far.max(2048.0),
        fog_power: 1.0,
    })
}

pub struct WorldBuilderPlugin;

impl Plugin for WorldBuilderPlugin {
    fn build(&self, app: &mut App) {
        // Note: `sync_runtime_navmesh_regions` is scheduled directly in `main.rs`
        // strictly `.after(nav::clear_phase2b_nav_graph)` (and `.before(residents::drive)`
        // when residents are enabled) so `NavState::graph_mut()` always gets exclusive access.
        app.init_resource::<WorldBuilderVisuals>().add_systems(
            Update,
            (
                track_exterior_position,
                drive_world_builder_travels_and_events,
                sync_world_builder_visuals,
                sync_terrain_sculpt_patches,
            )
                .chain()
                .in_set(WorldBuilderSystems)
                .after(PlaySet::Scripts),
        );
    }
}

fn track_exterior_position(
    p3b: Option<Res<Phase3bBridge>>,
    location: Option<Res<Location>>,
    player: Option<Res<Player>>,
) {
    let (Some(p3b), Some(loc), Some(player)) = (p3b, location, player) else {
        return;
    };
    if loc.interior.is_none() {
        p3b.record_exterior_position(loc.world, player.feet, player.heading.to_degrees());
    }
}

fn drive_world_builder_travels_and_events(
    p3b: Option<Res<Phase3bBridge>>,
    mut travel_out: MessageWriter<Travel>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
) {
    let Some(p3b) = p3b else { return };

    let travels = p3b.drain_ready_travels();
    let mut events = p3b.drain_events();
    for pending in travels {
        travel_out.write(pending.travel);
        if let Some(ev) = pending.portal_event {
            events.push(ev);
        }
    }

    if !events.is_empty() {
        if let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) {
            if let Some(rt) = script.rt.as_mut() {
                for ev in events {
                    nvf_play::codemods::dispatch_event_v03(rt, sim, ev);
                }
            }
        }
    }
}

fn extract_walkable_tris_from_node(
    node: &ParsedGltfNode,
    parent_xform: Mat4,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    out: &mut Vec<[[f32; 3]; 3]>,
) {
    if out.len() >= MAX_RUNTIME_REGION_TRIS {
        return;
    }
    let world_xform = parent_xform * node.transform.to_matrix();
    for prim in &node.primitives {
        let Some(VertexAttributeValues::Float32x3(positions)) =
            prim.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        let to_game = |p: [f32; 3]| -> [f32; 3] {
            let v = world_xform.transform_point3(Vec3::from_array(p));
            // Bevy (x, y_up, z_south) -> Game (x, -z_south, y_up)
            [v.x, -v.z, v.y]
        };
        let in_bounds = |g: [f32; 3]| -> bool {
            g[0] >= bounds_min[0]
                && g[0] <= bounds_max[0]
                && g[1] >= bounds_min[1]
                && g[1] <= bounds_max[1]
                && g[2] >= bounds_min[2]
                && g[2] <= bounds_max[2]
        };
        let mut push_tri = |i0: usize, i1: usize, i2: usize| {
            if out.len() >= MAX_RUNTIME_REGION_TRIS {
                return;
            }
            if let (Some(&p0), Some(&p1), Some(&p2)) =
                (positions.get(i0), positions.get(i1), positions.get(i2))
            {
                let g0 = to_game(p0);
                let g1 = to_game(p1);
                let g2 = to_game(p2);
                if in_bounds(g0) || in_bounds(g1) || in_bounds(g2) {
                    out.push([g0, g1, g2]);
                }
            }
        };
        match prim.mesh.indices() {
            Some(Indices::U16(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    push_tri(tri[0] as usize, tri[1] as usize, tri[2] as usize);
                }
            }
            Some(Indices::U32(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    push_tri(tri[0] as usize, tri[1] as usize, tri[2] as usize);
                }
            }
            None => {
                for base in (0..positions.len()).step_by(3) {
                    if base + 2 < positions.len() {
                        push_tri(base, base + 1, base + 2);
                    }
                }
            }
        }
    }
    for child in &node.children {
        extract_walkable_tris_from_node(child, world_xform, bounds_min, bounds_max, out);
    }
}

fn extract_walkable_tris_from_asset(
    asset: &ParsedGltfAsset,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    out: &mut Vec<[[f32; 3]; 3]>,
) {
    for root in &asset.roots {
        extract_walkable_tris_from_node(root, Mat4::IDENTITY, bounds_min, bounds_max, out);
    }
}

/// Extract game-space static trimesh collision (`vertices`, `indices`) from a parsed
/// `.glb`/`.gltf` interior shell so the player collides cleanly with `.glb` walls,
/// floors, desks, and terminals.
fn extract_collision_trimesh_from_node(
    node: &ParsedGltfNode,
    parent_xform: Mat4,
    verts: &mut Vec<[f32; 3]>,
    indices: &mut Vec<[u32; 3]>,
) {
    let max_collision_tris = 524_288; // [design] independent ceiling after import validation.
    if indices.len() >= max_collision_tris {
        return;
    }
    let world_xform = parent_xform * node.transform.to_matrix();
    for prim in &node.primitives {
        let Some(VertexAttributeValues::Float32x3(positions)) =
            prim.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        let base_v = verts.len() as u32;
        for &p in positions {
            let v = world_xform.transform_point3(Vec3::from_array(p));
            verts.push([v.x, -v.z, v.y]);
        }
        let max_v = verts.len() as u32;
        let mut push_idx = |a: u32, b: u32, c: u32| {
            if indices.len() >= max_collision_tris {
                return;
            }
            let (ia, ib, ic) = (base_v + a, base_v + b, base_v + c);
            if ia < max_v && ib < max_v && ic < max_v && ia != ib && ib != ic && ic != ia {
                indices.push([ia, ib, ic]);
            }
        };
        match prim.mesh.indices() {
            Some(Indices::U16(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    push_idx(u32::from(tri[0]), u32::from(tri[1]), u32::from(tri[2]));
                }
            }
            Some(Indices::U32(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    push_idx(tri[0], tri[1], tri[2]);
                }
            }
            None => {
                for base in (0..positions.len() as u32).step_by(3) {
                    if base + 2 < positions.len() as u32 {
                        push_idx(base, base + 1, base + 2);
                    }
                }
            }
        }
    }
    for child in &node.children {
        extract_collision_trimesh_from_node(child, world_xform, verts, indices);
    }
}

pub(crate) fn extract_collision_trimesh_from_asset(
    asset: &ParsedGltfAsset,
) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for root in &asset.roots {
        extract_collision_trimesh_from_node(root, Mat4::IDENTITY, &mut verts, &mut indices);
    }
    (verts, indices)
}

/// Apply queued runtime navmesh region upserts/removals to `NavState::graph_mut()`.
///
/// Must run strictly after `nav::clear_phase2b_nav_graph` (when `Phase2bNavSlot` has
/// dropped its transient `Arc<NavGraph>`). Never drains queued ops unless `graph_mut()`
/// succeeds, so ops are retained and retried automatically if ever busy.
pub(crate) fn sync_runtime_navmesh_regions(
    budget: Option<Res<crate::codemod_gltf::budget::AssetBudget>>,
    p3b: Option<Res<Phase3bBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    nav: Option<ResMut<NavState>>,
    world: Option<Res<WorldData>>,
    location: Option<Res<Location>>,
) {
    let (Some(p3b), Some(mut nav)) = (p3b, nav) else {
        return;
    };
    if !p3b.has_pending_navmesh_ops() {
        return;
    }
    let Some(graph) = nav.graph_mut() else {
        return;
    };
    let ops = p3b.drain_navmesh_ops();
    let default_world = location
        .as_deref()
        .map(|l| l.world)
        .or_else(|| world.as_deref().map(|w| w.world))
        .unwrap_or(0x000D_A726);

    for op in ops {
        match op {
            NavmeshPatchOp::Upsert {
                form_id,
                owner_mod,
                cell_form_id,
                spec,
            } => {
                let space = match cell_form_id {
                    Some(cid) => Space::Interior(cid),
                    None => Space::World(default_world),
                };
                let mut triangles: Vec<[[f32; 3]; 3]> = Vec::with_capacity(spec.surfaces.len() * 2);
                for q in &spec.surfaces {
                    if triangles.len() + 2 > MAX_RUNTIME_REGION_TRIS {
                        break;
                    }
                    triangles.push([q.p0, q.p1, q.p2]);
                    triangles.push([q.p0, q.p2, q.p3]);
                }
                // Also extract upward-facing walkable triangles from the interior's `.glb` shell.
                if let (Some(cid), Some(p2a)) = (cell_form_id, p2a.as_deref()) {
                    if let Some(cell) = p3b.interior_cell_by_form(cid) {
                        if let Some(ref shell) = cell.spec.shell_asset {
                            if let Ok(asset) = load_mod_gltf(budget.as_deref().map(|s| s.effective()).unwrap_or_default(), p2a, &owner_mod, shell, None) {
                                extract_walkable_tris_from_asset(
                                    &asset,
                                    spec.bounds_min,
                                    spec.bounds_max,
                                    &mut triangles,
                                );
                            }
                        }
                    }
                }
                let accepted = graph.upsert_runtime_region(&RuntimeNavRegion {
                    form_id,
                    space,
                    triangles,
                });
                info!(
                    "world-builder: baked navmesh region {:?} (0x{:08X}, {} walkable tris)",
                    spec.region_key, form_id, accepted
                );
            }
            NavmeshPatchOp::Remove { form_id } => {
                if graph.remove_runtime_region(form_id) {
                    info!("world-builder: removed navmesh region 0x{:08X}", form_id);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_world_builder_visuals(
    mut commands: Commands,
    p3b: Option<Res<Phase3bBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    location: Option<Res<Location>>,
    mut phys: Option<ResMut<PhysState>>,
    mut state: ResMut<WorldBuilderVisuals>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    prep_pool: Option<Res<crate::codemod_gltf_prep::CodemodAssetPrepPool>>,
    mut pcm_assets: Option<ResMut<Assets<PcmSound>>>,
) {
    let (Some(p3b), Some(p2a)) = (p3b, p2a) else {
        return;
    };
    let current_interior = location.as_deref().and_then(|l| l.interior);
    let (vis_gen, portals) = p3b.snapshot_portals();
    if vis_gen == state.last_visual_gen && current_interior == state.last_interior {
        return;
    }
    let prev_interior = state.last_interior;
    state.last_visual_gen = vis_gen;
    state.last_interior = current_interior;

    // Despawn previous interior shell visual, ambient audio, & portal visuals.
    // Preserve an active destination shell trimesh collider installed by `phys::travel` (`A3`).
    if let Some(root) = state.spawned_interior_root.take() {
        commands.entity(root).try_despawn();
    }
    let active_cell_and_shell = current_interior.and_then(|id| {
        let cell = p3b.interior_cell_by_form(id)?;
        cell.spec.shell_asset.map(|s| (id, s))
    });
    reconcile_interior_shell_collider(
        phys.as_deref_mut().map(|p| &mut *p.world),
        &mut state,
        prev_interior,
        current_interior,
        active_cell_and_shell.as_ref(),
    );
    if let Some(audio_e) = state.spawned_interior_audio.take() {
        stop_sound(&mut commands, audio_e, StopReason::Script);
    }
    for e in state.spawned_portal_roots.drain(..) {
        commands.entity(e).try_despawn();
    }

    let limits = asset_cache.as_deref().map(|c| c.limits).unwrap_or_default();
    // Spawn active Zero-ESP interior cell shell, static Rapier trimesh collider, ambient audio, & lighting.
    let mut current_cell_key: Option<(String, String)> = None;
    if let Some(int_id) = current_interior {
        if let Some(cell) = p3b.interior_cell_by_form(int_id) {
            current_cell_key = Some((cell.owner.mod_id.to_string(), cell.spec.cell_key.clone()));
            let root = if let Some(ref shell) = cell.spec.shell_asset {
                let cache_key = crate::codemod_gltf_pbr::AssetCacheKey {
                    mod_id: cell.owner.mod_id.to_string(),
                    asset_path: shell.clone(),
                    legacy_profile: limits.legacy_gltf_import,
                };
                // Fast path 1: already cached in CodemodAssetCache (colliders already installed by phys::travel).
                if let (Some(ref mut cache), Some(ref mut pbr_mats)) =
                    (asset_cache.as_deref_mut(), pbr_materials.as_deref_mut())
                {
                    if let Some(entry) = cache.get_hit(&cache_key).cloned() {
                        state.spawned_interior_collider = Some(INTERIOR_SHELL_COLLIDER_FORM_ID);
                        state.spawned_interior_collider_key = Some((int_id, shell.clone()));
                        spawn_cached_gltf_pbr(
                            &mut commands,
                            &mut materials,
                            pbr_mats,
                            &entry,
                            None,
                            Transform::IDENTITY,
                            Visibility::Visible,
                        )
                    } else {
                        let loaded = match prep_pool.as_deref().and_then(|pool| {
                            pool.take_ready_shell_parsed(
                                &cell.owner.mod_id,
                                shell,
                                cache_key.legacy_profile,
                            )
                        }) {
                            Some(asset) => Ok(asset),
                            None => load_mod_gltf(limits, &p2a, &cell.owner.mod_id, shell, None),
                        };
                        match loaded {
                            Ok(asset) => {
                                if state.spawned_interior_collider_key.as_ref() != Some(&(int_id, shell.clone())) {
                                    if let Some(ref mut phys) = phys {
                                        let (verts, indices) = extract_collision_trimesh_from_asset(&asset);
                                        if !indices.is_empty()
                                            && phys.world.add_static_trimesh(
                                                INTERIOR_SHELL_COLLIDER_FORM_ID,
                                                &verts,
                                                &indices,
                                            )
                                        {
                                            state.spawned_interior_collider =
                                                Some(INTERIOR_SHELL_COLLIDER_FORM_ID);
                                            state.spawned_interior_collider_key =
                                                Some((int_id, shell.clone()));
                                        }
                                    }
                                }
                                if let Some(ref mut ibps) = inverse_bindposes {
                                    let entry = match crate::codemod_gltf::insert_parsed_into_cache(
                                        cache, cache_key, asset.upload_bytes(), asset, &mut meshes, &mut materials, pbr_mats, &mut images, ibps,
                                    ) {
                                        Ok(entry) => entry,
                                        Err(err) => {
                                            warn!("world-builder: failed to cache interior shell {shell:?}: {err}");
                                            p3b.report_load_failed(cell.token);
                                            return;
                                        }
                                    };
                                    spawn_cached_gltf_pbr(
                                        &mut commands,
                                        &mut materials,
                                        pbr_mats,
                                        entry,
                                        None,
                                        Transform::IDENTITY,
                                        Visibility::Visible,
                                    )
                                } else {
                                    spawn_parsed_gltf_named_pbr(
                                        &mut commands,
                                        &mut meshes,
                                        &mut materials,
                                        Some(pbr_mats),
                                        &mut images,
                                        asset,
                                        Transform::IDENTITY,
                                        Visibility::Visible,
                                    )
                                    .0
                                }
                            }
                            Err(err) => {
                                warn!("world-builder: failed to load interior shell {shell:?}: {err}");
                                p3b.report_load_failed(cell.token);
                                return;
                            }
                        }
                    }
                } else {
                    match load_mod_gltf(limits, &p2a, &cell.owner.mod_id, shell, None) {
                        Ok(asset) => {
                            if let Some(ref mut phys) = phys {
                                let (verts, indices) = extract_collision_trimesh_from_asset(&asset);
                                if !indices.is_empty()
                                    && phys.world.add_static_trimesh(
                                        INTERIOR_SHELL_COLLIDER_FORM_ID,
                                        &verts,
                                        &indices,
                                    )
                                {
                                    state.spawned_interior_collider =
                                        Some(INTERIOR_SHELL_COLLIDER_FORM_ID);
                                    state.spawned_interior_collider_key =
                                        Some((int_id, shell.clone()));
                                }
                            }
                            spawn_parsed_gltf_named_pbr(
                                &mut commands,
                                &mut meshes,
                                &mut materials,
                                pbr_materials.as_deref_mut(),
                                &mut images,
                                asset,
                                Transform::IDENTITY,
                                Visibility::Visible,
                            )
                            .0
                        }
                        Err(err) => {
                            warn!("world-builder: failed to load interior shell {shell:?}: {err}");
                            p3b.report_load_failed(cell.token);
                            return;
                        }
                    }
                }
            } else {
                commands.spawn((Transform::IDENTITY, Visibility::Visible)).id()
            };

            // Play looping package-confined `ambient_audio` if configured on the interior cell.
            if let (Some(ref audio_path), Some(ref mut pcm_assets)) =
                (&cell.spec.ambient_audio, &mut pcm_assets)
            {
                match p2a
                    .read_mod_asset(
                        &cell.owner.mod_id,
                        audio_path,
                        &[".wav", ".ogg"],
                        MAX_MOD_ASSET_BYTES,
                    )
                    .and_then(|bytes| decode_asset_bytes(audio_path, bytes))
                {
                    Ok(pcm) => {
                        let handle = pcm_assets.add(pcm);
                        let audio_e = commands
                            .spawn((
                                AudioPlayer(handle),
                                PlaybackSettings {
                                    mode: PlaybackMode::Loop,
                                    volume: Volume::Linear(0.55),
                                    ..default()
                                },
                                SoundCategory::Effects,
                            ))
                            .id();
                        state.spawned_interior_audio = Some(audio_e);
                    }
                    Err(err) => {
                        warn!(
                            "world-builder: failed to load interior ambient_audio {audio_path:?}: {err}"
                        );
                    }
                }
            }

            // Add a soft ceiling fill light ONLY for genuine indoor Interior cells (`A4`).
            if cell.env.kind == EnvironmentKind::Interior {
                let light_pos = nvf_play::space::to_bevy([
                    (cell.spec.bounds_min[0] + cell.spec.bounds_max[0]) * 0.5,
                    (cell.spec.bounds_min[1] + cell.spec.bounds_max[1]) * 0.5,
                    (cell.spec.default_spawn.pos[2] + 180.0).min(cell.spec.bounds_max[2] - 16.0),
                ]);
                let light_color = Color::srgb(
                    (cell.spec.ambient_color.r * 0.5 + 0.5).clamp(0.0, 1.0),
                    (cell.spec.ambient_color.g * 0.5 + 0.5).clamp(0.0, 1.0),
                    (cell.spec.ambient_color.b * 0.5 + 0.5).clamp(0.0, 1.0),
                );
                commands.entity(root).with_children(|parent| {
                    parent.spawn((
                        PointLight {
                            color: light_color,
                            intensity: 28_000.0 * cell.spec.ambient_intensity.clamp(0.3, 4.0),
                            range: 1200.0,
                            shadow_maps_enabled: false,
                            ..default()
                        },
                        Transform::from_translation(light_pos),
                    ));
                });
            }
            state.spawned_interior_root = Some(root);
        }
    }

    // Spawn door portal `.glb` visuals belonging to the current space.
    for portal in portals {
        let in_this_space = match (&portal.spec.src_cell, &current_cell_key) {
            (None, None) => true,
            (Some(src), Some((m, k))) => m == portal.owner.mod_id.as_ref() && k == src,
            _ => false,
        };
        if !in_this_space {
            continue;
        }
        let Some(ref visual) = portal.spec.visual_asset else {
            continue;
        };
        let pos = nvf_play::space::to_bevy(portal.spec.src_pos);
        match load_and_spawn_gltf(
            &mut commands,
            &p2a,
            &portal.owner.mod_id,
            visual,
            None,
            Transform::from_translation(pos),
            Visibility::Visible,
            asset_cache.as_deref_mut(),
            &mut meshes,
            &mut materials,
            pbr_materials.as_deref_mut(),
            &mut images,
            inverse_bindposes.as_deref_mut(),
        ) {
            Ok((root, _)) => {
                state.spawned_portal_roots.push(root);
            }
            Err(err) => {
                warn!("world-builder: failed to load portal visual {visual:?}: {err}");
                p3b.report_load_failed(portal.token);
            }
        }
    }
}

/// Reconcile the Zero-ESP shell trimesh collider during visual sync:
/// - Only removes `INTERIOR_SHELL_COLLIDER_FORM_ID` when leaving to a shell-less space or when
///   the same interior cell swaps its `shell_asset` in place without travel.
/// - Preserves destination colliders installed by `phys::travel` across cell-to-cell travel
///   (`prev_interior != current_interior` when `active_cell_and_shell.is_some()`).
fn reconcile_interior_shell_collider(
    phys_world: Option<&mut fnv_phys::PhysWorld>,
    state: &mut WorldBuilderVisuals,
    prev_interior: Option<u32>,
    current_interior: Option<u32>,
    active_cell_and_shell: Option<&(u32, String)>,
) {
    let cell_changed = prev_interior != current_interior;
    let should_remove = match active_cell_and_shell {
        None => state.spawned_interior_collider.is_some(),
        Some(active) => {
            !cell_changed && state.spawned_interior_collider_key.as_ref() != Some(active)
        }
    };
    if should_remove {
        if let Some(fid) = state.spawned_interior_collider.take() {
            if let Some(world) = phys_world {
                world.remove_ref(fid);
            }
        }
        state.spawned_interior_collider_key = None;
    } else if cell_changed {
        if let Some(active) = active_cell_and_shell {
            state.spawned_interior_collider = Some(INTERIOR_SHELL_COLLIDER_FORM_ID);
            state.spawned_interior_collider_key = Some(active.clone());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_terrain_sculpt_patches(
    mut commands: Commands,
    p3b: Option<Res<Phase3bBridge>>,
    location: Option<Res<Location>>,
    mut phys: Option<ResMut<PhysState>>,
    mut state: ResMut<WorldBuilderVisuals>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(p3b) = p3b else { return };
    let is_exterior = location.as_deref().is_none_or(|l| l.interior.is_none());
    let travel_serial = phys.as_deref().map_or(0, |p| p.travel_serial);
    let (sculpt_gen, layers) = p3b.snapshot_sculpt_layers();
    if sculpt_gen == state.last_sculpt_gen
        && is_exterior == state.last_sculpt_exterior
        && travel_serial == state.last_travel_serial
    {
        return;
    }
    state.last_sculpt_gen = sculpt_gen;
    state.last_sculpt_exterior = is_exterior;
    state.last_travel_serial = travel_serial;

    // Cleanly remove previous sculpt visuals & static Rapier ground colliders.
    for e in state.spawned_sculpt_roots.drain(..) {
        commands.entity(e).try_despawn();
    }
    if let Some(ref mut phys) = phys {
        for fid in state.sculpt_collider_ids.drain(..) {
            phys.world.remove_ref(fid);
        }
    } else {
        state.sculpt_collider_ids.clear();
    }

    if !is_exterior || layers.is_empty() {
        return;
    }

    for (idx, rec) in layers.iter().enumerate() {
        let radius = rec.spec.radius;
        let cx = rec.spec.center[0];
        let cy = rec.spec.center[1];
        let n = SCULPT_GRID_STEPS;
        let stride = n + 1;
        let step = (2.0 * radius) / n as f32;

        let mut bevy_positions: Vec<[f32; 3]> = Vec::with_capacity(stride * stride);
        let mut game_positions: Vec<[f32; 3]> = Vec::with_capacity(stride * stride);
        let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(stride * stride);

        for iy in 0..=n {
            for ix in 0..=n {
                let gx = cx - radius + ix as f32 * step;
                let gy = cy - radius + iy as f32 * step;
                let base_z = phys
                    .as_deref()
                    .and_then(|p| p.terrain_z(gx, gy))
                    .unwrap_or(rec.spec.center[2]);
                let gz = p3b.evaluate_terrain_sculpt(gx, gy, base_z) + 1.5;
                game_positions.push([gx, gy, gz]);
                bevy_positions.push(nvf_play::space::to_bevy([gx, gy, gz]).to_array());
                uvs.push([ix as f32 / n as f32, iy as f32 / n as f32]);
            }
        }

        let mut indices_u32: Vec<u32> = Vec::new();
        let mut phys_indices: Vec<[u32; 3]> = Vec::new();
        for iy in 0..n {
            for ix in 0..n {
                let i0 = (iy * stride + ix) as u32;
                let i1 = i0 + 1;
                let i2 = ((iy + 1) * stride + ix) as u32;
                let i3 = i2 + 1;
                // Keep triangles whose quad center lies inside the circular sculpt disc.
                let qx = cx - radius + (ix as f32 + 0.5) * step;
                let qy = cy - radius + (iy as f32 + 0.5) * step;
                if (qx - cx).hypot(qy - cy) > radius {
                    continue;
                }
                indices_u32.extend_from_slice(&[i0, i1, i3, i0, i3, i2]);
                phys_indices.push([i0, i1, i3]);
                phys_indices.push([i0, i3, i2]);
            }
        }

        if phys_indices.is_empty() {
            continue;
        }

        // Static Rapier ground collider patch (bounded strictly inside `SCULPT_COLLIDER_FORM_BASE..INTERIOR_SHELL_COLLIDER_FORM_ID`).
        if idx < MAX_SCULPT_COLLIDERS {
            if let Some(ref mut phys) = phys {
                let collider_id = SCULPT_COLLIDER_FORM_BASE + idx as u32;
                if phys
                    .world
                    .add_static_trimesh(collider_id, &game_positions, &phys_indices)
                {
                    state.sculpt_collider_ids.push(collider_id);
                }
            }
        }

        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, bevy_positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(indices_u32));
        mesh.compute_smooth_normals();

        let color = match rec.spec.splat_color {
            Some(c) => Color::srgba(c.r, c.g, c.b, c.a.max(0.85)),
            None => Color::srgba(0.58, 0.54, 0.48, 0.92),
        };
        let mat = materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.88,
            metallic: 0.05,
            double_sided: true,
            cull_mode: None,
            ..default()
        });
        let entity = commands
            .spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
                Visibility::Visible,
            ))
            .id();
        state.spawned_sculpt_roots.push(entity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemods::host_api::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_play::codemods::host_api::owned_handles::HandleToken;
    use nvf_play::codemods::host_api::phase2b1::Rgba;
    use nvf_play::codemods::host_api::phase3b::{
        InteriorCellSpec, Phase3bAction, Phase3bCommand, Phase3bHost, SpawnPoint,
    };
    use nvf_play::codemod_p3b::EnvironmentSpec;

    #[test]
    fn zero_esp_environment_policy_and_sky_indoors_distinguish_exterior_sheltered_and_interior() {
        let bridge = Phase3bBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "mod.env",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok_int = HandleToken::new(1).unwrap();
        let tok_ext = HandleToken::new(2).unwrap();
        let tok_shelt = HandleToken::new(3).unwrap();

        let make_cell = |key: &str| InteriorCellSpec {
            cell_key: key.into(),
            name: key.into(),
            bounds_min: [-512.0, -512.0, -64.0],
            bounds_max: [512.0, 512.0, 512.0],
            ambient_color: Rgba { r: 0.2, g: 0.2, b: 0.2, a: 1.0 },
            ambient_intensity: 0.2, // Low intensity still stays outdoors if explicitly Exterior!
            fog_color: Rgba { r: 0.1, g: 0.1, b: 0.1, a: 1.0 },
            fog_near: 10.0,
            fog_far: 200.0,
            ambient_audio: None,
            default_spawn: SpawnPoint { pos: [0.0, 0.0, 10.0], yaw: 0.0 },
            shell_asset: None,
            allow_fast_travel: false,
        };
        bridge.apply_actions(&[
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: tok_int,
                    spec: make_cell("c_int"),
                },
            },
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: tok_ext,
                    spec: make_cell("c_ext"),
                },
            },
            Phase3bAction::Command {
                owner: owner.clone(),
                command: Phase3bCommand::DefineInteriorCell {
                    token: tok_shelt,
                    spec: make_cell("c_shelt"),
                },
            },
        ]);

        bridge
            .set_cell_environment(
                &owner,
                tok_ext,
                EnvironmentSpec {
                    kind: EnvironmentKind::Exterior,
                    climate: None,
                },
            )
            .unwrap();
        bridge
            .set_cell_environment(
                &owner,
                tok_shelt,
                EnvironmentSpec {
                    kind: EnvironmentKind::ShelteredExterior,
                    climate: None,
                },
            )
            .unwrap();

        let cells = bridge.snapshot_interiors().1;
        let find = |key: &str| cells.iter().find(|c| c.spec.cell_key == key).unwrap().form_id;
        let id_int = find("c_int");
        let id_ext = find("c_ext");
        let id_shelt = find("c_shelt");

        assert!(zero_esp_cell_lighting(&bridge, id_int).is_some());
        assert!(zero_esp_cell_lighting(&bridge, id_ext).is_none());
        assert!(zero_esp_cell_lighting(&bridge, id_shelt).is_none());

        // `sky::indoors()` uses `sky.interior` for Zero-ESP cells while keeping vanilla interior cells true.
        let mut s_ext = crate::world::Streamer {
            radius: 0,
            loaded: default(),
            fades: default(),
            fade_secs: 0.0,
            settled: true,
            arrival: None,
            per_frame: 1,
            spawning: default(),
            dying: default(),
            ahead: default(),
            hide: default(),
            interior: Some(id_ext),
            light_scale: 1.0,
            managed: default(),
            manage_actors: false,
            stats: default(),
            buffer: default(),
            centre: None,
            waiting: default(),
            model_overrides: default(),
            travels: 0,
            coop_areas: default(),
        };
        let sky_out = crate::sky::SkyState::default();
        assert!(!crate::sky::indoors(Some(&s_ext), Some(&sky_out)));

        let mut sky_in = crate::sky::SkyState::default();
        sky_in.interior = zero_esp_cell_lighting(&bridge, id_int);
        assert!(crate::sky::indoors(Some(&s_ext), Some(&sky_in)));

        s_ext.interior = Some(0x0000_1234);
        assert!(crate::sky::indoors(Some(&s_ext), Some(&sky_out)));
    }

    #[test]
    fn warm_zero_esp_cell_to_cell_travel_preserves_destination_shell_collider() {
        let mut phys = fnv_phys::PhysWorld::new(fnv_phys::PhysParams::default());
        let verts = [
            [-100.0, -100.0, 0.0],
            [100.0, -100.0, 0.0],
            [100.0, 100.0, 0.0],
            [-100.0, 100.0, 0.0],
        ];
        let indices = [[0, 1, 2], [0, 2, 3]];
        assert!(phys.add_static_trimesh(INTERIOR_SHELL_COLLIDER_FORM_ID, &verts, &indices));

        let cell_a = 0x7E00_0001u32;
        let cell_b = 0x7E00_0002u32;
        let mut state = WorldBuilderVisuals {
            spawned_interior_collider: Some(INTERIOR_SHELL_COLLIDER_FORM_ID),
            spawned_interior_collider_key: Some((cell_a, "assets/shell_a.glb".into())),
            ..Default::default()
        };

        // Warm cell_a -> cell_b travel must NOT remove cell_b's trimesh installed by `phys::travel`.
        let dest = (cell_b, "assets/shell_b.glb".into());
        reconcile_interior_shell_collider(
            Some(&mut phys),
            &mut state,
            Some(cell_a),
            Some(cell_b),
            Some(&dest),
        );
        assert_eq!(
            state.spawned_interior_collider,
            Some(INTERIOR_SHELL_COLLIDER_FORM_ID)
        );
        assert_eq!(state.spawned_interior_collider_key, Some(dest));
        // Confirm destination trimesh was NOT removed during warm travel (re-add afterwards for swap test).
        assert!(phys.remove_ref(INTERIOR_SHELL_COLLIDER_FORM_ID));
        assert!(phys.add_static_trimesh(INTERIOR_SHELL_COLLIDER_FORM_ID, &verts, &indices));

        // In-place same-cell shell swap without travel DOES remove old collider for replacement.
        let swapped = (cell_b, "assets/shell_b_v2.glb".into());
        reconcile_interior_shell_collider(
            Some(&mut phys),
            &mut state,
            Some(cell_b),
            Some(cell_b),
            Some(&swapped),
        );
        assert!(state.spawned_interior_collider.is_none());
        assert!(state.spawned_interior_collider_key.is_none());
        assert!(!phys.remove_ref(INTERIOR_SHELL_COLLIDER_FORM_ID));

        // Re-add collider and test exiting to exterior (`active_cell_and_shell = None`) clears it.
        assert!(phys.add_static_trimesh(INTERIOR_SHELL_COLLIDER_FORM_ID, &verts, &indices));
        state.spawned_interior_collider = Some(INTERIOR_SHELL_COLLIDER_FORM_ID);
        state.spawned_interior_collider_key = Some(swapped);
        reconcile_interior_shell_collider(
            Some(&mut phys),
            &mut state,
            Some(cell_b),
            None,
            None,
        );
        assert!(state.spawned_interior_collider.is_none());
        assert!(!phys.remove_ref(INTERIOR_SHELL_COLLIDER_FORM_ID));
    }
}
