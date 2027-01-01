//! Phase S2: World-space top-down orthographic skylighting + overhead roof/rain occlusion,
//! paired with Phase S1 universal AO/normal directional micro-shadowing (`skylighting_sample.wesl`).
//!
//! Architecture:
//! - Runs once per dirty frame in `RenderGraphSystems::Begin` (before any view's Prepass/MainPass)
//!   so both `MainPass` PBR lighting (`pbr_functions.wesl`, bindings 62-64) and deferred screen-space
//!   wetness (`surface_buffer/wetness.rs`, `surface_wetness.wesl`) consume the completed `512x512`
//!   `Rgba16Float` skylight map on the exact same frame.
//! - Camera-centered world-aligned ortho box (`8192 x 8192` game units = `~117m x 117m`,
//!   `16 u/texel`), snapped to exact whole-texel coordinates so texels never swim as the player moves.
//! - Rasterizes BOTH `OuterWorldGpuBuffers` indirect static casters AND nearby non-offloaded ECS
//!   `Mesh3d` shadow casters (`LandMesh` terrain + non-offloaded buildings/overhangs) into a
//!   `512x512` `Depth32Float` target (`CompareFunction::Greater`, clear `0.0` -> highest occluder Y).
//! - Cone-filters the heightmap in one `512x512` (`8x8` workgroup) compute pass (`skylighting_filter.wgsl`)
//!   producing `.r = H_max_norm` and `.g = open_sky_vis`, while fragments underneath a roof evaluate
//!   height-aware 8-azimuth side-opening visibility directly in `skylighting_sample.wesl`.
//! - Skips the ortho GPU pass completely indoors (`0.00 ms` GPU cost) while still exposing the
//!   `@group(0) @binding(62)` uniform so Phase S1 micro-shadowing works both indoors and outdoors.

use std::collections::HashMap;
use std::num::NonZeroU64;

use bevy::asset::{load_internal_asset, uuid_handle, AssetId};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowCaster;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef};
use bevy::pbr::NvfSkylightingBindings;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, texture_depth_2d, texture_storage_2d,
    uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    Buffer, BufferDescriptor, BufferInitDescriptor, BufferUsages, CachedComputePipelineId,
    CachedRenderPipelineId, CompareFunction, ComputePassDescriptor, ComputePipelineDescriptor,
    DepthBiasState, DepthStencilState, DrawIndexedIndirectArgs, Extent3d, FilterMode,
    FragmentState, LoadOp, MipmapFilterMode, MultisampleState, Operations, PipelineCache, PrimitiveState,
    RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerDescriptor, ShaderStages, StencilState, StorageTextureAccess, StoreOp, Texture,
    TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureView,
    TextureViewDescriptor, VertexState,
};
use bevy::render::renderer::{
    RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue,
};
use bevy::render::sync_world::RenderEntity;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::fly::FlyCam;
use crate::outer_world_gpu::OuterWorldGpuBuffers;
use crate::place_layers::Slot;
use crate::sky::SkyState;
use crate::static_shadows_gpu::place_slot_index;
use crate::terrain::LandMesh;

const SAMPLE_SHADER: Handle<Shader> = uuid_handle!("9f2d4b6a-1c8e-4e72-a315-8b4d7c2e5a10");
const CULL_SHADER: Handle<Shader> = uuid_handle!("3e8a1f5c-7d24-4b90-8c63-1a9f4e2d6b21");
const DRAW_SHADER: Handle<Shader> = uuid_handle!("5c1b7e9d-2a46-4f83-9d71-4c2e8a6f3b32");
const ECS_DRAW_SHADER: Handle<Shader> = uuid_handle!("6d4e2a8f-5b31-4c97-8e52-7a1c3f9d4b43");
const FILTER_SHADER: Handle<Shader> = uuid_handle!("8a7c3f1e-4d92-4a65-b184-2e6f5c1a9d54");

/// Side of the top-down orthographic skylight heightmap in texels.
pub const SKY_OCC_SIZE: u32 = 512;
/// World-space width & depth of the ortho box in game units (~117m at 70 u/m -> 16 u/texel).
pub const SKY_OCC_SPAN: f32 = 8192.0;
pub const SKY_OCC_TEXEL: f32 = SKY_OCC_SPAN / SKY_OCC_SIZE as f32;
/// Vertical ortho span in game units ([-2048, +6144] around snapped camera Y).
pub const SKY_OCC_Y_BELOW: f32 = 2048.0;
pub const SKY_OCC_Y_RANGE: f32 = 8192.0;
/// Maximum `OuterWorldGpu` indirect draws per bucket (opaque / alpha-mask).
const MAX_OUTER_DRAWS_PER_BUCKET: u32 = 16_384;
/// Maximum nearby ECS `Mesh3d` meshes rasterized per update.
const MAX_ECS_MESHES: usize = 2048;
/// Re-rasterize periodically even when stationary so animated doors/props refresh cleanly.
const IDLE_REFRESH_FRAMES: u32 = 6;

pub const DEFAULT_SKYLIGHT_STRENGTH: f32 = 1.0;
pub const DEFAULT_MIN_SKY_FLOOR: f32 = 0.05;
pub const DEFAULT_MICRO_SHADOW_STRENGTH: f32 = 0.75;
pub const DEFAULT_RAIN_OCC_STRENGTH: f32 = 1.0;
pub const DEFAULT_NORMAL_RELIEF_STRENGTH: f32 = 1.25;
pub const DEFAULT_CAVITY_STRENGTH: f32 = 1.0;
pub const DEFAULT_WORLD_PBR_STRENGTH: f32 = 1.0;
pub const DEFAULT_FOLIAGE_SPECULAR_STRENGTH: f32 = 1.0;

/// Live tuning for Phase S2 world-space skylighting + roof/rain occlusion, Phase S1
/// universal AO/normal directional micro-shadowing, and Phase M1/M2 live material controls
/// packed into `@group(0) @binding(62)` (`NvfSkylighting`, zero extra bindings).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SkylightingTuning {
    /// Master toggle for the top-down world-space skylighting & roof occlusion pass.
    pub enabled: bool,
    /// Strength of world-space skylighting darkening under overhangs/roofs (0.0..=1.5).
    pub strength: f32,
    /// Minimum sky IBL floor under deep roofs/porches (0.0..=0.45, default 0.05).
    pub min_sky_floor: f32,
    /// Phase S1 directional AO/normal micro-shadowing strength (0.0..=1.5, default 0.75).
    pub micro_shadow_strength: f32,
    /// Overhead rain occlusion strength fed into `surface_wetness.wesl` (0.0..=1.0, default 1.0).
    pub rain_occlusion_strength: f32,
    /// Debug view mode: 0 = off, 1 = world sky_vis, 2 = overhead rain exposure.
    pub debug_mode: u32,
    /// Phase M1 live normal-map relief multiplier on un-authored vanilla normals (1.0..=1.6, default 1.25).
    pub normal_relief_strength: f32,
    /// Phase M1 live per-texel texture cavity AO & ridge/crevice relief strength (0.0..=1.5, default 1.0).
    pub cavity_strength: f32,
    /// Phase M2 master toggle for 3-layer world & weapon procedural PBR synthesis.
    pub world_pbr_enabled: bool,
    /// Phase M2 procedural world/weapon PBR separation strength (0.0..=1.5, default 1.0).
    pub world_pbr_strength: f32,
    /// Phase M2 grass & tree foliage waxy specular cuticle strength (0.0..=1.5, default 1.0).
    pub foliage_specular_strength: f32,
    pub fidelity_stage: u32,
}

impl Default for SkylightingTuning {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: DEFAULT_SKYLIGHT_STRENGTH,
            min_sky_floor: DEFAULT_MIN_SKY_FLOOR,
            micro_shadow_strength: DEFAULT_MICRO_SHADOW_STRENGTH,
            rain_occlusion_strength: DEFAULT_RAIN_OCC_STRENGTH,
            debug_mode: 0,
            normal_relief_strength: DEFAULT_NORMAL_RELIEF_STRENGTH,
            cavity_strength: DEFAULT_CAVITY_STRENGTH,
            world_pbr_enabled: true,
            world_pbr_strength: DEFAULT_WORLD_PBR_STRENGTH,
            foliage_specular_strength: DEFAULT_FOLIAGE_SPECULAR_STRENGTH,
            fidelity_stage: 0,
        }
    }
}

/// GPU layout matching `NvfSkylighting` in `skylighting_sample.wesl` (80 bytes, std140).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SkylightingUniformData {
    pub origin_span: [f32; 4],
    pub y_range_strength: [f32; 4],
    pub params: [f32; 4],
    pub extra: [f32; 4],
    pub material_pop: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct SkylightCullUniformData {
    box_xz: [f32; 4],
    params: [f32; 4],
    counts: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct SkylightDrawUniformData {
    origin_span: [f32; 4],
    y_params: [f32; 4],
    view_right: [f32; 4],
    view_up: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct SkylightFilterUniformData {
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct EcsModelGpu {
    row0: [f32; 4],
    row1: [f32; 4],
    row2: [f32; 4],
}

#[inline]
fn as_bytes<T: Copy>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

#[inline]
fn slice_bytes<T: Copy>(s: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast::<u8>(), std::mem::size_of_val(s)) }
}

/// Compute texel-snapped ortho origin `(origin_x, origin_z, y_min)` so world texels never swim.
#[inline]
pub fn snap_ortho_origin(cam_pos: Vec3) -> (f32, f32, f32) {
    let ox = (cam_pos.x / SKY_OCC_TEXEL).floor() * SKY_OCC_TEXEL;
    let oz = (cam_pos.z / SKY_OCC_TEXEL).floor() * SKY_OCC_TEXEL;
    let y_min = (cam_pos.y / 64.0).floor() * 64.0 - SKY_OCC_Y_BELOW;
    (ox, oz, y_min)
}

#[derive(Clone, Copy, Debug)]
struct ExtractedEcsCaster {
    mesh_id: AssetId<Mesh>,
    model: EcsModelGpu,
}

#[derive(Resource, Default)]
struct ExtractedSkylighting {
    tuning: SkylightingTuning,
    outdoors: bool,
    origin_xz: Vec2,
    y_min: f32,
    place_slot_mask: u32,
    ecs_casters: Vec<ExtractedEcsCaster>,
    cam_valid: bool,
}

/// Render-world handle bundle shared with `surface_buffer/wetness.rs` so `surface_wetness.wesl`
/// samples the exact same `512x512` top-down roof/rain occlusion map without extra copies.
#[derive(Resource, Clone)]
pub struct SkylightingWetnessBindings {
    pub uniform: Buffer,
    pub texture: TextureView,
    pub sampler: Sampler,
}

struct OuterCullGpu {
    cull_uniform: Buffer,
    indirect_args: Buffer,
    bucket_counts: Buffer,
    _compacted_ids: Buffer,
    cull_bg_ro: BindGroup,
    cull_bg_rw: BindGroup,
    draw_bg_view: BindGroup,
    cull_pipeline: CachedComputePipelineId,
    opaque_pipeline: CachedRenderPipelineId,
    alpha_pipeline: CachedRenderPipelineId,
}

#[derive(Resource)]
struct SkylightingGpu {
    _height_texture: Texture,
    height_view: TextureView,
    _filtered_texture: Texture,
    filtered_view: TextureView,
    sampler: Sampler,

    sample_uniform: Buffer,
    draw_uniform: Buffer,
    filter_uniform: Buffer,

    filter_bg: BindGroup,
    filter_pipeline: CachedComputePipelineId,

    outer: Option<OuterCullGpu>,

    ecs_models_buf: Buffer,
    ecs_models_cap: usize,
    ecs_draw_layout: BindGroupLayoutDescriptor,
    ecs_draw_bg: BindGroup,
    ecs_pipelines: HashMap<MeshVertexBufferLayoutRef, CachedRenderPipelineId>,

    last_origin_xz: Vec2,
    last_y_min: f32,
    last_outer_count: u32,
    last_ecs_count: usize,
    frames_since_update: u32,
    map_populated: bool,
    need_update: bool,
    outer_caster_count: u32,
    ecs_draws: Vec<(AssetId<Mesh>, u32)>,
}

pub struct SkylightingPlugin;

impl Plugin for SkylightingPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SAMPLE_SHADER, "skylighting_sample.wesl", |s, _| {
            Shader::from_wesl(s, "embedded://nvforever/skylighting_sample.wesl")
        });
        load_internal_asset!(app, CULL_SHADER, "skylighting_cull.wgsl", Shader::from_wgsl);
        load_internal_asset!(app, DRAW_SHADER, "skylighting_draw.wgsl", Shader::from_wgsl);
        load_internal_asset!(app, ECS_DRAW_SHADER, "skylighting_ecs_draw.wgsl", Shader::from_wgsl);
        load_internal_asset!(app, FILTER_SHADER, "skylighting_filter.wgsl", Shader::from_wgsl);

        app.init_resource::<SkylightingTuning>();

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<ExtractedSkylighting>()
            .add_systems(
                RenderStartup,
                init_skylighting.after(crate::outer_world_gpu::init_outer_world_gpu),
            )
            .add_systems(ExtractSchedule, extract_skylighting)
            .add_systems(
                Render,
                prepare_skylighting
                    .in_set(RenderSystems::PrepareResources)
                    .after(crate::outer_world_gpu::prepare_outer_world_gpu),
            )
            .add_systems(
                RenderGraph,
                produce_skylighting.in_set(RenderGraphSystems::Begin),
            );
    }
}

fn init_skylighting(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    outer_bufs: Option<Res<OuterWorldGpuBuffers>>,
) {
    let size = Extent3d { width: SKY_OCC_SIZE, height: SKY_OCC_SIZE, depth_or_array_layers: 1 };
    let height_texture = device.create_texture(&TextureDescriptor {
        label: Some("nvf_skylight_height_depth"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Depth32Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let height_view = height_texture.create_view(&TextureViewDescriptor::default());

    let filtered_texture = device.create_texture(&TextureDescriptor {
        label: Some("nvf_skylight_filtered_map"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let filtered_view = filtered_texture.create_view(&TextureViewDescriptor::default());

    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_skylight_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Nearest,
        ..default()
    });

    let neutral = SkylightingUniformData {
        origin_span: [0.0, 0.0, 1.0 / SKY_OCC_SPAN, SKY_OCC_TEXEL],
        y_range_strength: [0.0, SKY_OCC_Y_RANGE, 0.0, DEFAULT_MIN_SKY_FLOOR],
        params: [DEFAULT_MICRO_SHADOW_STRENGTH, DEFAULT_RAIN_OCC_STRENGTH, 0.0, 0.0],
        extra: [
            1.0,
            1.0 / SKY_OCC_SIZE as f32,
            DEFAULT_NORMAL_RELIEF_STRENGTH,
            DEFAULT_CAVITY_STRENGTH,
        ],
        material_pop: [DEFAULT_WORLD_PBR_STRENGTH, DEFAULT_FOLIAGE_SPECULAR_STRENGTH, 1.0, 0.0],
    };
    let sample_uniform = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("nvf_skylight_sample_uniform"),
        contents: as_bytes(&neutral),
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    });
    let draw_uniform = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("nvf_skylight_draw_uniform"),
        contents: as_bytes(&SkylightDrawUniformData::default()),
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    });
    let filter_uniform = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("nvf_skylight_filter_uniform"),
        contents: as_bytes(&SkylightFilterUniformData::default()),
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    });

    // Cone-filter compute pipeline & bind group
    let filter_layout_desc = BindGroupLayoutDescriptor::new(
        "nvf_skylight_filter_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(
                    false,
                    NonZeroU64::new(std::mem::size_of::<SkylightFilterUniformData>() as u64),
                ),
                texture_depth_2d(),
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let filter_layout = pipeline_cache.get_bind_group_layout(&filter_layout_desc);
    let filter_bg = device.create_bind_group(
        "nvf_skylight_filter_bg",
        &filter_layout,
        &BindGroupEntries::sequential((
            filter_uniform.as_entire_binding(),
            &height_view,
            &filtered_view,
        )),
    );
    let filter_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_skylight_filter_pipeline".into()),
        layout: vec![filter_layout_desc],
        shader: FILTER_SHADER,
        entry_point: Some("cs_skylight_filter".into()),
        ..default()
    });

    // ECS position-only draw buffer & bind group
    let init_ecs_cap = 256usize;
    let ecs_models_buf = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_skylight_ecs_models"),
        size: (init_ecs_cap * std::mem::size_of::<EcsModelGpu>()) as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let ecs_draw_layout = BindGroupLayoutDescriptor::new(
        "nvf_skylight_ecs_draw_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX,
            (
                uniform_buffer_sized(
                    false,
                    NonZeroU64::new(std::mem::size_of::<SkylightDrawUniformData>() as u64),
                ),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let ecs_bg_layout = pipeline_cache.get_bind_group_layout(&ecs_draw_layout);
    let ecs_draw_bg = device.create_bind_group(
        "nvf_skylight_ecs_draw_bg",
        &ecs_bg_layout,
        &BindGroupEntries::sequential((
            draw_uniform.as_entire_binding(),
            ecs_models_buf.as_entire_binding(),
        )),
    );

    // Optional OuterWorldGpu indirect static caster cull + draw pipelines
    let outer = outer_bufs.as_deref().map(|ob| {
        let cull_uniform = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("nvf_skylight_cull_uniform"),
            contents: as_bytes(&SkylightCullUniformData::default()),
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        });
        let total_draws = 2u64 * MAX_OUTER_DRAWS_PER_BUCKET as u64;
        let indirect_args = device.create_buffer(&BufferDescriptor {
            label: Some("nvf_skylight_indirect_args"),
            size: total_draws * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bucket_counts = device.create_buffer(&BufferDescriptor {
            label: Some("nvf_skylight_bucket_counts"),
            size: 2 * 4,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let compacted_ids = device.create_buffer(&BufferDescriptor {
            label: Some("nvf_skylight_compacted_ids"),
            size: total_draws * 4,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let cull_ro_desc = BindGroupLayoutDescriptor::new(
            "nvf_skylight_cull_ro_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    uniform_buffer_sized(
                        false,
                        NonZeroU64::new(std::mem::size_of::<SkylightCullUniformData>() as u64),
                    ),
                    storage_buffer_read_only_sized(false, None),
                    storage_buffer_read_only_sized(false, None),
                    storage_buffer_read_only_sized(false, None),
                    storage_buffer_read_only_sized(false, None),
                ),
            ),
        );
        let cull_rw_desc = BindGroupLayoutDescriptor::new(
            "nvf_skylight_cull_rw_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    storage_buffer_sized(false, None),
                    storage_buffer_sized(false, None),
                    storage_buffer_sized(false, None),
                ),
            ),
        );
        let cull_ro_layout = pipeline_cache.get_bind_group_layout(&cull_ro_desc);
        let cull_rw_layout = pipeline_cache.get_bind_group_layout(&cull_rw_desc);
        let cull_bg_ro = device.create_bind_group(
            "nvf_skylight_cull_bg_ro",
            &cull_ro_layout,
            &BindGroupEntries::sequential((
                cull_uniform.as_entire_binding(),
                ob.instance_buffer().as_entire_binding(),
                ob.cell_buffer().as_entire_binding(),
                ob.shadow_caster_indices_buffer().as_entire_binding(),
                ob.material_buffer().as_entire_binding(),
            )),
        );
        let cull_bg_rw = device.create_bind_group(
            "nvf_skylight_cull_bg_rw",
            &cull_rw_layout,
            &BindGroupEntries::sequential((
                indirect_args.as_entire_binding(),
                bucket_counts.as_entire_binding(),
                compacted_ids.as_entire_binding(),
            )),
        );
        let cull_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("nvf_skylight_cull_pipeline".into()),
            layout: vec![cull_ro_desc, cull_rw_desc],
            shader: CULL_SHADER,
            entry_point: Some("cs_skylight_cull".into()),
            ..default()
        });

        let draw_view_desc = BindGroupLayoutDescriptor::new(
            "nvf_skylight_outer_draw_view_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX,
                (
                    uniform_buffer_sized(
                        false,
                        NonZeroU64::new(std::mem::size_of::<SkylightDrawUniformData>() as u64),
                    ),
                    storage_buffer_read_only_sized(false, None),
                ),
            ),
        );
        let draw_view_layout = pipeline_cache.get_bind_group_layout(&draw_view_desc);
        let draw_bg_view = device.create_bind_group(
            "nvf_skylight_outer_draw_bg_view",
            &draw_view_layout,
            &BindGroupEntries::sequential((
                draw_uniform.as_entire_binding(),
                compacted_ids.as_entire_binding(),
            )),
        );

        let depth_stencil = Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Greater),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        });
        let primitive = PrimitiveState {
            cull_mode: None,
            ..default()
        };
        let opaque_pipeline = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_skylight_outer_opaque".into()),
            layout: vec![draw_view_desc.clone(), ob.draw_bind_group_layout().clone()],
            vertex: VertexState {
                shader: DRAW_SHADER,
                entry_point: Some("vs_outer_opaque".into()),
                buffers: vec![OuterWorldGpuBuffers::vertex_buffer_layout()],
                ..default()
            },
            fragment: None,
            primitive,
            depth_stencil: depth_stencil.clone(),
            multisample: MultisampleState::default(),
            ..default()
        });
        let alpha_pipeline = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_skylight_outer_alpha".into()),
            layout: vec![draw_view_desc, ob.draw_bind_group_layout().clone()],
            vertex: VertexState {
                shader: DRAW_SHADER,
                entry_point: Some("vs_outer_alpha".into()),
                buffers: vec![OuterWorldGpuBuffers::vertex_buffer_layout()],
                ..default()
            },
            fragment: Some(FragmentState {
                shader: DRAW_SHADER,
                entry_point: Some("fs_outer_alpha".into()),
                targets: vec![],
                ..default()
            }),
            primitive,
            depth_stencil,
            multisample: MultisampleState::default(),
            ..default()
        });

        OuterCullGpu {
            cull_uniform,
            indirect_args,
            bucket_counts,
            _compacted_ids: compacted_ids,
            cull_bg_ro,
            cull_bg_rw,
            draw_bg_view,
            cull_pipeline,
            opaque_pipeline,
            alpha_pipeline,
        }
    });

    commands.insert_resource(SkylightingWetnessBindings {
        uniform: sample_uniform.clone(),
        texture: filtered_view.clone(),
        sampler: sampler.clone(),
    });
    commands.insert_resource(SkylightingGpu {
        _height_texture: height_texture,
        height_view,
        _filtered_texture: filtered_texture,
        filtered_view,
        sampler,
        sample_uniform,
        draw_uniform,
        filter_uniform,
        filter_bg,
        filter_pipeline,
        outer,
        ecs_models_buf,
        ecs_models_cap: init_ecs_cap,
        ecs_draw_layout,
        ecs_draw_bg,
        ecs_pipelines: HashMap::new(),
        last_origin_xz: Vec2::splat(f32::NAN),
        last_y_min: f32::NAN,
        last_outer_count: 0,
        last_ecs_count: 0,
        frames_since_update: IDLE_REFRESH_FRAMES,
        map_populated: false,
        need_update: false,
        outer_caster_count: 0,
        ecs_draws: Vec::new(),
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn extract_skylighting(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedSkylighting>,
    gpu: Option<Res<SkylightingGpu>>,
    tuning: Extract<Option<Res<SkylightingTuning>>>,
    sky: Extract<Option<Res<SkyState>>>,
    fly_cams: Extract<Query<(RenderEntity, &GlobalTransform, Option<&RenderLayers>), (With<Camera3d>, With<FlyCam>)>>,
    extra_world_cams: Extract<
        Query<RenderEntity, (With<Camera3d>, Without<FlyCam>, With<crate::scope_view::LensCamera>)>,
    >,
    ecs_meshes: Extract<
        Query<
            (
                &Mesh3d,
                &GlobalTransform,
                Option<&Aabb>,
                &InheritedVisibility,
                Option<&RenderLayers>,
                Has<LandMesh>,
            ),
            (
                Without<NotShadowCaster>,
                Without<SkinnedMesh>,
                Without<crate::grass::GrassChunk>,
            ),
        >,
    >,
    existing_bindings: Query<Entity, With<NvfSkylightingBindings>>,
) {
    let tuning = tuning.as_deref().copied().unwrap_or_default();
    let outdoors = sky.as_deref().is_some_and(|s| s.interior.is_none());
    extracted.tuning = tuning;
    extracted.outdoors = outdoors;
    extracted.ecs_casters.clear();
    extracted.cam_valid = false;

    let Some(gpu) = gpu.as_deref() else { return };

    // Attach `NvfSkylightingBindings` onto world cameras so both Phase S1 micro-shadowing and
    // Phase S2 world skylighting are available via `@group(0)` bindings 62-64.
    let mut wanted_views = Vec::with_capacity(4);
    let mut cam_pos = Vec3::ZERO;
    let mut cam_layers_mask: u32 = 1 << place_slot_index(Slot::A);
    let mut cam_layer_ref: Option<RenderLayers> = None;

    for (re, tf, layers) in &fly_cams {
        wanted_views.push(re);
        if !extracted.cam_valid {
            cam_pos = tf.translation();
            extracted.cam_valid = true;
            cam_layer_ref = layers.cloned();
            if let Some(l) = layers {
                let mut m = 0u32;
                for slot in Slot::ALL {
                    if l.intersects(&RenderLayers::layer(slot.place())) {
                        m |= 1 << place_slot_index(slot);
                    }
                }
                if m != 0 {
                    cam_layers_mask = m;
                }
            }
        }
    }
    for re in &extra_world_cams {
        wanted_views.push(re);
    }

    let bindings = NvfSkylightingBindings {
        uniform: gpu.sample_uniform.clone(),
        texture: gpu.filtered_view.clone(),
        sampler: gpu.sampler.clone(),
    };
    for &re in &wanted_views {
        if let Ok(mut ec) = commands.get_entity(re) {
            ec.insert(bindings.clone());
        }
    }
    for e in &existing_bindings {
        if !wanted_views.contains(&e) {
            if let Ok(mut ec) = commands.get_entity(e) {
                ec.remove::<NvfSkylightingBindings>();
            }
        }
    }

    if !extracted.cam_valid || !outdoors || !tuning.enabled {
        return;
    }

    let (ox, oz, y_min) = snap_ortho_origin(cam_pos);
    extracted.origin_xz = Vec2::new(ox, oz);
    extracted.y_min = y_min;
    extracted.place_slot_mask = cam_layers_mask;

    let half = SKY_OCC_SPAN * 0.5;
    let box_min_x = ox - half;
    let box_max_x = ox + half;
    let box_min_z = oz - half;
    let box_max_z = oz + half;
    let box_max_y = y_min + SKY_OCC_Y_RANGE;
    let arms_layer = RenderLayers::layer(crate::sky::ARMS_LAYER);
    let default_layer = RenderLayers::layer(0);

    for (mesh, tf, aabb, vis, layers, is_land) in &ecs_meshes {
        if !vis.get() {
            continue;
        }
        // Skip first-person arms and non-world render layers.
        if let Some(l) = layers {
            if l.intersects(&arms_layer) && !l.intersects(&default_layer) {
                continue;
            }
            if let Some(ref cam_l) = cam_layer_ref {
                if !l.intersects(cam_l) {
                    continue;
                }
            }
        }
        let aff = tf.affine();
        if let Some(aabb) = aabb {
            let center = aff.transform_point3a(aabb.center);
            let m = aff.matrix3;
            let he = aabb.half_extents;
            let wx = m.x_axis.x.abs() * he.x + m.y_axis.x.abs() * he.y + m.z_axis.x.abs() * he.z;
            let wy = m.x_axis.y.abs() * he.x + m.y_axis.y.abs() * he.y + m.z_axis.y.abs() * he.z;
            let wz = m.x_axis.z.abs() * he.x + m.y_axis.z.abs() * he.y + m.z_axis.z.abs() * he.z;
            if center.x + wx < box_min_x
                || center.x - wx > box_max_x
                || center.z + wz < box_min_z
                || center.z - wz > box_max_z
                || center.y + wy < y_min
                || center.y - wy > box_max_y
            {
                continue;
            }
            // Skip tiny clutter props unless terrain; keep roofs, awnings, railings, crates.
            if !is_land && wx.max(wz) < 18.0 && wy < 18.0 {
                continue;
            }
        } else {
            let pos = tf.translation();
            if !is_land
                && (pos.x < box_min_x - 2048.0
                    || pos.x > box_max_x + 2048.0
                    || pos.z < box_min_z - 2048.0
                    || pos.z > box_max_z + 2048.0)
            {
                continue;
            }
        }

        let mat = tf.to_matrix();
        let r0 = mat.row(0).to_array();
        let r1 = mat.row(1).to_array();
        let r2 = mat.row(2).to_array();
        extracted.ecs_casters.push(ExtractedEcsCaster {
            mesh_id: mesh.0.id(),
            model: EcsModelGpu { row0: r0, row1: r1, row2: r2 },
        });
        if extracted.ecs_casters.len() >= MAX_ECS_MESHES {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_skylighting(
    extracted: Res<ExtractedSkylighting>,
    mut gpu: Option<ResMut<SkylightingGpu>>,
    outer_bufs: Option<Res<OuterWorldGpuBuffers>>,
    render_meshes: Res<RenderAssets<RenderMesh>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };

    let active_map = extracted.cam_valid && extracted.outdoors && extracted.tuning.enabled;
    let outer_count = outer_bufs.as_deref().map_or(0, |b| b.shadow_caster_count());
    gpu.outer_caster_count = outer_count;

    let normal_relief = extracted.tuning.normal_relief_strength.clamp(1.0, 1.6);
    let cavity_str = extracted.tuning.cavity_strength.clamp(0.0, 1.5);
    let world_pbr_str = if extracted.tuning.world_pbr_enabled {
        extracted.tuning.world_pbr_strength.clamp(0.0, 1.5)
    } else {
        0.0
    };
    let foliage_spec_str = extracted.tuning.foliage_specular_strength.clamp(0.0, 1.5);

    if !active_map {
        gpu.map_populated = false;
        gpu.need_update = false;
        gpu.ecs_draws.clear();
        let u = SkylightingUniformData {
            origin_span: [0.0, 0.0, 1.0 / SKY_OCC_SPAN, SKY_OCC_TEXEL],
            y_range_strength: [
                0.0,
                SKY_OCC_Y_RANGE,
                0.0,
                extracted.tuning.min_sky_floor.clamp(0.0, 0.45),
            ],
            params: [
                extracted.tuning.micro_shadow_strength.clamp(0.0, 1.5),
                0.0,
                0.0,
                0.0,
            ],
            extra: [1.0, 1.0 / SKY_OCC_SIZE as f32, normal_relief, cavity_str],
            material_pop: [world_pbr_str, foliage_spec_str, 1.0, extracted.tuning.fidelity_stage as f32],
        };
        queue.write_buffer(&gpu.sample_uniform, 0, as_bytes(&u));
        return;
    }

    gpu.frames_since_update = gpu.frames_since_update.saturating_add(1);
    let moved = !gpu.map_populated
        || gpu.last_origin_xz != extracted.origin_xz
        || (gpu.last_y_min - extracted.y_min).abs() > 1.0
        || gpu.last_outer_count != outer_count
        || gpu.last_ecs_count != extracted.ecs_casters.len()
        || gpu.frames_since_update >= IDLE_REFRESH_FRAMES;

    gpu.need_update = moved;
    if moved {
        gpu.frames_since_update = 0;
        gpu.last_origin_xz = extracted.origin_xz;
        gpu.last_y_min = extracted.y_min;
        gpu.last_outer_count = outer_count;
        gpu.last_ecs_count = extracted.ecs_casters.len();

        let half = SKY_OCC_SPAN * 0.5;
        let ox = extracted.origin_xz.x;
        let oz = extracted.origin_xz.y;
        let y_min = extracted.y_min;

        let draw_u = SkylightDrawUniformData {
            origin_span: [ox, oz, 1.0 / SKY_OCC_SPAN, 0.0],
            y_params: [y_min, 1.0 / SKY_OCC_Y_RANGE, 0.0, 0.0],
            view_right: [1.0, 0.0, 0.0, 0.0],
            view_up: [0.0, 0.0, -1.0, 0.0],
        };
        queue.write_buffer(&gpu.draw_uniform, 0, as_bytes(&draw_u));

        let filter_u = SkylightFilterUniformData {
            params: [y_min, SKY_OCC_Y_RANGE, SKY_OCC_TEXEL, SKY_OCC_SIZE as f32],
        };
        queue.write_buffer(&gpu.filter_uniform, 0, as_bytes(&filter_u));

        if let Some(ref outer) = gpu.outer {
            let cull_u = SkylightCullUniformData {
                box_xz: [ox - half, oz - half, ox + half, oz + half],
                params: [y_min, y_min + SKY_OCC_Y_RANGE, outer_count as f32, MAX_OUTER_DRAWS_PER_BUCKET as f32],
                counts: [extracted.place_slot_mask, outer_count, MAX_OUTER_DRAWS_PER_BUCKET, 0],
            };
            queue.write_buffer(&outer.cull_uniform, 0, as_bytes(&cull_u));
            let zero_counts = [0u32; 2];
            queue.write_buffer(&outer.bucket_counts, 0, slice_bytes(&zero_counts));
        }

        // Upload ECS static caster transforms & specialize per-layout position-only pipelines.
        gpu.ecs_draws.clear();
        if !extracted.ecs_casters.is_empty() {
            let needed = extracted.ecs_casters.len();
            if needed > gpu.ecs_models_cap {
                let new_cap = needed.next_power_of_two().max(256);
                gpu.ecs_models_buf = device.create_buffer(&BufferDescriptor {
                    label: Some("nvf_skylight_ecs_models"),
                    size: (new_cap * std::mem::size_of::<EcsModelGpu>()) as u64,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.ecs_models_cap = new_cap;
                let bg_layout = pipeline_cache.get_bind_group_layout(&gpu.ecs_draw_layout);
                gpu.ecs_draw_bg = device.create_bind_group(
                    "nvf_skylight_ecs_draw_bg",
                    &bg_layout,
                    &BindGroupEntries::sequential((
                        gpu.draw_uniform.as_entire_binding(),
                        gpu.ecs_models_buf.as_entire_binding(),
                    )),
                );
            }
            let mut models = Vec::with_capacity(needed);
            for caster in &extracted.ecs_casters {
                let Some(rm) = render_meshes.get(caster.mesh_id) else { continue };
                let layout_ref = rm.layout.clone();
                if !gpu.ecs_pipelines.contains_key(&layout_ref) {
                    if let Ok(vb_layout) =
                        layout_ref.0.get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])
                    {
                        let pid = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                            label: Some("nvf_skylight_ecs_opaque".into()),
                            layout: vec![gpu.ecs_draw_layout.clone()],
                            vertex: VertexState {
                                shader: ECS_DRAW_SHADER,
                                entry_point: Some("vs_ecs_opaque".into()),
                                buffers: vec![vb_layout],
                                ..default()
                            },
                            fragment: None,
                            primitive: PrimitiveState {
                                cull_mode: None,
                                ..default()
                            },
                            depth_stencil: Some(DepthStencilState {
                                format: TextureFormat::Depth32Float,
                                depth_write_enabled: Some(true),
                                depth_compare: Some(CompareFunction::Greater),
                                stencil: StencilState::default(),
                                bias: DepthBiasState::default(),
                            }),
                            multisample: MultisampleState::default(),
                            ..default()
                        });
                        gpu.ecs_pipelines.insert(layout_ref, pid);
                    } else {
                        continue;
                    }
                }
                let idx = models.len() as u32;
                models.push(caster.model);
                gpu.ecs_draws.push((caster.mesh_id, idx));
            }
            if !models.is_empty() {
                queue.write_buffer(&gpu.ecs_models_buf, 0, slice_bytes(&models));
            }
        }
    }

    let filter_ready = pipeline_cache.get_compute_pipeline(gpu.filter_pipeline).is_some();
    let sample_u = SkylightingUniformData {
        origin_span: [
            gpu.last_origin_xz.x,
            gpu.last_origin_xz.y,
            1.0 / SKY_OCC_SPAN,
            SKY_OCC_TEXEL,
        ],
        y_range_strength: [
            gpu.last_y_min,
            SKY_OCC_Y_RANGE,
            extracted.tuning.strength.clamp(0.0, 1.5),
            extracted.tuning.min_sky_floor.clamp(0.0, 0.45),
        ],
        params: [
            extracted.tuning.micro_shadow_strength.clamp(0.0, 1.5),
            extracted.tuning.rain_occlusion_strength.clamp(0.0, 1.0),
            extracted.tuning.debug_mode as f32,
            if gpu.map_populated || (gpu.need_update && filter_ready) { 1.0 } else { 0.0 },
        ],
        extra: [1.0, 1.0 / SKY_OCC_SIZE as f32, normal_relief, cavity_str],
        material_pop: [world_pbr_str, foliage_spec_str, 1.0, extracted.tuning.fidelity_stage as f32],
    };
    queue.write_buffer(&gpu.sample_uniform, 0, as_bytes(&sample_u));
}

#[allow(clippy::too_many_arguments)]
fn produce_skylighting(
    mut gpu: Option<ResMut<SkylightingGpu>>,
    outer_bufs: Option<Res<OuterWorldGpuBuffers>>,
    render_meshes: Res<RenderAssets<RenderMesh>>,
    mesh_allocator: Res<MeshAllocator>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };
    if !gpu.need_update {
        return;
    }
    let Some(filter_pipe) = pipeline_cache.get_compute_pipeline(gpu.filter_pipeline) else {
        return;
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_skylighting");

    let mut all_ready = true;
    // 1. Cull OuterWorldGpu static casters overlapping the 512x512 ortho box.
    let mut ran_outer_cull = false;
    if let (Some(ref outer), Some(ob)) = (&gpu.outer, outer_bufs.as_deref()) {
        if gpu.outer_caster_count > 0 {
            if let Some(cull_pipe) = pipeline_cache.get_compute_pipeline(outer.cull_pipeline) {
                let mut cpass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
                    label: Some("nvf_skylight_cull"),
                    timestamp_writes: None,
                });
                cpass.set_pipeline(cull_pipe);
                cpass.set_bind_group(0, &outer.cull_bg_ro, &[]);
                cpass.set_bind_group(1, &outer.cull_bg_rw, &[]);
                cpass.dispatch_workgroups(gpu.outer_caster_count.div_ceil(64), 1, 1);
                ran_outer_cull = true;
            } else {
                all_ready = false;
            }
        }
        let _ = ob;
    }

    // 2. Top-down orthographic Depth32Float heightmap pass (Compare::Greater, clear 0.0).
    {
        let mut rpass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("nvf_skylight_height_pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &gpu.height_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(0.0),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // 2a. Indirect OuterWorldGpu static casters (opaque + alpha-masked).
        if ran_outer_cull {
            if let (Some(ref outer), Some(ob)) = (&gpu.outer, outer_bufs.as_deref()) {
                if let Some(outer_bg) = ob.draw_bind_group() {
                    let arg_stride = std::mem::size_of::<DrawIndexedIndirectArgs>() as u64;
                    let bucket_bytes = MAX_OUTER_DRAWS_PER_BUCKET as u64 * arg_stride;
                    rpass.set_vertex_buffer(0, *ob.vertex_buffer().slice(..));
                    rpass.set_index_buffer(*ob.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                    rpass.set_bind_group(0, &outer.draw_bg_view, &[]);
                    rpass.set_bind_group(1, outer_bg, &[]);

                    if let Some(p) = pipeline_cache.get_render_pipeline(outer.opaque_pipeline) {
                        rpass.set_pipeline(p);
                        rpass.multi_draw_indexed_indirect_count(
                            &outer.indirect_args,
                            0,
                            &outer.bucket_counts,
                            0,
                            MAX_OUTER_DRAWS_PER_BUCKET,
                        );
                    } else {
                        all_ready = false;
                    }
                    if let Some(p) = pipeline_cache.get_render_pipeline(outer.alpha_pipeline) {
                        rpass.set_pipeline(p);
                        rpass.multi_draw_indexed_indirect_count(
                            &outer.indirect_args,
                            bucket_bytes,
                            &outer.bucket_counts,
                            4,
                            MAX_OUTER_DRAWS_PER_BUCKET,
                        );
                    } else {
                        all_ready = false;
                    }
                } else {
                    all_ready = false;
                }
            }
        }

        // 2b. Nearby non-offloaded ECS Mesh3d static casters (LandMesh + ECS buildings).
        if !gpu.ecs_draws.is_empty() {
            rpass.set_bind_group(0, &gpu.ecs_draw_bg, &[]);
            let mut active_pipe: Option<CachedRenderPipelineId> = None;
            for &(mesh_id, inst_idx) in &gpu.ecs_draws {
                let Some(rm) = render_meshes.get(mesh_id) else { continue };
                let Some(&pid) = gpu.ecs_pipelines.get(&rm.layout) else { continue };
                let Some(pipe) = pipeline_cache.get_render_pipeline(pid) else {
                    all_ready = false;
                    continue;
                };
                let Some(vb) = mesh_allocator.mesh_vertex_slice(&mesh_id) else { continue };
                if active_pipe != Some(pid) {
                    rpass.set_pipeline(pipe);
                    active_pipe = Some(pid);
                }
                rpass.set_vertex_buffer(0, *vb.buffer.slice(..));
                match rm.buffer_info {
                    RenderMeshBufferInfo::Indexed { count, index_format } => {
                        let Some(ib) = mesh_allocator.mesh_index_slice(&mesh_id) else { continue };
                        rpass.set_index_buffer(*ib.buffer.slice(..), index_format);
                        rpass.draw_indexed(
                            ib.range.start..(ib.range.start + count),
                            vb.range.start as i32,
                            inst_idx..(inst_idx + 1),
                        );
                    }
                    RenderMeshBufferInfo::NonIndexed => {
                        rpass.draw(vb.range.start..vb.range.end, inst_idx..(inst_idx + 1));
                    }
                }
            }
        }
    }

    // 3. Cone-filter 512x512 heightmap -> Rgba16Float skylight map.
    {
        let mut cpass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_skylight_filter"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(filter_pipe);
        cpass.set_bind_group(0, &gpu.filter_bg, &[]);
        cpass.dispatch_workgroups(SKY_OCC_SIZE.div_ceil(8), SKY_OCC_SIZE.div_ceil(8), 1);
    }

    span.end(ctx.command_encoder());
    if all_ready {
        gpu.map_populated = true;
        gpu.need_update = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate_wgsl(name: &str, src: &str, caps: wgpu::naga::valid::Capabilities) {
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{name} WGSL parse failed:\n{}", e.emit_to_string(src)));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            caps,
        );
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name} WGSL validation failed:\n{}", e.emit_to_string(src)));
    }

    #[test]
    fn snap_ortho_origin_is_texel_aligned() {
        let (ox, oz, y_min) = snap_ortho_origin(Vec3::new(-71685.3, 8768.4, -2047.9));
        assert_eq!(ox % SKY_OCC_TEXEL, 0.0);
        assert_eq!(oz % SKY_OCC_TEXEL, 0.0);
        assert!((y_min + SKY_OCC_Y_BELOW) % 64.0 == 0.0);
        // Nearby movement within the same texel snaps to the exact same origin (no swim).
        let (ox2, oz2, _) = snap_ortho_origin(Vec3::new(-71681.0, 8768.4, -2040.1));
        assert_eq!((ox, oz), (ox2, oz2));
    }

    #[test]
    fn skylighting_wgsl_shaders_validate_in_naga() {
        validate_wgsl(
            "skylighting_cull.wgsl",
            include_str!("skylighting_cull.wgsl"),
            wgpu::naga::valid::Capabilities::empty(),
        );
        validate_wgsl(
            "skylighting_draw.wgsl",
            include_str!("skylighting_draw.wgsl"),
            wgpu::naga::valid::Capabilities::all(),
        );
        validate_wgsl(
            "skylighting_ecs_draw.wgsl",
            include_str!("skylighting_ecs_draw.wgsl"),
            wgpu::naga::valid::Capabilities::empty(),
        );
        validate_wgsl(
            "skylighting_filter.wgsl",
            include_str!("skylighting_filter.wgsl"),
            wgpu::naga::valid::Capabilities::empty(),
        );
    }

    #[test]
    fn skylighting_sample_wesl_validates_in_naga() {
        validate_wgsl(
            "skylighting_sample.wesl",
            include_str!("skylighting_sample.wesl"),
            wgpu::naga::valid::Capabilities::empty(),
        );
    }

    #[test]
    fn uniform_sizes_match_std140() {
        assert_eq!(std::mem::size_of::<SkylightingUniformData>(), 80);
        assert_eq!(std::mem::size_of::<SkylightCullUniformData>(), 48);
        assert_eq!(std::mem::size_of::<SkylightDrawUniformData>(), 64);
        assert_eq!(std::mem::size_of::<SkylightFilterUniformData>(), 16);
        assert_eq!(std::mem::size_of::<EcsModelGpu>(), 48);
    }
}
