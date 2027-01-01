//! GPU-driven distant tree billboards (`treelod_gpu.wgsl` + `tree.wesl` `TREE_BILLBOARD_GPU`).
//!
//! Architecture:
//!   - Each unique SpeedTree `TREE` base with a billboard texture registers one species slot
//!     (`0..MAX_TREE_SPECIES`) and spawns a single persistent ECS entity under `WorldRoot`
//!     sharing a 1-quad unit prototype `Mesh` and driven by `NvfDrawIndexedIndirect` (pool 1).
//!   - Exterior cells within reach are read asynchronously on `nvf_assets::read_pool` once per
//!     worldspace and appended incrementally to a flat worldspace instance SSBO (`instances_buf`,
//!     32 B/tree, ~2 MB max for 65,536 trees).
//!   - A 64x64 cell fade mask centered on the camera cell (16 KB) tracks `fade::step(tree_level)`
//!     and is updated only when the camera cell, `LoadedCellsGen`, or active fades change.
//!   - Every frame before `Core3dSystems::Prepass`, `run_treelod_cull` dispatches 3 compute
//!     passes (`cull` -> `prefix_sum` -> indirect `compact`) writing `treelod_args_buffer` and
//!     the compacted `visible_trees` storage buffer read by `tree.wesl`.

use crate::fade;
use crate::gpu_offload_caps::{GpuOffloadCaps, GpuOffloadEnv};
use crate::grass_gpu::{extract_frustum_planes, DrawIndexedIndirectArgs};
use crate::lod::LodState;
use crate::tree::{BillboardGpuMaterial, TreeBillboardsGpu, WindParams};
use crate::treelod::{self, Placed};
use crate::world::{bevy_to_game, WorldData};
use bevy::asset::{load_internal_asset, uuid_handle, RenderAssetUsages};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::ecs::system::SystemParam;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{NvfDrawIndexedIndirect, NvfIndirectDrawBuffers};
use bevy::prelude::*;
use bevy::render::batching::NoAutomaticBatching;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor,
    BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, PipelineCache, ShaderStages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::view::ExtractedView;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::tasks::{futures::check_ready, Task};
use fnv_world::cell_of;
use fnv_world::placed::tree_billboard;
use nvf_assets::model::ModelCtx;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;
use std::sync::Mutex;

type Grid = (i32, i32);

/// Marker trait for tightly-packed `#[repr(C)]` GPU POD structs with no padding bytes.
///
/// # Safety
/// Every field must be plain numeric/array data with zero uninitialized padding.
unsafe trait GpuPod: Copy {}

unsafe impl GpuPod for u32 {}
unsafe impl GpuPod for TreeCullUniforms {}
unsafe impl GpuPod for GpuTreeInstance {}
unsafe impl GpuPod for GpuVisibleTree {}
unsafe impl GpuPod for GpuScratchTree {}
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

pub const MAX_TREE_SPECIES: usize = 64;
pub const MAX_TREE_INSTANCES: usize = 65_536;
pub const FADE_GRID_SIDE: usize = 64;
pub const FADE_GRID_LEN: usize = FADE_GRID_SIDE * FADE_GRID_SIDE;
const MESH_ID_CAPACITY: u32 = 65_536;

const TREELOD_CULL_SHADER: Handle<Shader> = uuid_handle!("c4e87b1a-63f2-4c9d-9a4e-2f81b3d05e72");

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TreeCullUniforms {
    /// x: cam_game_x, y: cam_game_y, z: reach (game units), w: unused
    pub cam_game_xy_reach: [f32; 4],
    /// x: fade_origin_x, y: fade_origin_y, z: instance_count, w: species_count
    pub grid_counts: [i32; 4],
    /// Normalized Bevy world-space frustum planes (`dot(center, n.xyz) + n.w >= -r`)
    pub cam_planes: [[f32; 4]; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuTreeInstance {
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub half_width: f32,
    pub height: f32,
    pub cell_x: i32,
    pub cell_y: i32,
    pub species_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuVisibleTree {
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub half_width: f32,
    pub height: f32,
    pub fade_step: u32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuScratchTree {
    pub tree_idx: u32,
    pub local_idx: u32,
    pub species_and_fade: u32,
}

const _: () = {
    assert!(std::mem::size_of::<TreeCullUniforms>() == 128);
    assert!(std::mem::size_of::<GpuTreeInstance>() == 32);
    assert!(std::mem::size_of::<GpuVisibleTree>() == 32);
    assert!(std::mem::size_of::<GpuScratchTree>() == 12);
    assert!(std::mem::size_of::<DrawIndexedIndirectArgs>() == 20);
};

/// Build the shared 1-quad unit billboard prototype mesh (4 vertices, 6 indices):
/// corners `(-0.5, 0), (+0.5, 0), (+0.5, 1), (-0.5, 1)`, UVs `(0,1),(1,1),(1,0),(0,0)`,
/// up normal `(0, 0, 1)`.
pub fn unit_billboard_quad_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.5f32, 0.0, 0.0],
            [0.5, 0.0, 0.0],
            [0.5, 1.0, 0.0],
            [-0.5, 1.0, 0.0],
        ],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 4]);
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_UV_0,
        vec![[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    );
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    mesh
}

/// Allocate the shared `visible_trees` storage buffer asset (2.0 MiB = 65,536 x 32 B).
pub fn create_visible_trees_buffer(buffers: &mut Assets<ShaderBuffer>) -> Handle<ShaderBuffer> {
    let mut sb = ShaderBuffer::with_size(
        (MAX_TREE_INSTANCES * std::mem::size_of::<GpuVisibleTree>()) as u64,
        RenderAssetUsages::RENDER_WORLD,
    );
    sb.buffer_usage |= BufferUsages::STORAGE | BufferUsages::COPY_DST;
    buffers.add(sb)
}

/// Compute the south-west cell origin of the 64x64 cell fade mask centered on `camera_cell`.
#[inline]
pub fn fade_grid_origin(camera_cell: Grid) -> Grid {
    let half = (FADE_GRID_SIDE / 2) as i32;
    (camera_cell.0 - half, camera_cell.1 - half)
}

/// Write `fade_step` for `cell` into the 64x64 fade grid rooted at `origin` if in bounds.
#[inline]
pub fn fade_grid_set(grid: &mut [u32], origin: Grid, cell: Grid, fade_step: u32) -> bool {
    let fx = cell.0 - origin.0;
    let fy = cell.1 - origin.1;
    if fx >= 0 && fx < FADE_GRID_SIDE as i32 && fy >= 0 && fy < FADE_GRID_SIDE as i32 {
        grid[fy as usize * FADE_GRID_SIDE + fx as usize] = fade_step;
        true
    } else {
        false
    }
}

/// Look up `fade_step` for `cell` from the 64x64 fade grid rooted at `origin` (0 outside bounds).
#[cfg(test)]
#[inline]
pub fn fade_grid_get(grid: &[u32], origin: Grid, cell: Grid) -> u32 {
    let fx = cell.0 - origin.0;
    let fy = cell.1 - origin.1;
    if fx >= 0 && fx < FADE_GRID_SIDE as i32 && fy >= 0 && fy < FADE_GRID_SIDE as i32 {
        grid[fy as usize * FADE_GRID_SIDE + fx as usize]
    } else {
        0
    }
}

#[derive(Clone)]
struct RegisteredSpecies {
    id: u32,
    base: u32,
    size: [f32; 2],
    material: Handle<BillboardGpuMaterial>,
    entity: Option<Entity>,
}

/// Main-world state for GPU-driven distant tree billboards.
#[derive(Resource)]
pub struct TreeLodGpuState {
    pub visible_trees_buf: Option<Handle<ShaderBuffer>>,
    pub quad_mesh: Option<Handle<Mesh>>,

    pub enabled: bool,
    pub reach: f32,
    active_world: Option<u32>,
    active_root: Option<Entity>,

    centre: Option<Grid>,
    dist: f32,
    want: Vec<Grid>,
    uploaded_cells: HashSet<Grid>,
    reading: HashMap<Grid, Task<Vec<Placed>>>,
    all_want_uploaded: bool,

    species_by_base: HashMap<u32, Option<u32>>,
    species: Vec<RegisteredSpecies>,
    species_overflow_warned: bool,

    instances: Vec<GpuTreeInstance>,
    instance_overflow_warned: bool,
    pending_instances: Mutex<Vec<(u32, Vec<GpuTreeInstance>)>>,
    instances_reset_gen: u64,

    fade_origin: Grid,
    fade_centre: Option<Grid>,
    fade_grid: Vec<u32>,
    fade_scratch: Vec<u32>,
    fade_gen: u64,
    last_loaded_gen: Option<u64>,
    fades_active: bool,
}

impl Default for TreeLodGpuState {
    fn default() -> Self {
        Self {
            visible_trees_buf: None,
            quad_mesh: None,
            enabled: false,
            reach: 0.0,
            active_world: None,
            active_root: None,
            centre: None,
            dist: 0.0,
            want: Vec::new(),
            uploaded_cells: HashSet::new(),
            reading: HashMap::new(),
            all_want_uploaded: false,
            species_by_base: HashMap::new(),
            species: Vec::new(),
            species_overflow_warned: false,
            instances: Vec::new(),
            instance_overflow_warned: false,
            pending_instances: Mutex::new(Vec::new()),
            instances_reset_gen: 1,
            fade_origin: (0, 0),
            fade_centre: None,
            fade_grid: vec![0u32; FADE_GRID_LEN],
            fade_scratch: vec![0u32; FADE_GRID_LEN],
            fade_gen: 0,
            last_loaded_gen: None,
            fades_active: false,
        }
    }
}

impl TreeLodGpuState {
    /// Total tree instances currently cached in the persistent worldspace GPU buffer.
    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    /// Number of registered SpeedTree billboard species slots (`0..=MAX_TREE_SPECIES`).
    #[cfg(test)]
    pub fn species_count(&self) -> usize {
        self.species.len()
    }

    /// Append a batch of instances to the flat GPU instance array and queue an incremental upload.
    pub fn push_instances(&mut self, batch: &[GpuTreeInstance]) -> usize {
        if batch.is_empty() {
            return 0;
        }
        let room = MAX_TREE_INSTANCES.saturating_sub(self.instances.len());
        if room == 0 {
            if !self.instance_overflow_warned {
                self.instance_overflow_warned = true;
                warn!(
                    "treelod_gpu: MAX_TREE_INSTANCES ({MAX_TREE_INSTANCES}) reached; extra distant trees skipped"
                );
            }
            return 0;
        }
        let take = batch.len().min(room);
        if take < batch.len() && !self.instance_overflow_warned {
            self.instance_overflow_warned = true;
            warn!(
                "treelod_gpu: MAX_TREE_INSTANCES ({MAX_TREE_INSTANCES}) reached; truncating cell batch"
            );
        }
        let start = self.instances.len() as u32;
        let slice = &batch[..take];
        self.instances.extend_from_slice(slice);
        if let Ok(mut pending) = self.pending_instances.lock() {
            pending.push((start, slice.to_vec()));
        }
        take
    }

    /// Despawn only the persistent species entities (e.g. entering an interior or disabling LOD),
    /// keeping the worldspace's cached GPU instances intact for instant return to the same world.
    pub fn despawn_species_entities(&mut self, commands: &mut Commands) {
        for sp in &mut self.species {
            if let Some(e) = sp.entity.take() {
                commands.entity(e).despawn();
            }
        }
        self.active_root = None;
        self.enabled = false;
    }

    /// Clear all worldspace-scoped GPU instances, uploaded cells, species, and entities
    /// (called on worldspace transition).
    pub fn reset_world(&mut self, commands: &mut Commands) {
        self.despawn_species_entities(commands);
        self.active_world = None;
        self.centre = None;
        self.dist = 0.0;
        self.want.clear();
        self.uploaded_cells.clear();
        self.reading.clear();
        self.all_want_uploaded = false;
        self.species_by_base.clear();
        self.species.clear();
        self.species_overflow_warned = false;
        self.instances.clear();
        self.instance_overflow_warned = false;
        if let Ok(mut pending) = self.pending_instances.lock() {
            pending.clear();
        }
        self.instances_reset_gen = self.instances_reset_gen.wrapping_add(1);
        self.fade_centre = None;
        self.fade_grid.fill(0);
        self.fade_gen = self.fade_gen.wrapping_add(1);
        self.last_loaded_gen = None;
        self.fades_active = false;
        self.reach = 0.0;
    }

    fn ensure_gpu_assets(
        &mut self,
        meshes: &mut Assets<Mesh>,
        buffers: &mut Assets<ShaderBuffer>,
    ) -> (Handle<Mesh>, Handle<ShaderBuffer>) {
        let quad = self
            .quad_mesh
            .get_or_insert_with(|| meshes.add(unit_billboard_quad_mesh()))
            .clone();
        let buf = self
            .visible_trees_buf
            .get_or_insert_with(|| create_visible_trees_buffer(buffers))
            .clone();
        (quad, buf)
    }

    fn spawn_species_entity(
        commands: &mut Commands,
        root: Entity,
        quad_mesh: &Handle<Mesh>,
        sp: &mut RegisteredSpecies,
    ) {
        let e = commands
            .spawn((
                Name::new(format!(
                    "Distant trees GPU species {} ({:08X})",
                    sp.id, sp.base
                )),
                Mesh3d(quad_mesh.clone()),
                MeshMaterial3d(sp.material.clone()),
                Transform::IDENTITY,
                NoFrustumCulling,
                NoAutomaticBatching,
                NotShadowCaster,
                NotShadowReceiver,
                NvfDrawIndexedIndirect::for_pool(
                    NvfDrawIndexedIndirect::POOL_TREELOD,
                    sp.id,
                    NvfDrawIndexedIndirect::NONE,
                ),
            ))
            .id();
        commands.entity(root).add_child(e);
        sp.entity = Some(e);
    }

    fn ensure_species_entities(
        &mut self,
        commands: &mut Commands,
        root: Entity,
        quad_mesh: &Handle<Mesh>,
    ) {
        if self.active_root == Some(root) {
            for sp in &mut self.species {
                if sp.entity.is_none() {
                    Self::spawn_species_entity(commands, root, quad_mesh, sp);
                }
            }
            return;
        }
        self.despawn_species_entities(commands);
        self.active_root = Some(root);
        for sp in &mut self.species {
            Self::spawn_species_entity(commands, root, quad_mesh, sp);
        }
    }

    fn get_or_register_species(
        &mut self,
        base: u32,
        world: &WorldData,
        models: &mut ModelCtx,
        materials: &mut Assets<BillboardGpuMaterial>,
        (visible_buf, quad_mesh): (&Handle<ShaderBuffer>, &Handle<Mesh>),
        (commands, root): (&mut Commands, Entity),
    ) -> Option<(u32, [f32; 2])> {
        if let Some(entry) = self.species_by_base.get(&base) {
            return entry.map(|id| (id, self.species[id as usize].size));
        }
        let Some((size, tex)) = tree_billboard(world.lo, world.schema, base) else {
            self.species_by_base.insert(base, None);
            return None;
        };
        let a = &mut *models;
        let Some(image) = a
            .textures
            .get(&tex, true, &a.data, &mut a.images, a.formats.as_deref())
        else {
            self.species_by_base.insert(base, None);
            return None;
        };
        if self.species.len() >= MAX_TREE_SPECIES {
            if !self.species_overflow_warned {
                self.species_overflow_warned = true;
                warn!(
                    "treelod_gpu: MAX_TREE_SPECIES ({MAX_TREE_SPECIES}) reached; skipping extra species {base:08X}"
                );
            }
            self.species_by_base.insert(base, None);
            return None;
        }
        let id = self.species.len() as u32;
        let mat = materials.add(BillboardGpuMaterial {
            base: StandardMaterial {
                base_color_texture: Some(image),
                alpha_mode: AlphaMode::Mask(0.5),
                cull_mode: None,
                perceptual_roughness: 0.9,
                reflectance: 0.1,
                ..default()
            },
            extension: TreeBillboardsGpu {
                wind: WindParams::default(),
                visible_trees: visible_buf.clone(),
            },
        });
        let mut sp = RegisteredSpecies {
            id,
            base,
            size,
            material: mat,
            entity: None,
        };
        Self::spawn_species_entity(commands, root, quad_mesh, &mut sp);
        self.species.push(sp);
        self.species_by_base.insert(base, Some(id));
        Some((id, size))
    }

    fn follow_reach(&mut self, dist: f32) -> Option<f32> {
        if self.dist == dist {
            return None;
        }
        let was = std::mem::replace(&mut self.dist, dist);
        self.centre = None;
        Some(was)
    }

    /// Refresh the 64x64 cell fade mask when the camera cell, `LoadedCellsGen`, or active
    /// fades changed. Returns true if the GPU buffer contents changed.
    fn update_fade_mask(
        &mut self,
        camera_cell: Grid,
        drawn: &crate::full_detail::DrawnCells,
        loaded_gen: Option<u64>,
    ) -> bool {
        let gen_changed = loaded_gen.is_none_or(|g| self.last_loaded_gen != Some(g));
        if let Some(g) = loaded_gen {
            self.last_loaded_gen = Some(g);
        }
        let centre_changed = self.fade_centre != Some(camera_cell);
        let stream_fading = !drawn.streamer.fades.is_empty();
        let ring_changed = drawn.ring_changed();

        if !centre_changed && !gen_changed && !stream_fading && !ring_changed && !self.fades_active {
            return false;
        }

        let origin = fade_grid_origin(camera_cell);
        self.fade_scratch.fill(0);

        for &cell in drawn
            .streamer
            .loaded
            .keys()
            .chain(drawn.streamer.fades.keys())
        {
            let step = fade::step(drawn.tree_level(cell)) as u32;
            if step > 0 {
                fade_grid_set(&mut self.fade_scratch, origin, cell, step);
            }
        }
        for cell in drawn.ring_grids() {
            let step = fade::step(drawn.tree_level(cell)) as u32;
            if step > 0 {
                fade_grid_set(&mut self.fade_scratch, origin, cell, step);
            }
        }

        self.fade_centre = Some(camera_cell);
        self.fades_active = stream_fading || ring_changed;

        let changed = self.fade_origin != origin || self.fade_scratch != self.fade_grid;
        if changed {
            self.fade_origin = origin;
            std::mem::swap(&mut self.fade_grid, &mut self.fade_scratch);
            self.fade_gen = self.fade_gen.wrapping_add(1);
        }
        changed
    }
}

/// Bundled GPU distant-tree parameters so `treelod::update_distant_trees` stays concise.
#[derive(SystemParam)]
pub struct TreeLodGpuCtx<'w> {
    pub caps: Option<Res<'w, GpuOffloadCaps>>,
    pub state: Option<ResMut<'w, TreeLodGpuState>>,
    pub materials: ResMut<'w, Assets<BillboardGpuMaterial>>,
    pub buffers: ResMut<'w, Assets<ShaderBuffer>>,
}

impl TreeLodGpuCtx<'_> {
    #[inline]
    pub fn gpu_enabled(&self) -> bool {
        self.caps.as_deref().is_some_and(|c| c.treelod_gpu_enabled) && self.state.is_some()
    }
}

/// GPU-driven counterpart of [`treelod::update_distant_trees`], called when
/// `GpuOffloadCaps::treelod_gpu_enabled` is true.
#[allow(clippy::too_many_arguments)]
pub fn update_distant_trees_gpu(
    commands: &mut Commands,
    drawn: &crate::full_detail::DrawnCells,
    world: &WorldData,
    lod: &mut LodState,
    root: Option<Entity>,
    cam_pos: Option<Vec3>,
    models: &mut ModelCtx,
    pace: &crate::stream_pace::StreamPace,
    dist: f32,
    loaded_gen: Option<u64>,
    gpu_ctx: &mut TreeLodGpuCtx,
) {
    let Some(gpu) = gpu_ctx.state.as_deref_mut() else {
        return;
    };

    // If any CPU billboard entities lingered (e.g. before caps synced), remove them once.
    if !lod.trees.is_cpu_empty() {
        lod.trees.clear(commands);
    }

    // Worldspace switch invalidates the entire persistent GPU instance pool.
    if gpu.active_world.is_some() && gpu.active_world != Some(world.world) {
        gpu.reset_world(commands);
    }

    if !lod.enabled || dist <= 0.0 || drawn.streamer.interior.is_some() {
        gpu.despawn_species_entities(commands);
        gpu.reach = 0.0;
        lod.trees.count = 0;
        return;
    }

    let (Some(root), Some(cam_pos)) = (root, cam_pos) else {
        return;
    };

    gpu.active_world = Some(world.world);
    gpu.enabled = true;
    gpu.reach = dist;

    let (quad_mesh, visible_buf) = gpu.ensure_gpu_assets(&mut models.meshes, &mut gpu_ctx.buffers);
    gpu.ensure_species_entities(commands, root, &quad_mesh);

    let g = bevy_to_game(cam_pos);
    let c = cell_of(g.x, g.y);

    if let Some(was) = gpu.follow_reach(dist).filter(|was| *was > 0.0) {
        info!("distant trees (GPU): reach {was:.0} -> {dist:.0} units");
        gpu.all_want_uploaded = false;
    }

    if gpu.centre != Some(c) {
        gpu.centre = Some(c);
        gpu.all_want_uploaded = false;
        gpu.want = treelod::cells_within(g.truncate(), dist);
    }

    gpu.update_fade_mask(c, drawn, loaded_gen);

    if gpu.all_want_uploaded && gpu.reading.is_empty() {
        lod.trees.count = gpu.instance_count();
        return;
    }

    // Drain completed background cell reads and append newly discovered trees to the GPU pool.
    let mut ready_cells = Vec::new();
    gpu.reading.retain(|grid, task| match check_ready(task) {
        Some(list) => {
            ready_cells.push((*grid, list));
            false
        }
        None => true,
    });

    let mut batch = Vec::new();
    for (grid, list) in ready_cells {
        if !gpu.uploaded_cells.insert(grid) {
            continue;
        }
        append_cell_trees(
            gpu,
            grid,
            &list,
            world,
            models,
            &mut gpu_ctx.materials,
            &visible_buf,
            &quad_mesh,
            commands,
            root,
            &mut batch,
        );
    }

    // Schedule reads for cells within reach that have not been uploaded yet.
    let per_frame = pace.count(treelod::CELLS_PER_FRAME);
    let on_read_threads = crate::stream_pace::on_read_threads();
    let mut sync_reads = 0usize;
    let mut any_missing = false;
    let want_snapshot = std::mem::take(&mut gpu.want);
    for &grid in &want_snapshot {
        if gpu.uploaded_cells.contains(&grid) {
            continue;
        }
        any_missing = true;
        if on_read_threads {
            let in_flight = gpu.reading.len();
            if let std::collections::hash_map::Entry::Vacant(slot) = gpu.reading.entry(grid) {
                if in_flight < treelod::READS_IN_FLIGHT {
                    let (lo, schema, index, refs) =
                        (world.lo, world.schema, world.index, treelod::cell_refs(world, grid));
                    slot.insert(
                        nvf_assets::read_pool::read_pool()
                            .spawn(async move { treelod::trees_of(lo, schema, index, &refs) }),
                    );
                }
            }
        } else if sync_reads < per_frame {
            sync_reads += 1;
            let list = treelod::trees_of(
                world.lo,
                world.schema,
                world.index,
                &treelod::cell_refs(world, grid),
            );
            gpu.uploaded_cells.insert(grid);
            append_cell_trees(
                gpu,
                grid,
                &list,
                world,
                models,
                &mut gpu_ctx.materials,
                &visible_buf,
                &quad_mesh,
                commands,
                root,
                &mut batch,
            );
        }
    }
    gpu.want = want_snapshot;

    if !batch.is_empty() {
        gpu.push_instances(&batch);
    }
    if !any_missing && gpu.reading.is_empty() {
        gpu.all_want_uploaded = true;
    }
    lod.trees.count = gpu.instance_count();
}

#[allow(clippy::too_many_arguments)]
fn append_cell_trees(
    gpu: &mut TreeLodGpuState,
    grid: Grid,
    list: &[Placed],
    world: &WorldData,
    models: &mut ModelCtx,
    materials: &mut Assets<BillboardGpuMaterial>,
    visible_buf: &Handle<ShaderBuffer>,
    quad_mesh: &Handle<Mesh>,
    commands: &mut Commands,
    root: Entity,
    batch: &mut Vec<GpuTreeInstance>,
) {
    for t in list {
        let Some((species_id, size)) = gpu.get_or_register_species(
            t.base,
            world,
            models,
            materials,
            (visible_buf, quad_mesh),
            (commands, root),
        ) else {
            continue;
        };
        batch.push(GpuTreeInstance {
            pos_x: t.pos[0],
            pos_y: t.pos[1],
            pos_z: t.pos[2],
            half_width: size[0] * 0.5 * t.scale,
            height: size[1] * t.scale,
            cell_x: grid.0,
            cell_y: grid.1,
            species_id,
        });
    }
}

/// Marker extracted onto the primary world `Camera3d` so `run_treelod_cull` runs once per frame
/// for the player view (not for shadow views, reflection cameras, or 2D UI cameras).
#[derive(Component, Clone, Copy, Debug)]
pub struct TreeLodCullView;

/// Render-world snapshot extracted each frame from [`TreeLodGpuState`].
#[derive(Resource, Default)]
struct ExtractedTreeLodGpu {
    visible_trees_id: Option<AssetId<ShaderBuffer>>,
    quad_mesh_id: Option<AssetId<Mesh>>,
    enabled: bool,
    reach: f32,
    instance_count: u32,
    species_count: u32,
    fade_origin: Grid,
    fade_grid: Option<Vec<u32>>,
    last_fade_gen: u64,
    pending_instances: Vec<(u32, Vec<GpuTreeInstance>)>,
    last_reset_gen: u64,
}

#[derive(Resource)]
struct TreeLodGpuBuffers {
    uniform_buf: Buffer,
    instances_buf: Buffer,
    cell_fade_buf: Buffer,
    indirect_args_buf: Buffer,
    scratch_buf: Buffer,
    meta_buf: Buffer,
    dispatch_buf: Buffer,
}

#[derive(Resource)]
struct TreeLodCullPipelines {
    layout_ro: BindGroupLayoutDescriptor,
    layout_rw: BindGroupLayoutDescriptor,
    cull: CachedComputePipelineId,
    prefix_sum: CachedComputePipelineId,
    compact: CachedComputePipelineId,
}

fn init_treelod_gpu_resources(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    mut indirect_bufs: ResMut<NvfIndirectDrawBuffers>,
) {
    let caps = GpuOffloadCaps::from_device_info(
        device.features(),
        &device.limits(),
        GpuOffloadEnv::from_process_env(),
    );
    if !caps.treelod_gpu_enabled {
        return;
    }

    let layout_ro = BindGroupLayoutDescriptor::new(
        "nvf_treelod_cull_ro",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(
                    false,
                    NonZeroU64::new(std::mem::size_of::<TreeCullUniforms>() as u64),
                ),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let layout_rw = BindGroupLayoutDescriptor::new(
        "nvf_treelod_cull_rw",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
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
            shader: TREELOD_CULL_SHADER,
            entry_point: Some(entry.into()),
            ..default()
        })
    };

    let cull = make("nvf_treelod_cull", "cull");
    let prefix_sum = make("nvf_treelod_prefix_sum", "prefix_sum");
    let compact = make("nvf_treelod_compact", "compact");

    commands.insert_resource(TreeLodCullPipelines {
        layout_ro,
        layout_rw,
        cull,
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

    let uniform_buf = alloc(
        "nvf_treelod_uniform",
        std::mem::size_of::<TreeCullUniforms>(),
        BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    );
    let instances_buf = alloc(
        "nvf_treelod_instances",
        MAX_TREE_INSTANCES * std::mem::size_of::<GpuTreeInstance>(),
        BufferUsages::STORAGE | BufferUsages::COPY_DST,
    );
    let cell_fade_buf = alloc(
        "nvf_treelod_cell_fade",
        FADE_GRID_LEN * std::mem::size_of::<u32>(),
        BufferUsages::STORAGE | BufferUsages::COPY_DST,
    );
    let indirect_args_buf = alloc(
        "nvf_treelod_indirect_args",
        MAX_TREE_SPECIES * std::mem::size_of::<DrawIndexedIndirectArgs>(),
        BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
    );
    let scratch_buf = alloc(
        "nvf_treelod_scratch",
        MAX_TREE_INSTANCES * std::mem::size_of::<GpuScratchTree>(),
        BufferUsages::STORAGE,
    );
    let meta_buf = alloc(
        "nvf_treelod_meta",
        4 * std::mem::size_of::<u32>(),
        BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
    );
    let dispatch_buf = alloc(
        "nvf_treelod_dispatch",
        16,
        BufferUsages::INDIRECT | BufferUsages::COPY_DST,
    );

    indirect_bufs.treelod_args_buffer = Some(indirect_args_buf.clone());
    if indirect_bufs.mesh_id_buffer.is_none() {
        let mesh_ids: Vec<u32> = (0..MESH_ID_CAPACITY).collect();
        let mesh_id_buf = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("nvf_treelod_mesh_id_vb"),
            contents: pod_slice_bytes(&mesh_ids),
            usage: BufferUsages::VERTEX,
        });
        indirect_bufs.mesh_id_buffer = Some(mesh_id_buf);
        indirect_bufs.mesh_id_capacity = MESH_ID_CAPACITY;
    }

    commands.insert_resource(TreeLodGpuBuffers {
        uniform_buf,
        instances_buf,
        cell_fade_buf,
        indirect_args_buf,
        scratch_buf,
        meta_buf,
        dispatch_buf,
    });
}

fn extract_treelod_gpu(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedTreeLodGpu>,
    main_state: Extract<Option<Res<TreeLodGpuState>>>,
    lod_state: Extract<Option<Res<LodState>>>,
    world_cam: Extract<Query<bevy::render::sync_world::RenderEntity, crate::fly::WorldCamera>>,
) {
    for render_cam in &world_cam {
        commands.entity(render_cam).insert(TreeLodCullView);
    }

    let Some(state) = main_state.as_deref() else {
        extracted.enabled = false;
        extracted.instance_count = 0;
        extracted.species_count = 0;
        return;
    };

    if state.instances_reset_gen != extracted.last_reset_gen {
        extracted.pending_instances.clear();
        extracted.last_reset_gen = state.instances_reset_gen;
    }
    if let Ok(mut pending) = state.pending_instances.lock() {
        extracted.pending_instances.append(&mut *pending);
    }

    let lod_ok = lod_state.as_deref().is_none_or(|l| l.enabled);
    extracted.visible_trees_id = state.visible_trees_buf.as_ref().map(|h| h.id());
    extracted.quad_mesh_id = state.quad_mesh.as_ref().map(|h| h.id());
    extracted.enabled = state.enabled && lod_ok;
    extracted.reach = state.reach;
    extracted.instance_count = state.instances.len() as u32;
    extracted.species_count = state.species.len() as u32;

    if state.fade_gen != extracted.last_fade_gen {
        extracted.fade_origin = state.fade_origin;
        extracted.fade_grid = Some(state.fade_grid.clone());
        extracted.last_fade_gen = state.fade_gen;
    } else {
        extracted.fade_grid = None;
    }
}

fn prepare_treelod_gpu(
    mut extracted: ResMut<ExtractedTreeLodGpu>,
    bufs: Option<Res<TreeLodGpuBuffers>>,
    queue: Res<RenderQueue>,
    mesh_allocator: Res<MeshAllocator>,
) {
    let Some(bufs) = bufs else { return };

    for (start_idx, batch) in extracted.pending_instances.drain(..) {
        if batch.is_empty() {
            continue;
        }
        let offset = start_idx as u64 * std::mem::size_of::<GpuTreeInstance>() as u64;
        queue.write_buffer(&bufs.instances_buf, offset, pod_slice_bytes(&batch));
    }

    if let Some(grid) = extracted.fade_grid.take() {
        queue.write_buffer(&bufs.cell_fade_buf, 0, pod_slice_bytes(&grid));
    }

    let base_arg = match (
        extracted
            .quad_mesh_id
            .and_then(|id| mesh_allocator.mesh_vertex_slice(&id)),
        extracted
            .quad_mesh_id
            .and_then(|id| mesh_allocator.mesh_index_slice(&id)),
    ) {
        (Some(vb), Some(ib)) => DrawIndexedIndirectArgs {
            index_count: 6,
            instance_count: 0,
            first_index: ib.range.start,
            base_vertex: vb.range.start as i32,
            first_instance: 0,
        },
        _ => DrawIndexedIndirectArgs::default(),
    };

    // Always reset all species indirect args to 0 instances before Core3d draws (safe when
    // disabled, indoors, or while compute pipelines are compiling).
    let reset_args = [base_arg; MAX_TREE_SPECIES];
    queue.write_buffer(&bufs.indirect_args_buf, 0, pod_slice_bytes(&reset_args));
}

type ReadBindings = ((bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup);

type WriteBindings = ((bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId, bevy::render::render_resource::BufferId), bevy::render::render_resource::BindGroup);

#[allow(clippy::too_many_arguments)]
fn run_treelod_cull(
    view: bevy::render::renderer::ViewQuery<&ExtractedView, With<TreeLodCullView>>,
    extracted: Res<ExtractedTreeLodGpu>,
    bufs: Option<Res<TreeLodGpuBuffers>>,
    pipelines: Option<Res<TreeLodCullPipelines>>,
    pipeline_cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    mut ctx: RenderContext,
    mut logged: Local<bool>,
    mut bg_ro_cache: Local<Option<ReadBindings>>,
    mut bg_rw_cache: Local<Option<WriteBindings>>,
) {
    if !extracted.enabled
        || extracted.instance_count == 0
        || extracted.species_count == 0
        || extracted.reach <= 0.0
    {
        return;
    }

    let (Some(bufs), Some(pipelines)) = (bufs, pipelines) else {
        return;
    };

    let (Some(cull_pipe), Some(prefix_pipe), Some(compact_pipe)) = (
        pipeline_cache.get_compute_pipeline(pipelines.cull),
        pipeline_cache.get_compute_pipeline(pipelines.prefix_sum),
        pipeline_cache.get_compute_pipeline(pipelines.compact),
    ) else {
        return;
    };

    let Some(visible_buf) = extracted
        .visible_trees_id
        .and_then(|id| gpu_buffers.get(id))
        .map(|b| &b.buffer)
    else {
        return;
    };

    let cam_view = view.into_inner();
    let cam_pos = cam_view.world_from_view.translation();
    let cam_vp = cam_view.clip_from_world.unwrap_or_else(|| {
        cam_view.clip_from_view * cam_view.world_from_view.to_matrix().inverse()
    });
    let cam_planes = extract_frustum_planes(cam_vp);

    let uniforms = TreeCullUniforms {
        cam_game_xy_reach: [cam_pos.x, -cam_pos.z, extracted.reach, 0.0],
        grid_counts: [
            extracted.fade_origin.0,
            extracted.fade_origin.1,
            extracted.instance_count as i32,
            extracted.species_count as i32,
        ],
        cam_planes,
    };

    queue.write_buffer(&bufs.uniform_buf, 0, pod_bytes(&uniforms));
    let zero_meta = [0u32; 4];
    queue.write_buffer(&bufs.meta_buf, 0, pod_slice_bytes(&zero_meta));

    let ro_key = (bufs.uniform_buf.id(), bufs.instances_buf.id(), bufs.cell_fade_buf.id());
    let bg_ro = match bg_ro_cache.as_ref() {
        Some((k, bg)) if *k == ro_key => bg,
        _ => {
            let layout_ro = pipeline_cache.get_bind_group_layout(&pipelines.layout_ro);
            let bg = device.create_bind_group(
                "nvf_treelod_cull_bg_ro",
                &layout_ro,
                &BindGroupEntries::sequential((
                    bufs.uniform_buf.as_entire_binding(),
                    bufs.instances_buf.as_entire_binding(),
                    bufs.cell_fade_buf.as_entire_binding(),
                )),
            );
            &bg_ro_cache.insert((ro_key, bg)).1
        }
    };
    let rw_key = (
        bufs.indirect_args_buf.id(),
        bufs.scratch_buf.id(),
        bufs.meta_buf.id(),
        visible_buf.id(),
    );
    let bg_rw = match bg_rw_cache.as_ref() {
        Some((k, bg)) if *k == rw_key => bg,
        _ => {
            let layout_rw = pipeline_cache.get_bind_group_layout(&pipelines.layout_rw);
            let bg = device.create_bind_group(
                "nvf_treelod_cull_bg_rw",
                &layout_rw,
                &BindGroupEntries::sequential((
                    bufs.indirect_args_buf.as_entire_binding(),
                    bufs.scratch_buf.as_entire_binding(),
                    bufs.meta_buf.as_entire_binding(),
                    visible_buf.as_entire_binding(),
                )),
            );
            &bg_rw_cache.insert((rw_key, bg)).1
        }
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_treelod_cull");

    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_treelod_cull_pass"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bg_ro, &[]);
        pass.set_bind_group(1, bg_rw, &[]);

        pass.set_pipeline(cull_pipe);
        pass.dispatch_workgroups(extracted.instance_count.div_ceil(64), 1, 1);

        pass.set_pipeline(prefix_pipe);
        pass.dispatch_workgroups(1, 1, 1);
    }

    ctx.command_encoder().copy_buffer_to_buffer(
        &bufs.meta_buf,
        4,
        &bufs.dispatch_buf,
        0,
        12,
    );

    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_treelod_compact_pass"),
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
            "gpu treelod: active ({} instances, {} species, reach {:.0}u)",
            extracted.instance_count, extracted.species_count, extracted.reach,
        );
    }
}

pub struct TreeLodGpuPlugin;

impl Plugin for TreeLodGpuPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            TREELOD_CULL_SHADER,
            "treelod_gpu.wgsl",
            Shader::from_wgsl
        );

        app.init_resource::<TreeLodGpuState>();

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<NvfIndirectDrawBuffers>()
            .init_resource::<ExtractedTreeLodGpu>()
            .add_systems(RenderStartup, init_treelod_gpu_resources)
            .add_systems(ExtractSchedule, extract_treelod_gpu)
            .add_systems(
                Render,
                prepare_treelod_gpu.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(Core3d, run_treelod_cull.before(Core3dSystems::Prepass));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn wgsl_constants_match_rust_constants() {
        let wgsl = include_str!("treelod_gpu.wgsl");
        let checks = [
            format!("const MAX_TREE_SPECIES: u32 = {}u;", MAX_TREE_SPECIES),
            format!("const MAX_TREE_INSTANCES: u32 = {}u;", MAX_TREE_INSTANCES),
            format!("const FADE_GRID_SIDE: i32 = {};", FADE_GRID_SIDE),
            format!("const FADE_STEPS: u32 = {}u;", fade::STEPS),
        ];
        for needle in checks {
            assert!(
                wgsl.contains(&needle),
                "treelod_gpu.wgsl missing matching constant: {needle}"
            );
        }
    }

    #[test]
    fn gpu_struct_sizes_and_alignments() {
        assert_eq!(std::mem::size_of::<TreeCullUniforms>(), 128);
        assert_eq!(std::mem::size_of::<GpuTreeInstance>(), 32);
        assert_eq!(std::mem::size_of::<GpuVisibleTree>(), 32);
        assert_eq!(std::mem::size_of::<GpuScratchTree>(), 12);
        assert_eq!(std::mem::size_of::<DrawIndexedIndirectArgs>(), 20);
        assert_eq!(std::mem::align_of::<TreeCullUniforms>(), 4);
        assert_eq!(std::mem::align_of::<GpuTreeInstance>(), 4);
        assert_eq!(std::mem::align_of::<GpuVisibleTree>(), 4);
    }

    #[test]
    fn indirect_pool_packing_roundtrips_for_grass_and_treelod() {
        // Pool 0 (grass) preserves legacy bit layout identically.
        let grass = NvfDrawIndexedIndirect {
            camera_slot: 42,
            shadow_slot: 1023,
        };
        let (cam, shd) = NvfDrawIndexedIndirect::unpack(grass.pack()).unwrap();
        assert_eq!(NvfDrawIndexedIndirect::decode_slot(cam), (NvfDrawIndexedIndirect::POOL_GRASS, 42));
        assert_eq!(NvfDrawIndexedIndirect::decode_slot(shd), (NvfDrawIndexedIndirect::POOL_GRASS, 1023));

        // Pool 1 (treelod) roundtrips across all 64 species slots and NONE shadow slot.
        for s in [0u32, 1, 17, (MAX_TREE_SPECIES - 1) as u32] {
            let entry = NvfDrawIndexedIndirect::for_pool(
                NvfDrawIndexedIndirect::POOL_TREELOD,
                s,
                NvfDrawIndexedIndirect::NONE,
            );
            let (cam, shd) = NvfDrawIndexedIndirect::unpack(entry.pack()).unwrap();
            assert_eq!(
                NvfDrawIndexedIndirect::decode_slot(cam),
                (NvfDrawIndexedIndirect::POOL_TREELOD, s)
            );
            assert_eq!(shd, NvfDrawIndexedIndirect::NONE);
        }
        assert_eq!(NvfDrawIndexedIndirect::unpack(0), None);
    }

    #[test]
    fn unit_quad_mesh_matches_expected_layout() {
        let mesh = unit_billboard_quad_mesh();
        assert_eq!(mesh.count_vertices(), 4);
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("missing positions");
        };
        assert_eq!(
            pos.as_slice(),
            &[
                [-0.5, 0.0, 0.0],
                [0.5, 0.0, 0.0],
                [0.5, 1.0, 0.0],
                [-0.5, 1.0, 0.0],
            ]
        );
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!("missing uvs");
        };
        assert_eq!(
            uv.as_slice(),
            &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]
        );
        let Some(VertexAttributeValues::Float32x3(nor)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("missing normals");
        };
        assert!(nor.iter().all(|n| *n == [0.0, 0.0, 1.0]));
        assert_eq!(mesh.indices().unwrap().len(), 6);
    }

    #[test]
    fn fade_grid_lookup_handles_in_bounds_and_out_of_bounds() {
        let origin = fade_grid_origin((10, -5));
        assert_eq!(origin, (10 - 32, -5 - 32));
        let mut grid = vec![0u32; FADE_GRID_LEN];

        assert!(fade_grid_set(&mut grid, origin, (10, -5), 16));
        assert!(fade_grid_set(&mut grid, origin, (11, -4), 7));
        assert!(!fade_grid_set(&mut grid, origin, (origin.0 - 1, origin.1), 5));
        assert!(!fade_grid_set(
            &mut grid,
            origin,
            (origin.0 + FADE_GRID_SIDE as i32, origin.1),
            5
        ));

        assert_eq!(fade_grid_get(&grid, origin, (10, -5)), 16);
        assert_eq!(fade_grid_get(&grid, origin, (11, -4)), 7);
        assert_eq!(fade_grid_get(&grid, origin, (12, -4)), 0);
        assert_eq!(fade_grid_get(&grid, origin, (1000, 1000)), 0);
    }

    #[test]
    fn instance_upload_and_world_reset_lifecycle() {
        let mut world = World::new();
        let mut state = TreeLodGpuState::default();
        let a = GpuTreeInstance {
            pos_x: 100.0,
            pos_y: 200.0,
            pos_z: 30.0,
            half_width: 50.0,
            height: 150.0,
            cell_x: 0,
            cell_y: 0,
            species_id: 0,
        };
        let b = GpuTreeInstance {
            pos_x: 4200.0,
            pos_y: 200.0,
            pos_z: 40.0,
            half_width: 60.0,
            height: 180.0,
            cell_x: 1,
            cell_y: 0,
            species_id: 1,
        };

        assert_eq!(state.push_instances(&[a]), 1);
        assert_eq!(state.push_instances(&[b]), 1);
        assert_eq!(state.instance_count(), 2);
        {
            let pending = state.pending_instances.lock().unwrap();
            assert_eq!(pending.len(), 2);
            assert_eq!(pending[0].0, 0);
            assert_eq!(pending[0].1, vec![a]);
            assert_eq!(pending[1].0, 1);
            assert_eq!(pending[1].1, vec![b]);
        }

        let prev_gen = state.instances_reset_gen;
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        state.reset_world(&mut commands);
        queue.apply(&mut world);

        assert_eq!(state.instance_count(), 0);
        assert_eq!(state.species_count(), 0);
        assert!(state.pending_instances.lock().unwrap().is_empty());
        assert_ne!(state.instances_reset_gen, prev_gen);
    }
}
