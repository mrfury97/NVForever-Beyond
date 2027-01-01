//! GPU-driven compute grass scatter, per-tuft frustum/distance/burn culling, automatic LOD
//! routing, prefix-sum compaction, and `DrawIndexedIndirect` dispatch (`grass_scatter.wgsl`).
//!
//! Architecture:
//!   - Loaded exterior cells upload a fixed 65x65 height/normal grid (33.8 KB/cell) and
//!     per-(texture, grass_type) 4x17x17 coverage maps (1.15 KB/pair) into bounded GPU buffers.
//!   - Every frame before `Core3dSystems::Prepass` and `EARLY_SHADOW_PASS`, `run_grass_scatter`
//!     dispatches 3 compute passes over the camera's active grass lattice:
//!       1. `scatter`: deterministic `place_on`-equivalent placement + burn/distance/frustum
//!          culling + LOD0/LOD1/Cascade-0 routing into scratch buffers & atomic slot counts.
//!       2. `prefix_sum`: 1-thread exclusive prefix sum computing tight `first_instance` offsets
//!          and indirect dispatch size for `compact`.
//!       3. `compact`: indirect-dispatched compaction into the shared `visible_plants` buffer
//!          read by `grass.wesl` via true indexed hardware instancing (`NvfDrawIndexedIndirect`).

use bevy::asset::{load_internal_asset, uuid_handle, RenderAssetUsages};
use bevy::core_pipeline::mip_generation::experimental::depth::ViewDepthPyramid;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::pbr::{
    per_view_shadow_pass, LightEntity, NvfIndirectDrawBuffers, ViewLightEntities, EARLY_SHADOW_PASS,
};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor,
    BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, Extent3d, PipelineCache, ShaderStages, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use fnv_world::grass::{normal_at, Coverage, Grass};
use fnv_world::land::{Land, QUAD_SIDE, SPACING};
use fnv_world::land_surface::Surface;
use fnv_world::CELL_SIZE;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Mutex;

/// Marker trait for tightly-packed `#[repr(C)]` GPU POD structs with no padding bytes.
///
/// # Safety
/// Every field must be plain numeric/array data with zero uninitialized padding.
unsafe trait GpuPod: Copy {}

unsafe impl GpuPod for u32 {}
unsafe impl GpuPod for [u32; 2] {}
unsafe impl GpuPod for ScatterUniforms {}
unsafe impl GpuPod for GpuGrassCell {}
unsafe impl GpuPod for GpuGrassPair {}
unsafe impl GpuPod for GpuGrassType {}
unsafe impl GpuPod for GpuGrassBucket {}
unsafe impl GpuPod for DrawIndexedIndirectArgs {}

#[inline]
fn pod_bytes<T: GpuPod>(v: &T) -> &[u8] {
    // SAFETY: `T` is `#[repr(C)]` `Copy` with no padding bytes (`GpuPod`).
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

#[inline]
fn pod_slice_bytes<T: GpuPod>(s: &[T]) -> &[u8] {
    // SAFETY: `T` is `#[repr(C)]` `Copy` with no padding bytes (`GpuPod`).
    unsafe {
        std::slice::from_raw_parts(s.as_ptr().cast::<u8>(), std::mem::size_of_val(s))
    }
}

pub const MAX_GRASS_CELLS: usize = 128;
pub const MAX_COV_SLOTS: usize = 2048;
pub const MAX_GRASS_TYPES: usize = 256;
pub const MAX_GRASS_BUCKETS: usize = 256;
pub const MAX_DRAW_SLOTS: usize = 1024;
pub const MAX_VISIBLE_PLANTS: usize = 1_048_576;
pub const GRASS_PLANT_STRIDE: usize = 24;
pub const HEIGHT_SIDE: usize = 65;
pub const HEIGHT_STRIDE: usize = HEIGHT_SIDE * HEIGHT_SIDE; // 4225
pub const COV_U32_STRIDE: usize = 289; // 4 quadrants * 17 * 17 bytes / 4
pub const CELL_LOOKUP_SIDE: usize = 16;
const MESH_ID_CAPACITY: u32 = 65_536;

const GRASS_SCATTER_SHADER: Handle<Shader> = uuid_handle!("8c3f6a72-9d4e-4b11-9e2a-51b8d4c70e21");

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ScatterUniforms {
    pub cam_pos: [f32; 4],
    pub fade_lod: [f32; 4],
    pub grid_params: [f32; 4],
    pub thin_lod2: [f32; 4],
    pub hiz_params: [f32; 4],
    pub lattice_bounds: [i32; 4],
    pub cell_lookup_origin: [i32; 4],
    pub cam_planes: [[f32; 4]; 6],
    pub shadow_planes: [[f32; 4]; 6],
    pub prev_clip_from_world: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuGrassCell {
    pub grid_x: i32,
    pub grid_y: i32,
    pub water_height: f32,
    pub has_water: u32,
    pub pair_start: u32,
    pub pair_count: u32,
    pub height_slot: u32,
    pub active: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuGrassPair {
    pub cell_slot: u32,
    pub type_idx: u32,
    pub texture_id: u32,
    pub cov_slot: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuGrassType {
    pub form_id: u32,
    pub density: f32,
    pub min_slope: f32,
    pub max_slope: f32,
    pub water_dist: f32,
    pub water_rule: u32,
    pub pos_range: f32,
    pub height_range: f32,
    pub color_range: f32,
    pub flags: u32,
    pub shape_start: u32,
    pub shape_count: u32,
    pub tuft_radius: f32,
    pub tuft_height: f32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuGrassBucket {
    pub cam_lod0_near_slot: u32,
    pub cam_lod0_mid_slot: u32,
    pub cam_lod1_slot: u32,
    pub cam_lod2_slot: u32,
    pub shadow_slot: u32,
    pub flags: u32, // bit 0: has_lod1, bit 1: has_lod2
    pub _pad0: u32,
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DrawIndexedIndirectArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

const _: () = {
    assert!(std::mem::size_of::<ScatterUniforms>() == 368);
    assert!(std::mem::size_of::<GpuGrassCell>() == 32);
    assert!(std::mem::size_of::<GpuGrassPair>() == 16);
    assert!(std::mem::size_of::<GpuGrassType>() == 64);
    assert!(std::mem::size_of::<GpuGrassBucket>() == 32);
    assert!(std::mem::size_of::<DrawIndexedIndirectArgs>() == 20);
};

#[derive(Clone, Copy, Debug)]
pub struct SlotMeshInfo {
    pub mesh_id: AssetId<Mesh>,
    pub index_count: u32,
}

/// Marker inserted on each exterior cell entity registered in [`GrassGpuState`], so despawning
/// the cell recycles its GPU height and coverage slots automatically.
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassGpuCellMarker;

/// Prepared cell terrain & coverage payload built on a background read thread.
pub struct PreparedCellGrass {
    pub grid: (i32, i32),
    pub water: Option<f32>,
    pub heights: Vec<[u32; 2]>,
    pub pairs: Vec<(u32, usize, Vec<u32>)>, // (texture_id, type_idx, 289 packed u32s)
}

/// Pack a unit 3D normal (`nz >= 0`) into WGSL `pack2x16snorm(vec2(nx, ny))` format.
#[inline]
pub fn pack_snorm2x16(nx: f32, ny: f32) -> u32 {
    let q = |v: f32| -> u16 { (v.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 };
    (q(nx) as u32) | ((q(ny) as u32) << 16)
}

/// Sample a cell's `Surface` + `Land` onto the 65x65 GPU height/normal grid (64-unit spacing).
pub fn pack_cell_surface(land: &Land, surface: &Surface) -> Vec<[u32; 2]> {
    let spacing = CELL_SIZE / (HEIGHT_SIDE - 1) as f32;
    let mut out = Vec::with_capacity(HEIGHT_STRIDE);
    for r in 0..HEIGHT_SIDE {
        let y = (r as f32 * spacing).min(CELL_SIZE);
        for c in 0..HEIGHT_SIDE {
            let x = (c as f32 * spacing).min(CELL_SIZE);
            let h = surface.height_at_clamped(x, y);
            let n = surface.normal_at(x, y).unwrap_or_else(|| normal_at(land, x, y));
            out.push([h.to_bits(), pack_snorm2x16(n[0], n[1])]);
        }
    }
    out
}

/// Evaluate `Coverage::at(texture, x, y)` on the 4x17x17 quadrant grid and pack as 289 `u32`s.
pub fn pack_pair_coverage(cover: &Coverage, texture: u32) -> Vec<u32> {
    let half = CELL_SIZE / 2.0;
    let mut bytes = vec![0u8; 4 * QUAD_SIDE * QUAD_SIDE];
    for qy in 0..2usize {
        for qx in 0..2usize {
            let quad_base = (qy * 2 + qx) * (QUAD_SIDE * QUAD_SIDE);
            // Offset boundary points slightly inward so quadrant selection in `Coverage::at`
            // stays strictly inside `(qx, qy)` even on the shared `x == 2048` / `y == 2048` edge.
            let x0 = qx as f32 * half;
            let y0 = qy as f32 * half;
            for r in 0..QUAD_SIDE {
                let mut y = y0 + r as f32 * SPACING;
                if qy == 0 && r == QUAD_SIDE - 1 {
                    y -= 1e-3;
                }
                for c in 0..QUAD_SIDE {
                    let mut x = x0 + c as f32 * SPACING;
                    if qx == 0 && c == QUAD_SIDE - 1 {
                        x -= 1e-3;
                    }
                    let share = cover.at(texture, x, y).clamp(0.0, 1.0);
                    bytes[quad_base + r * QUAD_SIDE + c] = (share * 255.0).round() as u8;
                }
            }
        }
    }
    let mut words = Vec::with_capacity(COV_U32_STRIDE);
    for &chunk in bytes.as_chunks::<4>().0 {
        words.push(u32::from_le_bytes(chunk));
    }
    words
}

/// Map `fnv_world::grass::WaterRule` to the WGSL switch code in `grass_scatter.wgsl`.
pub fn water_rule_code(rule: fnv_world::grass::WaterRule) -> u32 {
    use fnv_world::grass::WaterRule;
    match rule {
        WaterRule::AboveAtLeast => 0,
        WaterRule::AboveAtMost => 1,
        WaterRule::BelowAtLeast => 2,
        WaterRule::BelowAtMost => 3,
        WaterRule::EitherAtLeast => 4,
        WaterRule::EitherAtMost => 5,
        WaterRule::EitherAtMostAbove => 6,
        WaterRule::EitherAtMostBelow => 7,
    }
}

struct PendingGpuUploads {
    heights: Vec<(u32, Vec<[u32; 2]>)>,
    covs: Vec<(u32, Vec<u32>)>,
}

/// Main-world state for the GPU grass scatter system.
#[derive(Resource)]
pub struct GrassGpuState {
    pub visible_plants_buf: Handle<ShaderBuffer>,
    pub burn_handle: Handle<Image>,

    // Live scatter parameters synced each frame
    pub enabled: bool,
    pub min_size: f32,
    pub density_scale: f32,
    pub texture_threshold: f32,
    pub fade_start: f32,
    pub fade_range: f32,
    pub lod_enabled: bool,
    pub lod_distance: f32,
    pub distance_thinning: bool,
    pub thin_start: f32,
    pub thin_strength: f32,
    pub hiz_cull: bool,
    pub has_burn: bool,
    pub cast_shadows: bool,
    pub wind_cull_pad: f32,
    pub camera_pos: Vec3,
    pub previous_camera_pos: Vec3,

    // Active cell table
    cells: Vec<Option<CellEntry>>,
    cell_by_entity: HashMap<Entity, u32>,
    cell_by_grid: HashMap<(i32, i32), u32>,

    // Coverage slot allocator
    cov_free: Vec<u32>,
    cov_next: u32,

    // Monotonic type, bucket, and draw-slot tables
    pub types: Vec<GpuGrassType>,
    pub buckets: Vec<GpuGrassBucket>,
    pub slot_meshes: Vec<SlotMeshInfo>,

    // Pending GPU uploads drained by `extract_grass_gpu` via interior mutability (read-only Extract)
    pending: Mutex<PendingGpuUploads>,
    cells_gen: u64,
    types_gen: u64,
    buckets_gen: u64,
}

struct CellEntry {
    entity: Entity,
    grid: (i32, i32),
    water: Option<f32>,
    pairs: Vec<(u32, usize, u32)>, // (texture_id, type_idx, cov_slot)
}

type GrassCellBatch = (Vec<GpuGrassCell>, Vec<GpuGrassPair>, HashMap<(i32, i32), u32>);

impl GrassGpuState {
    pub fn new(visible_plants_buf: Handle<ShaderBuffer>, burn_handle: Handle<Image>) -> Self {
        Self {
            visible_plants_buf,
            burn_handle,
            enabled: true,
            min_size: 80.0,
            density_scale: 1.0,
            texture_threshold: 0.0,
            fade_start: 7000.0,
            fade_range: 1000.0,
            lod_enabled: true,
            lod_distance: 2200.0,
            distance_thinning: true,
            thin_start: 1800.0,
            thin_strength: 0.65,
            hiz_cull: true,
            has_burn: false,
            cast_shadows: true,
            wind_cull_pad: 48.0,
            camera_pos: Vec3::ZERO,
            previous_camera_pos: Vec3::ZERO,
            cells: (0..MAX_GRASS_CELLS).map(|_| None).collect(),
            cell_by_entity: HashMap::new(),
            cell_by_grid: HashMap::new(),
            cov_free: Vec::new(),
            cov_next: 0,
            types: Vec::new(),
            buckets: Vec::new(),
            slot_meshes: Vec::new(),
            pending: Mutex::new(PendingGpuUploads {
                heights: Vec::new(),
                covs: Vec::new(),
            }),
            cells_gen: 1,
            types_gen: 0,
            buckets_gen: 0,
        }
    }

    pub fn active_cell_count(&self) -> usize {
        self.cell_by_entity.len()
    }

    /// Allocate a draw slot for a prototype `(mesh_id, index_count)`.
    pub fn alloc_draw_slot(&mut self, mesh_id: AssetId<Mesh>, index_count: u32) -> Option<u32> {
        if self.slot_meshes.len() >= MAX_DRAW_SLOTS {
            warn!("grass_gpu: MAX_DRAW_SLOTS ({MAX_DRAW_SLOTS}) reached; skipping extra grass shape");
            return None;
        }
        let slot = self.slot_meshes.len() as u32;
        self.slot_meshes.push(SlotMeshInfo { mesh_id, index_count });
        Some(slot)
    }

    /// Register a `GRAS` type and its shape buckets once when first loaded.
    pub fn register_type(
        &mut self,
        type_idx: usize,
        g: &Grass,
        shape_buckets: &[GpuGrassBucket],
        tuft_radius: f32,
        tuft_height: f32,
    ) {
        if type_idx >= MAX_GRASS_TYPES {
            warn!("grass_gpu: MAX_GRASS_TYPES ({MAX_GRASS_TYPES}) reached");
            return;
        }
        if self.types.len() <= type_idx {
            self.types.resize(type_idx + 1, GpuGrassType::default());
        }
        let shape_start = self.buckets.len() as u32;
        let mut added = 0u32;
        for &b in shape_buckets {
            if self.buckets.len() >= MAX_GRASS_BUCKETS {
                warn!("grass_gpu: MAX_GRASS_BUCKETS ({MAX_GRASS_BUCKETS}) reached");
                break;
            }
            self.buckets.push(b);
            added += 1;
        }
        let flags = u32::from(g.uniform_scaling) | (u32::from(g.fit_to_slope) << 1);
        self.types[type_idx] = GpuGrassType {
            form_id: g.form_id,
            density: g.density as f32,
            min_slope: g.min_slope as f32,
            max_slope: g.max_slope as f32,
            water_dist: g.water_distance as f32,
            water_rule: water_rule_code(g.water_rule),
            pos_range: g.position_range,
            height_range: g.height_range,
            color_range: g.color_range,
            flags,
            shape_start,
            shape_count: added,
            tuft_radius,
            tuft_height,
            _pad0: 0,
            _pad1: 0,
        };
        self.types_gen = self.types_gen.wrapping_add(1);
        self.buckets_gen = self.buckets_gen.wrapping_add(1);
    }

    fn alloc_cov_slot(&mut self) -> Option<u32> {
        if let Some(s) = self.cov_free.pop() {
            return Some(s);
        }
        if (self.cov_next as usize) < MAX_COV_SLOTS {
            let s = self.cov_next;
            self.cov_next += 1;
            return Some(s);
        }
        None
    }

    /// Insert or replace a loaded exterior cell in the GPU table.
    pub fn upsert_cell(&mut self, entity: Entity, prepared: PreparedCellGrass) {
        // Free previous registration for this entity or grid if any.
        self.remove_cell_entity(entity);
        if let Some(&old_slot) = self.cell_by_grid.get(&prepared.grid) {
            if let Some(old_ent) = self.cells[old_slot as usize].as_ref().map(|c| c.entity) {
                self.remove_cell_entity(old_ent);
            }
        }

        let Some(slot) = self.cells.iter().position(|c| c.is_none()).map(|i| i as u32) else {
            warn!("grass_gpu: MAX_GRASS_CELLS ({MAX_GRASS_CELLS}) reached; cell {:?} skipped", prepared.grid);
            return;
        };

        let mut pair_records = Vec::with_capacity(prepared.pairs.len());
        let mut cov_uploads = Vec::with_capacity(prepared.pairs.len());
        for (tex_id, type_idx, cov_words) in prepared.pairs {
            let Some(cov_slot) = self.alloc_cov_slot() else {
                warn!("grass_gpu: MAX_COV_SLOTS ({MAX_COV_SLOTS}) reached");
                break;
            };
            cov_uploads.push((cov_slot, cov_words));
            pair_records.push((tex_id, type_idx, cov_slot));
        }
        {
            let mut pending = self.pending.lock().expect("grass_gpu pending lock");
            pending.covs.extend(cov_uploads);
            pending.heights.push((slot, prepared.heights));
        }

        self.cells[slot as usize] = Some(CellEntry {
            entity,
            grid: prepared.grid,
            water: prepared.water,
            pairs: pair_records,
        });
        self.cell_by_entity.insert(entity, slot);
        self.cell_by_grid.insert(prepared.grid, slot);
        self.cells_gen = self.cells_gen.wrapping_add(1);
    }

    /// Free a despawned exterior cell's height and coverage slots.
    pub fn remove_cell_entity(&mut self, entity: Entity) {
        let Some(slot) = self.cell_by_entity.remove(&entity) else { return };
        if let Some(entry) = self.cells[slot as usize].take() {
            if self.cell_by_grid.get(&entry.grid) == Some(&slot) {
                self.cell_by_grid.remove(&entry.grid);
            }
            for (_, _, cov_slot) in entry.pairs {
                self.cov_free.push(cov_slot);
            }
            self.cells_gen = self.cells_gen.wrapping_add(1);
        }
    }

    fn build_gpu_cells_and_pairs(&self) -> GrassCellBatch {
        let mut gpu_cells = vec![GpuGrassCell::default(); MAX_GRASS_CELLS];
        let mut gpu_pairs = Vec::new();
        let mut grid_map = HashMap::with_capacity(self.cell_by_grid.len());
        for (slot, entry) in self.cells.iter().enumerate() {
            let Some(entry) = entry else { continue };
            let pair_start = gpu_pairs.len() as u32;
            for &(tex_id, type_idx, cov_slot) in &entry.pairs {
                if gpu_pairs.len() >= MAX_COV_SLOTS {
                    break;
                }
                gpu_pairs.push(GpuGrassPair {
                    cell_slot: slot as u32,
                    type_idx: type_idx as u32,
                    texture_id: tex_id,
                    cov_slot,
                });
            }
            let pair_count = gpu_pairs.len() as u32 - pair_start;
            gpu_cells[slot] = GpuGrassCell {
                grid_x: entry.grid.0,
                grid_y: entry.grid.1,
                water_height: entry.water.unwrap_or(0.0),
                has_water: u32::from(entry.water.is_some()),
                pair_start,
                pair_count,
                height_slot: slot as u32,
                active: 1,
            };
            grid_map.insert(entry.grid, slot as u32);
        }
        (gpu_cells, gpu_pairs, grid_map)
    }
}

/// Marker extracted onto the primary world `Camera3d` so `run_grass_scatter` runs once per frame
/// for the player view (not for shadow views, reflection cameras, or 2D UI cameras).
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassScatterView;

/// Render-world snapshot extracted each frame from [`GrassGpuState`].
#[derive(Resource, Default)]
struct ExtractedGrassGpu {
    visible_plants_id: Option<AssetId<ShaderBuffer>>,
    burn_id: Option<AssetId<Image>>,
    enabled: bool,
    min_size: f32,
    density_scale: f32,
    texture_threshold: f32,
    fade_start: f32,
    fade_range: f32,
    lod_enabled: bool,
    lod_distance: f32,
    distance_thinning: bool,
    thin_start: f32,
    thin_strength: f32,
    hiz_cull: bool,
    has_burn: bool,
    cast_shadows: bool,
    wind_cull_pad: f32,
    active_cells: usize,
    sun_render_entities: Vec<Entity>,
    grid_map: HashMap<(i32, i32), u32>,
    slot_meshes: Vec<SlotMeshInfo>,

    pending_heights: Vec<(u32, Vec<[u32; 2]>)>,
    pending_covs: Vec<(u32, Vec<u32>)>,
    gpu_cells: Option<Vec<GpuGrassCell>>,
    gpu_pairs: Option<Vec<GpuGrassPair>>,
    gpu_types: Option<Vec<GpuGrassType>>,
    gpu_buckets: Option<Vec<GpuGrassBucket>>,
    last_cells_gen: u64,
    last_types_gen: u64,
    last_buckets_gen: u64,
}

#[derive(Resource)]
struct GrassGpuBuffers {
    uniform_buf: Buffer,
    cell_lookup_buf: Buffer,
    cells_buf: Buffer,
    pairs_buf: Buffer,
    types_buf: Buffer,
    buckets_buf: Buffer,
    height_grid_buf: Buffer,
    cov_grid_buf: Buffer,
    indirect_args_buf: Buffer,
    scratch_plants_buf: Buffer,
    scratch_slots_buf: Buffer,
    meta_buf: Buffer,
    dispatch_buf: Buffer,
    /// 1x1 `R32Float` dummy depth texture bound when `ViewDepthPyramid` is unavailable.
    dummy_hiz_view: TextureView,
    /// CPU-prepared base `DrawIndexedIndirectArgs` (fresh `index_count`/`first_index`/`base_vertex`
    /// from `MeshAllocator`, `instance_count = 0`), written before each compute scatter pass.
    base_indirect_args: Vec<DrawIndexedIndirectArgs>,
}

#[derive(Resource)]
struct GrassScatterPipelines {
    layout_ro: BindGroupLayoutDescriptor,
    layout_rw: BindGroupLayoutDescriptor,
    scatter: CachedComputePipelineId,
    prefix_sum: CachedComputePipelineId,
    compact: CachedComputePipelineId,
}

/// Extract 6 normalized Gribb-Hartmann frustum planes from a WebGPU/Vulkan clip-from-world matrix
/// (`-w <= x, y <= w`, `0 <= z <= w`, valid for both reverse-Z perspective and orthographic views).
pub fn extract_frustum_planes(clip_from_world: Mat4) -> [[f32; 4]; 6] {
    let r0 = clip_from_world.row(0);
    let r1 = clip_from_world.row(1);
    let r2 = clip_from_world.row(2);
    let r3 = clip_from_world.row(3);
    let raw = [
        r3 + r0, // left
        r3 - r0, // right
        r3 + r1, // bottom
        r3 - r1, // top
        r2,      // far (reverse-Z) / near (forward-Z)
        r3 - r2, // near (reverse-Z) / far (forward-Z)
    ];
    let mut out = [[0.0f32; 4]; 6];
    for (i, p) in raw.iter().enumerate() {
        let len = p.truncate().length();
        if len > 1e-6 && len.is_finite() {
            let n = *p / len;
            out[i] = [n.x, n.y, n.z, n.w];
        } else {
            // Degenerate infinite far plane: always pass (`0*p + 1 >= -r`).
            out[i] = [0.0, 0.0, 0.0, 1.0];
        }
    }
    out
}

fn init_grass_gpu_resources(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    mut indirect_bufs: ResMut<NvfIndirectDrawBuffers>,
) {
    let layout_ro = BindGroupLayoutDescriptor::new(
        "nvf_grass_scatter_ro",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(false, NonZeroU64::new(std::mem::size_of::<ScatterUniforms>() as u64)),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    );
    let layout_rw = BindGroupLayoutDescriptor::new(
        "nvf_grass_scatter_rw",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
            ),
        ),
    );

    let make = |label: &'static str, entry: &'static str| {
        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout_ro.clone(), layout_rw.clone()],
            shader: GRASS_SCATTER_SHADER,
            entry_point: Some(entry.into()),
            ..default()
        })
    };

    let scatter = make("nvf_grass_scatter", "scatter");
    let prefix_sum = make("nvf_grass_prefix_sum", "prefix_sum");
    let compact = make("nvf_grass_compact", "compact");

    commands.insert_resource(GrassScatterPipelines {
        layout_ro,
        layout_rw,
        scatter,
        prefix_sum,
        compact,
    });

    let alloc = |label: &str, size: usize, usage: BufferUsages| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: size as u64,
            usage,
            mapped_at_creation: false,
        })
    };

    let uniform_buf = alloc("nvf_grass_uniform", std::mem::size_of::<ScatterUniforms>(), BufferUsages::UNIFORM | BufferUsages::COPY_DST);
    let cell_lookup_buf = alloc("nvf_grass_cell_lookup", CELL_LOOKUP_SIDE * CELL_LOOKUP_SIDE * 4, BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let cells_buf = alloc("nvf_grass_cells", MAX_GRASS_CELLS * std::mem::size_of::<GpuGrassCell>(), BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let pairs_buf = alloc("nvf_grass_pairs", MAX_COV_SLOTS * std::mem::size_of::<GpuGrassPair>(), BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let types_buf = alloc("nvf_grass_types", MAX_GRASS_TYPES * std::mem::size_of::<GpuGrassType>(), BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let buckets_buf = alloc("nvf_grass_buckets", MAX_GRASS_BUCKETS * std::mem::size_of::<GpuGrassBucket>(), BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let height_grid_buf = alloc("nvf_grass_heights", MAX_GRASS_CELLS * HEIGHT_STRIDE * 8, BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let cov_grid_buf = alloc("nvf_grass_coverage", MAX_COV_SLOTS * COV_U32_STRIDE * 4, BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let indirect_args_buf = alloc(
        "nvf_grass_indirect_args",
        MAX_DRAW_SLOTS * std::mem::size_of::<DrawIndexedIndirectArgs>(),
        BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
    );
    let scratch_plants_buf = alloc("nvf_grass_scratch_plants", MAX_VISIBLE_PLANTS * GRASS_PLANT_STRIDE, BufferUsages::STORAGE);
    let scratch_slots_buf = alloc("nvf_grass_scratch_slots", MAX_VISIBLE_PLANTS * 4, BufferUsages::STORAGE);
    let meta_buf = alloc(
        "nvf_grass_meta",
        (2 * MAX_DRAW_SLOTS + 4) * 4,
        BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
    );
    let dispatch_buf = alloc(
        "nvf_grass_dispatch",
        16,
        BufferUsages::INDIRECT | BufferUsages::COPY_DST,
    );
    let dummy_hiz_tex = device.create_texture(&TextureDescriptor {
        label: Some("nvf_grass_dummy_hiz"),
        size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::R32Float,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let dummy_hiz_view = dummy_hiz_tex.create_view(&TextureViewDescriptor::default());

    indirect_bufs.args_buffer = Some(indirect_args_buf.clone());
    if indirect_bufs.mesh_id_buffer.is_none() {
        let mesh_ids: Vec<u32> = (0..MESH_ID_CAPACITY).collect();
        let mesh_id_buf = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("nvf_grass_mesh_id_vb"),
            contents: pod_slice_bytes(&mesh_ids),
            usage: BufferUsages::VERTEX,
        });
        indirect_bufs.mesh_id_buffer = Some(mesh_id_buf);
        indirect_bufs.mesh_id_capacity = MESH_ID_CAPACITY;
    }

    commands.insert_resource(GrassGpuBuffers {
        uniform_buf,
        cell_lookup_buf,
        cells_buf,
        pairs_buf,
        types_buf,
        buckets_buf,
        height_grid_buf,
        cov_grid_buf,
        indirect_args_buf,
        scratch_plants_buf,
        scratch_slots_buf,
        meta_buf,
        dispatch_buf,
        dummy_hiz_view,
        base_indirect_args: Vec::new(),
    });
}

/// Recycle GPU cell slots when exterior cell entities despawn.
fn cleanup_despawned_grass_cells(
    mut removed: RemovedComponents<GrassGpuCellMarker>,
    mut state: ResMut<GrassGpuState>,
) {
    for entity in removed.read() {
        state.remove_cell_entity(entity);
    }
}

fn extract_grass_gpu(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedGrassGpu>,
    main_state: Extract<Option<Res<GrassGpuState>>>,
    world_cam: Extract<Query<bevy::render::sync_world::RenderEntity, crate::fly::WorldCamera>>,
    suns: Extract<Query<bevy::render::sync_world::RenderEntity, With<crate::sky::Sun>>>,
) {
    for render_cam in &world_cam {
        commands.entity(render_cam).insert(GrassScatterView);
    }

    extracted.sun_render_entities.clear();
    extracted.sun_render_entities.extend(suns.iter());

    let Some(state) = main_state.as_deref() else {
        extracted.enabled = false;
        extracted.active_cells = 0;
        return;
    };

    extracted.visible_plants_id = Some(state.visible_plants_buf.id());
    extracted.burn_id = Some(state.burn_handle.id());
    extracted.enabled = state.enabled;
    extracted.min_size = state.min_size;
    extracted.density_scale = state.density_scale;
    extracted.texture_threshold = state.texture_threshold;
    extracted.fade_start = state.fade_start;
    extracted.fade_range = state.fade_range;
    extracted.lod_enabled = state.lod_enabled;
    extracted.lod_distance = state.lod_distance;
    extracted.distance_thinning = state.distance_thinning;
    extracted.thin_start = state.thin_start;
    extracted.thin_strength = state.thin_strength;
    extracted.hiz_cull = state.hiz_cull;
    extracted.has_burn = state.has_burn;
    extracted.cast_shadows = state.cast_shadows;
    extracted.wind_cull_pad = state.wind_cull_pad;
    extracted.active_cells = state.active_cell_count();
    extracted.slot_meshes.clone_from(&state.slot_meshes);

    if let Ok(mut pending) = state.pending.lock() {
        extracted.pending_heights.append(&mut pending.heights);
        extracted.pending_covs.append(&mut pending.covs);
    }

    if state.cells_gen != extracted.last_cells_gen {
        let (gpu_cells, gpu_pairs, grid_map) = state.build_gpu_cells_and_pairs();
        extracted.gpu_cells = Some(gpu_cells);
        extracted.gpu_pairs = Some(gpu_pairs);
        extracted.grid_map = grid_map;
        extracted.last_cells_gen = state.cells_gen;
    } else {
        extracted.gpu_cells = None;
        extracted.gpu_pairs = None;
    }

    if state.types_gen != extracted.last_types_gen {
        extracted.gpu_types = Some(state.types.clone());
        extracted.last_types_gen = state.types_gen;
    } else {
        extracted.gpu_types = None;
    }

    if state.buckets_gen != extracted.last_buckets_gen {
        extracted.gpu_buckets = Some(state.buckets.clone());
        extracted.last_buckets_gen = state.buckets_gen;
    } else {
        extracted.gpu_buckets = None;
    }
}

fn prepare_grass_gpu(
    mut extracted: ResMut<ExtractedGrassGpu>,
    mut bufs: ResMut<GrassGpuBuffers>,
    queue: Res<RenderQueue>,
    mesh_allocator: Res<MeshAllocator>,
) {
    for (slot, heights) in extracted.pending_heights.drain(..) {
        let offset = slot as u64 * HEIGHT_STRIDE as u64 * 8;
        queue.write_buffer(&bufs.height_grid_buf, offset, pod_slice_bytes(&heights));
    }
    for (cov_slot, words) in extracted.pending_covs.drain(..) {
        let offset = cov_slot as u64 * COV_U32_STRIDE as u64 * 4;
        queue.write_buffer(&bufs.cov_grid_buf, offset, pod_slice_bytes(&words));
    }
    if let Some(cells) = extracted.gpu_cells.take() {
        queue.write_buffer(&bufs.cells_buf, 0, pod_slice_bytes(&cells));
    }
    if let Some(pairs) = extracted.gpu_pairs.take() {
        if !pairs.is_empty() {
            queue.write_buffer(&bufs.pairs_buf, 0, pod_slice_bytes(&pairs));
        }
    }
    if let Some(types) = extracted.gpu_types.take() {
        if !types.is_empty() {
            queue.write_buffer(&bufs.types_buf, 0, pod_slice_bytes(&types));
        }
    }
    if let Some(buckets) = extracted.gpu_buckets.take() {
        if !buckets.is_empty() {
            queue.write_buffer(&bufs.buckets_buf, 0, pod_slice_bytes(&buckets));
        }
    }

    bufs.base_indirect_args.clear();
    bufs.base_indirect_args.reserve(extracted.slot_meshes.len());
    for info in &extracted.slot_meshes {
        let arg = match (
            mesh_allocator.mesh_vertex_slice(&info.mesh_id),
            mesh_allocator.mesh_index_slice(&info.mesh_id),
        ) {
            (Some(vb), Some(ib)) => DrawIndexedIndirectArgs {
                index_count: info.index_count,
                instance_count: 0,
                first_index: ib.range.start,
                base_vertex: vb.range.start as i32,
                first_instance: 0,
            },
            _ => DrawIndexedIndirectArgs::default(),
        };
        bufs.base_indirect_args.push(arg);
    }

    // Always reset indirect args to 0 instances before Core3d draws (safe when disabled/indoors).
    if !bufs.base_indirect_args.is_empty() {
        queue.write_buffer(
            &bufs.indirect_args_buf,
            0,
            pod_slice_bytes(&bufs.base_indirect_args),
        );
    }
}

type ReadBindings = ((bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId, bevy::render::render_resource::TextureViewId, bevy::render::render_resource::TextureViewId), bevy::render::render_resource::BindGroup);

type WriteBindings = ((bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup);

#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn run_grass_scatter(
    view: bevy::render::renderer::ViewQuery<
        (&ExtractedView, Option<&ViewLightEntities>, Option<&ViewDepthPyramid>),
        With<GrassScatterView>,
    >,
    light_views: Query<(&LightEntity, &ExtractedView)>,
    extracted: Res<ExtractedGrassGpu>,
    bufs: Res<GrassGpuBuffers>,
    pipelines: Res<GrassScatterPipelines>,
    pipeline_cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    mut ctx: RenderContext,
    mut prev_cam: Local<Option<(Mat4, Vec3, Vec3, u64)>>,
    mut scatter_tick: Local<u64>,
    mut logged: Local<bool>,
    mut bg_ro_cache: Local<Option<ReadBindings>>,
    mut bg_rw_cache: Local<Option<WriteBindings>>,
) {
    *scatter_tick = scatter_tick.wrapping_add(1);
    let cur_tick = *scatter_tick;

    if !extracted.enabled
        || extracted.active_cells == 0
        || extracted.slot_meshes.is_empty()
        || extracted.min_size <= 1.0
        || extracted.density_scale <= 0.0
    {
        *prev_cam = None;
        return;
    }

    let (
        Some(scatter_pipe),
        Some(prefix_pipe),
        Some(compact_pipe),
    ) = (
        pipeline_cache.get_compute_pipeline(pipelines.scatter),
        pipeline_cache.get_compute_pipeline(pipelines.prefix_sum),
        pipeline_cache.get_compute_pipeline(pipelines.compact),
    )
    else {
        return;
    };

    let Some(visible_buf) = extracted
        .visible_plants_id
        .and_then(|id| gpu_buffers.get(id))
        .map(|b| &b.buffer)
    else {
        return;
    };
    let Some(burn_view) = extracted
        .burn_id
        .and_then(|id| gpu_images.get(id))
        .map(|i| &i.texture_view)
    else {
        return;
    };

    let (cam_view, view_lights, view_depth_pyramid) = view.into_inner();
    let cam_pos = cam_view.world_from_view.translation();
    let cam_fwd = cam_view.world_from_view.forward().as_vec3();
    let cam_vp = cam_view
        .clip_from_world
        .unwrap_or_else(|| cam_view.clip_from_view * cam_view.world_from_view.to_matrix().inverse());
    let cam_planes = extract_frustum_planes(cam_vp);

    // Previous-frame Hi-Z occlusion culling: reuse Bevy's `ViewDepthPyramid` (already built at the
    // end of the previous frame by `late_downsample_depth` at 0.00 ms extra cost). Automatically
    // disables for 1 frame on interior transitions, teleports (>300u), or fast >45 deg snaps.
    let (hiz_view, prev_vp_mat, hiz_params) = match (*prev_cam, view_depth_pyramid) {
        (Some((prev_vp, prev_pos, prev_fwd, prev_tick)), Some(pyramid))
            if extracted.hiz_cull
                && prev_tick.wrapping_add(1) == cur_tick
                && prev_pos.distance(cam_pos) < 300.0
                && prev_fwd.dot(cam_fwd) > 0.70
                && pyramid.mip_count > 0 =>
        {
            (
                &pyramid.all_mips,
                prev_vp,
                [1.0, (pyramid.mip_count - 1) as f32, 350.0, 0.00015],
            )
        }
        _ => (&bufs.dummy_hiz_view, cam_vp, [0.0, 0.0, 0.0, 0.0]),
    };

    // Find Cascade 0 directional shadow frustum for the outdoor Sun (never ArmsShade or
    // other auxiliary directional lights, which carry a tiny near-eye frustum).
    let mut shadow_planes = [[0.0f32; 4]; 6];
    let mut has_shadow_frustum = 0i32;
    if extracted.cast_shadows && !extracted.sun_render_entities.is_empty() {
        if let Some(vl) = view_lights {
            for &light_e in &vl.lights {
                if let Ok((LightEntity::Directional { light_entity, cascade_index: 0 }, sv)) =
                    light_views.get(light_e)
                {
                    if !extracted.sun_render_entities.contains(light_entity) {
                        continue;
                    }
                    let svp = sv.clip_from_world.unwrap_or_else(|| {
                        sv.clip_from_view * sv.world_from_view.to_matrix().inverse()
                    });
                    shadow_planes = extract_frustum_planes(svp);
                    has_shadow_frustum = 1;
                    break;
                }
            }
        }
    }

    // Build 16x16 cell lookup centered on camera's game cell.
    let cam_game_x = cam_pos.x;
    let cam_game_y = -cam_pos.z;
    let cam_cx = (cam_game_x / CELL_SIZE).floor() as i32;
    let cam_cy = (cam_game_y / CELL_SIZE).floor() as i32;
    let cx_min = cam_cx - (CELL_LOOKUP_SIDE as i32 / 2);
    let cy_min = cam_cy - (CELL_LOOKUP_SIDE as i32 / 2);

    let mut lookup = [0xFFFF_FFFFu32; CELL_LOOKUP_SIDE * CELL_LOOKUP_SIDE];
    let mut active_in_range = false;
    for dy in 0..CELL_LOOKUP_SIDE {
        for dx in 0..CELL_LOOKUP_SIDE {
            let g = (cx_min + dx as i32, cy_min + dy as i32);
            if let Some(&slot) = extracted.grid_map.get(&g) {
                lookup[dy * CELL_LOOKUP_SIDE + dx] = slot;
                active_in_range = true;
            }
        }
    }
    if !active_in_range {
        *prev_cam = None;
        return;
    }
    *prev_cam = Some((cam_vp, cam_pos, cam_fwd, cur_tick));

    // Compute world-locked lattice range covering camera's fade radius.
    let min_size = extracted.min_size.max(10.0);
    let fade_end = extracted.fade_start + extracted.fade_range;
    let reach = (fade_end + 192.0).min(CELL_SIZE * 7.5);
    let gi_min = ((cam_game_x - reach) / min_size - 0.5).floor() as i32;
    let gi_max = ((cam_game_x + reach) / min_size - 0.5).ceil() as i32;
    let gj_min = ((cam_game_y - reach) / min_size - 0.5).floor() as i32;
    let gj_max = ((cam_game_y + reach) / min_size - 0.5).ceil() as i32;
    let lattice_w = (gi_max - gi_min + 1).clamp(0, 2048);
    let lattice_h = (gj_max - gj_min + 1).clamp(0, 2048);
    if lattice_w <= 0 || lattice_h <= 0 {
        return;
    }

    let lod1_dist = extracted.lod_distance.max(0.0);
    let lod2_dist = (lod1_dist * 2.2).max(lod1_dist + 1800.0);
    let near_ring_dist = if extracted.lod_enabled {
        (lod1_dist * 0.45).clamp(250.0, 650.0)
    } else {
        650.0
    };
    let thin_strength = if extracted.distance_thinning {
        extracted.thin_strength.clamp(0.0, 0.85)
    } else {
        0.0
    };
    let flags_packed = (has_shadow_frustum & 1) | (i32::from(extracted.has_burn) << 1);

    let uniforms = ScatterUniforms {
        cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, extracted.fade_start],
        fade_lod: [
            extracted.fade_range.max(1.0),
            lod1_dist,
            if extracted.lod_enabled { 1.0 } else { 0.0 },
            if extracted.cast_shadows { 1.0 } else { 0.0 },
        ],
        grid_params: [
            min_size,
            extracted.density_scale,
            extracted.texture_threshold,
            extracted.wind_cull_pad,
        ],
        thin_lod2: [
            extracted.thin_start.clamp(400.0, 12_000.0),
            thin_strength,
            lod2_dist,
            near_ring_dist,
        ],
        hiz_params,
        lattice_bounds: [gi_min, gj_min, lattice_w, lattice_h],
        cell_lookup_origin: [cx_min, cy_min, extracted.slot_meshes.len() as i32, flags_packed],
        cam_planes,
        shadow_planes,
        prev_clip_from_world: prev_vp_mat.to_cols_array_2d(),
    };

    queue.write_buffer(&bufs.uniform_buf, 0, pod_bytes(&uniforms));
    queue.write_buffer(&bufs.cell_lookup_buf, 0, pod_slice_bytes(&lookup));
    // Zero total_scratch + indirect dispatch args in `meta_buf` at index `2 * MAX_DRAW_SLOTS`.
    let zero_tail = [0u32; 4];
    queue.write_buffer(
        &bufs.meta_buf,
        (2 * MAX_DRAW_SLOTS) as u64 * 4,
        pod_slice_bytes(&zero_tail),
    );

    let ro_key = (bufs.uniform_buf.id(), bufs.cells_buf.id(), burn_view.id(), hiz_view.id());
    let bg_ro = match bg_ro_cache.as_ref() {
        Some((k, bg)) if *k == ro_key => bg,
        _ => {
            let layout_ro = pipeline_cache.get_bind_group_layout(&pipelines.layout_ro);
            let bg = device.create_bind_group(
                "nvf_grass_scatter_bg_ro",
                &layout_ro,
                &BindGroupEntries::sequential((
                    bufs.uniform_buf.as_entire_binding(),
                    bufs.cell_lookup_buf.as_entire_binding(),
                    bufs.cells_buf.as_entire_binding(),
                    bufs.pairs_buf.as_entire_binding(),
                    bufs.types_buf.as_entire_binding(),
                    bufs.buckets_buf.as_entire_binding(),
                    bufs.height_grid_buf.as_entire_binding(),
                    bufs.cov_grid_buf.as_entire_binding(),
                    burn_view,
                    hiz_view,
                )),
            );
            &bg_ro_cache.insert((ro_key, bg)).1
        }
    };
    let rw_key = (bufs.indirect_args_buf.id(), visible_buf.id());
    let bg_rw = match bg_rw_cache.as_ref() {
        Some((k, bg)) if *k == rw_key => bg,
        _ => {
            let layout_rw = pipeline_cache.get_bind_group_layout(&pipelines.layout_rw);
            let bg = device.create_bind_group(
                "nvf_grass_scatter_bg_rw",
                &layout_rw,
                &BindGroupEntries::sequential((
                    bufs.indirect_args_buf.as_entire_binding(),
                    bufs.scratch_plants_buf.as_entire_binding(),
                    bufs.scratch_slots_buf.as_entire_binding(),
                    bufs.meta_buf.as_entire_binding(),
                    visible_buf.as_entire_binding(),
                )),
            );
            &bg_rw_cache.insert((rw_key, bg)).1
        }
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_grass_scatter");

    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_grass_scatter_pass"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bg_ro, &[]);
        pass.set_bind_group(1, bg_rw, &[]);

        pass.set_pipeline(scatter_pipe);
        pass.dispatch_workgroups((lattice_w as u32).div_ceil(8), (lattice_h as u32).div_ceil(8), 1);

        pass.set_pipeline(prefix_pipe);
        pass.dispatch_workgroups(1, 1, 1);
    }

    // Copy `DispatchIndirectArgs` to a dedicated indirect-only buffer so `meta_buf` is not
    // simultaneously used as `STORAGE_READ_WRITE` and `INDIRECT` in the `compact` dispatch.
    ctx.command_encoder().copy_buffer_to_buffer(
        &bufs.meta_buf,
        (2 * MAX_DRAW_SLOTS + 1) as u64 * 4,
        &bufs.dispatch_buf,
        0,
        12,
    );

    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_grass_compact_pass"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bg_ro, &[]);
        pass.set_bind_group(1, bg_rw, &[]);
        pass.set_pipeline(compact_pipe);
        pass.dispatch_workgroups_indirect(&bufs.dispatch_buf, 0);
    }

    span.end(ctx.command_encoder());

    if !*logged {
        *logged = true;
        info!(
            "gpu grass scatter: active ({} cells, {} draw slots, lattice {}x{}, lod={} @ {:.0}u/{:.0}u, thin={} ({:.0}% @ {:.0}u), hiz={}, shadows={})",
            extracted.active_cells,
            extracted.slot_meshes.len(),
            lattice_w,
            lattice_h,
            extracted.lod_enabled,
            lod1_dist,
            lod2_dist,
            extracted.distance_thinning,
            thin_strength * 100.0,
            extracted.thin_start,
            hiz_params[0] > 0.5,
            has_shadow_frustum != 0,
        );
    }
}

pub struct GrassGpuPlugin;

impl Plugin for GrassGpuPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            GRASS_SCATTER_SHADER,
            "grass_scatter.wgsl",
            Shader::from_wgsl
        );

        app.add_systems(PostUpdate, cleanup_despawned_grass_cells);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<NvfIndirectDrawBuffers>()
            .init_resource::<ExtractedGrassGpu>()
            .add_systems(RenderStartup, init_grass_gpu_resources)
            .add_systems(ExtractSchedule, extract_grass_gpu)
            .add_systems(Render, prepare_grass_gpu.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                run_grass_scatter
                    .before(Core3dSystems::Prepass)
                    .before(per_view_shadow_pass::<EARLY_SHADOW_PASS>),
            );
    }
}

/// Allocate the shared `visible_plants` storage buffer asset (25.17 MB = 1,048,576 x 24B, `STORAGE | COPY_DST`).
pub fn create_visible_plants_buffer(buffers: &mut Assets<ShaderBuffer>) -> Handle<ShaderBuffer> {
    let mut sb = ShaderBuffer::with_size(
        (MAX_VISIBLE_PLANTS * GRASS_PLANT_STRIDE) as u64,
        RenderAssetUsages::RENDER_WORLD,
    );
    sb.buffer_usage |= BufferUsages::STORAGE | BufferUsages::COPY_DST;
    buffers.add(sb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::pbr::NvfDrawIndexedIndirect;

    #[test]
    fn wgsl_constants_match_rust_constants() {
        let wgsl = include_str!("grass_scatter.wgsl");
        let needle_plants = format!("const MAX_VISIBLE_PLANTS: u32 = {}u;", MAX_VISIBLE_PLANTS);
        let needle_slots = format!("const MAX_DRAW_SLOTS: u32 = {}u;", MAX_DRAW_SLOTS);
        assert!(wgsl.contains(&needle_plants), "grass_scatter.wgsl must match Rust MAX_VISIBLE_PLANTS ({MAX_VISIBLE_PLANTS})");
        assert!(wgsl.contains(&needle_slots), "grass_scatter.wgsl must match Rust MAX_DRAW_SLOTS ({MAX_DRAW_SLOTS})");
    }

    #[test]
    fn frustum_planes_keep_visible_and_cull_behind() {
        // Bevy infinite reverse-Z perspective looking down -Z from origin.
        #[allow(deprecated)]
        let proj = Mat4::perspective_infinite_reverse_rh(std::f32::consts::FRAC_PI_2, 16.0 / 9.0, 1.0);
        let planes = extract_frustum_planes(proj);
        let inside = |p: Vec3, r: f32| {
            planes.iter().all(|pl| pl[0] * p.x + pl[1] * p.y + pl[2] * p.z + pl[3] >= -r)
        };
        assert!(inside(Vec3::new(0.0, 0.0, -50.0), 1.0), "point ahead should pass");
        assert!(!inside(Vec3::new(0.0, 0.0, 50.0), 1.0), "point behind camera should cull");
        assert!(!inside(Vec3::new(500.0, 0.0, -50.0), 1.0), "point far right should cull");
        assert!(inside(Vec3::new(0.0, 0.0, -50000.0), 1.0), "distant point ahead should pass infinite far");
    }

    #[test]
    fn snorm2x16_roundtrips_unit_normals() {
        for n in [
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.5, -0.3, (1.0f32 - 0.25 - 0.09).sqrt()),
            Vec3::new(-0.707, 0.707, 0.05).normalize(),
        ] {
            let packed = pack_snorm2x16(n.x, n.y);
            let ux = (packed & 0xffff) as i16 as f32 / 32767.0;
            let uy = ((packed >> 16) & 0xffff) as i16 as f32 / 32767.0;
            let uz = (1.0 - ux * ux - uy * uy).max(0.0).sqrt();
            let unpacked = Vec3::new(ux, uy, uz);
            assert!((unpacked - n).length() < 1e-3, "n={n:?} unpacked={unpacked:?}");
        }
    }

    #[test]
    fn packed_plant_scale_and_yaw_roundtrip() {
        let tau = std::f32::consts::TAU;
        for (sx, sy, yaw, shade, fit, far) in [
            (1.0f32, 1.0f32, 0.0f32, 1.0f32, false, false),
            (2.75, 1.35, std::f32::consts::PI, 0.42, true, true),
            (0.05, 7.9, tau - 0.003, 0.0, true, false),
        ] {
            let sx_u = ((sx / 8.0).clamp(0.0, 1.0) * 65535.0 + 0.5) as u32 & 0xFFFF;
            let sy_u = ((sy / 8.0).clamp(0.0, 1.0) * 65535.0 + 0.5) as u32 & 0xFFFF;
            let scale_xy = sx_u | (sy_u << 16);
            let u_sx = ((scale_xy & 0xFFFF) as f32 / 65535.0) * 8.0;
            let u_sy = (((scale_xy >> 16) & 0xFFFF) as f32 / 65535.0) * 8.0;
            assert!((u_sx - sx).abs() < 2e-4 && (u_sy - sy).abs() < 2e-4);

            let yaw_u = ((yaw / tau).clamp(0.0, 1.0) * 65535.0 + 0.5) as u32 & 0xFFFF;
            let shade_u = (shade.clamp(0.0, 1.0) * 255.0 + 0.5) as u32 & 0xFF;
            let packed = yaw_u | (shade_u << 16) | (u32::from(fit) << 24) | (u32::from(far) << 25);
            let u_yaw = ((packed & 0xFFFF) as f32 / 65535.0) * tau;
            let u_shade = (((packed >> 16) & 0xFF) as f32) / 255.0;
            assert!((u_yaw - yaw).abs() < 2e-4 && (u_shade - shade).abs() < 5e-3);
            assert_eq!((packed & (1 << 24)) != 0, fit);
            assert_eq!((packed & (1 << 25)) != 0, far);
        }
    }

    #[test]
    fn draw_indirect_slot_pack_roundtrips() {
        let a = NvfDrawIndexedIndirect { camera_slot: 0, shadow_slot: 12 };
        assert_eq!(NvfDrawIndexedIndirect::unpack(a.pack()), Some((0, 12)));
        let b = NvfDrawIndexedIndirect { camera_slot: 7, shadow_slot: NvfDrawIndexedIndirect::NONE };
        assert_eq!(NvfDrawIndexedIndirect::unpack(b.pack()), Some((7, NvfDrawIndexedIndirect::NONE)));
        assert_eq!(NvfDrawIndexedIndirect::unpack(0), None);
    }
}
