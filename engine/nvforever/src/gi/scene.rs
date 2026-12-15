//! Persistent hardware ray-tracing scene layer (BLAS + TLAS + light/material extraction)
//! for Two-Level Radiance Caching GI-1.0 (`crate::gi`).
//!
//! Zero-copy BLAS builds point directly at Bevy's `MeshAllocator` vertex/index slab
//! buffers (`BufferUsages::BLAS_INPUT`), rebuilt automatically whenever
//! `meshes_displaced_by_slab_growth()` reports a relocated mesh, and never compacted
//! (avoids the `wgpu-core` 30.0.1 lock-order hazard).

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::{AssetId, Assets};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, ViewVisibility};
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::pbr::{MeshMaterial3d, NvfGiBindings, StandardMaterial};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Buffer, BufferDescriptor, BufferUsages, ShaderType, Tlas};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::RenderEntity;
use bevy::render::Extract;
use nvf_assets::nif_material::NifMaterial;

use crate::fly::FlyCam;
use crate::grass::GrassChunk;
use crate::sky::{light_unit, CloudLayer, SkyDome, SkyState, Sun};
use crate::terrain::TerrainMaterial;

use super::GiTuning;

/// Maximum instances packed into the single world TLAS per frame.
pub const MAX_TLAS_INSTANCES: usize = 16_384;
/// Maximum dynamic local point/spot lights extracted into the trace uniform/storage list.
pub const MAX_GI_LIGHTS: usize = 128;
/// World-space cutoff radius around the main camera for near TLAS instance collection (game units).
pub const MAX_INSTANCE_RANGE: f32 = 10_000.0;
/// Extended reach for large far-field LOD buildings/mountains/cliffs so low sun & skyline shadows work outdoors.
pub const MAX_FAR_LOD_RANGE: f32 = 35_000.0;
/// Minimum world-space bounding radius (game units) required for an instance beyond `MAX_INSTANCE_RANGE`.
const FAR_LOD_MIN_RADIUS: f32 = 400.0;
/// Maximum distant LOD instances admitted into the TLAS per extraction scan.
const MAX_FAR_LOD_INSTANCES: usize = 256;
/// Cap on new BLAS builds per frame to prevent streaming hitches in dense modded cells.
const MAX_BLAS_BUILDS_PER_FRAME: usize = 24;

static VALIDATION_ERROR_TRIPPED: AtomicBool = AtomicBool::new(false);

pub fn hardware_validation_tripped() -> bool {
    VALIDATION_ERROR_TRIPPED.load(Ordering::Relaxed)
}

/// Convert a Bevy `GlobalTransform` into a `wgpu::TlasInstance` row-major 3x4 matrix.
#[inline]
pub fn affine_to_row_major_3x4(t: &GlobalTransform) -> [f32; 12] {
    let a = t.affine();
    let x = a.matrix3.x_axis;
    let y = a.matrix3.y_axis;
    let z = a.matrix3.z_axis;
    let p = a.translation;
    [
        x.x, y.x, z.x, p.x,
        x.y, y.y, z.y, p.y,
        x.z, y.z, z.z, p.z,
    ]
}

/// GPU per-instance surface data indexed by `RayIntersection::instance_custom_data`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
#[repr(C)]
pub struct GiInstanceGpu {
    /// rgb: linear diffuse albedo, w: roughness
    pub albedo_roughness: Vec4,
    /// rgb: linear pre-exposure emissive radiance, w: metallic
    pub emissive_metallic: Vec4,
}

/// GPU local light entry for multi-bounce / first-hit shading inside trace rays.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
#[repr(C)]
pub struct GiLightGpu {
    /// xyz: world position, w: range
    pub pos_range: Vec4,
    /// rgb: pre-exposure linear color * lumens / (4*PI*PI), w: light_type (0=point, 1=spot)
    pub color_type: Vec4,
    /// xyz: spot forward direction (unit), w: cos(outer_angle)
    pub dir_outer: Vec4,
    /// x: cos(inner_angle), yzw: unused
    pub spot_params: Vec4,
}

/// Header + camera + sky/sun state uploaded once per frame for GI passes.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
#[repr(C)]
pub struct GiSceneUniform {
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    pub prev_view_proj: Mat4,
    /// xyz: camera world pos, w: prev_view_proj_valid (>0.5)
    pub cam_pos: Vec4,
    /// xyz: direction toward sun (unit), w: sun shadow valid (>0.5)
    pub sun_dir: Vec4,
    /// rgb: pre-exposure linear sun radiance scale (illuminance * color / PI), w: physical_pbr (>0.5)
    pub sun_rad: Vec4,
    /// rgb: sky zenith pre-exposure linear radiance, w: is_interior (>0.5)
    pub sky_zenith: Vec4,
    /// rgb: sky horizon/ambient pre-exposure linear radiance, w: exposure
    pub sky_horizon: Vec4,
    /// x: gi_width, y: gi_height, z: full_width, w: full_height
    pub dims: Vec4,
    /// x: probe_cols, y: probe_rows, z: frame_index (u32 bits as f32), w: light_count (as f32)
    pub counts: Vec4,
    /// x: rays_per_probe, y: temporal_blend, z: hash_cell_size, w: emissive_boost
    pub settings: Vec4,
    /// x: bounce_strength, y: sky_occlusion, z: debug_view, w: vertex_return_supported (>0.5)
    pub render_params: Vec4,
    /// x: physical_sky_clearness, y: sky_dir_scale, z: has_motion_vectors (>0.5), w: sun_vis_active (>0.5)
    pub sky_params: Vec4,
}

#[derive(Clone, Debug)]
pub struct ExtractedInstance {
    pub mesh_id: AssetId<Mesh>,
    pub transform: [f32; 12],
    pub dist_sq: f32,
    pub gpu: GiInstanceGpu,
}

#[derive(Resource, Default)]
pub struct GiExtractedScene {
    pub enabled: bool,
    pub instances_updated: bool,
    pub quality: u32,
    pub bounce_strength: f32,
    pub sky_occlusion: f32,
    pub emissive_boost: f32,
    pub temporal_blend: f32,
    pub hash_cell_size: f32,
    pub debug_view: u32,
    pub physical_pbr: bool,
    pub is_interior: bool,
    pub cam_pos: Vec3,
    pub sun_dir: Vec3,
    pub sun_rad: Vec3,
    pub sun_enabled: bool,
    pub sky_zenith: Vec3,
    pub sky_horizon: Vec3,
    pub sky_clearness: f32,
    pub sky_dir_scale: f32,
    pub instances: Vec<ExtractedInstance>,
    pub lights: Vec<GiLightGpu>,
}

fn color_to_linear_rgb(c: Color) -> Vec3 {
    let l = c.to_linear();
    Vec3::new(l.red.max(0.0), l.green.max(0.0), l.blue.max(0.0))
}

fn material_albedo(
    base: Color,
    tex: Option<&Handle<Image>>,
    textures: Option<&nvf_assets::TextureCache>,
) -> (Vec3, Option<AssetId<Image>>) {
    let mut rgb = color_to_linear_rgb(base);
    let mut pending = None;
    if let (Some(h), Some(cache)) = (tex, textures) {
        if let Some(mean) = cache.mean_rgb(h.id()) {
            rgb *= Vec3::from_array(mean);
        } else {
            pending = Some(h.id());
        }
    }
    (rgb.clamp(Vec3::splat(0.03), Vec3::splat(0.95)), pending)
}

/// Spatial bucket size (Bevy world units) for incremental GI scene lookup.
const GI_CELL_SIZE: f32 = 4096.0;
/// Minimum transform shift (units) before an already-cached entity bumps the GI scene revision.
const GI_POS_MOVE_EPS_SQ: f32 = 4.0 * 4.0;

#[inline]
fn gi_cell_of(pos: Vec3) -> (i32, i32) {
    (
        (pos.x / GI_CELL_SIZE).floor() as i32,
        (pos.z / GI_CELL_SIZE).floor() as i32,
    )
}

#[inline]
fn compute_world_center_and_radius(gt: &GlobalTransform, aabb: Option<&Aabb>) -> (Vec3, Option<f32>) {
    let world_center = aabb.map_or_else(|| gt.translation(), |b| gt.transform_point(Vec3::from(b.center)));
    let world_radius = aabb.map(|b| {
        let af = gt.affine();
        let max_scale = af
            .matrix3
            .x_axis
            .length_squared()
            .max(af.matrix3.y_axis.length_squared())
            .max(af.matrix3.z_axis.length_squared())
            .sqrt()
            .max(1e-4);
        Vec3::from(b.half_extents).length() * max_scale
    });
    (world_center, world_radius)
}

#[derive(Clone, Debug)]
pub struct CachedGiEntry {
    pub mesh_id: AssetId<Mesh>,
    pub world_center: Vec3,
    pub world_radius: Option<f32>,
    pub transform: [f32; 12],
    pub gpu: GiInstanceGpu,
    pub cell: (i32, i32),
    pub is_far_candidate: bool,
    pub pending_tex: Option<AssetId<Image>>,
}

/// Persistent main-world index of ray-tracable GI scene meshes, maintained incrementally via
/// ECS change detection (`Added`/`Changed`/`RemovedComponents`) so `ExtractSchedule` never scans
/// all world meshes every few frames.
#[derive(Resource, Default)]
pub struct GiSceneCache {
    pub entries: EntityHashMap<CachedGiEntry>,
    pub cells: HashMap<(i32, i32), Vec<Entity>>,
    pub far_candidates: Vec<Entity>,
    pub tex_pending: Vec<Entity>,
    pub seeded: bool,
    pub revision: u64,
    frame: u64,
}

impl GiSceneCache {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.cells.clear();
        self.far_candidates.clear();
        self.tex_pending.clear();
        self.seeded = false;
        self.revision = self.revision.wrapping_add(1);
    }

    fn remove_from_bucket(bucket: &mut Vec<Entity>, e: Entity) {
        if let Some(idx) = bucket.iter().position(|&x| x == e) {
            bucket.swap_remove(idx);
        }
    }

    fn remove_entity(&mut self, e: Entity) -> bool {
        let Some(old) = self.entries.remove(&e) else {
            return false;
        };
        if let Some(bucket) = self.cells.get_mut(&old.cell) {
            Self::remove_from_bucket(bucket, e);
            if bucket.is_empty() {
                self.cells.remove(&old.cell);
            }
        }
        if old.is_far_candidate {
            Self::remove_from_bucket(&mut self.far_candidates, e);
        }
        if old.pending_tex.is_some() {
            Self::remove_from_bucket(&mut self.tex_pending, e);
        }
        true
    }

    fn upsert_entry(&mut self, e: Entity, new: CachedGiEntry) -> bool {
        let mut changed = false;
        if let Some(old) = self.entries.get_mut(&e) {
            if old.mesh_id != new.mesh_id || old.gpu != new.gpu {
                changed = true;
            } else if old.world_center.distance_squared(new.world_center) > GI_POS_MOVE_EPS_SQ {
                changed = true;
            }
            if old.cell != new.cell {
                let old_cell = old.cell;
                if let Some(bucket) = self.cells.get_mut(&old_cell) {
                    Self::remove_from_bucket(bucket, e);
                    if bucket.is_empty() {
                        self.cells.remove(&old_cell);
                    }
                }
                self.cells.entry(new.cell).or_default().push(e);
            }
            if old.is_far_candidate != new.is_far_candidate {
                if new.is_far_candidate {
                    self.far_candidates.push(e);
                } else {
                    Self::remove_from_bucket(&mut self.far_candidates, e);
                }
            }
            if old.pending_tex != new.pending_tex {
                if old.pending_tex.is_none() && new.pending_tex.is_some() {
                    self.tex_pending.push(e);
                } else if old.pending_tex.is_some() && new.pending_tex.is_none() {
                    Self::remove_from_bucket(&mut self.tex_pending, e);
                }
            }
            *old = new;
        } else {
            self.cells.entry(new.cell).or_default().push(e);
            if new.is_far_candidate {
                self.far_candidates.push(e);
            }
            if new.pending_tex.is_some() {
                self.tex_pending.push(e);
            }
            self.entries.insert(e, new);
            changed = true;
        }
        changed
    }
}

type GiCacheItem<'w, 's> = (
    Entity,
    &'static Mesh3d,
    &'static GlobalTransform,
    Option<&'static Aabb>,
    Option<&'static RenderLayers>,
    Option<&'static MeshMaterial3d<NifMaterial>>,
    Option<&'static MeshMaterial3d<StandardMaterial>>,
    Option<&'static MeshMaterial3d<TerrainMaterial>>,
);

type GiChangedFilter = Or<(
    Added<Mesh3d>,
    Changed<Mesh3d>,
    Changed<GlobalTransform>,
    Changed<MeshMaterial3d<NifMaterial>>,
    Changed<MeshMaterial3d<StandardMaterial>>,
    Changed<MeshMaterial3d<TerrainMaterial>>,
    Changed<RenderLayers>,
    Changed<Aabb>,
)>;

fn resolve_entry_material(
    nif_h: Option<&MeshMaterial3d<NifMaterial>>,
    std_h: Option<&MeshMaterial3d<StandardMaterial>>,
    ter_h: Option<&MeshMaterial3d<TerrainMaterial>>,
    nif_assets: Option<&Assets<NifMaterial>>,
    std_assets: Option<&Assets<StandardMaterial>>,
    ter_assets: Option<&Assets<TerrainMaterial>>,
    textures: Option<&nvf_assets::TextureCache>,
) -> (GiInstanceGpu, Option<AssetId<Image>>) {
    let mut pending_tex = None;
    let (albedo, emissive, roughness, metallic) = if let Some(m) = nif_h.and_then(|h| nif_assets.and_then(|a| a.get(&h.0))) {
        let ew = m.base.emissive_exposure_weight.clamp(0.0, 1.0);
        let e_scale = 1.0 - ew + ew / light_unit().max(1.0);
        let (alb, pend) = material_albedo(m.base.base_color, m.base.base_color_texture.as_ref(), textures);
        pending_tex = pend;
        (
            alb,
            color_to_linear_rgb(Color::LinearRgba(m.base.emissive)) * e_scale,
            m.base.perceptual_roughness.clamp(0.05, 1.0),
            m.base.metallic.clamp(0.0, 1.0),
        )
    } else if let Some(m) = std_h.and_then(|h| std_assets.and_then(|a| a.get(&h.0))) {
        let ew = m.emissive_exposure_weight.clamp(0.0, 1.0);
        let e_scale = 1.0 - ew + ew / light_unit().max(1.0);
        let (alb, pend) = material_albedo(m.base_color, m.base_color_texture.as_ref(), textures);
        pending_tex = pend;
        (
            alb,
            color_to_linear_rgb(Color::LinearRgba(m.emissive)) * e_scale,
            m.perceptual_roughness.clamp(0.05, 1.0),
            m.metallic.clamp(0.0, 1.0),
        )
    } else if let Some(m) = ter_h.and_then(|h| ter_assets.and_then(|a| a.get(&h.0))) {
        let base = color_to_linear_rgb(m.base.base_color);
        let tinted = if base.x > 0.92 && base.y > 0.92 && base.z > 0.92 {
            Vec3::new(0.30, 0.23, 0.16)
        } else {
            base
        };
        (tinted, Vec3::ZERO, m.base.perceptual_roughness.clamp(0.2, 1.0), 0.0)
    } else {
        (Vec3::splat(0.45), Vec3::ZERO, 0.75, 0.0)
    };
    (
        GiInstanceGpu {
            albedo_roughness: albedo.clamp(Vec3::ZERO, Vec3::splat(1.0)).extend(roughness),
            emissive_metallic: emissive.max(Vec3::ZERO).extend(metallic),
        },
        pending_tex,
    )
}

/// Maintain `GiSceneCache` incrementally in `PostUpdate` after transform propagation.
/// When GI is off, this clears once and returns immediately.
#[allow(clippy::too_many_arguments)]
pub fn update_gi_scene_cache(
    mut cache: ResMut<GiSceneCache>,
    tuning: Option<Res<GiTuning>>,
    mut removed: RemovedComponents<Mesh3d>,
    all_meshes: Query<
        GiCacheItem<'static, 'static>,
        (
            Without<SkyDome>,
            Without<CloudLayer>,
            Without<GrassChunk>,
            Without<bevy::mesh::skinning::SkinnedMesh>,
            Without<crate::water::DistantWater>,
        ),
    >,
    changed_meshes: Query<
        GiCacheItem<'static, 'static>,
        (
            Without<SkyDome>,
            Without<CloudLayer>,
            Without<GrassChunk>,
            Without<bevy::mesh::skinning::SkinnedMesh>,
            Without<crate::water::DistantWater>,
            GiChangedFilter,
        ),
    >,
    changed_materials_only: Query<(), (Or<(Added<Mesh3d>, Changed<Mesh3d>, Changed<MeshMaterial3d<NifMaterial>>, Changed<MeshMaterial3d<StandardMaterial>>, Changed<MeshMaterial3d<TerrainMaterial>>)>,)>,
    nif_mats: Option<Res<Assets<NifMaterial>>>,
    std_mats: Option<Res<Assets<StandardMaterial>>>,
    terrain_mats: Option<Res<Assets<TerrainMaterial>>>,
    tex_cache: Option<Res<nvf_assets::TextureCache>>,
) {
    if !super::is_active(tuning.as_deref()) {
        if cache.seeded || !cache.entries.is_empty() {
            cache.clear();
        }
        let _ = removed.read().count();
        return;
    }

    cache.frame = cache.frame.wrapping_add(1);
    let layer0 = RenderLayers::layer(0);
    let nif_assets = nif_mats.as_deref();
    let std_assets = std_mats.as_deref();
    let ter_assets = terrain_mats.as_deref();
    let textures = tex_cache.as_deref();
    let mut dirty = false;

    for e in removed.read() {
        if cache.remove_entity(e) {
            dirty = true;
        }
    }

    if !cache.seeded {
        cache.entries.clear();
        cache.cells.clear();
        cache.far_candidates.clear();
        cache.tex_pending.clear();
        for (e, mesh3d, gt, aabb, layers, nif_h, std_h, ter_h) in &all_meshes {
            if layers.is_some_and(|l| !l.intersects(&layer0)) {
                continue;
            }
            let (world_center, world_radius) = compute_world_center_and_radius(gt, aabb);
            if !world_center.is_finite() {
                continue;
            }
            let (gpu, pending_tex) = resolve_entry_material(nif_h, std_h, ter_h, nif_assets, std_assets, ter_assets, textures);
            let entry = CachedGiEntry {
                mesh_id: mesh3d.0.id(),
                world_center,
                world_radius,
                transform: affine_to_row_major_3x4(gt),
                gpu,
                cell: gi_cell_of(world_center),
                is_far_candidate: world_radius.is_some_and(|r| r >= FAR_LOD_MIN_RADIUS),
                pending_tex,
            };
            cache.upsert_entry(e, entry);
        }
        cache.seeded = true;
        cache.revision = cache.revision.wrapping_add(1);
        return;
    }

    for (e, mesh3d, gt, aabb, layers, nif_h, std_h, ter_h) in &changed_meshes {
        if layers.is_some_and(|l| !l.intersects(&layer0)) {
            if cache.remove_entity(e) {
                dirty = true;
            }
            continue;
        }
        let (world_center, world_radius) = compute_world_center_and_radius(gt, aabb);
        if !world_center.is_finite() {
            continue;
        }
        let mat_changed = !cache.entries.contains_key(&e) || changed_materials_only.contains(e);
        let (gpu, pending_tex) = if mat_changed {
            resolve_entry_material(nif_h, std_h, ter_h, nif_assets, std_assets, ter_assets, textures)
        } else {
            let prev = &cache.entries[&e];
            (prev.gpu, prev.pending_tex)
        };
        let entry = CachedGiEntry {
            mesh_id: mesh3d.0.id(),
            world_center,
            world_radius,
            transform: affine_to_row_major_3x4(gt),
            gpu,
            cell: gi_cell_of(world_center),
            is_far_candidate: world_radius.is_some_and(|r| r >= FAR_LOD_MIN_RADIUS),
            pending_tex,
        };
        if cache.upsert_entry(e, entry) {
            dirty = true;
        }
    }

    // Resolve streamed textures whose mean albedo was not ready yet on spawn frame.
    if !cache.tex_pending.is_empty() && cache.frame.is_multiple_of(16) {
        if let Some(textures) = textures {
            let mut still_pending = Vec::new();
            let pending_list = std::mem::take(&mut cache.tex_pending);
            for e in pending_list {
                let Some(entry) = cache.entries.get(&e) else { continue };
                let Some(tex_id) = entry.pending_tex else { continue };
                if textures.mean_rgb(tex_id).is_some() {
                    if let Ok((_, _, _, _, _, nif_h, std_h, ter_h)) = all_meshes.get(e) {
                        let (gpu, new_pending) = resolve_entry_material(nif_h, std_h, ter_h, nif_assets, std_assets, ter_assets, Some(textures));
                        if let Some(entry_mut) = cache.entries.get_mut(&e) {
                            if entry_mut.gpu != gpu {
                                entry_mut.gpu = gpu;
                                dirty = true;
                            }
                            entry_mut.pending_tex = new_pending;
                            if new_pending.is_some() {
                                still_pending.push(e);
                            }
                        }
                    }
                } else {
                    still_pending.push(e);
                }
            }
            cache.tex_pending = still_pending;
        }
    }

    if dirty {
        cache.revision = cache.revision.wrapping_add(1);
    }
}

type GiExtractWorld<'w> = (
    Option<Res<'w, GiTuning>>,
    Option<Res<'w, SkyState>>,
    Option<Res<'w, GlobalAmbientLight>>,
    Option<Res<'w, GiSceneCache>>,
    Option<Res<'w, crate::outer_world_gpu::OuterWorldGpuState>>,
    Option<Res<'w, nvf_assets::TextureCache>>,
);

/// Extract ray-tracable world meshes, materials, sky/sun, and local lights for GI.
/// Also manages `NvfGiBindings` & `GiActiveView` on the main `FlyCam` render entity in
/// `ExtractSchedule` so `check_views_need_specialization` and `prepare_mesh_view_bind_groups`
/// stay in sync.
#[allow(clippy::too_many_arguments)]
pub fn extract_gi_scene(
    mut commands: Commands,
    world_res: Extract<GiExtractWorld<'static>>,
    cams: Extract<Query<(RenderEntity, &GlobalTransform), With<FlyCam>>>,
    suns: Extract<Query<(&DirectionalLight, &GlobalTransform), With<Sun>>>,
    points: Extract<Query<(&PointLight, &GlobalTransform, &ViewVisibility)>>,
    spots: Extract<Query<(&SpotLight, &GlobalTransform, &ViewVisibility)>>,
    vis_q: Extract<Query<(&ViewVisibility, Option<&InheritedVisibility>)>>,
    scene_gpu: Option<Res<GiSceneGpu>>,
    fallback: Option<Res<super::GiFallbackBinding>>,
    bound: Query<Entity, With<NvfGiBindings>>,
    mut prev_instances: Local<Vec<ExtractedInstance>>,
    mut prev_lights: Local<Vec<GiLightGpu>>,
    mut extract_frame: Local<u64>,
    mut last_extract_cam: Local<Vec3>,
    mut last_revision: Local<u64>,
    mut was_enabled: Local<bool>,
) {
    let (tuning, sky, ambient, cache, outer_gpu, tex_cache) = &*world_res;
    let mut out = GiExtractedScene::default();
    let ray_query_ok = scene_gpu.as_ref().is_some_and(|g| g.ray_query_supported);
    let Some(tuning) = tuning.as_deref().filter(|t| super::is_active(Some(t))) else {
        *was_enabled = false;
        for e in &bound {
            commands.entity(e).remove::<(NvfGiBindings, super::GiActiveView)>();
        }
        commands.insert_resource(out);
        return;
    };
    if !ray_query_ok || hardware_validation_tripped() {
        *was_enabled = false;
        for e in &bound {
            commands.entity(e).remove::<(NvfGiBindings, super::GiActiveView)>();
        }
        commands.insert_resource(out);
        return;
    }

    let Ok((cam_render_entity, cam_gt)) = cams.single() else {
        *was_enabled = false;
        for e in &bound {
            commands.entity(e).remove::<(NvfGiBindings, super::GiActiveView)>();
        }
        commands.insert_resource(out);
        return;
    };

    commands.entity(cam_render_entity).insert(super::GiActiveView);
    if bound.get(cam_render_entity).is_err() {
        if let Some(fb) = fallback.as_deref() {
            commands.entity(cam_render_entity).insert(NvfGiBindings {
                uniform: fb.uniform.clone(),
                texture: fb.texture.clone(),
                dir_depth_texture: fb.dir_depth_texture.clone(),
            });
        }
    }

    let cam_pos = cam_gt.translation();
    let physical = nvf_assets::authored::physical_pbr();

    out.enabled = true;
    out.quality = tuning.quality;
    out.bounce_strength = tuning.bounce_strength;
    out.sky_occlusion = tuning.sky_occlusion;
    out.emissive_boost = tuning.emissive_boost;
    out.temporal_blend = tuning.temporal_blend;
    out.hash_cell_size = tuning.hash_cell_size;
    out.debug_view = tuning.debug_view;
    out.physical_pbr = physical;
    out.cam_pos = cam_pos;

    // Sky & Sun pre-exposure irradiance estimation.
    let is_interior = sky.as_ref().is_some_and(|s| s.interior.is_some());
    out.is_interior = is_interior;
    if let Ok((sun, sun_gt)) = suns.single() {
        let dir = sun_gt.back().as_vec3().normalize_or(Vec3::Y);
        out.sun_dir = dir;
        if sun.illuminance > 1e-4 && !is_interior {
            let lin = color_to_linear_rgb(sun.color);
            // Convert lux to outgoing radiance scaling (illuminance / PI).
            out.sun_rad = lin * (sun.illuminance / std::f32::consts::PI);
            out.sun_enabled = true;
        }
    } else {
        out.sun_dir = Vec3::Y;
    }

    if let Some(amb) = ambient.as_deref() {
        let amb_rgb = color_to_linear_rgb(amb.color) * (amb.brightness / light_unit().max(1.0) * 0.35);
        out.sky_horizon = amb_rgb;
        out.sky_zenith = amb_rgb;
    }
    if let Some(s) = sky.as_deref() {
        if s.interior.is_none() {
            out.sky_clearness = s.physical_sky_clearness();
            if physical {
                let d = s.physical_cloud_light();
                out.sky_zenith = Vec3::from_array(d.upper).max(Vec3::ZERO);
                out.sky_horizon = Vec3::from_array(d.horizon).max(Vec3::ZERO);
            } else {
                let amb_lum = s.display_lights.ambient_brightness / (std::f32::consts::PI * light_unit().max(1.0));
                let amb_col = color_to_linear_rgb(s.display_lights.ambient_color);
                out.sky_horizon = amb_col * amb_lum.max(0.0);
                out.sky_zenith = out.sky_horizon * 1.15;
            }
            if out.sky_clearness > 0.05 {
                let sample_dirs = [
                    Vec3::Y,
                    Vec3::new(0.866, 0.5, 0.0),
                    Vec3::new(-0.866, 0.5, 0.0),
                    Vec3::new(0.0, 0.5, 0.866),
                    Vec3::new(0.0, 0.5, -0.866),
                ];
                let luma_v = |v: Vec3| v.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                let phys_luma = sample_dirs
                    .iter()
                    .map(|&d| luma_v(crate::sky::eval_physical_sky(d, out.sun_dir, out.sky_clearness)))
                    .sum::<f32>()
                    / sample_dirs.len() as f32;
                let target_luma = (luma_v(out.sky_zenith) * 0.4 + luma_v(out.sky_horizon) * 0.6).max(0.0);
                if phys_luma > 1e-4 {
                    out.sky_dir_scale = (target_luma / phys_luma).clamp(0.0, 2.5);
                }
            }
        }
    }

    // Collect nearest world-layer meshes from `GiSceneCache` spatial buckets instead of scanning
    // all entities every frame.
    let cache_rev = cache
        .as_deref()
        .map_or(0u64, |c| c.revision)
        .wrapping_add(outer_gpu.as_deref().map_or(0u64, |g| g.rtgi_revision().rotate_left(17)));
    let cache_seeded = cache.as_deref().is_some_and(|c| c.seeded);
    let need_mesh_scan = cache_seeded
        && (!*was_enabled
            || scene_gpu.as_ref().is_some_and(|g| g.has_pending_blases || g.tlas.is_none())
            || cam_pos.distance_squared(*last_extract_cam) > 256.0 * 256.0
            || ((*extract_frame).is_multiple_of(8) && cache_rev != *last_revision));

    let max_dist_sq = MAX_INSTANCE_RANGE * MAX_INSTANCE_RANGE;
    let max_far_dist_sq = MAX_FAR_LOD_RANGE * MAX_FAR_LOD_RANGE;
    if need_mesh_scan {
        if let Some(cache) = cache.as_deref() {
            prev_instances.clear();
            let mut far_instances: Vec<ExtractedInstance> = Vec::new();
            let mut seen_far: EntityHashSet = EntityHashSet::default();
            let cam_cell = gi_cell_of(cam_pos);
            let cell_rad = (MAX_INSTANCE_RANGE / GI_CELL_SIZE).ceil() as i32;

            for dx in -cell_rad..=cell_rad {
                for dz in -cell_rad..=cell_rad {
                    let Some(bucket) = cache.cells.get(&(cam_cell.0 + dx, cam_cell.1 + dz)) else {
                        continue;
                    };
                    for &e in bucket {
                        let Some(entry) = cache.entries.get(&e) else { continue };
                        let dist_sq = entry.world_center.distance_squared(cam_pos);
                        if dist_sq > max_dist_sq || !dist_sq.is_finite() {
                            continue;
                        }
                        if let Ok((vis, inh)) = vis_q.get(e) {
                            if inh.is_some_and(|i| !i.get()) {
                                continue;
                            }
                            if !vis.get() && dist_sq > 3000.0 * 3000.0 {
                                continue;
                            }
                        }
                        if let Some(radius) = entry.world_radius {
                            if (radius < 18.0 && dist_sq > 1600.0 * 1600.0)
                                || (radius < 48.0 && dist_sq > 4000.0 * 4000.0)
                            {
                                continue;
                            }
                        }
                        prev_instances.push(ExtractedInstance {
                            mesh_id: entry.mesh_id,
                            transform: entry.transform,
                            dist_sq,
                            gpu: entry.gpu,
                        });
                    }
                }
            }

            // Include entity-less active-cell GPU-drawn static instances (Phase 3) so HW RTGI
            // bounce lighting matches 1:1 with zero ECS Mesh3d entities.
            if let Some(og) = outer_gpu.as_deref().filter(|g| g.enabled()) {
                let textures = tex_cache.as_deref();
                og.for_each_active_rtgi_instance(1u32, |inst| {
                    let dist_sq = inst.world_center.distance_squared(cam_pos);
                    if dist_sq > max_dist_sq || !dist_sq.is_finite() {
                        return;
                    }
                    if (inst.world_radius < 18.0 && dist_sq > 1600.0 * 1600.0)
                        || (inst.world_radius < 48.0 && dist_sq > 4000.0 * 4000.0)
                    {
                        return;
                    }
                    let mut rgb = Vec3::from_array(inst.base_color).max(Vec3::ZERO);
                    if let (Some(tid), Some(tc)) = (inst.base_tex_id, textures) {
                        if let Some(mean) = tc.mean_rgb(tid) {
                            rgb *= Vec3::from_array(mean);
                        }
                    }
                    let albedo = rgb.clamp(Vec3::splat(0.03), Vec3::splat(0.95));
                    let em = Vec3::from_array(inst.emissive).max(Vec3::ZERO);
                    prev_instances.push(ExtractedInstance {
                        mesh_id: inst.mesh_id,
                        transform: inst.transform,
                        dist_sq,
                        gpu: GiInstanceGpu {
                            albedo_roughness: Vec4::new(albedo.x, albedo.y, albedo.z, 0.8),
                            emissive_metallic: Vec4::new(em.x, em.y, em.z, 0.0),
                        },
                    });
                });
            }

            if !is_interior {
                for &e in &cache.far_candidates {
                    if !seen_far.insert(e) {
                        continue;
                    }
                    let Some(entry) = cache.entries.get(&e) else { continue };
                    let dist_sq = entry.world_center.distance_squared(cam_pos);
                    if dist_sq <= max_dist_sq || dist_sq > max_far_dist_sq || !dist_sq.is_finite() {
                        continue;
                    }
                    if let Ok((_, inh)) = vis_q.get(e) {
                        if inh.is_some_and(|i| !i.get()) {
                            continue;
                        }
                    }
                    far_instances.push(ExtractedInstance {
                        mesh_id: entry.mesh_id,
                        transform: entry.transform,
                        dist_sq,
                        gpu: entry.gpu,
                    });
                }
            }

            if far_instances.len() > MAX_FAR_LOD_INSTANCES {
                far_instances.select_nth_unstable_by(MAX_FAR_LOD_INSTANCES, |a, b| a.dist_sq.total_cmp(&b.dist_sq));
                far_instances.truncate(MAX_FAR_LOD_INSTANCES);
            }
            let near_cap = MAX_TLAS_INSTANCES.saturating_sub(far_instances.len());
            if prev_instances.len() > near_cap {
                prev_instances.select_nth_unstable_by(near_cap, |a, b| a.dist_sq.total_cmp(&b.dist_sq));
                prev_instances.truncate(near_cap);
            }
            prev_instances.extend(far_instances);
            std::mem::swap(&mut out.instances, &mut prev_instances);
            out.instances_updated = true;
            *last_extract_cam = cam_pos;
            *last_revision = cache_rev;
        }
    }

    *extract_frame = extract_frame.wrapping_add(1);
    *was_enabled = true;

    // Collect up to MAX_GI_LIGHTS nearest active PointLight + SpotLight sources.
    prev_lights.clear();
    let mut ranked_lights: Vec<(f32, GiLightGpu)> = Vec::new();
    let inv_4pi2 = 1.0 / (4.0 * std::f32::consts::PI * std::f32::consts::PI);

    for (pl, gt, vis) in &points {
        if !vis.get() || pl.intensity <= 0.0 || pl.range <= 1.0 {
            continue;
        }
        let d2 = gt.translation().distance_squared(cam_pos);
        if d2 > max_dist_sq {
            continue;
        }
        let rad = color_to_linear_rgb(pl.color) * (pl.intensity * inv_4pi2);
        ranked_lights.push((
            d2,
            GiLightGpu {
                pos_range: gt.translation().extend(pl.range),
                color_type: rad.extend(0.0),
                dir_outer: Vec4::ZERO,
                spot_params: Vec4::ZERO,
            },
        ));
    }

    for (sl, gt, vis) in &spots {
        if !vis.get() || sl.intensity <= 0.0 || sl.range <= 1.0 {
            continue;
        }
        let d2 = gt.translation().distance_squared(cam_pos);
        if d2 > max_dist_sq {
            continue;
        }
        let rad = color_to_linear_rgb(sl.color) * (sl.intensity * inv_4pi2);
        let fwd = gt.forward().as_vec3().normalize_or(Vec3::NEG_Z);
        ranked_lights.push((
            d2,
            GiLightGpu {
                pos_range: gt.translation().extend(sl.range),
                color_type: rad.extend(1.0),
                dir_outer: fwd.extend(sl.outer_angle.cos()),
                spot_params: Vec4::new(sl.inner_angle.cos(), 0.0, 0.0, 0.0),
            },
        ));
    }

    ranked_lights.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranked_lights.truncate(MAX_GI_LIGHTS);
    for (_, l) in ranked_lights {
        prev_lights.push(l);
    }
    std::mem::swap(&mut out.lights, &mut prev_lights);

    commands.insert_resource(out);
}

#[derive(Clone)]
struct CachedBlas {
    blas: wgpu::Blas,
    vertex_count: u32,
    vertex_start: u32,
    index_start: u32,
    index_count: u32,
    last_seen_frame: u64,
}

#[derive(Resource)]
pub struct GiSceneGpu {
    blases: HashMap<AssetId<Mesh>, CachedBlas>,
    pub tlas: Option<Tlas>,
    pub tlas_instance_count: u32,
    pub instance_buffer: Option<Buffer>,
    pub light_buffer: Option<Buffer>,
    pub fallback_instance_buffer: Buffer,
    pub fallback_light_buffer: Buffer,
    pub vertex_return_supported: bool,
    pub ray_query_supported: bool,
    pub has_pending_blases: bool,
    pub frame: u64,
}

impl GiSceneGpu {
    pub fn new(device: &RenderDevice) -> Self {
        let features = device.features();
        let ray_query_supported = features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        let vertex_return_supported = ray_query_supported
            && features.contains(wgpu::Features::EXPERIMENTAL_RAY_HIT_VERTEX_RETURN);
        let fallback_instance_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("gi_fallback_instances"),
            size: std::mem::size_of::<GiInstanceGpu>() as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fallback_light_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("gi_fallback_lights"),
            size: std::mem::size_of::<GiLightGpu>() as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            blases: HashMap::default(),
            tlas: None,
            tlas_instance_count: 0,
            instance_buffer: None,
            light_buffer: None,
            fallback_instance_buffer,
            fallback_light_buffer,
            vertex_return_supported,
            ray_query_supported,
            has_pending_blases: false,
            frame: 0,
        }
    }

    pub fn blas_count(&self) -> usize {
        self.blases.len()
    }

    fn release_dynamic(&mut self) {
        self.blases.clear();
        self.tlas = None;
        self.tlas_instance_count = 0;
        self.instance_buffer = None;
        self.light_buffer = None;
        self.has_pending_blases = false;
    }
}

/// Validates a `RenderMesh` + its `MeshAllocator` slices for zero-copy `wgpu::Blas` construction.
fn blas_geometry_valid(render_mesh: &RenderMesh, vertex_start: u32, index_start: Option<u32>) -> Option<(u32, Option<wgpu::IndexFormat>, u32)> {
    if render_mesh.primitive_topology() != bevy::mesh::PrimitiveTopology::TriangleList {
        return None;
    }
    let layout = render_mesh.layout.0.layout();
    if layout.array_stride < 12 || !layout.array_stride.is_multiple_of(4) {
        return None;
    }
    let pos_idx = render_mesh
        .layout
        .0
        .attribute_ids()
        .iter()
        .position(|id| *id == Mesh::ATTRIBUTE_POSITION.id)?;
    let pos_attr = layout.attributes.get(pos_idx)?;
    if pos_attr.offset != 0 || pos_attr.format != wgpu::VertexFormat::Float32x3 {
        return None;
    }
    let vcount = render_mesh.vertex_count;
    if vcount < 3 {
        return None;
    }
    match &render_mesh.buffer_info {
        RenderMeshBufferInfo::Indexed { count, index_format } => {
            let start = index_start?;
            if *count < 3 || !count.is_multiple_of(3) {
                return None;
            }
            if *index_format == wgpu::IndexFormat::Uint16 && !start.is_multiple_of(2) {
                return None;
            }
            let _ = vertex_start;
            Some((*count, Some(*index_format), start))
        }
        RenderMeshBufferInfo::NonIndexed => {
            if !vcount.is_multiple_of(3) {
                return None;
            }
            Some((vcount, None, 0))
        }
    }
}

/// Maintain per-mesh zero-copy BLASes, rebuild the single world TLAS, and upload instance/light metadata.
#[allow(clippy::too_many_arguments)]
pub fn prepare_gi_scene(
    extracted: Res<GiExtractedScene>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mesh_allocator: Option<Res<MeshAllocator>>,
    render_meshes: Option<Res<RenderAssets<RenderMesh>>>,
    mut gpu: ResMut<GiSceneGpu>,
) {
    gpu.frame = gpu.frame.wrapping_add(1);
    if !extracted.enabled || !gpu.ray_query_supported || hardware_validation_tripped() {
        if gpu.blas_count() > 0 || gpu.tlas.is_some() {
            gpu.release_dynamic();
        }
        return;
    }

    let (Some(mesh_allocator), Some(render_meshes)) = (mesh_allocator, render_meshes) else {
        return;
    };

    // Upload local light storage buffer every frame so moving lamps stay responsive even on TLAS-reuse frames.
    let lights_slice: &[GiLightGpu] = if extracted.lights.is_empty() {
        &[GiLightGpu::default()]
    } else {
        &extracted.lights
    };
    let light_bytes = bytemuck_light_bytes(lights_slice);
    ensure_storage_buffer(&render_device, &mut gpu.light_buffer, "gi_lights", light_bytes.len() as u64);
    if let Some(buf) = &gpu.light_buffer {
        render_queue.write_buffer(buf, 0, light_bytes);
    }

    // Immediately prune any BLAS whose mesh was unloaded or lost its vertex slab slice so
    // fast travel / cell unloads never retain dead acceleration structures in VRAM.
    let mut pruned_any = false;
    if !gpu.blases.is_empty() {
        let before = gpu.blases.len();
        gpu.blases.retain(|id, _| {
            render_meshes.get(*id).is_some() && mesh_allocator.mesh_vertex_slice(id).is_some()
        });
        pruned_any = gpu.blases.len() != before;
    }

    // Invalidate any BLAS relocated when its MeshAllocator slab grew.
    let mut displaced_any = false;
    for displaced in mesh_allocator.meshes_displaced_by_slab_growth() {
        if gpu.blases.remove(&displaced).is_some() {
            displaced_any = true;
        }
    }
    if (displaced_any || pruned_any) && !extracted.instances_updated {
        gpu.has_pending_blases = true;
    }

    if !extracted.instances_updated && gpu.tlas.is_some() {
        return;
    }

    let wgpu_device = render_device.wgpu_device();
    let frame = gpu.frame;
    let vertex_return = gpu.vertex_return_supported;

    // Collect distinct meshes needed this frame that do not yet have an up-to-date BLAS.
    let mut pending_ids: Vec<AssetId<Mesh>> = Vec::new();
    let mut has_remaining_pending = false;
    for inst in &extracted.instances {
        let id = inst.mesh_id;
        let Some(rm) = render_meshes.get(id) else { continue };
        let Some(vslice) = mesh_allocator.mesh_vertex_slice(&id) else { continue };
        let islice = mesh_allocator.mesh_index_slice(&id);
        let idx_start = islice.as_ref().map(|s| s.range.start).unwrap_or(0);
        let idx_count = islice.as_ref().map(|s| s.range.len() as u32).unwrap_or(0);

        let up_to_date = gpu.blases.get(&id).is_some_and(|c| {
            c.vertex_count == rm.vertex_count
                && c.vertex_start == vslice.range.start
                && c.index_start == idx_start
                && c.index_count == idx_count
        });
        if up_to_date {
            if let Some(c) = gpu.blases.get_mut(&id) {
                c.last_seen_frame = frame;
            }
        } else if blas_geometry_valid(rm, vslice.range.start, islice.as_ref().map(|s| s.range.start)).is_some()
            && !pending_ids.contains(&id)
        {
            if pending_ids.len() < MAX_BLAS_BUILDS_PER_FRAME {
                pending_ids.push(id);
            } else {
                has_remaining_pending = true;
            }
        }
    }
    gpu.has_pending_blases = has_remaining_pending;

    // Build missing BLASes inside a validation error scope (no compaction, avoids wgpu-core 30 lock hazard).
    let scope = wgpu_device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut built_ids: Vec<AssetId<Mesh>> = Vec::new();
    let mut built_descs: Vec<(
        wgpu::BlasTriangleGeometrySizeDescriptor,
        u32,
        u64,
        Option<u32>,
    )> = Vec::new();

    for id in pending_ids {
        let Some(rm) = render_meshes.get(id) else { continue };
        let Some(vslice) = mesh_allocator.mesh_vertex_slice(&id) else { continue };
        let islice = mesh_allocator.mesh_index_slice(&id);
        let Some((geom_count, index_format, index_start)) =
            blas_geometry_valid(rm, vslice.range.start, islice.as_ref().map(|s| s.range.start))
        else {
            continue;
        };

        let size_desc = wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: rm.vertex_count,
            index_format,
            index_count: index_format.map(|_| geom_count),
            flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
        };
        let mut flags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
        if vertex_return {
            flags |= wgpu::AccelerationStructureFlags::ALLOW_RAY_HIT_VERTEX_RETURN;
        }
        let blas = wgpu_device.create_blas(
            &wgpu::CreateBlasDescriptor {
                label: Some("gi_mesh_blas"),
                flags,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            },
            wgpu::BlasGeometrySizeDescriptors::Triangles {
                descriptors: vec![size_desc.clone()],
            },
        );
        let stride = rm.layout.0.layout().array_stride;
        let cached = CachedBlas {
            blas,
            vertex_count: rm.vertex_count,
            vertex_start: vslice.range.start,
            index_start,
            index_count: islice.as_ref().map(|s| s.range.len() as u32).unwrap_or(0),
            last_seen_frame: frame,
        };
        gpu.blases.insert(id, cached);
        built_ids.push(id);
        built_descs.push((size_desc, vslice.range.start, stride, index_format.map(|_| index_start)));
    }

    // Ensure fixed-capacity TLAS exists.
    if gpu.tlas.is_none() {
        let mut tlas_flags = wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD;
        if vertex_return {
            tlas_flags |= wgpu::AccelerationStructureFlags::ALLOW_RAY_HIT_VERTEX_RETURN;
        }
        let tlas = wgpu_device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("gi_world_tlas"),
            max_instances: MAX_TLAS_INSTANCES as u32,
            flags: tlas_flags,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        gpu.tlas = Some(tlas);
    }

    // Populate TLAS instance slots + parallel GiInstanceGpu payload.
    let mut instance_payload: Vec<GiInstanceGpu> = Vec::with_capacity(extracted.instances.len().max(1));
    let mut tlas_instances: Vec<wgpu::TlasInstance> = Vec::with_capacity(extracted.instances.len());
    for inst in &extracted.instances {
        let Some(cached) = gpu.blases.get(&inst.mesh_id) else { continue };
        let custom_idx = instance_payload.len() as u32;
        tlas_instances.push(wgpu::TlasInstance::new(&cached.blas, inst.transform, custom_idx, 0xFF));
        instance_payload.push(inst.gpu);
    }
    let active_instances = tlas_instances.len().min(MAX_TLAS_INSTANCES);
    if instance_payload.is_empty() {
        instance_payload.push(GiInstanceGpu::default());
    }
    gpu.tlas_instance_count = active_instances as u32;

    if let Some(tlas) = gpu.tlas.as_mut() {
        let cap = tlas.get().len();
        for (i, inst) in tlas_instances.into_iter().take(cap).enumerate() {
            tlas[i] = Some(inst);
        }
        if active_instances < cap {
            tlas[active_instances..cap].fill(None);
        }
    }

    // Upload GiInstanceGpu storage buffer before TLAS dispatch.
    let inst_bytes = bytemuck_instance_bytes(&instance_payload);
    ensure_storage_buffer(&render_device, &mut gpu.instance_buffer, "gi_instances", inst_bytes.len() as u64);
    if let Some(buf) = &gpu.instance_buffer {
        render_queue.write_buffer(buf, 0, inst_bytes);
    }

    // Encode BLAS builds (for newly created BLASes this frame) and the TLAS rebuild.
    if !built_ids.is_empty() || gpu.tlas.is_some() {
        let mut encoder = wgpu_device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gi_as_build"),
        });

        let mut blas_entries: Vec<wgpu::BlasBuildEntry<'_>> = Vec::with_capacity(built_ids.len());
        for (id, (size_desc, vstart, stride, istart)) in built_ids.iter().zip(built_descs.iter()) {
            let Some(cached) = gpu.blases.get(id) else { continue };
            let Some(vslice) = mesh_allocator.mesh_vertex_slice(id) else { continue };
            let islice = mesh_allocator.mesh_index_slice(id);
            let idx_buf: Option<&wgpu::Buffer> = if istart.is_some() {
                match islice.as_ref() {
                    Some(s) => Some(s.buffer),
                    None => continue,
                }
            } else {
                None
            };
            blas_entries.push(wgpu::BlasBuildEntry {
                blas: &cached.blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size: size_desc,
                    vertex_buffer: vslice.buffer,
                    first_vertex: *vstart,
                    vertex_stride: *stride,
                    index_buffer: idx_buf,
                    first_index: *istart,
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            });
        }

        let tlas_slice: &[wgpu::Tlas] = gpu.tlas.as_slice();
        encoder.build_acceleration_structures(blas_entries.iter(), tlas_slice.iter());
        render_queue.submit(std::iter::once(encoder.finish()));
    }

    drop(scope);
}

fn ensure_storage_buffer(device: &RenderDevice, slot: &mut Option<Buffer>, label: &'static str, needed_bytes: u64) {
    let needed = needed_bytes.max(64).next_power_of_two();
    if slot.as_ref().is_some_and(|b| b.size() >= needed) {
        return;
    }
    *slot = Some(device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size: needed,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }));
}

fn bytemuck_instance_bytes(items: &[GiInstanceGpu]) -> &[u8] {
    // SAFETY: GiInstanceGpu is #[repr(C)] of plain Vec4 fields with no padding.
    unsafe {
        std::slice::from_raw_parts(items.as_ptr().cast::<u8>(), std::mem::size_of_val(items))
    }
}

fn bytemuck_light_bytes(items: &[GiLightGpu]) -> &[u8] {
    // SAFETY: GiLightGpu is #[repr(C)] of plain Vec4 fields with no padding.
    unsafe {
        std::slice::from_raw_parts(items.as_ptr().cast::<u8>(), std::mem::size_of_val(items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_to_row_major_3x4_matches_translation_and_axes() {
        let mut t = Transform::from_xyz(10.0, 20.0, 30.0);
        t.rotate_y(std::f32::consts::FRAC_PI_2);
        let gt = GlobalTransform::from(t);
        let m = affine_to_row_major_3x4(&gt);
        assert!((m[3] - 10.0).abs() < 1e-4);
        assert!((m[7] - 20.0).abs() < 1e-4);
        assert!((m[11] - 30.0).abs() < 1e-4);
        // Column 0 (x-axis rotated +90deg around Y) -> (0, 0, -1), column 2 (z-axis) -> (1, 0, 0)
        assert!(m[0].abs() < 1e-4 && (m[2] - 1.0).abs() < 1e-4);
        assert!((m[8] + 1.0).abs() < 1e-4 && m[10].abs() < 1e-4);
    }

    #[test]
    fn gpu_struct_sizes_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<GiInstanceGpu>(), 32);
        assert_eq!(std::mem::size_of::<GiLightGpu>(), 64);
        assert_eq!(std::mem::size_of::<GiSceneUniform>() % 16, 0);
    }

    #[test]
    fn gi_scene_cache_tracks_upsert_move_and_remove() {
        let mut cache = GiSceneCache::default();
        let e_near = Entity::from_raw_u32(1).unwrap();
        let e_far = Entity::from_raw_u32(2).unwrap();
        let mk_entry = |pos: Vec3, radius: Option<f32>| CachedGiEntry {
            mesh_id: AssetId::default(),
            world_center: pos,
            world_radius: radius,
            transform: [1.0, 0.0, 0.0, pos.x, 0.0, 1.0, 0.0, pos.y, 0.0, 0.0, 1.0, pos.z],
            gpu: GiInstanceGpu::default(),
            cell: gi_cell_of(pos),
            is_far_candidate: radius.is_some_and(|r| r >= FAR_LOD_MIN_RADIUS),
            pending_tex: None,
        };

        assert!(cache.upsert_entry(e_near, mk_entry(Vec3::new(100.0, 0.0, 100.0), Some(64.0))));
        assert!(cache.upsert_entry(e_far, mk_entry(Vec3::new(20_000.0, 0.0, 0.0), Some(500.0))));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.far_candidates.len(), 1);
        assert!(cache.cells.contains_key(&(0, 0)));

        // Tiny sub-threshold jitter should not mark dirty.
        assert!(!cache.upsert_entry(e_near, mk_entry(Vec3::new(101.0, 0.0, 101.0), Some(64.0))));
        // Crossing into another cell moves the bucket cleanly.
        assert!(cache.upsert_entry(e_near, mk_entry(Vec3::new(5000.0, 0.0, 100.0), Some(64.0))));
        assert!(!cache.cells.contains_key(&(0, 0)));
        assert!(cache.cells.contains_key(&(1, 0)));

        assert!(cache.remove_entity(e_near));
        assert!(cache.remove_entity(e_far));
        assert!(cache.entries.is_empty());
        assert!(cache.far_candidates.is_empty());
        assert!(cache.cells.is_empty());
    }
}
