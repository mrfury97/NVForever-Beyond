//! Entity-less GPU-driven static outer-world renderer (`full_detail.rs` 9x9 +
//! `distant_objects.rs` 12x12, Phase 2 of CPU -> GPU rendering offload).
//!
//! Architecture:
//!   - Eligible purely-static `STAT`/`SCOL` shapes (the exact shapes qualified by
//!     `static_batch::try_collect_static_ref` with compatible `NifMaterial` properties) are
//!     deduplicated into a persistent GPU vertex/index mega-buffer (`32 B/vert`, u32 indices)
//!     managed by ref-counted coalescing free-list sub-allocators.
//!   - Unique textures (`base_color`, `normal_map`, `emissive`, `orm`) are ref-counted into a
//!     bindless `binding_array<texture_2d<f32>>` heap with slots `0/1/2` reserved for 1x1
//!     white / flat-normal / black fallbacks. Slots are returned to the free-list immediately
//!     when cells unload (zero leaks across sustained worldspace travel).
//!   - Each outer-ring or distant cell owns one 32-byte `GpuOuterCell` slot; updating fade
//!     steps or radial reach bands touches only that 32-byte struct — zero ECS hierarchy walks.
//!   - Before `Core3dSystems::Prepass`, `outer_world_cull.wgsl` runs a single compute pass
//!     performing cell-state checks, exact crossfade/reach-band dither evaluation, 6-plane
//!     world-AABB frustum culling, and conservative previous-frame Hi-Z occlusion culling,
//!     compacting visible draws into 4 `multi_draw_indexed_indirect_count` buckets:
//!       - 0: Opaque, back-culled
//!       - 1: Opaque, two-sided
//!       - 2: Alpha-tested or dither-fading, back-culled
//!       - 3: Alpha-tested or dither-fading, two-sided
//!   - `outer_world_prepass` and `outer_world_main_opaque_pass` bind Bevy's own
//!     `PrepassViewBindGroup` / `MeshViewBindGroup` at `@group(0)`/`@group(1)` and our shared
//!     outer-world bind group at `@group(2)`, achieving 1:1 lighting, shadow, fog, AO, Bend
//!     shadow, GI, aerial LUT, and depth-invariance parity with `NifMaterial`.
//!   - `OuterWorldGpuBuffers` exposes public read-only getters for the mega-buffer, instance
//!     SSBO, material SSBO, cell SSBO, bindless texture bind group, and instance high-water
//!     count so Phase 3 (GPU-culled static shadow passes) can reuse them directly with zero
//!     data duplication.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use bevy::asset::{load_internal_asset, uuid_handle, AssetEvent, AssetId};
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::mip_generation::experimental::depth::ViewDepthPyramid;
use bevy::core_pipeline::prepass::{
    MotionVectorPrepass, NormalPrepass, PreviousViewUniformOffset, ViewPrepassTextures,
    MOTION_VECTOR_PREPASS_FORMAT, NORMAL_PREPASS_FORMAT,
};
use bevy::math::{Affine2, Affine3A};
use bevy::mesh::VertexBufferLayout;
use bevy::pbr::{
    init_prepass_pipeline, MeshPipeline, MeshPipelineKey, MeshPipelineSystems, MeshViewBindGroup,
    PrepassPipeline, PrepassViewBindGroup, ViewKeyCache, TONEMAPPING_LUT_SAMPLER_BINDING_INDEX,
    TONEMAPPING_LUT_TEXTURE_BINDING_INDEX,
};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_cube,
    uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntries, BindingResource, Buffer, BufferDescriptor, BufferUsages,
    CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    CompareFunction, ComputePassDescriptor, ComputePipelineDescriptor, DepthBiasState,
    DepthStencilState, Extent3d, Face, FilterMode, FragmentState, FrontFace, IndexFormat,
    MipmapFilterMode, MultisampleState, PipelineCache, PrimitiveState, PrimitiveTopology,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    SpecializedRenderPipeline, SpecializedRenderPipelines, StencilFaceState, StencilState,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, TextureViewDimension, TextureViewId, VertexAttribute,
    VertexFormat, VertexState, VertexStepMode,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, Msaa, ViewTarget, ViewUniformOffset};
use bevy::render::{
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
};
use bevy::shader::ShaderDefVal;
use nvf_assets::model::StaticShapeCpu;
use nvf_assets::NifMaterial;

use crate::gpu_offload_caps::{GpuOffloadCaps, GpuOffloadEnv, MIN_BINDLESS_TEXTURE_SLOTS};

// ---------------------------------------------------------------------------
// Capacities & constants
// ---------------------------------------------------------------------------

/// Initial persistent vertex mega-buffer capacity (2M x 32 B = 64 MB); auto-grows on demand
/// up to [`MAX_MEGA_VERTS_CAP`] so vanilla keeps low VRAM while heavy modded load orders never
/// silently spill back to CPU ECS entities.
pub const MAX_MEGA_VERTS: u32 = 2_097_152;
/// Maximum auto-grown vertex mega-buffer capacity (16M x 32 B = 512 MB).
pub const MAX_MEGA_VERTS_CAP: u32 = 16_777_216;
/// Initial persistent index mega-buffer capacity (8M x 4 B = 32 MB); auto-grows on demand
/// up to [`MAX_MEGA_INDICES_CAP`].
pub const MAX_MEGA_INDICES: u32 = 8_388_608;
/// Maximum auto-grown index mega-buffer capacity (64M x 4 B = 256 MB).
pub const MAX_MEGA_INDICES_CAP: u32 = 67_108_864;
/// Persistent instance table capacity (262,144 x 112 B = 29.36 MB).
pub const MAX_OUTER_INSTANCES: usize = 262_144;
/// Persistent material table capacity (16,384 x 80 B = 1.31 MB).
pub const MAX_OUTER_MATERIALS: usize = 16_384;
/// Persistent outer cell table capacity (4,096 x 32 B = 131 KB).
pub const MAX_OUTER_CELLS: usize = 4_096;
/// Maximum indirect draws per bucket (4 buckets x 65,536 = 262,144 draws).
pub const MAX_DRAWS_PER_BUCKET: u32 = 65_536;
/// Number of draw buckets (opaque/alpha-dither x back-culled/two-sided).
pub const OUTER_BUCKET_COUNT: usize = 4;
/// Default cap for the bindless 2D texture array (clamped to device limits).
pub const DEFAULT_MAX_BINDLESS_TEXTURES: u32 = 16_384;
/// Fixed cap for the bindless cubemap texture array (environment maps).
pub const MAX_BINDLESS_CUBES: u32 = 128;
/// Headroom reserved in `max_sampled_textures_per_shader_stage` for Bevy's own view bindings.
const VIEW_SAMPLED_TEXTURE_HEADROOM: u32 = 64;

/// Reserved bindless texture slots (never evicted).
pub const TEX_SLOT_WHITE: u32 = 0;
pub const TEX_SLOT_FLAT_NORMAL: u32 = 1;
pub const TEX_SLOT_BLACK: u32 = 2;
pub const FIRST_DYNAMIC_TEX_SLOT: u32 = 3;
/// Reserved bindless cubemap slot (1x1x6 black fallback, never evicted).
pub const CUBE_SLOT_BLACK: u32 = 0;
pub const FIRST_DYNAMIC_CUBE_SLOT: u32 = 1;

// Vertex attribute presence flags (`GpuOuterVertex::flags`).
pub const VERT_FLAG_HAS_UV: u32 = 1 << 0;
pub const VERT_FLAG_HAS_TANGENT: u32 = 1 << 1;
pub const VERT_FLAG_HAS_COLOR: u32 = 1 << 2;
/// Leaf card corner offset (`UV_1`, `[cx, cy]`) packed as `f16x2` inside `tangent_snorm8x4`.
pub const VERT_FLAG_HAS_LEAF_CORNER: u32 = 1 << 3;

// Instance flags (`GpuOuterInstance::world_aabb_max[3]` bitcast).
pub const INST_FLAG_ALPHA_TEST: u32 = 1 << 0;
pub const INST_FLAG_TWO_SIDED: u32 = 1 << 1;
pub const INST_FLAG_CAST_SHADOW: u32 = 1 << 2;
pub const INST_FLAG_ACTIVE: u32 = 1 << 3;
pub const INST_FLAG_FLIP_WINDING: u32 = 1 << 4;
/// Active-cell / interior static shadow caster (Phase 3): skipped by `outer_world_cull.wgsl`
/// so it never double-draws in the main camera prepass or opaque pass, while participating in
/// GPU-culled static shadow passes (`static_shadow_cull.wgsl`).
pub const INST_FLAG_SHADOW_ONLY: u32 = 1 << 5;
/// Active exterior `STAT`/`SCOL` eligible for GPU mesh-terrain blending (`@group(3)`).
pub const INST_FLAG_TERRAIN_BLEND: u32 = 1 << 6;
/// SpeedTree bark or leaf-card instance animated by `outer_tree_wind`.
pub const INST_FLAG_TREE_WIND: u32 = 1 << 7;
/// SpeedTree leaf-card instance whose index buffer packs 8 heading-sorted slices contiguously.
pub const INST_FLAG_LEAF_ORDERS: u32 = 1 << 8;

// Cell flags (`GpuOuterCell::flags`).
pub const CELL_FLAG_ACTIVE: u32 = 1 << 0;
pub const CELL_FLAG_HIDDEN: u32 = 1 << 1;
pub const CELL_FLAG_IS_DISTANT: u32 = 1 << 2;
pub const CELL_FLAG_CASTS_SHADOW: u32 = 1 << 3;

// Cell fade modes (`GpuOuterCell::fade_mode`).
pub const FADE_MODE_OWN: u32 = 0;
pub const FADE_MODE_UNDER: u32 = 1;
pub const FADE_MODE_EDGE: u32 = 2;

// Material flags (`GpuOuterMaterial::flags`).
pub const MAT_FLAG_HAS_BASE_TEX: u32 = 1 << 0;
pub const MAT_FLAG_HAS_NORMAL_TEX: u32 = 1 << 1;
pub const MAT_FLAG_NORMAL_2CH: u32 = 1 << 2;
pub const MAT_FLAG_FLIP_NORMAL_Y: u32 = 1 << 3;
pub const MAT_FLAG_SPEC_IN_NORMAL_ALPHA: u32 = 1 << 4;
pub const MAT_FLAG_HAS_EMISSIVE_TEX: u32 = 1 << 5;
pub const MAT_FLAG_HAS_ORM_TEX: u32 = 1 << 6;
pub const MAT_FLAG_UNLIT: u32 = 1 << 7;
pub const MAT_FLAG_ALPHA_MASK: u32 = 1 << 8;
pub const MAT_FLAG_DOUBLE_SIDED: u32 = 1 << 9;
pub const MAT_FLAG_AUTHORED: u32 = 1 << 10;
pub const MAT_FLAG_EMISSIVE_BYPASS: u32 = 1 << 11;
pub const MAT_FLAG_UNLIT_VERTEX_DISPLAY: u32 = 1 << 12;
pub const MAT_FLAG_EMISSIVE_PLAIN: u32 = 1 << 13;
pub const MAT_FLAG_FOG_ENABLED: u32 = 1 << 14;
#[allow(dead_code)]
pub const MAT_FLAG_ORM_RG: u32 = 1 << 15;
pub const MAT_FLAG_DECAL: u32 = 1 << 16;
pub const MAT_FLAG_HAS_DEPTH_TEX: u32 = 1 << 17;
pub const MAT_FLAG_HAS_ENV_CUBE: u32 = 1 << 18;
pub const MAT_FLAG_HAS_ENV_MASK: u32 = 1 << 19;
pub const MAT_FLAG_UV_XFORM: u32 = 1 << 20;
pub const MAT_FLAG_TREE_BARK: u32 = 1 << 21;
pub const MAT_FLAG_TREE_LEAVES: u32 = 1 << 22;

const OUTER_WORLD_CULL_SHADER: Handle<Shader> =
    uuid_handle!("5d2e9a41-7b83-4c16-a9e4-3f6c8d12b05a");
const OUTER_WORLD_DRAW_SHADER: Handle<Shader> =
    uuid_handle!("8a4b1f63-2e95-4d70-b3c1-6e9a4f28d73c");

// ---------------------------------------------------------------------------
// GPU POD structs (zero padding, matching WGSL / WESL byte-for-byte)
// ---------------------------------------------------------------------------

/// Marker trait for tightly-packed `#[repr(C)]` GPU POD structs with no padding bytes.
///
/// # Safety
/// Every field must be plain numeric/array data with zero uninitialized padding.
unsafe trait GpuPod: Copy {}

#[inline]
fn pod_bytes<T: GpuPod>(v: &T) -> &[u8] {
    // SAFETY: `T` is `#[repr(C)]` `Copy` with zero padding bytes (`GpuPod`).
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

#[inline]
fn pod_slice_bytes<T: GpuPod>(s: &[T]) -> &[u8] {
    // SAFETY: `T` is `#[repr(C)]` `Copy` with zero padding bytes (`GpuPod`).
    unsafe {
        std::slice::from_raw_parts(s.as_ptr().cast::<u8>(), std::mem::size_of_val(s))
    }
}

/// 32-byte packed static vertex stored in the persistent mega-buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuOuterVertex {
    pub pos: [f32; 3],
    pub uv_f16x2: u32,
    pub normal_oct: u32,
    pub tangent_snorm8x4: u32,
    pub color_rgba8: u32,
    pub flags: u32,
}

/// 112-byte static instance entry in the persistent instance SSBO (shared with Phase 3).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuOuterInstance {
    pub world_row0: [f32; 4],
    pub world_row1: [f32; 4],
    pub world_row2: [f32; 4],
    pub world_aabb_min: [f32; 4],
    pub world_aabb_max: [f32; 4],
    pub first_index: u32,
    pub index_count: u32,
    pub vertex_offset: i32,
    pub material_id: u32,
    pub cell_slot: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

/// 160-byte material entry in the persistent material SSBO (10 x vec4, shared with Phase 3).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuOuterMaterial {
    pub base_tex_idx: u32,
    pub normal_tex_idx: u32,
    pub emissive_tex_idx: u32,
    pub orm_tex_idx: u32,
    pub flags: u32,
    pub metal_gain: f32,
    pub emissive_exposure_weight: f32,
    pub depth_tex_idx: u32,
    pub base_color: [f32; 4],
    pub emissive: [f32; 4],
    pub pbr_params: [f32; 4],
    /// `Affine2` 2x2 matrix columns: `[m00, m10, m01, m11]`.
    pub uv_xform_0: [f32; 4],
    /// `[tx, ty, parallax_depth_scale, parallax_max_layers]`.
    pub uv_xform_1: [f32; 4],
    /// `NifSurface::env`: `[scale, mask_mode, fade_near, fade_far]`.
    pub env_params: [f32; 4],
    /// `NifSurface::env_how`: `[axes, light_mode, is_window, normal_mode]`.
    pub env_how: [f32; 4],
    pub env_mask_tex_idx: u32,
    pub env_cube_idx: u32,
    /// Coarse world material class (`0` default, `1..=5` Phase M2 classes, `6` Layer 1 excluded;
    /// packed from `NifSurface::world_mat_class`).
    pub _pad0: u32,
    pub _pad1: u32,
}

/// 32-byte cell fade & reach state entry in the persistent cell SSBO.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuOuterCell {
    pub fade_step: u32,
    pub fade_mode: u32,
    pub reach_min: f32,
    pub reach_max: f32,
    pub flags: u32,
    /// Seamless-doors place layer slot: `0` = Slot A (layer 0), `1` = Slot B (layer 5), `2` = Slot C (layer 27).
    pub place_slot: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

/// 8-byte compacted visible draw metadata written by `outer_world_cull.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuCompactedDraw {
    pub instance_id: u32,
    pub dither_level: i32,
}

/// 20-byte standard WebGPU `DrawIndexedIndirectArgs` struct.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrawIndexedIndirectArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

/// 208-byte compute cull uniform block matching `OuterCullUniforms` in `outer_world_cull.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OuterCullUniforms {
    pub cam_pos: [f32; 4],
    pub hiz_params: [f32; 4],
    pub counts: [u32; 4],
    pub cam_planes: [[f32; 4]; 6],
    pub prev_clip_from_world: [[f32; 4]; 4],
}

/// 64-byte global SpeedTree wind uniform at `@group(2) @binding(6)` (shared with static shadows).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OuterTreeWindUniform {
    pub wind: [f32; 4],
    pub previous_wind: [f32; 4],
    pub time_info: [f32; 4],
    pub frame_info: [u32; 4],
}

/// 48-byte mesh-terrain-blend uniform at `@group(3) @binding(0)` matching `OuterTerrainBlendUniform`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OuterTerrainBlendUniform {
    pub mesh_terrain: [f32; 4],
    pub mesh_terrain_origin: [f32; 4],
    pub mesh_terrain_widths: [f32; 4],
}

unsafe impl GpuPod for u32 {}
unsafe impl GpuPod for GpuOuterVertex {}
unsafe impl GpuPod for GpuOuterInstance {}
unsafe impl GpuPod for GpuOuterMaterial {}
unsafe impl GpuPod for GpuOuterCell {}
unsafe impl GpuPod for GpuCompactedDraw {}
unsafe impl GpuPod for DrawIndexedIndirectArgs {}
unsafe impl GpuPod for OuterCullUniforms {}
unsafe impl GpuPod for OuterTreeWindUniform {}
unsafe impl GpuPod for OuterTerrainBlendUniform {}

// ---------------------------------------------------------------------------
// Vertex packing / unpacking helpers (exact WGSL counterparts)
// ---------------------------------------------------------------------------

#[inline]
pub fn pack_f16x2(uv: [f32; 2]) -> u32 {
    let u = if uv[0].is_finite() { uv[0].clamp(-65504.0, 65504.0) } else { 0.0 };
    let v = if uv[1].is_finite() { uv[1].clamp(-65504.0, 65504.0) } else { 0.0 };
    let lo = half::f16::from_f32(u).to_bits() as u32;
    let hi = half::f16::from_f32(v).to_bits() as u32;
    lo | (hi << 16)
}

#[cfg(test)]
#[inline]
pub fn unpack_f16x2(packed: u32) -> [f32; 2] {
    let lo = half::f16::from_bits((packed & 0xFFFF) as u16).to_f32();
    let hi = half::f16::from_bits((packed >> 16) as u16).to_f32();
    [lo, hi]
}

#[inline]
pub fn pack_snorm2x16(x: f32, y: f32) -> u32 {
    let sx = (x.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 as u32;
    let sy = (y.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 as u32;
    sx | (sy << 16)
}

#[cfg(test)]
#[inline]
pub fn unpack_snorm2x16(packed: u32) -> [f32; 2] {
    let sx = (packed & 0xFFFF) as u16 as i16;
    let sy = (packed >> 16) as u16 as i16;
    [
        (sx as f32 / 32767.0).max(-1.0),
        (sy as f32 / 32767.0).max(-1.0),
    ]
}

/// Encode unit normal into 32-bit octahedral `snorm2x16` matching `decode_oct_normal` in WGSL.
#[inline]
pub fn encode_oct_normal(n: [f32; 3]) -> u32 {
    let v = Vec3::from_array(n).normalize_or(Vec3::Z);
    let inv_l1 = 1.0 / (v.x.abs() + v.y.abs() + v.z.abs()).max(1e-8);
    let mut ox = v.x * inv_l1;
    let mut oy = v.y * inv_l1;
    if v.z < 0.0 {
        let nx = (1.0 - oy.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        let ny = (1.0 - ox.abs()) * if oy >= 0.0 { 1.0 } else { -1.0 };
        ox = nx;
        oy = ny;
    }
    pack_snorm2x16(ox, oy)
}

/// CPU mirror of WGSL `decode_oct_normal`.
#[cfg(test)]
#[inline]
pub fn decode_oct_normal(packed: u32) -> [f32; 3] {
    let [fx, fy] = unpack_snorm2x16(packed);
    let mut nx = fx;
    let mut ny = fy;
    let nz = 1.0 - fx.abs() - fy.abs();
    let t = (-nz).max(0.0);
    nx += if nx >= 0.0 { -t } else { t };
    ny += if ny >= 0.0 { -t } else { t };
    Vec3::new(nx, ny, nz).normalize_or(Vec3::Y).to_array()
}

#[inline]
pub fn pack_snorm4x8(v: [f32; 4]) -> u32 {
    let mut out = 0u32;
    for (i, &c) in v.iter().enumerate() {
        let q = (c.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8 as u32;
        out |= q << (i * 8);
    }
    out
}

#[cfg(test)]
#[inline]
pub fn unpack_snorm4x8(packed: u32) -> [f32; 4] {
    std::array::from_fn(|i| {
        let s = ((packed >> (i * 8)) & 0xFF) as u8 as i8;
        (s as f32 / 127.0).max(-1.0)
    })
}

#[inline]
pub fn pack_unorm4x8(v: [f32; 4]) -> u32 {
    let mut out = 0u32;
    for (i, &c) in v.iter().enumerate() {
        let q = (c.clamp(0.0, 1.0) * 255.0).round() as u8 as u32;
        out |= q << (i * 8);
    }
    out
}

#[cfg(test)]
#[inline]
pub fn unpack_unorm4x8(packed: u32) -> [f32; 4] {
    std::array::from_fn(|i| ((packed >> (i * 8)) & 0xFF) as f32 / 255.0)
}

/// Worker-thread pre-packed GPU vertex/index data + local AABB for zero-copy main-thread
/// submission via [`OuterWorldGpuState::add_cell_items_prepacked`].
pub struct PrepackedOuterGeom {
    verts: Vec<GpuOuterVertex>,
    indices: Vec<u32>,
    local_min: Vec3,
    local_max: Vec3,
}

/// Pack a [`StaticShapeCpu`] into a [`PrepackedOuterGeom`] on a background worker thread so
/// large unique meshes (such as distant LOD object blocks) never pack vertices on the main thread.
pub fn prepack_outer_geom(geom: &StaticShapeCpu) -> PrepackedOuterGeom {
    let (verts, local_min, local_max) = pack_static_shape_vertices_with_bounds(geom);
    PrepackedOuterGeom {
        verts,
        indices: geom.indices.clone(),
        local_min,
        local_max,
    }
}

enum VertUpload {
    Owned(Vec<GpuOuterVertex>),
    Shared(Arc<PrepackedOuterGeom>),
}

impl VertUpload {
    fn as_slice(&self) -> &[GpuOuterVertex] {
        match self {
            VertUpload::Owned(v) => v,
            VertUpload::Shared(p) => &p.verts,
        }
    }
}

enum IdxUpload {
    Owned(Vec<u32>),
    Shared(Arc<PrepackedOuterGeom>),
}

impl IdxUpload {
    fn as_slice(&self) -> &[u32] {
        match self {
            IdxUpload::Owned(v) => v,
            IdxUpload::Shared(p) => &p.indices,
        }
    }
}

/// Pack all vertices of a [`StaticShapeCpu`] into compact 32-byte [`GpuOuterVertex`] records,
/// returning `(packed_verts, local_aabb_min, local_aabb_max)` in a single pass.
fn pack_static_shape_vertices_with_bounds(geom: &StaticShapeCpu) -> (Vec<GpuOuterVertex>, Vec3, Vec3) {
    let n = geom.positions.len();
    let has_uv = geom.uvs.is_some();
    let has_leaf_corner = geom.leaf_corners.is_some();
    let has_tangent = !has_leaf_corner && geom.tangents.is_some();
    let has_color = geom.colors.is_some();
    let flags = (u32::from(has_uv) * VERT_FLAG_HAS_UV)
        | (u32::from(has_tangent) * VERT_FLAG_HAS_TANGENT)
        | (u32::from(has_color) * VERT_FLAG_HAS_COLOR)
        | (u32::from(has_leaf_corner) * VERT_FLAG_HAS_LEAF_CORNER);

    let default_tangent = pack_snorm4x8([1.0, 0.0, 0.0, 1.0]);
    let mut out = Vec::with_capacity(n);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for i in 0..n {
        let pos = geom.positions[i];
        let p = Vec3::from_array(pos);
        lo = lo.min(p);
        hi = hi.max(p);
        let uv_f16x2 = geom.uvs.as_ref().map_or(0, |u| pack_f16x2(u[i]));
        let normal_oct = encode_oct_normal(geom.normals[i]);
        let tangent_snorm8x4 = if let Some(corners) = geom.leaf_corners.as_ref() {
            pack_f16x2(corners[i])
        } else {
            geom.tangents.as_ref().map_or(default_tangent, |t| {
                let dir = Vec3::new(t[i][0], t[i][1], t[i][2]).normalize_or(Vec3::X);
                let w = if t[i][3] < 0.0 { -1.0 } else { 1.0 };
                pack_snorm4x8([dir.x, dir.y, dir.z, w])
            })
        };
        let color_rgba8 = geom
            .colors
            .as_ref()
            .map_or(0xFFFF_FFFFu32, |c| pack_unorm4x8(c[i]));
        out.push(GpuOuterVertex {
            pos,
            uv_f16x2,
            normal_oct,
            tangent_snorm8x4,
            color_rgba8,
            flags,
        });
    }
    (out, lo, hi)
}

/// Pack all vertices of a [`StaticShapeCpu`] into compact 32-byte [`GpuOuterVertex`] records.
#[cfg(test)]
pub fn pack_static_shape_vertices(geom: &StaticShapeCpu) -> Vec<GpuOuterVertex> {
    pack_static_shape_vertices_with_bounds(geom).0
}

/// Compute world-space AABB and bounding sphere radius in O(1) from a cached local AABB under `world`.
fn compute_world_bounds_from_aabb(local_min: Vec3, local_max: Vec3, bounds_pad: f32, world: Affine3A) -> (Vec3, Vec3, f32) {
    if !local_min.is_finite() || !local_max.is_finite() {
        let c = Vec3::from(world.translation);
        return (c, c, 0.0);
    }
    let local_center = (local_min + local_max) * 0.5;
    let local_extents = (local_max - local_min) * 0.5;
    let world_center = world.transform_point3(local_center);
    let world_extents = Vec3::from(
        world.matrix3.x_axis.abs() * local_extents.x
            + world.matrix3.y_axis.abs() * local_extents.y
            + world.matrix3.z_axis.abs() * local_extents.z,
    );
    let mut lo = world_center - world_extents;
    let mut hi = world_center + world_extents;
    if bounds_pad > 0.0 {
        let sx = world.matrix3.x_axis.length();
        let sy = world.matrix3.y_axis.length();
        let sz = world.matrix3.z_axis.length();
        let pad = Vec3::splat(bounds_pad * sx.max(sy).max(sz));
        lo -= pad;
        hi += pad;
    }
    let radius = (hi - lo).length() * 0.5;
    (lo, hi, radius)
}

/// Extract 6 inward-facing normalized world-space frustum planes from a reverse-Z `clip_from_world`.
fn extract_frustum_planes(clip_from_world: Mat4) -> [[f32; 4]; 6] {
    let r0 = clip_from_world.row(0);
    let r1 = clip_from_world.row(1);
    let r2 = clip_from_world.row(2);
    let r3 = clip_from_world.row(3);
    // Reverse-Z (wgpu/Bevy): z in [0, w] (near = w, far = 0).
    let raw = [
        r3 + r0, // left:   x >= -w
        r3 - r0, // right:  x <=  w
        r3 + r1, // bottom: y >= -w
        r3 - r1, // top:    y <=  w
        r3 - r2, // near:   z <=  w
        r2,      // far:    z >=  0
    ];
    let mut out = [[0.0f32; 4]; 6];
    for (i, p) in raw.into_iter().enumerate() {
        let len = p.truncate().length();
        out[i] = if len > 1e-8 {
            (p / len).to_array()
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
    }
    out
}

// ---------------------------------------------------------------------------
// Coalescing free-list sub-allocator for persistent GPU mega-buffers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FreeListAllocator {
    capacity: u32,
    used: u32,
    /// Disjoint free spans sorted ascending by `start`.
    free: Vec<Range<u32>>,
}

impl FreeListAllocator {
    pub fn new(capacity: u32) -> Self {
        let free = if capacity > 0 { std::iter::once(0..capacity).collect() } else { Vec::new() };
        Self { capacity, used: 0, free }
    }

    #[allow(dead_code)]
    #[inline]
    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    #[allow(dead_code)]
    #[inline]
    pub fn used(&self) -> u32 {
        self.used
    }

    #[allow(dead_code)]
    #[inline]
    pub fn free_span_count(&self) -> usize {
        self.free.len()
    }

    /// Check whether `count` contiguous elements can be allocated without mutating state.
    pub fn can_alloc(&self, count: u32) -> bool {
        if count == 0 {
            return true;
        }
        self.free.iter().any(|r| r.end - r.start >= count)
    }

    /// Allocate `count` contiguous elements (first-fit), returning the starting index.
    pub fn alloc(&mut self, count: u32) -> Option<u32> {
        if count == 0 {
            return Some(0);
        }
        let pos = self.free.iter().position(|r| r.end - r.start >= count)?;
        let start = self.free[pos].start;
        self.free[pos].start += count;
        if self.free[pos].is_empty() {
            self.free.remove(pos);
        }
        self.used += count;
        Some(start)
    }

    /// Return `[start, start + count)` to the free list and coalesce adjacent spans.
    pub fn free(&mut self, start: u32, count: u32) {
        if count == 0 {
            return;
        }
        let end = start + count;
        debug_assert!(end <= self.capacity);
        self.used = self.used.saturating_sub(count);
        let idx = self.free.partition_point(|r| r.start < start);
        let merge_prev = idx > 0 && self.free[idx - 1].end == start;
        let merge_next = idx < self.free.len() && self.free[idx].start == end;
        match (merge_prev, merge_next) {
            (true, true) => {
                let next_end = self.free[idx].end;
                self.free[idx - 1].end = next_end;
                self.free.remove(idx);
            }
            (true, false) => {
                self.free[idx - 1].end = end;
            }
            (false, true) => {
                self.free[idx].start = start;
            }
            (false, false) => {
                self.free.insert(idx, start..end);
            }
        }
    }

    /// Extend the allocator's capacity from `self.capacity` to `new_capacity`, coalescing
    /// the newly added `[old_cap, new_capacity)` tail span with any trailing free span.
    pub fn grow(&mut self, new_capacity: u32) {
        if new_capacity <= self.capacity {
            return;
        }
        let old_cap = self.capacity;
        self.capacity = new_capacity;
        if let Some(last) = self.free.last_mut() {
            if last.end == old_cap {
                last.end = new_capacity;
                return;
            }
        }
        self.free.push(old_cap..new_capacity);
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.used = 0;
        self.free.clear();
        if self.capacity > 0 {
            self.free.push(0..self.capacity);
        }
    }
}

// ---------------------------------------------------------------------------
// Public Main-World API (`OuterCellId`, `OuterCellFade`, `OuterWorldGpuState`)
// ---------------------------------------------------------------------------

/// Handle to one cell slot in the GPU outer-world cell table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OuterCellId(pub u32);

/// Fade / distance-band configuration for one GPU outer-world cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OuterCellFade {
    /// Hidden (not drawn at all; e.g. cell fading off while covered, or still spawning).
    Hidden,
    /// Full-detail ring cell at its own step `k` (`0..=16`).
    RingOwn(u8),
    /// Full-detail ring cell standing under a loaded cell at step `k` (complement).
    RingUnder(u8),
    /// Distant cell at rest, alone: radial reach fade `[reach_min, reach_max]`.
    DistantEdge { reach_min: f32, reach_max: f32 },
    /// Distant cell fading in/out at step `k`, composed with radial reach fade.
    DistantOwn { step: u8, reach_min: f32, reach_max: f32 },
    /// Distant cell under a loaded/ring cover at step `k`, capped by radial reach fade.
    DistantUnder { step: u8, reach_min: f32, reach_max: f32 },
    /// Rebuilt distant predecessor cell drawing pure complement of step `k`.
    Complement(u8),
}

impl OuterCellFade {
    pub fn to_gpu_cell(self, casts_shadow: bool) -> GpuOuterCell {
        let shadow_bit = if casts_shadow { CELL_FLAG_CASTS_SHADOW } else { 0 };
        match self {
            OuterCellFade::Hidden => GpuOuterCell {
                fade_step: 0,
                fade_mode: FADE_MODE_OWN,
                reach_min: 0.0,
                reach_max: 0.0,
                flags: CELL_FLAG_ACTIVE | CELL_FLAG_HIDDEN,
                ..Default::default()
            },
            OuterCellFade::RingOwn(k) => GpuOuterCell {
                fade_step: u32::from(k.min(crate::fade::STEPS)),
                fade_mode: FADE_MODE_OWN,
                reach_min: 0.0,
                reach_max: 0.0,
                flags: CELL_FLAG_ACTIVE | shadow_bit,
                ..Default::default()
            },
            OuterCellFade::RingUnder(k) => GpuOuterCell {
                fade_step: u32::from(k.min(crate::fade::STEPS)),
                fade_mode: FADE_MODE_UNDER,
                reach_min: 0.0,
                reach_max: 0.0,
                flags: CELL_FLAG_ACTIVE | shadow_bit,
                ..Default::default()
            },
            OuterCellFade::DistantEdge { reach_min, reach_max } => GpuOuterCell {
                fade_step: u32::from(crate::fade::STEPS),
                fade_mode: FADE_MODE_EDGE,
                reach_min,
                reach_max,
                flags: CELL_FLAG_ACTIVE | CELL_FLAG_IS_DISTANT,
                ..Default::default()
            },
            OuterCellFade::DistantOwn { step, reach_min, reach_max } => GpuOuterCell {
                fade_step: u32::from(step.min(crate::fade::STEPS)),
                fade_mode: FADE_MODE_OWN,
                reach_min,
                reach_max,
                flags: CELL_FLAG_ACTIVE | CELL_FLAG_IS_DISTANT,
                ..Default::default()
            },
            OuterCellFade::DistantUnder { step, reach_min, reach_max } => GpuOuterCell {
                fade_step: u32::from(step.min(crate::fade::STEPS)),
                fade_mode: FADE_MODE_UNDER,
                reach_min,
                reach_max,
                flags: CELL_FLAG_ACTIVE | CELL_FLAG_IS_DISTANT,
                ..Default::default()
            },
            OuterCellFade::Complement(k) => GpuOuterCell {
                fade_step: u32::from(k.min(crate::fade::STEPS)),
                fade_mode: FADE_MODE_UNDER,
                reach_min: 0.0,
                reach_max: 0.0,
                flags: CELL_FLAG_ACTIVE,
                ..Default::default()
            },
        }
    }
}

/// Runtime toggle for Phase 3 entity-less GPU main-camera drawing of active-cell static
/// geometry (`NVF_GPU_ACTIVE_WORLD=0|1`, default `true` when `NVF_GPU_OUTER_WORLD` is enabled).
pub fn active_world_gpu_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let outer_on = std::env::var("NVF_GPU_OUTER_WORLD")
            .ok()
            .is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"));
        if !outer_on {
            return false;
        }
        std::env::var("NVF_GPU_ACTIVE_WORLD")
            .ok()
            .is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
    })
}

/// Optional SpeedTree GPU offload parameters attached to a submitted tree part.
#[derive(Clone, Copy, Debug)]
pub struct OuterTreeParams {
    pub is_leaves: bool,
    pub has_leaf_orders: bool,
    /// `[0.0, rock_angular_speed, rustle_angular_speed, tree_height]` stored in `env_params`.
    pub motion: [f32; 4],
    /// `[cx, cy, cz, radius]` crown sphere in tree-local units stored in `env_how`.
    pub crown: [f32; 4],
}

/// One static shape submitted to [`OuterWorldGpuState::add_cell_items`].
pub struct OuterSubmitItem {
    pub ref_id: u32,
    pub mesh_id: AssetId<Mesh>,
    pub geom: Arc<StaticShapeCpu>,
    pub material: Handle<NifMaterial>,
    /// Game-space transform relative to the cell's south-west origin (same as `BatchItem::transform`).
    pub transform: Affine3A,
    pub cast_shadow: bool,
    /// True for active exterior `STAT`/`SCOL` shapes eligible for GPU mesh-terrain blending.
    pub blend_eligible: bool,
    /// SpeedTree bark / leaf-card wind & crown metadata (`None` for regular static meshes).
    pub tree: Option<OuterTreeParams>,
}

/// Session-wide counters explaining why items fell back from `OuterWorldGpuState` to CPU ECS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OuterWorldFallbackCounts {
    pub arena_vert_full: u64,
    pub arena_idx_full: u64,
    pub inst_full: u64,
    pub mat_full: u64,
    pub tex_full: u64,
    pub cell_full: u64,
    pub mat_env: u64,
    pub mat_depth: u64,
    pub mat_uv: u64,
    pub mat_decal: u64,
    pub mat_anti_tile: u64,
    pub mat_cutout: u64,
    pub mat_other: u64,
}

impl OuterWorldFallbackCounts {
    pub fn total(&self) -> u64 {
        self.arena_vert_full
            + self.arena_idx_full
            + self.inst_full
            + self.mat_full
            + self.tex_full
            + self.cell_full
            + self.mat_env
            + self.mat_depth
            + self.mat_uv
            + self.mat_decal
            + self.mat_anti_tile
            + self.mat_cutout
            + self.mat_other
    }
}

/// Live main-world accounting counters for diagnostics and unit tests.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OuterWorldStats {
    pub active_cells: usize,
    pub max_cells: usize,
    pub active_instances: usize,
    pub max_instances: usize,
    pub instance_high_water: u32,
    pub unique_geoms: usize,
    pub mega_verts_used: u32,
    pub mega_verts_cap: u32,
    pub mega_indices_used: u32,
    pub mega_indices_cap: u32,
    pub unique_materials: usize,
    pub max_materials: usize,
    pub bindless_textures_used: usize,
    pub bindless_texture_capacity: u32,
    pub vert_grows: u32,
    pub idx_grows: u32,
    pub fallbacks: OuterWorldFallbackCounts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexRole {
    White,
    Normal,
    Black,
}

type TextureSlotUpdate = (u32, Option<(AssetId<Image>, TexRole)>);

#[derive(Debug)]
struct GeomEntry {
    vert_offset: u32,
    vert_count: u32,
    idx_offset: u32,
    idx_count: u32,
    local_min: Vec3,
    local_max: Vec3,
    ref_count: u32,
}

#[derive(Debug)]
struct TexSlotEntry {
    id: AssetId<Image>,
    /// Keeps the `Image` asset alive in `RenderAssets<GpuImage>` while referenced by any cell.
    _handle: Handle<Image>,
    ref_count: u32,
}

#[derive(Debug)]
struct MatSlotEntry {
    id: AssetId<NifMaterial>,
    /// Keeps the `NifMaterial` asset alive while referenced by any cell.
    _handle: Handle<NifMaterial>,
    gpu: GpuOuterMaterial,
    base_slot: Option<u32>,
    normal_slot: Option<u32>,
    emissive_slot: Option<u32>,
    orm_slot: Option<u32>,
    depth_slot: Option<u32>,
    env_mask_slot: Option<u32>,
    env_cube_slot: Option<u32>,
    base_tex_id: Option<AssetId<Image>>,
    normal_tex_id: Option<AssetId<Image>>,
    tree: Option<OuterTreeParams>,
    ref_count: u32,
}

#[derive(Debug, Clone)]
struct CellInstanceRecord {
    inst_slot: u32,
    ref_id: u32,
    geom_key: (AssetId<Mesh>, bool),
    /// `None` for opaque shadow-only instances (Phase 3) which never sample materials/textures.
    mat_slot: Option<u32>,
    gpu: GpuOuterInstance,
}

#[derive(Debug)]
struct CellEntry {
    gpu: GpuOuterCell,
    instances: Vec<CellInstanceRecord>,
}

/// Matches `bevy_pbr::light_probe::irradiance_volume::IRRADIANCE_VOLUMES_ARE_USABLE` (`pub(crate)`).
const IRRADIANCE_VOLUMES_ARE_USABLE: bool = cfg!(not(target_arch = "wasm32"));

#[derive(Default)]
struct PendingOuterUploads {
    new_vert_capacity: Option<u32>,
    new_idx_capacity: Option<u32>,
    vert_uploads: Vec<(u32, VertUpload)>,
    idx_uploads: Vec<(u32, IdxUpload)>,
    tex_updates: Vec<TextureSlotUpdate>,
    cube_updates: Vec<(u32, Option<AssetId<Image>>)>,
    mat_updates: Vec<(u32, GpuOuterMaterial, Option<AssetId<Image>>)>,
    inst_updates: Vec<(u32, GpuOuterInstance)>,
    cell_updates: Vec<(u32, GpuOuterCell)>,
    shadow_casters_dirty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeomAcquireErr {
    Degenerate,
    VertFull,
    IdxFull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatAcquireErr {
    MatFull,
    TexFull,
}

/// Read-only snapshot of an entity-less GPU-offloaded static instance for inspection tools
/// (e.g. Live Studio scene queries and pixel raycasting).
#[derive(Debug, Clone, Copy)]
pub(crate) struct OuterGpuInstanceInfo {
    pub ref_id: u32,
    pub aabb_min: Vec3,
    pub aabb_max: Vec3,
}

/// Slab ray-AABB intersection returning nearest hit distance `t` in `[0.0, max_t]`.
fn slab_ray_aabb(origin: Vec3, inv_dir: Vec3, mn: Vec3, mx: Vec3, max_t: f32) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = max_t;
    for axis in 0..3 {
        let inv = inv_dir[axis];
        if inv.is_infinite() {
            if origin[axis] < mn[axis] || origin[axis] > mx[axis] {
                return None;
            }
        } else {
            let mut t0 = (mn[axis] - origin[axis]) * inv;
            let mut t1 = (mx[axis] - origin[axis]) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmax < tmin {
                return None;
            }
        }
    }
    (tmin > 1e-3 && tmin <= max_t).then_some(tmin)
}

/// Main-world owner of the persistent GPU outer-world arenas, ref-counted bindless texture
/// heap, material table, instance table, and cell table.
#[derive(Resource)]
pub struct OuterWorldGpuState {
    enabled: bool,
    static_shadows_enabled: bool,
    tex_capacity: u32,
    vert_alloc: FreeListAllocator,
    idx_alloc: FreeListAllocator,
    vert_cap_limit: u32,
    idx_cap_limit: u32,
    vert_grows: u32,
    idx_grows: u32,
    fallbacks: OuterWorldFallbackCounts,
    geoms: HashMap<(AssetId<Mesh>, bool), GeomEntry>,

    tex_free: Vec<u32>,
    tex_by_id: HashMap<AssetId<Image>, u32>,
    tex_slots: Vec<Option<TexSlotEntry>>,

    cube_free: Vec<u32>,
    cube_by_id: HashMap<AssetId<Image>, u32>,
    cube_slots: Vec<Option<TexSlotEntry>>,

    mat_free: Vec<u32>,
    mat_by_id: HashMap<AssetId<NifMaterial>, u32>,
    mat_slots: Vec<Option<MatSlotEntry>>,

    inst_free: Vec<u32>,
    inst_live: Vec<bool>,
    inst_high_water: u32,
    active_instances: usize,
    /// Dense list of live `INST_FLAG_CAST_SHADOW` instance slots for O(shadow_casters) GPU shadow culling.
    shadow_casters: Vec<u32>,
    /// Reverse index (`inst_slot -> index in shadow_casters`, or `u32::MAX` if absent) for O(1) swap-remove.
    shadow_caster_pos: Vec<u32>,

    cell_free: Vec<u32>,
    cells: Vec<Option<CellEntry>>,
    active_cells: usize,

    // Incremental GPU upload queues drained into `ExtractedOuterWorldGpu` every frame
    // via `Mutex` so `Extract<Option<Res<OuterWorldGpuState>>>` stays read-only.
    pending: Mutex<PendingOuterUploads>,
}

impl Default for OuterWorldGpuState {
    fn default() -> Self {
        Self::with_capacity(false, DEFAULT_MAX_BINDLESS_TEXTURES)
    }
}

impl OuterWorldGpuState {
    pub fn with_capacity(enabled: bool, tex_capacity: u32) -> Self {
        Self::with_capacity_and_shadows(enabled, false, tex_capacity)
    }

    pub fn with_capacity_and_shadows(
        enabled: bool,
        static_shadows_enabled: bool,
        tex_capacity: u32,
    ) -> Self {
        let cap = tex_capacity.max(FIRST_DYNAMIC_TEX_SLOT);
        let tex_free: Vec<u32> = (FIRST_DYNAMIC_TEX_SLOT..cap).rev().collect();
        let cube_free: Vec<u32> = (FIRST_DYNAMIC_CUBE_SLOT..MAX_BINDLESS_CUBES).rev().collect();
        let mat_free: Vec<u32> = (0..MAX_OUTER_MATERIALS as u32).rev().collect();
        let inst_free: Vec<u32> = (0..MAX_OUTER_INSTANCES as u32).rev().collect();
        let cell_free: Vec<u32> = (0..MAX_OUTER_CELLS as u32).rev().collect();
        Self {
            enabled,
            static_shadows_enabled: enabled && static_shadows_enabled,
            tex_capacity: cap,
            vert_alloc: FreeListAllocator::new(MAX_MEGA_VERTS),
            idx_alloc: FreeListAllocator::new(MAX_MEGA_INDICES),
            vert_cap_limit: MAX_MEGA_VERTS_CAP,
            idx_cap_limit: MAX_MEGA_INDICES_CAP,
            vert_grows: 0,
            idx_grows: 0,
            fallbacks: OuterWorldFallbackCounts::default(),
            geoms: HashMap::new(),
            tex_free,
            tex_by_id: HashMap::new(),
            tex_slots: (0..cap as usize).map(|_| None).collect(),
            cube_free,
            cube_by_id: HashMap::new(),
            cube_slots: (0..MAX_BINDLESS_CUBES as usize).map(|_| None).collect(),
            mat_free,
            mat_by_id: HashMap::new(),
            mat_slots: (0..MAX_OUTER_MATERIALS).map(|_| None).collect(),
            inst_free,
            inst_live: vec![false; MAX_OUTER_INSTANCES],
            inst_high_water: 0,
            active_instances: 0,
            shadow_casters: Vec::new(),
            shadow_caster_pos: vec![u32::MAX; MAX_OUTER_INSTANCES],
            cell_free,
            cells: (0..MAX_OUTER_CELLS).map(|_| None).collect(),
            active_cells: 0,
            pending: Mutex::new(PendingOuterUploads::default()),
        }
    }

    /// Compute the safe runtime bindless texture capacity from detected device limits.
    pub fn compute_bindless_capacity(caps: &GpuOffloadCaps) -> u32 {
        let blend_reserve = nvf_assets::nif_surface_blend::PALETTE_IMAGES as u32 + 2;
        let limit = caps.max_binding_array_elements.min(
            caps.max_sampled_textures
                .saturating_sub(VIEW_SAMPLED_TEXTURE_HEADROOM + MAX_BINDLESS_CUBES + blend_reserve),
        );
        limit.clamp(MIN_BINDLESS_TEXTURE_SLOTS, DEFAULT_MAX_BINDLESS_TEXTURES)
    }

    #[inline]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// True when Phase 3 GPU-culled static shadow passes are active (`NVF_GPU_STATIC_SHADOWS=1`
    /// and `outer_world_gpu_enabled == true`).
    #[inline]
    pub fn static_shadows_enabled(&self) -> bool {
        self.static_shadows_enabled
    }

    /// Return up to `max_results` nearest live visible GPU-offloaded instances within `max_radius`
    /// of `origin_bevy` (Bevy world space).
    pub(crate) fn query_instances_near(&self, origin_bevy: Vec3, max_radius: f32, max_results: usize) -> Vec<(f32, OuterGpuInstanceInfo)> {
        if !self.enabled || max_results == 0 || max_radius <= 0.0 {
            return Vec::new();
        }
        let r2 = max_radius * max_radius;
        let mut hits: Vec<(f32, OuterGpuInstanceInfo)> = Vec::new();
        for cell in self.cells.iter().flatten() {
            let faded_out = (cell.gpu.fade_mode == FADE_MODE_OWN && cell.gpu.fade_step == 0)
                || (cell.gpu.fade_mode != FADE_MODE_OWN && cell.gpu.fade_step >= 16);
            if (cell.gpu.flags & CELL_FLAG_ACTIVE) == 0 || (cell.gpu.flags & CELL_FLAG_HIDDEN) != 0 || faded_out {
                continue;
            }
            for rec in &cell.instances {
                let flags = rec.gpu.world_aabb_max[3].to_bits();
                if (flags & INST_FLAG_ACTIVE) == 0 || (flags & INST_FLAG_SHADOW_ONLY) != 0 {
                    continue;
                }
                let mn = Vec3::new(rec.gpu.world_aabb_min[0], rec.gpu.world_aabb_min[1], rec.gpu.world_aabb_min[2]);
                let mx = Vec3::new(rec.gpu.world_aabb_max[0], rec.gpu.world_aabb_max[1], rec.gpu.world_aabb_max[2]);
                let center = 0.5 * (mn + mx);
                let d2 = center.distance_squared(origin_bevy);
                if d2 <= r2 {
                    hits.push((
                        d2.sqrt(),
                        OuterGpuInstanceInfo {
                            ref_id: rec.ref_id,
                            aabb_min: mn,
                            aabb_max: mx,
                        },
                    ));
                }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.truncate(max_results);
        hits
    }

    /// Intersect a Bevy-space ray `(origin_bevy, dir_bevy)` against all live visible GPU-offloaded
    /// instance world AABBs up to `max_dist`, returning the nearest hit `(t, info)`.
    pub(crate) fn raycast_aabb(&self, origin_bevy: Vec3, dir_bevy: Vec3, max_dist: f32) -> Option<(f32, OuterGpuInstanceInfo)> {
        if !self.enabled || max_dist <= 0.0 {
            return None;
        }
        let dir = dir_bevy.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        let inv = Vec3::new(
            if dir.x.abs() > 1e-8 { 1.0 / dir.x } else { f32::INFINITY },
            if dir.y.abs() > 1e-8 { 1.0 / dir.y } else { f32::INFINITY },
            if dir.z.abs() > 1e-8 { 1.0 / dir.z } else { f32::INFINITY },
        );
        let mut best_t = max_dist;
        let mut best: Option<OuterGpuInstanceInfo> = None;
        for cell in self.cells.iter().flatten() {
            let faded_out = (cell.gpu.fade_mode == FADE_MODE_OWN && cell.gpu.fade_step == 0)
                || (cell.gpu.fade_mode != FADE_MODE_OWN && cell.gpu.fade_step >= 16);
            if (cell.gpu.flags & CELL_FLAG_ACTIVE) == 0 || (cell.gpu.flags & CELL_FLAG_HIDDEN) != 0 || faded_out {
                continue;
            }
            for rec in &cell.instances {
                let flags = rec.gpu.world_aabb_max[3].to_bits();
                if (flags & INST_FLAG_ACTIVE) == 0 || (flags & INST_FLAG_SHADOW_ONLY) != 0 {
                    continue;
                }
                let mn = Vec3::new(rec.gpu.world_aabb_min[0], rec.gpu.world_aabb_min[1], rec.gpu.world_aabb_min[2]);
                let mx = Vec3::new(rec.gpu.world_aabb_max[0], rec.gpu.world_aabb_max[1], rec.gpu.world_aabb_max[2]);
                if let Some(t) = slab_ray_aabb(origin_bevy, inv, mn, mx, best_t) {
                    best_t = t;
                    best = Some(OuterGpuInstanceInfo {
                        ref_id: rec.ref_id,
                        aabb_min: mn,
                        aabb_max: mx,
                    });
                }
            }
        }
        best.map(|info| (best_t, info))
    }

    /// Configure enable flags and bindless capacity once `GpuOffloadCaps` is detected.
    pub fn configure_from_caps(&mut self, caps: &GpuOffloadCaps) {
        if !caps.detected {
            return;
        }
        self.enabled = caps.outer_world_gpu_enabled;
        self.static_shadows_enabled = caps.static_shadows_gpu_enabled;
        if self.enabled && self.active_cells == 0 {
            let new_cap = Self::compute_bindless_capacity(caps);
            if new_cap != self.tex_capacity {
                self.tex_capacity = new_cap;
                self.tex_free = (FIRST_DYNAMIC_TEX_SLOT..new_cap).rev().collect();
                self.tex_slots = (0..new_cap as usize).map(|_| None).collect();
                self.tex_by_id.clear();
            }
        }
    }

    /// Whether a `NifMaterial` can be rasterized 1:1 by Phase 3's shadow-only shader
    /// (`static_shadow_draw.wgsl`).
    ///
    /// Opaque shapes need only vertex positions and winding, so materials with cubemap
    /// reflections (`env`), parallax (`depth_map`), or specular tint maps are still shadow-eligible.
    /// Alpha-masked shapes additionally require identity UV transforms so alpha cutout matches 1:1.
    pub fn shadow_material_eligible(mat: &NifMaterial) -> bool {
        let b = &mat.base;
        let e = &mat.extension;
        let alpha_ok = matches!(b.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
        alpha_ok
            && !nvf_assets::nif_material::see_through(mat)
            && !e.refract
            && !e.decal
            && !e.first_person
            && !e.shade_light
            && !e.pipboy_screen
            && e.blended_cutout.is_none()
            && (e.holes.x < 0.0 || e.holes.x >= 255.0)
            && e.soft.x <= 0.0
            && e.facegen_offset.is_none()
            && !e.skin
            && !e.eye
            && !e.hair
            && e.outfit_kind <= 0.5
    }

    /// Whether a `NifMaterial` can be shaded 1:1 by `outer_world_draw.wesl`.
    /// Supports opaque/alpha-mask PBR, decals, UV transforms, parallax depth maps, and
    /// environment cubemaps (`env_cube` + optional `env_mask`). Shapes with special-case
    /// material features (refraction, anti-tiling, dissolve holes, skin/hair/eye/outfit
    /// shaders) cleanly fall back to the ECS path.
    pub fn material_eligible(mat: &NifMaterial) -> bool {
        let b = &mat.base;
        let e = &mat.extension;
        let env_ok = e.env.x <= 0.0 || e.env_cube.is_some();
        matches!(b.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_))
            && env_ok
            && !e.refract
            && !e.first_person
            && !e.shade_light
            && !e.pipboy_screen
            && !e.anti_tiling
            && e.terrain_repeat <= 0.0
            && e.blended_cutout.is_none()
            && (e.holes.x < 0.0 || e.holes.x >= 255.0)
            && e.soft.x <= 0.0
            && e.facegen_offset.is_none()
            && !e.skin
            && !e.eye
            && !e.hair
            && e.outfit_kind <= 0.5
            && b.specular_tint_texture.is_none()
            && b.clearcoat <= 0.0
            && b.anisotropy_strength <= 0.0
    }

    /// Record why a material was skipped before `add_cell_items` so F9 Deep Probe can report
    /// exact material fallback causes alongside arena/table overflow counts.
    pub fn record_material_fallback(&mut self, mat: Option<&NifMaterial>) {
        let Some(m) = mat else {
            self.fallbacks.mat_other += 1;
            return;
        };
        let b = &m.base;
        let e = &m.extension;
        if e.env.x > 0.0 {
            self.fallbacks.mat_env += 1;
        } else if b.depth_map.is_some() {
            self.fallbacks.mat_depth += 1;
        } else if b.uv_transform != Affine2::IDENTITY {
            self.fallbacks.mat_uv += 1;
        } else if e.decal {
            self.fallbacks.mat_decal += 1;
        } else if e.anti_tiling || e.terrain_repeat > 0.0 {
            self.fallbacks.mat_anti_tile += 1;
        } else if e.blended_cutout.is_some() {
            self.fallbacks.mat_cutout += 1;
        } else {
            self.fallbacks.mat_other += 1;
        }
    }

    #[allow(dead_code)]
    pub fn stats(&self) -> OuterWorldStats {
        OuterWorldStats {
            active_cells: self.active_cells,
            max_cells: MAX_OUTER_CELLS,
            active_instances: self.active_instances,
            max_instances: MAX_OUTER_INSTANCES,
            instance_high_water: self.inst_high_water,
            unique_geoms: self.geoms.len(),
            mega_verts_used: self.vert_alloc.used(),
            mega_verts_cap: self.vert_alloc.capacity(),
            mega_indices_used: self.idx_alloc.used(),
            mega_indices_cap: self.idx_alloc.capacity(),
            unique_materials: self.mat_by_id.len(),
            max_materials: MAX_OUTER_MATERIALS,
            bindless_textures_used: self.tex_by_id.len(),
            bindless_texture_capacity: self.tex_capacity,
            vert_grows: self.vert_grows,
            idx_grows: self.idx_grows,
            fallbacks: self.fallbacks,
        }
    }

    #[cfg(test)]
    pub fn shadow_caster_indices(&self) -> &[u32] {
        &self.shadow_casters
    }

    #[cfg(test)]
    pub fn cell_instance_flags(&self, cell: OuterCellId) -> Vec<u32> {
        self.cells
            .get(cell.0 as usize)
            .and_then(Option::as_ref)
            .map(|entry| {
                entry
                    .instances
                    .iter()
                    .map(|rec| rec.gpu.world_aabb_max[3].to_bits())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Allocate a new GPU outer-world cell slot (starts `Hidden` until [`Self::update_cell`]).
    pub fn alloc_cell(&mut self) -> Option<OuterCellId> {
        let Some(slot) = self.cell_free.pop() else {
            self.fallbacks.cell_full += 1;
            return None;
        };
        let gpu = OuterCellFade::Hidden.to_gpu_cell(false);
        self.cells[slot as usize] = Some(CellEntry {
            gpu,
            instances: Vec::new(),
        });
        self.active_cells += 1;
        self.pending.get_mut().unwrap().cell_updates.push((slot, gpu));
        Some(OuterCellId(slot))
    }

    /// Update a cell's 32-byte GPU fade / distance-band / shadow descriptor in O(1) (Slot A).
    pub fn update_cell(&mut self, cell: OuterCellId, fade: OuterCellFade, casts_shadow: bool) {
        self.update_cell_slot(cell, fade, casts_shadow, 0);
    }

    /// Update a cell's 32-byte GPU fade / distance-band / shadow descriptor with explicit
    /// seamless-doors `place_slot` (`0` = Slot A, `1` = Slot B, `2` = Slot C).
    pub fn update_cell_slot(
        &mut self,
        cell: OuterCellId,
        fade: OuterCellFade,
        casts_shadow: bool,
        place_slot: u32,
    ) {
        let Some(entry) = self.cells.get_mut(cell.0 as usize).and_then(Option::as_mut) else {
            return;
        };
        let mut next = fade.to_gpu_cell(casts_shadow);
        next.place_slot = place_slot;
        if entry.gpu != next {
            entry.gpu = next;
            self.pending.get_mut().unwrap().cell_updates.push((cell.0, next));
        }
    }

    /// Submit eligible active-cell / interior static shapes into `cell` for BOTH main-camera
    /// GPU indirect draw AND GPU-culled static shadows.
    pub fn add_active_cell_items(
        &mut self,
        cell: OuterCellId,
        cell_origin: Vec3,
        items: &[OuterSubmitItem],
        materials: &Assets<NifMaterial>,
    ) -> Vec<usize> {
        self.add_cell_items_inner(cell, cell_origin, items, None, materials, false)
    }

    /// Submit eligible static shapes into `cell` for both outer-world rendering and shadows.
    /// Returns indices of items that were not eligible (or couldn't fit in the GPU arena) so
    /// the caller can fall back to ECS for them.
    pub fn add_cell_items(
        &mut self,
        cell: OuterCellId,
        cell_origin: Vec3,
        items: &[OuterSubmitItem],
        materials: &Assets<NifMaterial>,
    ) -> Vec<usize> {
        self.add_cell_items_inner(cell, cell_origin, items, None, materials, false)
    }

    /// Submit eligible static shapes into `cell` using worker-thread [`PrepackedOuterGeom`]
    /// entries (zero main-thread vertex packing or index cloning for non-flipped shapes).
    pub fn add_cell_items_prepacked(
        &mut self,
        cell: OuterCellId,
        cell_origin: Vec3,
        items: &[OuterSubmitItem],
        prepacked: &[Option<Arc<PrepackedOuterGeom>>],
        materials: &Assets<NifMaterial>,
    ) -> Vec<usize> {
        self.add_cell_items_inner(cell, cell_origin, items, Some(prepacked), materials, false)
    }

    /// Submit eligible active-cell / interior static shapes into `cell` for GPU-culled static
    /// shadows only (`INST_FLAG_SHADOW_ONLY`, skipped by main-camera `outer_world_cull.wgsl`).
    /// Opaque items consume zero material slots and zero bindless texture slots.
    /// Returns indices of items that were not eligible or couldn't fit (caller keeps CPU shadows).
    pub fn add_shadow_only_cell_items(
        &mut self,
        cell: OuterCellId,
        cell_origin: Vec3,
        items: &[OuterSubmitItem],
        materials: &Assets<NifMaterial>,
    ) -> Vec<usize> {
        self.add_cell_items_inner(cell, cell_origin, items, None, materials, true)
    }

    fn add_cell_items_inner(
        &mut self,
        cell: OuterCellId,
        cell_origin: Vec3,
        items: &[OuterSubmitItem],
        prepacked: Option<&[Option<Arc<PrepackedOuterGeom>>]>,
        materials: &Assets<NifMaterial>,
        shadow_only: bool,
    ) -> Vec<usize> {
        let mut fallback = Vec::new();
        if self.cells.get(cell.0 as usize).and_then(Option::as_ref).is_none() {
            return (0..items.len()).collect();
        }
        let game_to_bevy = crate::world::game_to_bevy().compute_affine();
        let origin_affine = Affine3A::from_translation(cell_origin);

        for (idx, item) in items.iter().enumerate() {
            let Some(mat) = materials.get(&item.material) else {
                if !shadow_only {
                    self.record_material_fallback(None);
                }
                fallback.push(idx);
                continue;
            };
            let eligible = if shadow_only {
                Self::shadow_material_eligible(mat)
            } else {
                Self::material_eligible(mat)
            };
            if !eligible {
                if !shadow_only {
                    self.record_material_fallback(Some(mat));
                }
                fallback.push(idx);
                continue;
            }
            if self.inst_free.is_empty() {
                self.fallbacks.inst_full += 1;
                fallback.push(idx);
                continue;
            }

            let bevy_world = game_to_bevy * origin_affine * item.transform;
            let det = bevy_world.matrix3.determinant();
            let flipped = det < 0.0;
            let geom_key = (item.mesh_id, flipped);

            // Acquire geometry first (ref-counted deduplication + dynamic mega-buffer growth).
            let prepacked_geom = prepacked.and_then(|s| s.get(idx)).and_then(Option::as_ref);
            let (vert_offset, idx_offset, idx_count, local_min, local_max) =
                match self.acquire_geom(geom_key, &item.geom, prepacked_geom, flipped) {
                    Ok(res) => res,
                    Err(GeomAcquireErr::VertFull) => {
                        self.fallbacks.arena_vert_full += 1;
                        fallback.push(idx);
                        continue;
                    }
                    Err(GeomAcquireErr::IdxFull) => {
                        self.fallbacks.arena_idx_full += 1;
                        fallback.push(idx);
                        continue;
                    }
                    Err(GeomAcquireErr::Degenerate) => {
                        fallback.push(idx);
                        continue;
                    }
                };

            let is_alpha_mask_mat = matches!(mat.base.alpha_mode, AlphaMode::Mask(_));
            // Opaque shadow-only instances never sample materials or bindless textures, so skip
            // material/texture allocation to preserve bindless slot headroom for visible outer cells
            // (tree instances always need their material slot for wind motion params).
            let (mat_slot_opt, is_alpha_mask, is_double_sided) =
                if shadow_only && !is_alpha_mask_mat && item.tree.is_none() {
                    (None, false, mat.base.double_sided || mat.base.cull_mode.is_none())
                } else {
                    match self.acquire_material(&item.material, mat, item.tree) {
                        Ok((slot, alpha, dbl)) => (Some(slot), alpha, dbl),
                        Err(err) => {
                            match err {
                                MatAcquireErr::MatFull => self.fallbacks.mat_full += 1,
                                MatAcquireErr::TexFull => self.fallbacks.tex_full += 1,
                            }
                            self.release_geom(geom_key);
                            fallback.push(idx);
                            continue;
                        }
                    }
                };

            let inst_slot = self.inst_free.pop().expect("checked non-empty above");
            self.inst_live[inst_slot as usize] = true;
            if inst_slot + 1 > self.inst_high_water {
                self.inst_high_water = inst_slot + 1;
            }
            self.active_instances += 1;
            if item.cast_shadow {
                let pos = self.shadow_casters.len() as u32;
                self.shadow_casters.push(inst_slot);
                self.shadow_caster_pos[inst_slot as usize] = pos;
                self.pending.get_mut().unwrap().shadow_casters_dirty = true;
            }

            let (aabb_min, aabb_max, world_radius) =
                compute_world_bounds_from_aabb(local_min, local_max, item.geom.bounds_pad, bevy_world);
            let mut flags = INST_FLAG_ACTIVE;
            if is_alpha_mask {
                flags |= INST_FLAG_ALPHA_TEST;
            }
            if is_double_sided {
                flags |= INST_FLAG_TWO_SIDED;
            }
            if item.cast_shadow {
                flags |= INST_FLAG_CAST_SHADOW;
            }
            if flipped {
                flags |= INST_FLAG_FLIP_WINDING;
            }
            if shadow_only {
                flags |= INST_FLAG_SHADOW_ONLY;
            }
            if item.blend_eligible {
                flags |= INST_FLAG_TERRAIN_BLEND;
            }
            let mut draw_index_count = idx_count;
            if let Some(tp) = item.tree {
                flags |= INST_FLAG_TREE_WIND;
                if tp.has_leaf_orders {
                    let orders = crate::tree::LEAF_ORDERS as u32;
                    if idx_count >= orders && idx_count % orders == 0 {
                        draw_index_count = idx_count / orders;
                        if crate::tree::leaf_orders_on() {
                            flags |= INST_FLAG_LEAF_ORDERS;
                        }
                    }
                }
            }

            let m = bevy_world.matrix3;
            let t = bevy_world.translation;
            let gpu_inst = GpuOuterInstance {
                world_row0: [m.x_axis.x, m.y_axis.x, m.z_axis.x, t.x],
                world_row1: [m.x_axis.y, m.y_axis.y, m.z_axis.y, t.y],
                world_row2: [m.x_axis.z, m.y_axis.z, m.z_axis.z, t.z],
                world_aabb_min: [aabb_min.x, aabb_min.y, aabb_min.z, world_radius],
                world_aabb_max: [aabb_max.x, aabb_max.y, aabb_max.z, f32::from_bits(flags)],
                first_index: idx_offset,
                index_count: draw_index_count,
                vertex_offset: vert_offset as i32,
                material_id: mat_slot_opt.unwrap_or(0),
                cell_slot: cell.0,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            self.pending.get_mut().unwrap().inst_updates.push((inst_slot, gpu_inst));

            if let Some(cell_entry) = self.cells[cell.0 as usize].as_mut() {
                cell_entry.instances.push(CellInstanceRecord {
                    inst_slot,
                    ref_id: item.ref_id,
                    geom_key,
                    mat_slot: mat_slot_opt,
                    gpu: gpu_inst,
                });
            }
        }
        fallback
    }

    /// Hide all GPU instances belonging to `ref_id` inside `cell` (used when a distant
    /// reference acquires a live model override such as destruction).
    pub fn hide_ref_in_cell(&mut self, cell: OuterCellId, ref_id: u32) {
        self.set_ref_hidden_in_cell(cell, ref_id, true);
    }

    /// Hide or restore all GPU instances belonging to `ref_id` inside `cell` in O(1), keeping
    /// the dense `shadow_casters` index list synchronized with `INST_FLAG_ACTIVE`.
    pub fn set_ref_hidden_in_cell(&mut self, cell: OuterCellId, ref_id: u32, hidden: bool) {
        let Some(entry) = self.cells.get_mut(cell.0 as usize).and_then(Option::as_mut) else {
            return;
        };
        for rec in &mut entry.instances {
            if rec.ref_id != ref_id {
                continue;
            }
            let mut flags = rec.gpu.world_aabb_max[3].to_bits();
            let was_active = (flags & INST_FLAG_ACTIVE) != 0;
            if hidden && was_active {
                flags &= !INST_FLAG_ACTIVE;
                rec.gpu.world_aabb_max[3] = f32::from_bits(flags);
                self.pending.get_mut().unwrap().inst_updates.push((rec.inst_slot, rec.gpu));
                let pos = self.shadow_caster_pos[rec.inst_slot as usize];
                if pos != u32::MAX {
                    let swapped = self.shadow_casters.swap_remove(pos as usize);
                    self.shadow_caster_pos[swapped as usize] = u32::MAX;
                    if (pos as usize) < self.shadow_casters.len() {
                        let moved = self.shadow_casters[pos as usize];
                        self.shadow_caster_pos[moved as usize] = pos;
                    }
                    self.pending.get_mut().unwrap().shadow_casters_dirty = true;
                }
            } else if !hidden && !was_active {
                flags |= INST_FLAG_ACTIVE;
                rec.gpu.world_aabb_max[3] = f32::from_bits(flags);
                self.pending.get_mut().unwrap().inst_updates.push((rec.inst_slot, rec.gpu));
                if (flags & INST_FLAG_CAST_SHADOW) != 0
                    && self.shadow_caster_pos[rec.inst_slot as usize] == u32::MAX
                {
                    let pos = self.shadow_casters.len() as u32;
                    self.shadow_casters.push(rec.inst_slot);
                    self.shadow_caster_pos[rec.inst_slot as usize] = pos;
                    self.pending.get_mut().unwrap().shadow_casters_dirty = true;
                }
            }
        }
    }

    /// Free a cell and release all of its instance, geometry, material, and bindless texture
    /// ref-counts back to their respective free lists.
    pub fn free_cell(&mut self, cell: OuterCellId) {
        let Some(entry) = self.cells.get_mut(cell.0 as usize).and_then(Option::take) else {
            return;
        };
        self.active_cells = self.active_cells.saturating_sub(1);
        self.pending.get_mut().unwrap().cell_updates.push((cell.0, GpuOuterCell::default()));
        self.cell_free.push(cell.0);

        for rec in entry.instances {
            self.inst_live[rec.inst_slot as usize] = false;
            self.inst_free.push(rec.inst_slot);
            self.active_instances = self.active_instances.saturating_sub(1);
            let pos = self.shadow_caster_pos[rec.inst_slot as usize];
            if pos != u32::MAX {
                let swapped = self.shadow_casters.swap_remove(pos as usize);
                self.shadow_caster_pos[swapped as usize] = u32::MAX;
                if (pos as usize) < self.shadow_casters.len() {
                    let moved = self.shadow_casters[pos as usize];
                    self.shadow_caster_pos[moved as usize] = pos;
                }
                self.pending.get_mut().unwrap().shadow_casters_dirty = true;
            }
            self.pending
                .get_mut()
                .unwrap()
                .inst_updates
                .push((rec.inst_slot, GpuOuterInstance::default()));
            self.release_geom(rec.geom_key);
            if let Some(mat_slot) = rec.mat_slot {
                self.release_material(mat_slot);
            }
        }

        while self.inst_high_water > 0
            && !self.inst_live[(self.inst_high_water - 1) as usize]
        {
            self.inst_high_water -= 1;
        }
    }

    /// Re-sync a live-modified `NifMaterial` (e.g. XEMI day/night emittance or authored PBR swap).
    pub fn refresh_material(&mut self, id: AssetId<NifMaterial>, mat: &NifMaterial) {
        let Some(&slot) = self.mat_by_id.get(&id) else {
            return;
        };
        let Some(existing) = self.mat_slots[slot as usize].as_ref() else {
            return;
        };
        let tree = existing.tree;
        let old_slots = (
            existing.base_slot,
            existing.normal_slot,
            existing.emissive_slot,
            existing.orm_slot,
            existing.depth_slot,
            existing.env_mask_slot,
            existing.env_cube_slot,
        );
        // Acquire new texture refs before releasing old ones so shared textures keep their slot.
        let new_base = self.acquire_opt_tex(mat.base.base_color_texture.as_ref(), TexRole::White);
        let new_normal = self.acquire_opt_tex(mat.base.normal_map_texture.as_ref(), TexRole::Normal);
        let new_emissive = self.acquire_opt_tex(mat.base.emissive_texture.as_ref(), TexRole::Black);
        let new_orm = self.acquire_opt_tex(
            mat.base
                .metallic_roughness_texture
                .as_ref()
                .or(mat.base.occlusion_texture.as_ref()),
            TexRole::White,
        );
        let new_depth = self.acquire_opt_tex(mat.base.depth_map.as_ref(), TexRole::Black);
        let env_mask_handle = (mat.extension.env.x > 0.0 && mat.extension.env.y > 0.5)
            .then_some(mat.extension.env_mask.as_ref())
            .flatten();
        let new_env_mask = self.acquire_opt_tex(env_mask_handle, TexRole::White);
        let env_cube_handle = (mat.extension.env.x > 0.0)
            .then_some(mat.extension.env_cube.as_ref())
            .flatten();
        let new_env_cube = self.acquire_opt_cube(env_cube_handle);

        let (base_slot, normal_slot, emissive_slot, orm_slot, depth_slot, env_mask_slot, env_cube_slot) =
            match (new_base, new_normal, new_emissive, new_orm, new_depth, new_env_mask, new_env_cube) {
                (Ok(b), Ok(n), Ok(e), Ok(o), Ok(d), Ok(em), Ok(ec)) => {
                    if let Some(s) = old_slots.0 { self.release_tex(s); }
                    if let Some(s) = old_slots.1 { self.release_tex(s); }
                    if let Some(s) = old_slots.2 { self.release_tex(s); }
                    if let Some(s) = old_slots.3 { self.release_tex(s); }
                    if let Some(s) = old_slots.4 { self.release_tex(s); }
                    if let Some(s) = old_slots.5 { self.release_tex(s); }
                    if let Some(s) = old_slots.6 { self.release_cube(s); }
                    (b, n, e, o, d, em, ec)
                }
                (b, n, e, o, d, em, ec) => {
                    // Roll back any newly acquired slots on exhaustion; keep old material state.
                    if let Ok(Some(s)) = b { self.release_tex(s); }
                    if let Ok(Some(s)) = n { self.release_tex(s); }
                    if let Ok(Some(s)) = e { self.release_tex(s); }
                    if let Ok(Some(s)) = o { self.release_tex(s); }
                    if let Ok(Some(s)) = d { self.release_tex(s); }
                    if let Ok(Some(s)) = em { self.release_tex(s); }
                    if let Ok(Some(s)) = ec { self.release_cube(s); }
                    return;
                }
            };

        let gpu = pack_gpu_material(
            mat,
            base_slot,
            normal_slot,
            emissive_slot,
            orm_slot,
            depth_slot,
            env_mask_slot,
            env_cube_slot,
            tree,
        );
        let base_tex_id = mat.base.base_color_texture.as_ref().map(Handle::id);
        let normal_tex_id = mat.base.normal_map_texture.as_ref().map(Handle::id);
        if let Some(entry) = self.mat_slots[slot as usize].as_mut() {
            entry.gpu = gpu;
            entry.base_slot = base_slot;
            entry.normal_slot = normal_slot;
            entry.emissive_slot = emissive_slot;
            entry.orm_slot = orm_slot;
            entry.depth_slot = depth_slot;
            entry.env_mask_slot = env_mask_slot;
            entry.env_cube_slot = env_cube_slot;
            entry.base_tex_id = base_tex_id;
            entry.normal_tex_id = normal_tex_id;
        }
        self.pending.get_mut().unwrap().mat_updates.push((slot, gpu, normal_tex_id));
    }

    fn next_grown_capacity(current: u32, needed_extra: u32, max_cap: u32) -> Option<u32> {
        if current >= max_cap {
            return None;
        }
        let target = current.saturating_add(needed_extra);
        let mut next = current.max(1);
        while next < target {
            let doubled = next.saturating_mul(2);
            if doubled >= max_cap {
                next = max_cap;
                break;
            }
            next = doubled;
        }
        if next > current && next <= max_cap {
            Some(next)
        } else {
            None
        }
    }

    fn acquire_geom(
        &mut self,
        key: (AssetId<Mesh>, bool),
        geom: &StaticShapeCpu,
        prepacked: Option<&Arc<PrepackedOuterGeom>>,
        flipped: bool,
    ) -> Result<(u32, u32, u32, Vec3, Vec3), GeomAcquireErr> {
        if let Some(entry) = self.geoms.get_mut(&key) {
            entry.ref_count += 1;
            return Ok((entry.vert_offset, entry.idx_offset, entry.idx_count, entry.local_min, entry.local_max));
        }
        let vert_count = prepacked.map_or(geom.positions.len(), |p| p.verts.len()) as u32;
        let idx_count = prepacked.map_or(geom.indices.len(), |p| p.indices.len()) as u32;
        if vert_count < 3 || idx_count < 3 {
            return Err(GeomAcquireErr::Degenerate);
        }
        if !self.vert_alloc.can_alloc(vert_count) {
            let Some(new_cap) =
                Self::next_grown_capacity(self.vert_alloc.capacity(), vert_count, self.vert_cap_limit)
            else {
                return Err(GeomAcquireErr::VertFull);
            };
            self.vert_alloc.grow(new_cap);
            if !self.vert_alloc.can_alloc(vert_count) {
                return Err(GeomAcquireErr::VertFull);
            }
            self.vert_grows += 1;
            self.pending.get_mut().unwrap().new_vert_capacity = Some(new_cap);
        }
        if !self.idx_alloc.can_alloc(idx_count) {
            let Some(new_cap) =
                Self::next_grown_capacity(self.idx_alloc.capacity(), idx_count, self.idx_cap_limit)
            else {
                return Err(GeomAcquireErr::IdxFull);
            };
            self.idx_alloc.grow(new_cap);
            if !self.idx_alloc.can_alloc(idx_count) {
                return Err(GeomAcquireErr::IdxFull);
            }
            self.idx_grows += 1;
            self.pending.get_mut().unwrap().new_idx_capacity = Some(new_cap);
        }
        let vert_offset = self.vert_alloc.alloc(vert_count).ok_or(GeomAcquireErr::VertFull)?;
        let Some(idx_offset) = self.idx_alloc.alloc(idx_count) else {
            self.vert_alloc.free(vert_offset, vert_count);
            return Err(GeomAcquireErr::IdxFull);
        };

        let (vert_upload, idx_upload, local_min, local_max) = if let Some(packed) = prepacked {
            let idx_upload = if flipped {
                let mut swapped = Vec::with_capacity(packed.indices.len());
                for tri in packed.indices.as_chunks::<3>().0 {
                    swapped.push(tri[0]);
                    swapped.push(tri[2]);
                    swapped.push(tri[1]);
                }
                IdxUpload::Owned(swapped)
            } else {
                IdxUpload::Shared(Arc::clone(packed))
            };
            (
                VertUpload::Shared(Arc::clone(packed)),
                idx_upload,
                packed.local_min,
                packed.local_max,
            )
        } else {
            let (packed_verts, local_min, local_max) = pack_static_shape_vertices_with_bounds(geom);
            let packed_indices = if flipped {
                let mut swapped = Vec::with_capacity(geom.indices.len());
                for tri in geom.indices.as_chunks::<3>().0 {
                    swapped.push(tri[0]);
                    swapped.push(tri[2]);
                    swapped.push(tri[1]);
                }
                swapped
            } else {
                geom.indices.clone()
            };
            (
                VertUpload::Owned(packed_verts),
                IdxUpload::Owned(packed_indices),
                local_min,
                local_max,
            )
        };

        let p = self.pending.get_mut().unwrap();
        p.vert_uploads.push((vert_offset, vert_upload));
        p.idx_uploads.push((idx_offset, idx_upload));
        self.geoms.insert(
            key,
            GeomEntry {
                vert_offset,
                vert_count,
                idx_offset,
                idx_count,
                local_min,
                local_max,
                ref_count: 1,
            },
        );
        Ok((vert_offset, idx_offset, idx_count, local_min, local_max))
    }

    fn release_geom(&mut self, key: (AssetId<Mesh>, bool)) {
        let remove = if let Some(entry) = self.geoms.get_mut(&key) {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            entry.ref_count == 0
        } else {
            false
        };
        if remove {
            if let Some(entry) = self.geoms.remove(&key) {
                self.vert_alloc.free(entry.vert_offset, entry.vert_count);
                self.idx_alloc.free(entry.idx_offset, entry.idx_count);
            }
        }
    }

    fn acquire_opt_tex(
        &mut self,
        handle: Option<&Handle<Image>>,
        role: TexRole,
    ) -> Result<Option<u32>, ()> {
        let Some(h) = handle else {
            return Ok(None);
        };
        let id = h.id();
        if let Some(&slot) = self.tex_by_id.get(&id) {
            if let Some(entry) = self.tex_slots[slot as usize].as_mut() {
                entry.ref_count += 1;
            }
            return Ok(Some(slot));
        }
        let Some(slot) = self.tex_free.pop() else {
            return Err(());
        };
        self.tex_by_id.insert(id, slot);
        self.tex_slots[slot as usize] = Some(TexSlotEntry {
            id,
            _handle: h.clone(),
            ref_count: 1,
        });
        self.pending.get_mut().unwrap().tex_updates.push((slot, Some((id, role))));
        Ok(Some(slot))
    }

    fn release_tex(&mut self, slot: u32) {
        let remove = if let Some(entry) = self.tex_slots.get_mut(slot as usize).and_then(Option::as_mut) {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            entry.ref_count == 0
        } else {
            false
        };
        if remove {
            if let Some(entry) = self.tex_slots[slot as usize].take() {
                self.tex_by_id.remove(&entry.id);
                self.tex_free.push(slot);
                self.pending.get_mut().unwrap().tex_updates.push((slot, None));
            }
        }
    }

    fn acquire_opt_cube(&mut self, handle: Option<&Handle<Image>>) -> Result<Option<u32>, ()> {
        let Some(h) = handle else {
            return Ok(None);
        };
        let id = h.id();
        if let Some(&slot) = self.cube_by_id.get(&id) {
            if let Some(entry) = self.cube_slots[slot as usize].as_mut() {
                entry.ref_count += 1;
            }
            return Ok(Some(slot));
        }
        let Some(slot) = self.cube_free.pop() else {
            return Err(());
        };
        self.cube_by_id.insert(id, slot);
        self.cube_slots[slot as usize] = Some(TexSlotEntry {
            id,
            _handle: h.clone(),
            ref_count: 1,
        });
        self.pending.get_mut().unwrap().cube_updates.push((slot, Some(id)));
        Ok(Some(slot))
    }

    fn release_cube(&mut self, slot: u32) {
        let remove = if let Some(entry) = self.cube_slots.get_mut(slot as usize).and_then(Option::as_mut) {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            entry.ref_count == 0
        } else {
            false
        };
        if remove {
            if let Some(entry) = self.cube_slots[slot as usize].take() {
                self.cube_by_id.remove(&entry.id);
                self.cube_free.push(slot);
                self.pending.get_mut().unwrap().cube_updates.push((slot, None));
            }
        }
    }

    fn acquire_material(
        &mut self,
        handle: &Handle<NifMaterial>,
        mat: &NifMaterial,
        tree: Option<OuterTreeParams>,
    ) -> Result<(u32, bool, bool), MatAcquireErr> {
        let id = handle.id();
        if let Some(&slot) = self.mat_by_id.get(&id) {
            if let Some(entry) = self.mat_slots[slot as usize].as_mut() {
                entry.ref_count += 1;
                let alpha = (entry.gpu.flags & MAT_FLAG_ALPHA_MASK) != 0;
                let dbl = (entry.gpu.flags & MAT_FLAG_DOUBLE_SIDED) != 0;
                return Ok((slot, alpha, dbl));
            }
        }
        let slot = self.mat_free.pop().ok_or(MatAcquireErr::MatFull)?;
        let base_slot = match self.acquire_opt_tex(mat.base.base_color_texture.as_ref(), TexRole::White) {
            Ok(s) => s,
            Err(()) => {
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let normal_slot = match self.acquire_opt_tex(mat.base.normal_map_texture.as_ref(), TexRole::Normal) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let emissive_slot = match self.acquire_opt_tex(mat.base.emissive_texture.as_ref(), TexRole::Black) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                if let Some(s) = normal_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let orm_handle = mat
            .base
            .metallic_roughness_texture
            .as_ref()
            .or(mat.base.occlusion_texture.as_ref());
        let orm_slot = match self.acquire_opt_tex(orm_handle, TexRole::White) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                if let Some(s) = normal_slot { self.release_tex(s); }
                if let Some(s) = emissive_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let depth_slot = match self.acquire_opt_tex(mat.base.depth_map.as_ref(), TexRole::Black) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                if let Some(s) = normal_slot { self.release_tex(s); }
                if let Some(s) = emissive_slot { self.release_tex(s); }
                if let Some(s) = orm_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let env_mask_handle = (mat.extension.env.x > 0.0 && mat.extension.env.y > 0.5)
            .then_some(mat.extension.env_mask.as_ref())
            .flatten();
        let env_mask_slot = match self.acquire_opt_tex(env_mask_handle, TexRole::White) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                if let Some(s) = normal_slot { self.release_tex(s); }
                if let Some(s) = emissive_slot { self.release_tex(s); }
                if let Some(s) = orm_slot { self.release_tex(s); }
                if let Some(s) = depth_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };
        let env_cube_handle = (mat.extension.env.x > 0.0)
            .then_some(mat.extension.env_cube.as_ref())
            .flatten();
        let env_cube_slot = match self.acquire_opt_cube(env_cube_handle) {
            Ok(s) => s,
            Err(()) => {
                if let Some(s) = base_slot { self.release_tex(s); }
                if let Some(s) = normal_slot { self.release_tex(s); }
                if let Some(s) = emissive_slot { self.release_tex(s); }
                if let Some(s) = orm_slot { self.release_tex(s); }
                if let Some(s) = depth_slot { self.release_tex(s); }
                if let Some(s) = env_mask_slot { self.release_tex(s); }
                self.mat_free.push(slot);
                return Err(MatAcquireErr::TexFull);
            }
        };

        let gpu = pack_gpu_material(
            mat,
            base_slot,
            normal_slot,
            emissive_slot,
            orm_slot,
            depth_slot,
            env_mask_slot,
            env_cube_slot,
            tree,
        );
        let base_tex_id = mat.base.base_color_texture.as_ref().map(Handle::id);
        let normal_tex_id = mat.base.normal_map_texture.as_ref().map(Handle::id);
        let alpha = (gpu.flags & MAT_FLAG_ALPHA_MASK) != 0;
        let dbl = (gpu.flags & MAT_FLAG_DOUBLE_SIDED) != 0;
        self.mat_by_id.insert(id, slot);
        self.mat_slots[slot as usize] = Some(MatSlotEntry {
            id,
            _handle: handle.clone(),
            gpu,
            base_slot,
            normal_slot,
            emissive_slot,
            orm_slot,
            depth_slot,
            env_mask_slot,
            env_cube_slot,
            base_tex_id,
            normal_tex_id,
            tree,
            ref_count: 1,
        });
        self.pending.get_mut().unwrap().mat_updates.push((slot, gpu, normal_tex_id));
        Ok((slot, alpha, dbl))
    }

    fn release_material(&mut self, slot: u32) {
        let remove = if let Some(entry) = self.mat_slots.get_mut(slot as usize).and_then(Option::as_mut) {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            entry.ref_count == 0
        } else {
            false
        };
        if remove {
            if let Some(entry) = self.mat_slots[slot as usize].take() {
                self.mat_by_id.remove(&entry.id);
                if let Some(s) = entry.base_slot { self.release_tex(s); }
                if let Some(s) = entry.normal_slot { self.release_tex(s); }
                if let Some(s) = entry.emissive_slot { self.release_tex(s); }
                if let Some(s) = entry.orm_slot { self.release_tex(s); }
                if let Some(s) = entry.depth_slot { self.release_tex(s); }
                if let Some(s) = entry.env_mask_slot { self.release_tex(s); }
                if let Some(s) = entry.env_cube_slot { self.release_cube(s); }
                self.mat_free.push(slot);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pack_gpu_material(
    mat: &NifMaterial,
    base_slot: Option<u32>,
    normal_slot: Option<u32>,
    emissive_slot: Option<u32>,
    orm_slot: Option<u32>,
    depth_slot: Option<u32>,
    env_mask_slot: Option<u32>,
    env_cube_slot: Option<u32>,
    tree: Option<OuterTreeParams>,
) -> GpuOuterMaterial {
    let b = &mat.base;
    let e = &mat.extension;
    let mut flags = 0u32;
    if base_slot.is_some() {
        flags |= MAT_FLAG_HAS_BASE_TEX;
    }
    if normal_slot.is_some() {
        flags |= MAT_FLAG_HAS_NORMAL_TEX;
        if b.flip_normal_map_y {
            flags |= MAT_FLAG_FLIP_NORMAL_Y;
        }
        // In FNV NIF materials, `specular_texture` is the same image as `normal_map_texture`
        // (normal map alpha carries the specular mask).
        if b.specular_texture.is_some() {
            flags |= MAT_FLAG_SPEC_IN_NORMAL_ALPHA;
        }
    }
    if emissive_slot.is_some() {
        flags |= MAT_FLAG_HAS_EMISSIVE_TEX;
    }
    if orm_slot.is_some() {
        flags |= MAT_FLAG_HAS_ORM_TEX;
    }
    if b.unlit {
        flags |= MAT_FLAG_UNLIT;
    }
    let alpha_cutoff = match b.alpha_mode {
        AlphaMode::Mask(c) => {
            flags |= MAT_FLAG_ALPHA_MASK;
            c
        }
        _ => 0.5,
    };
    if b.double_sided || b.cull_mode.is_none() {
        flags |= MAT_FLAG_DOUBLE_SIDED;
    }
    if e.emissive_rule.w > 0.5 {
        flags |= MAT_FLAG_AUTHORED;
    }
    if e.emissive_rule.x > 0.5 {
        flags |= MAT_FLAG_EMISSIVE_BYPASS;
    }
    if e.emissive_rule.z > 0.5 {
        flags |= MAT_FLAG_UNLIT_VERTEX_DISPLAY;
    }
    if e.emissive_rule.y > 0.0 {
        flags |= MAT_FLAG_EMISSIVE_PLAIN;
    }
    if b.fog_enabled {
        flags |= MAT_FLAG_FOG_ENABLED;
    }
    if e.decal {
        flags |= MAT_FLAG_DECAL;
    }
    if depth_slot.is_some() && b.parallax_depth_scale > 0.0 {
        flags |= MAT_FLAG_HAS_DEPTH_TEX;
    }
    if env_cube_slot.is_some() && e.env.x > 0.0 {
        flags |= MAT_FLAG_HAS_ENV_CUBE;
        if env_mask_slot.is_some() {
            flags |= MAT_FLAG_HAS_ENV_MASK;
        }
    }
    if b.uv_transform != Affine2::IDENTITY {
        flags |= MAT_FLAG_UV_XFORM;
    }

    let bc = b.base_color.to_linear();
    let em = b.emissive;
    let m = b.uv_transform.matrix2;
    let t = b.uv_transform.translation;
    let (env_params, env_how) = if let Some(tp) = tree {
        flags |= if tp.is_leaves {
            MAT_FLAG_TREE_LEAVES
        } else {
            MAT_FLAG_TREE_BARK
        };
        (tp.motion, tp.crown)
    } else {
        (e.env.to_array(), e.env_how.to_array())
    };
    GpuOuterMaterial {
        base_tex_idx: base_slot.unwrap_or(TEX_SLOT_WHITE),
        normal_tex_idx: normal_slot.unwrap_or(TEX_SLOT_FLAT_NORMAL),
        emissive_tex_idx: emissive_slot.unwrap_or(TEX_SLOT_BLACK),
        orm_tex_idx: orm_slot.unwrap_or(TEX_SLOT_WHITE),
        flags,
        metal_gain: e.metal_gain,
        emissive_exposure_weight: b.emissive_exposure_weight,
        depth_tex_idx: depth_slot.unwrap_or(TEX_SLOT_BLACK),
        base_color: [bc.red, bc.green, bc.blue, bc.alpha],
        emissive: [em.red, em.green, em.blue, em.alpha],
        pbr_params: [
            b.perceptual_roughness,
            b.metallic,
            b.reflectance,
            alpha_cutoff,
        ],
        uv_xform_0: [m.x_axis.x, m.x_axis.y, m.y_axis.x, m.y_axis.y],
        uv_xform_1: [
            t.x,
            t.y,
            b.parallax_depth_scale,
            b.max_parallax_layer_count.clamp(4.0, 32.0),
        ],
        env_params,
        env_how,
        env_mask_tex_idx: env_mask_slot.unwrap_or(TEX_SLOT_WHITE),
        env_cube_idx: env_cube_slot.unwrap_or(CUBE_SLOT_BLACK),
        _pad0: if tree.is_some() {
            0
        } else if e.world_mat_class < -0.5 {
            6
        } else {
            e.world_mat_class.clamp(0.0, 5.0).round() as u32
        },
        _pad1: 0,
    }
}

fn is_two_component_normal_format(fmt: TextureFormat) -> bool {
    matches!(
        fmt,
        TextureFormat::Rg8Unorm
            | TextureFormat::Rg16Unorm
            | TextureFormat::Bc5RgUnorm
            | TextureFormat::EacRg11Unorm
    )
}

// ---------------------------------------------------------------------------
// Main-world sync systems
// ---------------------------------------------------------------------------

fn sync_outer_world_caps(
    caps: Res<GpuOffloadCaps>,
    mut state: ResMut<OuterWorldGpuState>,
    mut synced: Local<bool>,
) {
    if !*synced {
        let effective = if caps.detected {
            Some(*caps)
        } else {
            crate::gpu_offload_caps::detected()
        };
        if let Some(c) = effective {
            *synced = true;
            state.configure_from_caps(&c);
        }
    }
}

fn sync_modified_outer_materials(
    mut events: MessageReader<AssetEvent<NifMaterial>>,
    materials: Res<Assets<NifMaterial>>,
    mut state: ResMut<OuterWorldGpuState>,
) {
    if !state.enabled() {
        events.clear();
        return;
    }
    for ev in events.read() {
        if let AssetEvent::Modified { id } = ev {
            if let Some(mat) = materials.get(*id) {
                state.refresh_material(*id, mat);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Render-world resources, extraction, and Phase 3 public buffer API
// ---------------------------------------------------------------------------

/// Extracted marker placed on world 3D cameras that draw outer-world geometry.
#[derive(Component, Clone, Copy, Debug)]
pub struct OuterWorldView {
    /// True for the primary `FlyCam` player camera (eligible for previous-frame Hi-Z).
    pub is_primary: bool,
    /// Bitmask of visible seamless-door place slots (`bit 0` = Slot A / layer 0, `bit 1` = Slot B /
    /// layer 5, `bit 2` = Slot C / layer 27). `0` matches all slots.
    pub slot_mask: u32,
}

fn view_place_slot_mask(layers: Option<&bevy::camera::visibility::RenderLayers>) -> u32 {
    let Some(l) = layers else {
        return 1u32;
    };
    let mut mask = 0u32;
    if l.intersects(&bevy::camera::visibility::RenderLayers::layer(0)) {
        mask |= 1u32 << 0;
    }
    if l.intersects(&bevy::camera::visibility::RenderLayers::layer(5)) {
        mask |= 1u32 << 1;
    }
    if l.intersects(&bevy::camera::visibility::RenderLayers::layer(27)) {
        mask |= 1u32 << 2;
    }
    if mask == 0 { 1u32 } else { mask }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OuterTerrainBlendKey {
    revision: u64,
    coverage: u32,
    controls_bits: [u32; 4],
    widths_bits: [u32; 4],
    sub: u8,
}

#[derive(Clone)]
struct ExtractedOuterTerrainBlend {
    key: OuterTerrainBlendKey,
    uniform: OuterTerrainBlendUniform,
    colour: AssetId<Image>,
    height: AssetId<Image>,
    palette_images: Vec<Option<AssetId<Image>>>,
    palette_samplers: Vec<Option<AssetId<Image>>>,
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedOuterWorldGpu {
    enabled: bool,
    instance_high_water: u32,
    active_instances: usize,
    active_cells: usize,
    new_vert_capacity: Option<u32>,
    new_idx_capacity: Option<u32>,
    vert_uploads: Vec<(u32, VertUpload)>,
    idx_uploads: Vec<(u32, IdxUpload)>,
    tex_updates: Vec<TextureSlotUpdate>,
    cube_updates: Vec<(u32, Option<AssetId<Image>>)>,
    mat_updates: Vec<(u32, GpuOuterMaterial, Option<AssetId<Image>>)>,
    inst_updates: Vec<(u32, GpuOuterInstance)>,
    cell_updates: Vec<(u32, GpuOuterCell)>,
    shadow_casters_upload: Option<Vec<u32>>,
    wind_vec: [f32; 4],
    wind_time: f32,
    wind_delta: f32,
    wind_frame: u32,
    terrain_blend: Option<ExtractedOuterTerrainBlend>,
}

/// Persistent render-world GPU buffers and bindless texture heap for static outer-world
/// geometry.
///
/// Public read-only getters expose the mega-buffer, instance/material/cell SSBOs, and
/// bindless texture bind group so Phase 3 (GPU-culled static shadow passes) can reuse
/// them directly without duplicating any geometry or texture data.
/// Phase 4: Shared GPU Mip-Feedback snapshot transferred asynchronously from the render world
/// (every `MIP_FEEDBACK_CADENCE` primary frames) to main-world `texture_streaming.rs`.
#[derive(Default)]
pub struct OuterMipFeedbackData {
    /// Latest GPU-measured max required texture side (in texels) per visible `AssetId<Image>`.
    pub demands: HashMap<AssetId<Image>, f32>,
    pub generation: u64,
    pub last_nonzero_slots: usize,
    pub readbacks_completed: u64,
}

#[derive(Resource, Clone, Default)]
pub struct OuterMipFeedbackBridge(pub Arc<Mutex<OuterMipFeedbackData>>);

const MIP_FEEDBACK_CADENCE: u64 = 8;

enum ReadbackSlotState {
    Idle,
    CopiedPendingMap,
    Mapping(Arc<AtomicU8>),
}

struct MipFeedbackReadbackState {
    slots: [ReadbackSlotState; 2],
    next_write: usize,
    last_copy_tick: u64,
}

impl Default for MipFeedbackReadbackState {
    fn default() -> Self {
        Self {
            slots: [ReadbackSlotState::Idle, ReadbackSlotState::Idle],
            next_write: 0,
            last_copy_tick: 0,
        }
    }
}

#[derive(Default)]
struct OuterCullFrameState {
    prev_primary_cam: Option<(Mat4, Vec3, Vec3, u64)>,
    primary_tick: u64,
    last_culled_view: Option<Entity>,
    cull_bg_ro_primary: Option<(TextureViewId, BindGroup)>,
    cull_bg_ro_secondary: Option<(TextureViewId, BindGroup)>,
}

#[derive(Resource)]
pub struct OuterWorldGpuBuffers {
    vertex_buffer: Buffer,
    vertex_capacity: u32,
    index_buffer: Buffer,
    index_capacity: u32,
    instance_buffer: Buffer,
    material_buffer: Buffer,
    cell_buffer: Buffer,
    shadow_caster_indices_buffer: Buffer,
    indirect_args_buffer: Buffer,
    bucket_counts_buffer: Buffer,
    compacted_draws_buffer: Buffer,
    cull_uniform_primary: Buffer,
    cull_uniform_secondary: Buffer,
    cull_bg_rw: BindGroup,
    cull_state: Mutex<OuterCullFrameState>,
    dummy_hiz_view: TextureView,

    fallback_white_view: TextureView,
    fallback_normal_view: TextureView,
    fallback_black_view: TextureView,
    fallback_black_cube_view: TextureView,
    texture_sampler: Sampler,
    bindless_capacity: u32,
    partial_bindless: bool,

    /// Global SpeedTree wind uniform buffer bound at `@group(2) @binding(6)`.
    tree_wind_buffer: Buffer,
    tree_wind: OuterTreeWindUniform,

    /// Dedicated mesh-terrain-blend `@group(3)` uniform buffer and cached bind group.
    blend_uniform_buffer: Buffer,
    blend_uniform: OuterTerrainBlendUniform,
    blend_bind_group_layout: BindGroupLayoutDescriptor,
    blend_bind_group: Option<BindGroup>,
    blend_state_key: Option<OuterTerrainBlendKey>,
    blend_view_ids: Vec<Option<TextureViewId>>,
    blend_active_sub: u8,

    /// Slot table mapping bindless slot -> `(ImageId, TexRole)`.
    slot_images: Vec<Option<(AssetId<Image>, TexRole)>>,
    /// Live `TextureViewId` currently bound in `draw_bind_group` per 2D slot, so texture
    /// streaming promotions/demotions swap bindless descriptors in-place and immediately drop
    /// old `VkImage` views.
    slot_view_ids: Vec<Option<TextureViewId>>,
    /// Slots whose `GpuImage` was not ready yet in `RenderAssets<GpuImage>`.
    pending_tex_slots: Vec<u32>,
    /// Slot table mapping bindless cubemap slot -> `ImageId`.
    slot_cubes: Vec<Option<AssetId<Image>>>,
    /// Live `TextureViewId` currently bound in `draw_bind_group` per cubemap slot.
    slot_cube_view_ids: Vec<Option<TextureViewId>>,
    /// Cubemap slots whose `GpuImage` was not ready yet in `RenderAssets<GpuImage>`.
    pending_cube_slots: Vec<u32>,
    /// Materials waiting for their normal map's `GpuImage` to check `TWO_COMPONENT_NORMAL_MAP`.
    pending_normal_mats: Vec<(u32, GpuOuterMaterial, AssetId<Image>)>,

    /// Phase 4 GPU Mip-Feedback atomic SSBO (`bindless_capacity * 4` bytes) + double-buffered
    /// non-blocking `MAP_READ` readback buffers.
    mip_feedback_enabled: bool,
    mip_feedback_bytes: u64,
    mip_feedback_gpu: Buffer,
    mip_feedback_readback: [Buffer; 2],
    mip_feedback_state: Mutex<MipFeedbackReadbackState>,

    draw_bind_group_layout: BindGroupLayoutDescriptor,
    draw_bind_group: Option<BindGroup>,
    draw_bg_dirty: bool,
    instance_high_water: u32,
    active_instances: usize,
    shadow_caster_count: u32,
}

/// Public read-only GPU buffer API shared with Phase 3 (static GPU shadow passes).
#[allow(dead_code)]
impl OuterWorldGpuBuffers {
    /// Persistent 32-byte packed vertex mega-buffer (`VERTEX | COPY_DST`).
    #[inline]
    pub fn vertex_buffer(&self) -> &Buffer {
        &self.vertex_buffer
    }

    /// Persistent `u32` index mega-buffer (`INDEX | COPY_DST`).
    #[inline]
    pub fn index_buffer(&self) -> &Buffer {
        &self.index_buffer
    }

    /// Persistent `GpuOuterInstance` SSBO (`STORAGE | COPY_DST`).
    #[inline]
    pub fn instance_buffer(&self) -> &Buffer {
        &self.instance_buffer
    }

    /// Persistent `GpuOuterMaterial` SSBO (`STORAGE | COPY_DST`).
    #[inline]
    pub fn material_buffer(&self) -> &Buffer {
        &self.material_buffer
    }

    /// Persistent `GpuOuterCell` SSBO (`STORAGE | COPY_DST`).
    #[inline]
    pub fn cell_buffer(&self) -> &Buffer {
        &self.cell_buffer
    }

    /// Compact `u32` SSBO listing only active `INST_FLAG_CAST_SHADOW` instance slots.
    #[inline]
    pub fn shadow_caster_indices_buffer(&self) -> &Buffer {
        &self.shadow_caster_indices_buffer
    }

    /// Number of valid entries in [`Self::shadow_caster_indices_buffer`].
    #[inline]
    pub fn shadow_caster_count(&self) -> u32 {
        self.shadow_caster_count
    }

    /// Current `@group(2)` bind group (instances, materials, compacted_draws, sampler, bindless textures).
    #[inline]
    pub fn draw_bind_group(&self) -> Option<&BindGroup> {
        self.draw_bind_group.as_ref()
    }

    /// `@group(2)` bind group layout descriptor shared by prepass, main pass, and Phase 3 shadows.
    #[inline]
    pub fn draw_bind_group_layout(&self) -> &BindGroupLayoutDescriptor {
        &self.draw_bind_group_layout
    }

    /// Anisotropic repeat filtering sampler matching `NifMaterial`.
    #[inline]
    pub fn texture_sampler(&self) -> &Sampler {
        &self.texture_sampler
    }

    /// Runtime bindless texture array capacity (elements in `outer_textures`).
    #[inline]
    pub fn bindless_texture_capacity(&self) -> u32 {
        self.bindless_capacity
    }

    /// Current exclusive upper bound of live instance slots (`0..instance_high_water`).
    #[inline]
    pub fn instance_high_water(&self) -> u32 {
        self.instance_high_water
    }

    /// True once buffers and `@group(2)` bindless bind group are ready and at least one instance is live.
    #[inline]
    pub fn is_ready(&self) -> bool {
        self.draw_bind_group.is_some() && self.instance_high_water > 0 && self.active_instances > 0
    }

    #[inline]
    fn blend_bind_group(&self) -> Option<&BindGroup> {
        self.blend_bind_group.as_ref()
    }

    #[inline]
    fn blend_active_sub(&self) -> u8 {
        if self.blend_bind_group.is_some() {
            self.blend_active_sub
        } else {
            0
        }
    }

    /// Hardware vertex buffer layout matching `GpuOuterVertex` (32 bytes/vert).
    pub fn vertex_buffer_layout() -> VertexBufferLayout {
        VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuOuterVertex>() as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                VertexAttribute {
                    format: VertexFormat::Uint32,
                    offset: 12,
                    shader_location: 1,
                },
                VertexAttribute {
                    format: VertexFormat::Uint32,
                    offset: 16,
                    shader_location: 2,
                },
                VertexAttribute {
                    format: VertexFormat::Uint32,
                    offset: 20,
                    shader_location: 3,
                },
                VertexAttribute {
                    format: VertexFormat::Uint32,
                    offset: 24,
                    shader_location: 4,
                },
                VertexAttribute {
                    format: VertexFormat::Uint32,
                    offset: 28,
                    shader_location: 5,
                },
            ],
        }
    }
}

fn create_solid_1x1_view(
    device: &RenderDevice,
    queue: &RenderQueue,
    label: &str,
    format: TextureFormat,
    rgba: [u8; 4],
) -> TextureView {
    let tex = device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        &rgba,
        bevy::render::render_resource::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&TextureViewDescriptor::default())
}

// ---------------------------------------------------------------------------
// Pipelines: Compute Cull + Prepass + Main Opaque/AlphaMask
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct OuterWorldCullPipeline {
    layout_ro: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
}

#[derive(Resource)]
struct OuterWorldMainPipeline {
    mesh_pipeline: MeshPipeline,
    draw_layout: BindGroupLayoutDescriptor,
    blend_layout: BindGroupLayoutDescriptor,
}

#[derive(Resource)]
struct OuterWorldPrepassPipeline {
    prepass_pipeline: PrepassPipeline,
    draw_layout: BindGroupLayoutDescriptor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct OuterMainPipelineKey {
    view_key: MeshPipelineKey,
    bucket: u8,
    invert_culling: bool,
    physical_pbr: bool,
    hdr_output: bool,
    reflect_enabled: bool,
    target_format: TextureFormat,
    /// `0` = mesh-terrain-blend off, `1..=4` = active `HeightLayout::sub()`.
    mesh_terrain_blend_sub: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct OuterPrepassPipelineKey {
    msaa_samples: u32,
    normal_prepass: bool,
    motion_vector_prepass: bool,
    bucket: u8,
    invert_culling: bool,
}

impl SpecializedRenderPipeline for OuterWorldMainPipeline {
    type Key = OuterMainPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let vk = key.view_key;
        let is_alpha_or_dither = key.bucket >= 2;
        let is_two_sided = (key.bucket & 1) != 0;

        let mut shader_defs: Vec<ShaderDefVal> = Vec::new();
        if is_alpha_or_dither {
            shader_defs.push("OUTER_ALPHA_OR_DITHER".into());
            shader_defs.push("MAY_DISCARD".into());
        }
        if key.physical_pbr {
            shader_defs.push("NVF_PHYSICAL_PBR".into());
            shader_defs.push("NVF_PBR_METAL".into());
            shader_defs.push("NVF_CANOPY".into());
        }
        if key.reflect_enabled {
            shader_defs.push("NVF_PBR_REFLECT".into());
            if !key.physical_pbr {
                shader_defs.push("NVF_PBR_METAL".into());
            }
        }
        if key.hdr_output {
            shader_defs.push("NVF_HDR".into());
        }

        let view_layout = self.mesh_pipeline.get_view_layout(vk.into());
        // Derive `bevy_pbr` compile-time feature defs directly from the view bind-group layout
        // entries so our shader matches `@group(0)` / `@group(1)` byte-for-byte regardless of
        // crate feature boundaries.
        let has_binding = |b: u32| view_layout.main_layout.entries.iter().any(|e| e.binding == b);
        if has_binding(34) {
            shader_defs.push("BLUE_NOISE_TEXTURE".into());
        }
        if has_binding(37) {
            shader_defs.push("DFG_LUT".into());
        }
        if has_binding(35) {
            shader_defs.push("AREA_LIGHT_LUTS".into());
        }
        if has_binding(4) {
            shader_defs.push("PCSS_SAMPLERS_AVAILABLE".into());
        }

        if vk.msaa_samples() > 1 {
            shader_defs.push("MULTISAMPLED".into());
        }
        if vk.contains(MeshPipelineKey::CONTACT_SHADOWS) {
            shader_defs.push("CONTACT_SHADOWS".into());
        }
        if vk.contains(MeshPipelineKey::OIT_ENABLED) {
            shader_defs.push("OIT_ENABLED".into());
        }
        if vk.contains(MeshPipelineKey::NORMAL_PREPASS) {
            shader_defs.push("NORMAL_PREPASS".into());
            if vk.msaa_samples() == 1 {
                shader_defs.push("LOAD_PREPASS_NORMALS".into());
            }
        }
        if vk.contains(MeshPipelineKey::DEPTH_PREPASS) {
            shader_defs.push("DEPTH_PREPASS".into());
        }
        if vk.contains(MeshPipelineKey::SCREEN_SPACE_AMBIENT_OCCLUSION) {
            shader_defs.push("SCREEN_SPACE_AMBIENT_OCCLUSION".into());
        }
        if vk.contains(MeshPipelineKey::MOTION_VECTOR_PREPASS) {
            shader_defs.push("MOTION_VECTOR_PREPASS".into());
        }
        if vk.contains(MeshPipelineKey::DEFERRED_PREPASS) {
            shader_defs.push("DEFERRED_PREPASS".into());
        }

        let proj = vk.intersection(MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS);
        if proj == MeshPipelineKey::VIEW_PROJECTION_NONSTANDARD {
            shader_defs.push("VIEW_PROJECTION_NONSTANDARD".into());
        } else if proj == MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE {
            shader_defs.push("VIEW_PROJECTION_PERSPECTIVE".into());
        } else if proj == MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC {
            shader_defs.push("VIEW_PROJECTION_ORTHOGRAPHIC".into());
        }

        if vk.contains(MeshPipelineKey::TONEMAP_IN_SHADER) {
            shader_defs.push("TONEMAP_IN_SHADER".into());
            shader_defs.push(ShaderDefVal::UInt(
                "TONEMAPPING_LUT_TEXTURE_BINDING_INDEX".into(),
                TONEMAPPING_LUT_TEXTURE_BINDING_INDEX,
            ));
            shader_defs.push(ShaderDefVal::UInt(
                "TONEMAPPING_LUT_SAMPLER_BINDING_INDEX".into(),
                TONEMAPPING_LUT_SAMPLER_BINDING_INDEX,
            ));
            let method = vk.intersection(MeshPipelineKey::TONEMAP_METHOD_RESERVED_BITS);
            if method == MeshPipelineKey::TONEMAP_METHOD_LINEAR {
                shader_defs.push("TONEMAP_METHOD_LINEAR".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_REINHARD {
                shader_defs.push("TONEMAP_METHOD_REINHARD".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_REINHARD_LUMINANCE {
                shader_defs.push("TONEMAP_METHOD_REINHARD_LUMINANCE".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_ACES_FITTED {
                shader_defs.push("TONEMAP_METHOD_ACES_FITTED".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_AGX {
                shader_defs.push("TONEMAP_METHOD_AGX".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_SOMEWHAT_BORING_DISPLAY_TRANSFORM {
                shader_defs.push("TONEMAP_METHOD_SOMEWHAT_BORING_DISPLAY_TRANSFORM".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_BLENDER_FILMIC {
                shader_defs.push("TONEMAP_METHOD_BLENDER_FILMIC".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_TONY_MC_MAPFACE {
                shader_defs.push("TONEMAP_METHOD_TONY_MC_MAPFACE".into());
            } else if method == MeshPipelineKey::TONEMAP_METHOD_PBR_NEUTRAL {
                shader_defs.push("TONEMAP_METHOD_PBR_NEUTRAL".into());
            }
            if vk.contains(MeshPipelineKey::DEBAND_DITHER) {
                shader_defs.push("DEBAND_DITHER".into());
            }
        }

        if vk.contains(MeshPipelineKey::ENVIRONMENT_MAP) {
            shader_defs.push("ENVIRONMENT_MAP".into());
        }
        if vk.contains(MeshPipelineKey::IRRADIANCE_VOLUME) && IRRADIANCE_VOLUMES_ARE_USABLE {
            shader_defs.push("IRRADIANCE_VOLUME".into());
        }
        if vk.contains(MeshPipelineKey::TEMPORAL_JITTER) {
            shader_defs.push("TEMPORAL_JITTER".into());
        }
        let shadow_filter = vk.intersection(MeshPipelineKey::SHADOW_FILTER_METHOD_RESERVED_BITS);
        if shadow_filter == MeshPipelineKey::SHADOW_FILTER_METHOD_HARDWARE_2X2 {
            shader_defs.push("SHADOW_FILTER_METHOD_HARDWARE_2X2".into());
        } else if shadow_filter == MeshPipelineKey::SHADOW_FILTER_METHOD_GAUSSIAN {
            shader_defs.push("SHADOW_FILTER_METHOD_GAUSSIAN".into());
        } else if shadow_filter == MeshPipelineKey::SHADOW_FILTER_METHOD_TEMPORAL {
            shader_defs.push("SHADOW_FILTER_METHOD_TEMPORAL".into());
        }
        if vk.contains(MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE) {
            shader_defs.push("VIEW_TRANSMISSION_TEXTURE".into());
        }
        let blur_quality =
            vk.intersection(MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_RESERVED_BITS);
        shader_defs.push(ShaderDefVal::Int(
            "SCREEN_SPACE_SPECULAR_TRANSMISSION_BLUR_TAPS".into(),
            match blur_quality {
                MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_LOW => 4,
                MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_MEDIUM => 8,
                MeshPipelineKey::SCREEN_SPACE_SPECULAR_TRANSMISSION_HIGH => 16,
                _ => 32,
            },
        ));
        if vk.contains(MeshPipelineKey::DISTANCE_FOG) {
            shader_defs.push("DISTANCE_FOG".into());
        }
        if vk.contains(MeshPipelineKey::ATMOSPHERE) {
            shader_defs.push("ATMOSPHERE".into());
        }
        if vk.contains(MeshPipelineKey::NVF_SUN_VISIBILITY) {
            shader_defs.push("NVF_SUN_VISIBILITY".into());
            if vk.contains(MeshPipelineKey::NVF_CLOUD_VISIBILITY) {
                shader_defs.push("NVF_CLOUD_VISIBILITY".into());
            }
            if vk.contains(MeshPipelineKey::NVF_TERRAIN_VISIBILITY) {
                shader_defs.push("NVF_TERRAIN_VISIBILITY".into());
            }
            if vk.contains(MeshPipelineKey::NVF_CLOUD_VOLUME_VISIBILITY) {
                shader_defs.push("NVF_CLOUD_VOLUME".into());
            }
        }
        if vk.contains(MeshPipelineKey::NVF_AMBIENT_OCCLUSION) {
            shader_defs.push("NVF_AMBIENT_OCCLUSION".into());
        }
        if vk.contains(MeshPipelineKey::NVF_RTGI_VOLUME) {
            shader_defs.push("NVF_RTGI_VOLUME".into());
        }
        if vk.contains(MeshPipelineKey::NVF_RT_EFFECTS) {
            shader_defs.push("NVF_RT_EFFECTS".into());
        }
        if vk.contains(MeshPipelineKey::NVF_SKIN_ALBEDO) {
            shader_defs.push("NVF_SKIN_ALBEDO".into());
        }
        if vk.contains(MeshPipelineKey::NVF_AERIAL_LUT) {
            shader_defs.push("NVF_AERIAL_LUT".into());
        }
        if vk.contains(MeshPipelineKey::NVF_BEND_SHADOWS) {
            shader_defs.push("NVF_BEND_SHADOWS".into());
        }
        if vk.contains(MeshPipelineKey::NVF_SKYLIGHTING) {
            shader_defs.push("NVF_SKYLIGHTING".into());
        }
        if self.mesh_pipeline.binding_arrays_are_usable {
            shader_defs.push("MULTIPLE_LIGHT_PROBES_IN_ARRAY".into());
            shader_defs.push("MULTIPLE_LIGHTMAPS_IN_ARRAY".into());
        }
        if IRRADIANCE_VOLUMES_ARE_USABLE {
            shader_defs.push("IRRADIANCE_VOLUMES_ARE_USABLE".into());
        }
        if self.mesh_pipeline.clustered_decals_are_usable {
            shader_defs.push("CLUSTERED_DECALS_ARE_USABLE".into());
        }

        let has_depth_prepass = vk.contains(MeshPipelineKey::DEPTH_PREPASS);
        let (depth_write_enabled, depth_compare) = if has_depth_prepass {
            (false, CompareFunction::Equal)
        } else {
            (true, CompareFunction::GreaterEqual)
        };
        let cull_mode = if is_two_sided {
            None
        } else if key.invert_culling {
            Some(Face::Front)
        } else {
            Some(Face::Back)
        };

        let mut fragment_defs = shader_defs.clone();
        fragment_defs.push("NVF_CROWN_SHADOW".into());
        let mut layout = vec![
            view_layout.main_layout.clone(),
            view_layout.binding_array_layout.clone(),
            self.draw_layout.clone(),
        ];
        if key.mesh_terrain_blend_sub > 0 {
            let height_layout = nvf_assets::nif_surface_blend::HeightLayout::new(
                key.mesh_terrain_blend_sub as usize,
            );
            fragment_defs.push("MESH_TERRAIN_BLEND".into());
            fragment_defs.push("OUTER_TERRAIN_BLEND".into());
            fragment_defs.push("BINDLESS".into());
            fragment_defs.extend(nvf_assets::nif_surface_blend::blend_shader_defs(height_layout));
            layout.push(self.blend_layout.clone());
        }
        let mut targets = vec![Some(ColorTargetState {
            format: key.target_format,
            blend: None,
            write_mask: ColorWrites::ALL,
        })];
        bevy::pbr::nvf_surface_buffer_fragment(vk, &mut fragment_defs, &mut targets);

        RenderPipelineDescriptor {
            label: Some(format!("nvf_outer_world_main_b{}", key.bucket).into()),
            layout,
            vertex: VertexState {
                shader: OUTER_WORLD_DRAW_SHADER,
                shader_defs,
                entry_point: Some("vertex".into()),
                buffers: vec![OuterWorldGpuBuffers::vertex_buffer_layout()],
                constants: default(),
            },
            fragment: Some(FragmentState {
                shader: OUTER_WORLD_DRAW_SHADER,
                shader_defs: fragment_defs,
                entry_point: Some("fragment".into()),
                targets,
                constants: default(),
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: FrontFace::Ccw,
                cull_mode,
                unclipped_depth: false,
                ..default()
            },
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(depth_write_enabled),
                depth_compare: Some(depth_compare),
                stencil: StencilState {
                    front: StencilFaceState::IGNORE,
                    back: StencilFaceState::IGNORE,
                    read_mask: 0,
                    write_mask: 0,
                },
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: vk.msaa_samples(),
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            ..default()
        }
    }
}

impl SpecializedRenderPipeline for OuterWorldPrepassPipeline {
    type Key = OuterPrepassPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let is_alpha_or_dither = key.bucket >= 2;
        let is_two_sided = (key.bucket & 1) != 0;

        let mut shader_defs: Vec<ShaderDefVal> = vec!["PREPASS_PIPELINE".into()];
        if key.normal_prepass {
            shader_defs.push("NORMAL_PREPASS".into());
        }
        if key.motion_vector_prepass {
            shader_defs.push("MOTION_VECTOR_PREPASS".into());
        }
        if is_alpha_or_dither {
            shader_defs.push("OUTER_ALPHA_OR_DITHER".into());
        }

        let view_layout = if key.motion_vector_prepass {
            self.prepass_pipeline.view_layout_motion_vectors.clone()
        } else {
            self.prepass_pipeline.view_layout_no_motion_vectors.clone()
        };

        let mut targets: Vec<Option<ColorTargetState>> = Vec::new();
        if key.normal_prepass || key.motion_vector_prepass {
            targets.push(key.normal_prepass.then_some(ColorTargetState {
                format: NORMAL_PREPASS_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            }));
            targets.push(key.motion_vector_prepass.then_some(ColorTargetState {
                format: MOTION_VECTOR_PREPASS_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            }));
            // Pad slots 2 & 3 with `None` to match `prepass/node.rs`'s 4-attachment descriptor.
            targets.push(None);
            targets.push(None);
        }

        let needs_fragment = key.normal_prepass || key.motion_vector_prepass || is_alpha_or_dither;
        let fragment = needs_fragment.then(|| FragmentState {
            shader: OUTER_WORLD_DRAW_SHADER,
            shader_defs: shader_defs.clone(),
            entry_point: Some("fragment".into()),
            targets,
            constants: default(),
        });

        let cull_mode = if is_two_sided {
            None
        } else if key.invert_culling {
            Some(Face::Front)
        } else {
            Some(Face::Back)
        };

        RenderPipelineDescriptor {
            label: Some(format!("nvf_outer_world_prepass_b{}", key.bucket).into()),
            layout: vec![
                view_layout,
                self.prepass_pipeline.empty_layout.clone(),
                self.draw_layout.clone(),
            ],
            vertex: VertexState {
                shader: OUTER_WORLD_DRAW_SHADER,
                shader_defs,
                entry_point: Some("vertex".into()),
                buffers: vec![OuterWorldGpuBuffers::vertex_buffer_layout()],
                constants: default(),
            },
            fragment,
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: FrontFace::Ccw,
                cull_mode,
                unclipped_depth: false,
                ..default()
            },
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: StencilState {
                    front: StencilFaceState::IGNORE,
                    back: StencilFaceState::IGNORE,
                    read_mask: 0,
                    write_mask: 0,
                },
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: key.msaa_samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            ..default()
        }
    }
}

/// Cached specialized pipeline IDs attached per `OuterWorldView` in `RenderSystems::Prepare`.
#[derive(Component)]
struct OuterWorldViewPipelines {
    main_buckets: [CachedRenderPipelineId; OUTER_BUCKET_COUNT],
    prepass_buckets: Option<[CachedRenderPipelineId; OUTER_BUCKET_COUNT]>,
    blend_active: bool,
}

// ---------------------------------------------------------------------------
// Render-world initialization, extraction, preparation, and draw systems
// ---------------------------------------------------------------------------

pub(crate) fn init_outer_world_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    mesh_pipeline: Res<MeshPipeline>,
    prepass_pipeline: Res<PrepassPipeline>,
) {
    let env = GpuOffloadEnv::from_process_env();
    let caps = GpuOffloadCaps::from_device_info(device.features(), &device.limits(), env);
    if !caps.outer_world_gpu_enabled {
        info!("outer_world_gpu: disabled (outer_world_gpu_enabled=false); using CPU static_batch fallback");
        return;
    }

    let bindless_capacity = OuterWorldGpuState::compute_bindless_capacity(&caps);

    let vertex_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_vertices"),
        size: MAX_MEGA_VERTS as u64 * std::mem::size_of::<GpuOuterVertex>() as u64,
        usage: BufferUsages::VERTEX | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let index_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_indices"),
        size: MAX_MEGA_INDICES as u64 * 4,
        usage: BufferUsages::INDEX | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instance_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_instances"),
        size: MAX_OUTER_INSTANCES as u64 * std::mem::size_of::<GpuOuterInstance>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let material_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_materials"),
        size: MAX_OUTER_MATERIALS as u64 * std::mem::size_of::<GpuOuterMaterial>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cell_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_cells"),
        size: MAX_OUTER_CELLS as u64 * std::mem::size_of::<GpuOuterCell>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let shadow_caster_indices_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_shadow_caster_indices"),
        size: MAX_OUTER_INSTANCES as u64 * std::mem::size_of::<u32>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let total_draws = OUTER_BUCKET_COUNT as u64 * MAX_DRAWS_PER_BUCKET as u64;
    let indirect_args_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_indirect_args"),
        size: total_draws * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bucket_counts_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_bucket_counts"),
        size: (OUTER_BUCKET_COUNT * 4) as u64,
        usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let compacted_draws_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_compacted_draws"),
        size: total_draws * std::mem::size_of::<GpuCompactedDraw>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cull_uniform_primary = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_cull_uniform_primary"),
        size: std::mem::size_of::<OuterCullUniforms>() as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cull_uniform_secondary = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_cull_uniform_secondary"),
        size: std::mem::size_of::<OuterCullUniforms>() as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let dummy_hiz = device.create_texture(&TextureDescriptor {
        label: Some("nvf_outer_world_dummy_hiz"),
        size: Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::R32Float,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let dummy_hiz_view = dummy_hiz.create_view(&TextureViewDescriptor::default());

    let fallback_white_view = create_solid_1x1_view(
        &device,
        &queue,
        "nvf_outer_world_fallback_white",
        TextureFormat::Rgba8UnormSrgb,
        [255, 255, 255, 255],
    );
    let fallback_normal_view = create_solid_1x1_view(
        &device,
        &queue,
        "nvf_outer_world_fallback_normal",
        TextureFormat::Rgba8Unorm,
        [128, 128, 255, 255],
    );
    let fallback_black_view = create_solid_1x1_view(
        &device,
        &queue,
        "nvf_outer_world_fallback_black",
        TextureFormat::Rgba8UnormSrgb,
        [0, 0, 0, 255],
    );
    let fallback_black_cube_view = {
        let tex = device.create_texture(&TextureDescriptor {
            label: Some("nvf_outer_world_fallback_black_cube"),
            size: Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let zeros = [0u8; 6 * 4];
        queue.write_texture(
            tex.as_image_copy(),
            &zeros,
            bevy::render::render_resource::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
        );
        tex.create_view(&TextureViewDescriptor {
            dimension: Some(TextureViewDimension::Cube),
            ..default()
        })
    };

    let texture_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_outer_world_sampler"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        address_mode_w: AddressMode::Repeat,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });

    // Phase 4 GPU Mip-Feedback atomic SSBO + double-buffered non-blocking MAP_READ buffers.
    // Written inside `outer_world_cull.wgsl` (compute stage) so fragment shaders remain purely
    // read-only and keep 100% hardware Early-Z rejection.
    let mip_feedback_enabled = std::env::var("NVF_GPU_MIP_FEEDBACK")
        .ok()
        .as_deref()
        .map(str::trim)
        != Some("0");
    let mip_feedback_bytes = (bindless_capacity as u64).max(16) * 4;
    let mip_feedback_gpu = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_mip_feedback_gpu"),
        size: mip_feedback_bytes,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mip_feedback_readback = [
        device.create_buffer(&BufferDescriptor {
            label: Some("nvf_outer_world_mip_feedback_rb0"),
            size: mip_feedback_bytes,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        device.create_buffer(&BufferDescriptor {
            label: Some("nvf_outer_world_mip_feedback_rb1"),
            size: mip_feedback_bytes,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
    ];

    // Compute cull bind group layouts (with read-only material table + writable mip-feedback SSBO).
    let cull_layout_ro = BindGroupLayoutDescriptor::new(
        "nvf_outer_world_cull_ro",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(
                    false,
                    std::num::NonZeroU64::new(std::mem::size_of::<OuterCullUniforms>() as u64),
                ),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                texture_2d(TextureSampleType::Float { filterable: false }),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let cull_layout_rw = BindGroupLayoutDescriptor::new(
        "nvf_outer_world_cull_rw",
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
    let cull_rw_layout_gpu = pipeline_cache.get_bind_group_layout(&cull_layout_rw);
    let cull_bg_rw = device.create_bind_group(
        "nvf_outer_world_cull_bg_rw",
        &cull_rw_layout_gpu,
        &BindGroupEntries::sequential((
            bucket_counts_buffer.as_entire_binding(),
            indirect_args_buffer.as_entire_binding(),
            compacted_draws_buffer.as_entire_binding(),
            mip_feedback_gpu.as_entire_binding(),
        )),
    );
    let cull_pipe = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_outer_world_cull_pipeline".into()),
        layout: vec![cull_layout_ro.clone(), cull_layout_rw.clone()],
        shader: OUTER_WORLD_CULL_SHADER,
        entry_point: Some("cs_cull".into()),
        ..default()
    });

    // Draw `@group(2)` layout shared by prepass, main pass, and Phase 3 static shadows (100% read-only).
    let draw_bind_group_layout = BindGroupLayoutDescriptor::new(
        "nvf_outer_world_draw_group2",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                sampler(SamplerBindingType::Filtering),
                texture_2d(TextureSampleType::Float { filterable: true })
                    .count(NonZeroU32::new(bindless_capacity).expect("bindless capacity > 0")),
                texture_cube(TextureSampleType::Float { filterable: true })
                    .count(NonZeroU32::new(MAX_BINDLESS_CUBES).expect("cube capacity > 0")),
                storage_buffer_read_only_sized(
                    false,
                    std::num::NonZeroU64::new(std::mem::size_of::<OuterTreeWindUniform>() as u64),
                ),
            ),
        ),
    );
    let tree_wind_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_tree_wind"),
        size: std::mem::size_of::<OuterTreeWindUniform>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // Dedicated `@group(3)` layout for GPU mesh-terrain-blend on `OuterWorldMainPipeline`.
    let blend_bind_group_layout = BindGroupLayoutDescriptor::new(
        "nvf_outer_world_terrain_blend_group3",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                storage_buffer_read_only_sized(
                    false,
                    std::num::NonZeroU64::new(std::mem::size_of::<OuterTerrainBlendUniform>() as u64),
                ),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }).count(
                    NonZeroU32::new(nvf_assets::nif_surface_blend::PALETTE_IMAGES as u32)
                        .expect("palette images > 0"),
                ),
                sampler(SamplerBindingType::Filtering).count(
                    NonZeroU32::new(nvf_assets::nif_surface_blend::PALETTE_SAMPLERS as u32)
                        .expect("palette samplers > 0"),
                ),
            ),
        ),
    );
    let blend_uniform_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_outer_world_terrain_blend_uniform"),
        size: std::mem::size_of::<OuterTerrainBlendUniform>() as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let partial_bindless = device
        .features()
        .contains(bevy::render::settings::WgpuFeatures::PARTIALLY_BOUND_BINDING_ARRAY);
    info!(
        "outer_world_gpu: initialized (mega_verts={}M, mega_indices={}M, instances={}, materials={}, cells={}, bindless_tex={}, partial_bindless={}, mip_feedback={})",
        MAX_MEGA_VERTS / 1_000_000,
        MAX_MEGA_INDICES / 1_000_000,
        MAX_OUTER_INSTANCES,
        MAX_OUTER_MATERIALS,
        MAX_OUTER_CELLS,
        bindless_capacity,
        partial_bindless,
        mip_feedback_enabled,
    );

    commands.insert_resource(OuterWorldCullPipeline {
        layout_ro: cull_layout_ro,
        pipeline: cull_pipe,
    });
    commands.insert_resource(OuterWorldMainPipeline {
        mesh_pipeline: mesh_pipeline.clone(),
        draw_layout: draw_bind_group_layout.clone(),
        blend_layout: blend_bind_group_layout.clone(),
    });
    commands.insert_resource(OuterWorldPrepassPipeline {
        prepass_pipeline: prepass_pipeline.clone(),
        draw_layout: draw_bind_group_layout.clone(),
    });
    commands.insert_resource(OuterWorldGpuBuffers {
        vertex_buffer,
        vertex_capacity: MAX_MEGA_VERTS,
        index_buffer,
        index_capacity: MAX_MEGA_INDICES,
        instance_buffer,
        material_buffer,
        cell_buffer,
        shadow_caster_indices_buffer,
        indirect_args_buffer,
        bucket_counts_buffer,
        compacted_draws_buffer,
        cull_uniform_primary,
        cull_uniform_secondary,
        cull_bg_rw,
        cull_state: Mutex::new(OuterCullFrameState::default()),
        dummy_hiz_view,
        fallback_white_view,
        fallback_normal_view,
        fallback_black_view,
        fallback_black_cube_view,
        texture_sampler,
        bindless_capacity,
        partial_bindless,
        tree_wind_buffer,
        tree_wind: OuterTreeWindUniform::default(),
        blend_uniform_buffer,
        blend_uniform: OuterTerrainBlendUniform::default(),
        blend_bind_group_layout,
        blend_bind_group: None,
        blend_state_key: None,
        blend_view_ids: Vec::new(),
        blend_active_sub: 0,
        slot_images: vec![None; bindless_capacity as usize],
        slot_view_ids: vec![None; bindless_capacity as usize],
        pending_tex_slots: Vec::new(),
        slot_cubes: vec![None; MAX_BINDLESS_CUBES as usize],
        slot_cube_view_ids: vec![None; MAX_BINDLESS_CUBES as usize],
        pending_cube_slots: Vec::new(),
        pending_normal_mats: Vec::new(),
        mip_feedback_enabled,
        mip_feedback_bytes,
        mip_feedback_gpu,
        mip_feedback_readback,
        mip_feedback_state: Mutex::new(MipFeedbackReadbackState::default()),
        draw_bind_group_layout,
        draw_bind_group: None,
        draw_bg_dirty: true,
        instance_high_water: 0,
        active_instances: 0,
        shadow_caster_count: 0,
    });
    commands.insert_resource(bevy::core_pipeline::prepass::node::NvfPrepassHook {
        prepare: outer_world_cull_for_view,
        draw: outer_world_prepass_draw_hook,
    });
    commands.insert_resource(bevy::core_pipeline::core_3d::NvfMainOpaqueHook {
        prepare: outer_world_cull_for_view,
        draw: outer_world_main_opaque_draw_hook,
    });
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn extract_outer_world_gpu(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedOuterWorldGpu>,
    main_state: Extract<Option<Res<OuterWorldGpuState>>>,
    sky: Extract<Option<Res<crate::sky::SkyState>>>,
    time: Extract<Option<Res<Time>>>,
    frame_count: Extract<Option<Res<bevy::diagnostic::FrameCount>>>,
    blend_state: Extract<Option<Res<crate::mesh_terrain_blend::BlendState>>>,
    surface_cache: Extract<Option<Res<crate::terrain_surface::SurfaceCache>>>,
    primary_cam: Extract<
        Query<
            (
                bevy::render::sync_world::RenderEntity,
                Option<&bevy::camera::visibility::RenderLayers>,
            ),
            crate::fly::WorldCamera,
        >,
    >,
    refl_cam: Extract<
        Query<
            (
                bevy::render::sync_world::RenderEntity,
                Option<&bevy::camera::visibility::RenderLayers>,
            ),
            With<crate::reflection::ReflectionCamera>,
        >,
    >,
) {
    for (e, layers) in &primary_cam {
        commands.entity(e).insert(OuterWorldView {
            is_primary: true,
            slot_mask: view_place_slot_mask(layers),
        });
    }
    for (e, layers) in &refl_cam {
        commands.entity(e).insert(OuterWorldView {
            is_primary: false,
            slot_mask: view_place_slot_mask(layers),
        });
    }

    extracted.wind_vec = sky
        .as_deref()
        .map_or([0.0; 4], |s| crate::tree::wind_vector(s).to_array());
    if let Some(t) = time.as_deref() {
        extracted.wind_time = t.elapsed_secs_wrapped();
        extracted.wind_delta = t.delta_secs();
    }
    if let Some(fc) = frame_count.as_deref() {
        extracted.wind_frame = fc.0;
    }

    match (
        blend_state.as_deref().and_then(|s| s.active),
        surface_cache.as_deref(),
    ) {
        (Some(cfg), Some(cache)) => {
            if let Some(pub_surf) = cache.published.as_ref() {
                let coverage = cache.coverage_for(pub_surf);
                let controls = cfg.controls().to_array();
                let widths = cfg.width_controls().to_array();
                let key = OuterTerrainBlendKey {
                    revision: pub_surf.revision,
                    coverage,
                    controls_bits: controls.map(f32::to_bits),
                    widths_bits: widths.map(f32::to_bits),
                    sub: pub_surf.layout.sub() as u8,
                };
                let unchanged = extracted
                    .terrain_blend
                    .as_ref()
                    .is_some_and(|cur| cur.key == key);
                if !unchanged {
                    let palette = pub_surf.live_palette(coverage);
                    extracted.terrain_blend = Some(ExtractedOuterTerrainBlend {
                        key,
                        uniform: OuterTerrainBlendUniform {
                            mesh_terrain: controls,
                            mesh_terrain_origin: [
                                pub_surf.origin.0 as f32,
                                pub_surf.origin.1 as f32,
                                coverage as f32,
                                0.0,
                            ],
                            mesh_terrain_widths: widths,
                        },
                        colour: pub_surf.colour.id(),
                        height: pub_surf.height.id(),
                        palette_images: palette
                            .images
                            .iter()
                            .map(|opt| opt.as_ref().map(Handle::id))
                            .collect(),
                        palette_samplers: palette
                            .samplers
                            .iter()
                            .map(|opt| opt.as_ref().map(Handle::id))
                            .collect(),
                    });
                }
            } else {
                extracted.terrain_blend = None;
            }
        }
        _ => {
            extracted.terrain_blend = None;
        }
    }

    let Some(state) = main_state.as_deref() else {
        extracted.enabled = false;
        return;
    };
    extracted.enabled = state.enabled;
    extracted.instance_high_water = state.inst_high_water;
    extracted.active_instances = state.active_instances;
    extracted.active_cells = state.active_cells;
    if !state.enabled {
        return;
    }

    if let Ok(mut pending) = state.pending.lock() {
        if let Some(vcap) = pending.new_vert_capacity.take() {
            extracted.new_vert_capacity = Some(
                extracted.new_vert_capacity.map_or(vcap, |cur| cur.max(vcap)),
            );
        }
        if let Some(icap) = pending.new_idx_capacity.take() {
            extracted.new_idx_capacity = Some(
                extracted.new_idx_capacity.map_or(icap, |cur| cur.max(icap)),
            );
        }
        extracted.vert_uploads.append(&mut pending.vert_uploads);
        extracted.idx_uploads.append(&mut pending.idx_uploads);
        extracted.tex_updates.append(&mut pending.tex_updates);
        extracted.cube_updates.append(&mut pending.cube_updates);
        extracted.mat_updates.append(&mut pending.mat_updates);
        extracted.inst_updates.append(&mut pending.inst_updates);
        extracted.cell_updates.append(&mut pending.cell_updates);
        if pending.shadow_casters_dirty {
            pending.shadow_casters_dirty = false;
            extracted.shadow_casters_upload = Some(state.shadow_casters.clone());
        }
    }
}

pub(crate) fn prepare_outer_world_gpu(
    mut extracted: ResMut<ExtractedOuterWorldGpu>,
    bufs: Option<ResMut<OuterWorldGpuBuffers>>,
    feedback_bridge: Option<Res<OuterMipFeedbackBridge>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    gpu_images: Res<RenderAssets<GpuImage>>,
) {
    let Some(mut bufs) = bufs else {
        return;
    };
    // Reset per-frame view cull deduplication so every active view re-culls once per frame
    // inside whichever fused hook runs first (`NvfPrepassHook` or `NvfMainOpaqueHook`).
    bufs.cull_state.lock().unwrap().last_culled_view = None;

    // Phase 4: Non-blocking async GPU Mip-Feedback readback pump.
    // Advances `CopiedPendingMap -> Mapping -> Idle` and publishes exact per-texture texel
    // demands to main-world `texture_streaming.rs` without ever blocking the render thread.
    if bufs.mip_feedback_enabled {
        let mut fb = bufs.mip_feedback_state.lock().unwrap();
        for idx in 0..2 {
            match &fb.slots[idx] {
                ReadbackSlotState::Idle => {}
                ReadbackSlotState::CopiedPendingMap => {
                    let flag = Arc::new(AtomicU8::new(0));
                    let cb_flag = Arc::clone(&flag);
                    bufs.mip_feedback_readback[idx]
                        .slice(..)
                        .map_async(bevy::render::render_resource::MapMode::Read, move |res| {
                            cb_flag.store(if res.is_ok() { 1 } else { 2 }, Ordering::Release);
                        });
                    fb.slots[idx] = ReadbackSlotState::Mapping(flag);
                }
                ReadbackSlotState::Mapping(flag) => {
                    let st = flag.load(Ordering::Acquire);
                    if st == 1 {
                        if let Ok(range) = bufs.mip_feedback_readback[idx].slice(..).get_mapped_range() {
                            let mut demands: HashMap<AssetId<Image>, f32> = HashMap::new();
                            let n = (range.len() / 4).min(bufs.slot_images.len());
                            for (slot, image) in bufs.slot_images.iter().take(n).enumerate().skip(FIRST_DYNAMIC_TEX_SLOT as usize) {
                                let off = slot * 4;
                                let side = u32::from_ne_bytes([
                                    range[off],
                                    range[off + 1],
                                    range[off + 2],
                                    range[off + 3],
                                ]);
                                if side == 0 {
                                    continue;
                                }
                                if let Some((img_id, _)) = *image {
                                    let entry = demands.entry(img_id).or_insert(0.0);
                                    let s = side as f32;
                                    if s > *entry {
                                        *entry = s;
                                    }
                                }
                            }
                            if let Some(ref bridge) = feedback_bridge {
                                if let Ok(mut dst) = bridge.0.lock() {
                                    dst.last_nonzero_slots = demands.len();
                                    dst.demands = demands;
                                    dst.generation = dst.generation.wrapping_add(1);
                                    dst.readbacks_completed = dst.readbacks_completed.saturating_add(1);
                                }
                            }
                        }
                        bufs.mip_feedback_readback[idx].unmap();
                        fb.slots[idx] = ReadbackSlotState::Idle;
                    } else if st == 2 {
                        fb.slots[idx] = ReadbackSlotState::Idle;
                    }
                }
            }
        }
    }
    if !extracted.enabled {
        bufs.instance_high_water = 0;
        bufs.active_instances = 0;
        bufs.shadow_caster_count = 0;
        return;
    }

    bufs.instance_high_water = extracted.instance_high_water;
    bufs.active_instances = extracted.active_instances;

    // Upload global SpeedTree wind uniform once per frame (`@group(2) @binding(6)`).
    {
        let prev_unwrapped = extracted.wind_time - extracted.wind_delta;
        let prev_time = if prev_unwrapped < 0.0 {
            prev_unwrapped + 3600.0
        } else {
            prev_unwrapped
        };
        if bufs.tree_wind.wind != extracted.wind_vec {
            bufs.tree_wind.previous_wind = bufs.tree_wind.wind;
            bufs.tree_wind.wind = extracted.wind_vec;
            bufs.tree_wind.frame_info[1] = extracted.wind_frame;
        }
        bufs.tree_wind.time_info = [extracted.wind_time, prev_time, 0.0, 0.0];
        bufs.tree_wind.frame_info[0] = extracted.wind_frame;
        queue.write_buffer(&bufs.tree_wind_buffer, 0, pod_bytes(&bufs.tree_wind));
    }
    if let Some(casters) = extracted.shadow_casters_upload.take() {
        bufs.shadow_caster_count = casters.len() as u32;
        if !casters.is_empty() {
            queue.write_buffer(&bufs.shadow_caster_indices_buffer, 0, pod_slice_bytes(&casters));
        }
    }

    // 0. Grow vertex/index mega-buffers on demand BEFORE writing new uploads, preserving all
    //    existing deduplicated geometry via GPU-side `copy_buffer_to_buffer`.
    let grow_verts = extracted
        .new_vert_capacity
        .take()
        .filter(|&cap| cap > bufs.vertex_capacity);
    let grow_indices = extracted
        .new_idx_capacity
        .take()
        .filter(|&cap| cap > bufs.index_capacity);
    if grow_verts.is_some() || grow_indices.is_some() {
        let mut encoder = device.create_command_encoder(&bevy::render::render_resource::CommandEncoderDescriptor {
            label: Some("nvf_outer_world_arena_grow"),
        });
        if let Some(new_cap) = grow_verts {
            let stride = std::mem::size_of::<GpuOuterVertex>() as u64;
            let old_bytes = bufs.vertex_capacity as u64 * stride;
            let new_bytes = new_cap as u64 * stride;
            let new_buf = device.create_buffer(&BufferDescriptor {
                label: Some("nvf_outer_world_vertices"),
                size: new_bytes,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(&bufs.vertex_buffer, 0, &new_buf, 0, old_bytes);
            info!(
                "outer_world_gpu: grew vertex mega-buffer {} -> {} verts ({} -> {} MB)",
                bufs.vertex_capacity,
                new_cap,
                old_bytes / (1024 * 1024),
                new_bytes / (1024 * 1024),
            );
            bufs.vertex_buffer = new_buf;
            bufs.vertex_capacity = new_cap;
        }
        if let Some(new_cap) = grow_indices {
            let old_bytes = bufs.index_capacity as u64 * 4;
            let new_bytes = new_cap as u64 * 4;
            let new_buf = device.create_buffer(&BufferDescriptor {
                label: Some("nvf_outer_world_indices"),
                size: new_bytes,
                usage: BufferUsages::INDEX | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(&bufs.index_buffer, 0, &new_buf, 0, old_bytes);
            info!(
                "outer_world_gpu: grew index mega-buffer {} -> {} indices ({} -> {} MB)",
                bufs.index_capacity,
                new_cap,
                old_bytes / (1024 * 1024),
                new_bytes / (1024 * 1024),
            );
            bufs.index_buffer = new_buf;
            bufs.index_capacity = new_cap;
        }
        queue.submit([encoder.finish()]);
    }

    // 1. Upload new deduplicated vertex & index ranges into persistent mega-buffers.
    for (offset, verts) in extracted.vert_uploads.drain(..) {
        let slice = verts.as_slice();
        if !slice.is_empty() {
            let byte_offset = offset as u64 * std::mem::size_of::<GpuOuterVertex>() as u64;
            queue.write_buffer(&bufs.vertex_buffer, byte_offset, pod_slice_bytes(slice));
        }
    }
    for (offset, indices) in extracted.idx_uploads.drain(..) {
        let slice = indices.as_slice();
        if !slice.is_empty() {
            let byte_offset = offset as u64 * 4;
            queue.write_buffer(&bufs.index_buffer, byte_offset, pod_slice_bytes(slice));
        }
    }

    // 2. Apply incremental instance & cell SSBO updates.
    for (slot, inst) in extracted.inst_updates.drain(..) {
        let byte_offset = slot as u64 * std::mem::size_of::<GpuOuterInstance>() as u64;
        queue.write_buffer(&bufs.instance_buffer, byte_offset, pod_bytes(&inst));
    }
    for (slot, cell) in extracted.cell_updates.drain(..) {
        let byte_offset = slot as u64 * std::mem::size_of::<GpuOuterCell>() as u64;
        queue.write_buffer(&bufs.cell_buffer, byte_offset, pod_bytes(&cell));
    }

    // 3. Apply material SSBO updates (resolving 2-component BC5 normal maps from `GpuImage`).
    for (slot, mut mat, normal_id) in extracted.mat_updates.drain(..) {
        if let Some(nid) = normal_id {
            if let Some(gpu_img) = gpu_images.get(nid) {
                if is_two_component_normal_format(gpu_img.texture_descriptor.format) {
                    mat.flags |= MAT_FLAG_NORMAL_2CH;
                }
            } else {
                bufs.pending_normal_mats.push((slot, mat, nid));
            }
        }
        let byte_offset = slot as u64 * std::mem::size_of::<GpuOuterMaterial>() as u64;
        queue.write_buffer(&bufs.material_buffer, byte_offset, pod_bytes(&mat));
    }
    if !bufs.pending_normal_mats.is_empty() {
        let pending = std::mem::take(&mut bufs.pending_normal_mats);
        let mut still_pending = Vec::new();
        for (slot, mut mat, nid) in pending {
            if let Some(gpu_img) = gpu_images.get(nid) {
                if is_two_component_normal_format(gpu_img.texture_descriptor.format) {
                    mat.flags |= MAT_FLAG_NORMAL_2CH;
                    let byte_offset =
                        slot as u64 * std::mem::size_of::<GpuOuterMaterial>() as u64;
                    queue.write_buffer(&bufs.material_buffer, byte_offset, pod_bytes(&mat));
                }
            } else {
                still_pending.push((slot, mat, nid));
            }
        }
        bufs.pending_normal_mats = still_pending;
    }

    // 4. Update bindless texture slot table & track live `TextureViewId` swaps (Phase 4:
    //    when texture streaming promotes/demotes an image, `RenderAssets<GpuImage>` gets a new
    //    `TextureViewId`; detecting the change rebuilds `draw_bind_group` in-place and immediately
    //    releases the old `VkImage` view).
    for (slot, entry) in extracted.tex_updates.drain(..) {
        let idx = slot as usize;
        if idx < bufs.slot_images.len() {
            bufs.slot_images[idx] = entry;
            bufs.slot_view_ids[idx] = None;
            bufs.draw_bg_dirty = true;
            if let Some((img_id, _)) = entry {
                if gpu_images.get(img_id).is_none() && !bufs.pending_tex_slots.contains(&slot) {
                    bufs.pending_tex_slots.push(slot);
                }
            }
        }
    }
    if !bufs.pending_tex_slots.is_empty() {
        let pending = std::mem::take(&mut bufs.pending_tex_slots);
        let mut still = Vec::new();
        for slot in pending {
            if let Some((img_id, _)) = bufs.slot_images.get(slot as usize).copied().flatten() {
                if gpu_images.get(img_id).is_some() {
                    bufs.draw_bg_dirty = true;
                } else {
                    still.push(slot);
                }
            }
        }
        bufs.pending_tex_slots = still;
    }
    {
        let cap = trimmed_bindless_len(
            &bufs.slot_images,
            FIRST_DYNAMIC_TEX_SLOT as usize,
            true,
        );
        for slot in (FIRST_DYNAMIC_TEX_SLOT as usize)..cap {
            if let Some((img_id, _)) = bufs.slot_images[slot] {
                let cur_vid = gpu_images.get(img_id).map(|g| g.texture_view.id());
                if cur_vid != bufs.slot_view_ids[slot] {
                    bufs.slot_view_ids[slot] = cur_vid;
                    bufs.draw_bg_dirty = true;
                }
            }
        }
    }

    // 4b. Update bindless cubemap slot table & live `TextureViewId` swaps.
    for (slot, entry) in extracted.cube_updates.drain(..) {
        let idx = slot as usize;
        if idx < bufs.slot_cubes.len() {
            bufs.slot_cubes[idx] = entry;
            bufs.slot_cube_view_ids[idx] = None;
            bufs.draw_bg_dirty = true;
            if let Some(img_id) = entry {
                if gpu_images.get(img_id).is_none() && !bufs.pending_cube_slots.contains(&slot) {
                    bufs.pending_cube_slots.push(slot);
                }
            }
        }
    }
    if !bufs.pending_cube_slots.is_empty() {
        let pending = std::mem::take(&mut bufs.pending_cube_slots);
        let mut still = Vec::new();
        for slot in pending {
            if let Some(img_id) = bufs.slot_cubes.get(slot as usize).copied().flatten() {
                if gpu_images.get(img_id).is_some() {
                    bufs.draw_bg_dirty = true;
                } else {
                    still.push(slot);
                }
            }
        }
        bufs.pending_cube_slots = still;
    }
    {
        let cube_cap = trimmed_bindless_len(
            &bufs.slot_cubes,
            FIRST_DYNAMIC_CUBE_SLOT as usize,
            true,
        );
        for slot in (FIRST_DYNAMIC_CUBE_SLOT as usize)..cube_cap {
            if let Some(img_id) = bufs.slot_cubes[slot] {
                let cur_vid = gpu_images.get(img_id).map(|g| g.texture_view.id());
                if cur_vid != bufs.slot_cube_view_ids[slot] {
                    bufs.slot_cube_view_ids[slot] = cur_vid;
                    bufs.draw_bg_dirty = true;
                }
            }
        }
    }

    // 5. Rebuild `@group(2)` bindless bind group only when a texture/cube slot changed or streamed in.
    //    When `PARTIALLY_BOUND_BINDING_ARRAY` is supported (standard on Vulkan), trim both
    //    `TextureViewArray` slices to the highest occupied slot + 1 so `wgpu-core`'s per-pass
    //    `merge_bind_group` tracks only active textures (~130-400) instead of 16,512 fallback
    //    entries on every prepass, main pass, and shadow pass.
    if bufs.draw_bg_dirty || bufs.draw_bind_group.is_none() {
        let cap = trimmed_bindless_len(
            &bufs.slot_images,
            FIRST_DYNAMIC_TEX_SLOT as usize,
            bufs.partial_bindless,
        );
        let mut views: Vec<&wgpu::TextureView> = Vec::with_capacity(cap);
        for slot in 0..cap {
            let view: &wgpu::TextureView = match slot as u32 {
                TEX_SLOT_WHITE => &bufs.fallback_white_view,
                TEX_SLOT_FLAT_NORMAL => &bufs.fallback_normal_view,
                TEX_SLOT_BLACK => &bufs.fallback_black_view,
                _ => match bufs.slot_images[slot] {
                    Some((img_id, role)) => match gpu_images.get(img_id) {
                        Some(gpu_img) => &gpu_img.texture_view,
                        None => match role {
                            TexRole::White => &bufs.fallback_white_view,
                            TexRole::Normal => &bufs.fallback_normal_view,
                            TexRole::Black => &bufs.fallback_black_view,
                        },
                    },
                    None => &bufs.fallback_white_view,
                },
            };
            views.push(view);
        }
        let cube_cap = trimmed_bindless_len(
            &bufs.slot_cubes,
            FIRST_DYNAMIC_CUBE_SLOT as usize,
            bufs.partial_bindless,
        );
        let mut cube_views: Vec<&wgpu::TextureView> = Vec::with_capacity(cube_cap);
        for slot in 0..cube_cap {
            let view: &wgpu::TextureView = match slot as u32 {
                CUBE_SLOT_BLACK => &bufs.fallback_black_cube_view,
                _ => match bufs.slot_cubes[slot] {
                    Some(img_id) => match gpu_images.get(img_id) {
                        Some(gpu_img) if gpu_img.texture_descriptor.size.depth_or_array_layers == 6 => {
                            &gpu_img.texture_view
                        }
                        _ => &bufs.fallback_black_cube_view,
                    },
                    None => &bufs.fallback_black_cube_view,
                },
            };
            cube_views.push(view);
        }
        let layout = pipeline_cache.get_bind_group_layout(&bufs.draw_bind_group_layout);
        let bg = device.create_bind_group(
            "nvf_outer_world_draw_bg",
            &layout,
            &[
                BindGroupEntry {
                    binding: 0,
                    resource: bufs.instance_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: bufs.material_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: bufs.compacted_draws_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::Sampler(&bufs.texture_sampler),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::TextureViewArray(&views),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: BindingResource::TextureViewArray(&cube_views),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: bufs.tree_wind_buffer.as_entire_binding(),
                },
            ],
        );
        bufs.draw_bind_group = Some(bg);
        bufs.draw_bg_dirty = false;
    }

    // 6. Prepare dedicated `@group(3)` bind group for GPU mesh-terrain-blend on active statics.
    if let Some(tb) = extracted.terrain_blend.as_ref() {
        if let (Some(colour_img), Some(height_img)) =
            (gpu_images.get(tb.colour), gpu_images.get(tb.height))
        {
            if bufs.blend_uniform != tb.uniform {
                bufs.blend_uniform = tb.uniform;
                queue.write_buffer(&bufs.blend_uniform_buffer, 0, pod_bytes(&bufs.blend_uniform));
            }
            let total_tracked = 2 + tb.palette_images.len() + tb.palette_samplers.len();
            let mut need_rebuild =
                bufs.blend_bind_group.is_none() || bufs.blend_state_key.as_ref() != Some(&tb.key);
            if !need_rebuild && bufs.blend_view_ids.len() != total_tracked {
                need_rebuild = true;
            }
            if !need_rebuild {
                let c_vid = Some(colour_img.texture_view.id());
                let h_vid = Some(height_img.texture_view.id());
                if bufs.blend_view_ids[0] != c_vid || bufs.blend_view_ids[1] != h_vid {
                    need_rebuild = true;
                } else {
                    for (idx, opt_id) in tb.palette_images.iter().enumerate() {
                        let vid = opt_id.and_then(|id| gpu_images.get(id).map(|g| g.texture_view.id()));
                        if bufs.blend_view_ids[2 + idx] != vid {
                            need_rebuild = true;
                            break;
                        }
                    }
                    if !need_rebuild {
                        let s_base = 2 + tb.palette_images.len();
                        for (idx, opt_id) in tb.palette_samplers.iter().enumerate() {
                            let vid = opt_id.and_then(|id| gpu_images.get(id).map(|g| g.texture_view.id()));
                            if bufs.blend_view_ids[s_base + idx] != vid {
                                need_rebuild = true;
                                break;
                            }
                        }
                    }
                }
            }
            if need_rebuild {
                let pal_img_len = if bufs.partial_bindless {
                    tb.palette_images
                        .len()
                        .clamp(1, nvf_assets::nif_surface_blend::PALETTE_IMAGES)
                } else {
                    nvf_assets::nif_surface_blend::PALETTE_IMAGES
                };
                let pal_smp_len = if bufs.partial_bindless {
                    tb.palette_samplers
                        .len()
                        .clamp(1, nvf_assets::nif_surface_blend::PALETTE_SAMPLERS)
                } else {
                    nvf_assets::nif_surface_blend::PALETTE_SAMPLERS
                };
                let mut pal_views: Vec<&wgpu::TextureView> = Vec::with_capacity(pal_img_len);
                for i in 0..pal_img_len {
                    let v: &wgpu::TextureView = tb
                        .palette_images
                        .get(i)
                        .and_then(|o| *o)
                        .and_then(|id| gpu_images.get(id))
                        .map_or(&bufs.fallback_white_view, |g| &g.texture_view);
                    pal_views.push(v);
                }
                let mut pal_samplers: Vec<&wgpu::Sampler> = Vec::with_capacity(pal_smp_len);
                for j in 0..pal_smp_len {
                    let s: &wgpu::Sampler = tb
                        .palette_samplers
                        .get(j)
                        .and_then(|o| *o)
                        .and_then(|id| gpu_images.get(id))
                        .map_or(&bufs.texture_sampler, |g| &g.sampler);
                    pal_samplers.push(s);
                }
                let layout = pipeline_cache.get_bind_group_layout(&bufs.blend_bind_group_layout);
                let bg = device.create_bind_group(
                    "nvf_outer_world_terrain_blend_bg",
                    &layout,
                    &[
                        BindGroupEntry {
                            binding: 0,
                            resource: bufs.blend_uniform_buffer.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::TextureView(&colour_img.texture_view),
                        },
                        BindGroupEntry {
                            binding: 2,
                            resource: BindingResource::TextureView(&height_img.texture_view),
                        },
                        BindGroupEntry {
                            binding: 3,
                            resource: BindingResource::TextureViewArray(&pal_views),
                        },
                        BindGroupEntry {
                            binding: 4,
                            resource: BindingResource::SamplerArray(&pal_samplers),
                        },
                    ],
                );
                bufs.blend_bind_group = Some(bg);
                bufs.blend_state_key = Some(tb.key.clone());
                bufs.blend_active_sub = tb.key.sub;
                bufs.blend_view_ids.clear();
                bufs.blend_view_ids.reserve(total_tracked);
                bufs.blend_view_ids.push(Some(colour_img.texture_view.id()));
                bufs.blend_view_ids.push(Some(height_img.texture_view.id()));
                for opt_id in &tb.palette_images {
                    bufs.blend_view_ids
                        .push(opt_id.and_then(|id| gpu_images.get(id).map(|g| g.texture_view.id())));
                }
                for opt_id in &tb.palette_samplers {
                    bufs.blend_view_ids
                        .push(opt_id.and_then(|id| gpu_images.get(id).map(|g| g.texture_view.id())));
                }
            }
        }
    } else if bufs.blend_bind_group.is_some() || bufs.blend_active_sub != 0 {
        bufs.blend_bind_group = None;
        bufs.blend_state_key = None;
        bufs.blend_view_ids.clear();
        bufs.blend_active_sub = 0;
    }
}

/// Compute the slice length to bind for a bindless `TextureViewArray`.
/// When `PARTIALLY_BOUND_BINDING_ARRAY` is supported, trim trailing unused slots so
/// `wgpu-core`'s per-pass `TextureViewBindGroupState::merge_bind_group` only walks live
/// texture views instead of up to 16,384 fallback placeholders.
fn trimmed_bindless_len<T>(slots: &[Option<T>], min_len: usize, partial: bool) -> usize {
    if !partial {
        return slots.len();
    }
    slots
        .iter()
        .rposition(Option::is_some)
        .map_or(min_len, |idx| idx + 1)
        .max(min_len)
        .min(slots.len())
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare_outer_world_pipelines(
    mut commands: Commands,
    views: Query<
        (
            Entity,
            &ExtractedView,
            &ViewTarget,
            &Msaa,
            Option<&ViewPrepassTextures>,
            Has<NormalPrepass>,
            Has<MotionVectorPrepass>,
        ),
        With<OuterWorldView>,
    >,
    view_key_cache: Res<ViewKeyCache>,
    bufs: Option<Res<OuterWorldGpuBuffers>>,
    main_pipeline: Option<Res<OuterWorldMainPipeline>>,
    prepass_pipeline: Option<Res<OuterWorldPrepassPipeline>>,
    mut main_specializer: ResMut<SpecializedRenderPipelines<OuterWorldMainPipeline>>,
    mut prepass_specializer: ResMut<SpecializedRenderPipelines<OuterWorldPrepassPipeline>>,
    pipeline_cache: Res<PipelineCache>,
) {
    let (Some(main_pipeline), Some(prepass_pipeline)) = (main_pipeline, prepass_pipeline) else {
        return;
    };
    let physical_pbr = nvf_assets::authored::physical_pbr();
    let reflect_enabled = nvf_assets::reflection_cube::enabled();
    let hdr_output = bevy::render::view::window::NVF_HDR_SURFACE_ACTIVE.load(Ordering::Relaxed);
    let mesh_terrain_blend_sub = bufs.as_deref().map_or(0, OuterWorldGpuBuffers::blend_active_sub);

    for (entity, view, target, msaa, prepass_tex, has_normal, has_mv) in &views {
        let Some(&view_key) = view_key_cache.get(&view.retained_view_entity) else {
            continue;
        };
        let target_format = target.main_texture_format();
        let main_buckets = std::array::from_fn(|b| {
            main_specializer.specialize(
                &pipeline_cache,
                &main_pipeline,
                OuterMainPipelineKey {
                    view_key,
                    bucket: b as u8,
                    invert_culling: view.invert_culling,
                    physical_pbr,
                    hdr_output,
                    reflect_enabled,
                    target_format,
                    mesh_terrain_blend_sub,
                },
            )
        });
        let prepass_buckets = prepass_tex.map(|_| {
            std::array::from_fn(|b| {
                prepass_specializer.specialize(
                    &pipeline_cache,
                    &prepass_pipeline,
                    OuterPrepassPipelineKey {
                        msaa_samples: msaa.samples(),
                        normal_prepass: has_normal,
                        motion_vector_prepass: has_mv,
                        bucket: b as u8,
                        invert_culling: view.invert_culling,
                    },
                )
            })
        });
        commands.entity(entity).insert(OuterWorldViewPipelines {
            main_buckets,
            prepass_buckets,
            blend_active: mesh_terrain_blend_sub > 0,
        });
    }
}

fn outer_world_cull_for_view(world: &World, ctx: &mut RenderContext, view_entity: Entity) {
    let Some(bufs) = world.get_resource::<OuterWorldGpuBuffers>() else {
        return;
    };
    let Some(cull_pipe) = world.get_resource::<OuterWorldCullPipeline>() else {
        return;
    };
    let Some(outer_view) = world.get::<OuterWorldView>(view_entity) else {
        return;
    };
    let Some(extracted_view) = world.get::<ExtractedView>(view_entity) else {
        return;
    };
    let Some(pipeline_cache) = world.get_resource::<PipelineCache>() else {
        return;
    };
    let Some(device) = world.get_resource::<RenderDevice>() else {
        return;
    };
    let Some(queue) = world.get_resource::<RenderQueue>() else {
        return;
    };

    let mut state = bufs.cull_state.lock().unwrap();
    if state.last_culled_view == Some(view_entity) {
        return;
    }
    state.last_culled_view = Some(view_entity);
    if outer_view.is_primary {
        state.primary_tick = state.primary_tick.wrapping_add(1);
    }
    let primary_tick_now = state.primary_tick;

    // Phase 4: Every `MIP_FEEDBACK_CADENCE` primary frames (outside any render pass), copy the
    // accumulated GPU mip-feedback buffer into an idle double-buffered MAP_READ buffer and clear
    // the GPU buffer for the next window.
    if outer_view.is_primary && bufs.mip_feedback_enabled {
        let mut fb = bufs.mip_feedback_state.lock().unwrap();
        if primary_tick_now.wrapping_sub(fb.last_copy_tick) >= MIP_FEEDBACK_CADENCE {
            let slot = fb.next_write;
            if matches!(fb.slots[slot], ReadbackSlotState::Idle) {
                ctx.command_encoder().copy_buffer_to_buffer(
                    &bufs.mip_feedback_gpu,
                    0,
                    &bufs.mip_feedback_readback[slot],
                    0,
                    bufs.mip_feedback_bytes,
                );
                ctx.command_encoder()
                    .clear_buffer(&bufs.mip_feedback_gpu, 0, None);
                fb.slots[slot] = ReadbackSlotState::CopiedPendingMap;
                fb.last_copy_tick = primary_tick_now;
                fb.next_write = 1 - slot;
            }
        }
    }

    // Always clear the 4 bucket counts so empty scenes issue 0 indirect draws cleanly.
    ctx.command_encoder()
        .clear_buffer(&bufs.bucket_counts_buffer, 0, None);

    if !bufs.is_ready() {
        if outer_view.is_primary {
            state.prev_primary_cam = None;
        }
        return;
    }
    let Some(pipeline) = pipeline_cache.get_compute_pipeline(cull_pipe.pipeline) else {
        return;
    };

    let depth_pyramid = world.get::<ViewDepthPyramid>(view_entity);
    let cam_pos = extracted_view.world_from_view.translation();
    let cam_fwd = extracted_view.world_from_view.forward().as_vec3();
    let cam_vp = extracted_view.clip_from_world.unwrap_or_else(|| {
        extracted_view.clip_from_view * extracted_view.world_from_view.to_matrix().inverse()
    });
    let cam_planes = extract_frustum_planes(cam_vp);

    // Conservative previous-frame Hi-Z occlusion culling (primary camera only; auto-disables
    // for 1 frame on teleports or fast >45 deg camera snaps).
    let (hiz_view, prev_vp_mat, hiz_params) = if outer_view.is_primary {
        let cur_tick = state.primary_tick;
        let res = match (state.prev_primary_cam, depth_pyramid) {
            (Some((prev_vp, prev_pos, prev_fwd, prev_tick)), Some(pyramid))
                if prev_tick.wrapping_add(1) == cur_tick
                    && prev_pos.distance(cam_pos) < 300.0
                    && prev_fwd.dot(cam_fwd) > 0.70
                    && pyramid.mip_count > 0 =>
            {
                (
                    &pyramid.all_mips,
                    prev_vp,
                    [1.0, (pyramid.mip_count - 1) as f32, 1024.0, 0.0001],
                )
            }
            _ => (&bufs.dummy_hiz_view, cam_vp, [0.0, 0.0, 0.0, 0.0]),
        };
        state.prev_primary_cam = Some((cam_vp, cam_pos, cam_fwd, cur_tick));
        res
    } else {
        (&bufs.dummy_hiz_view, cam_vp, [0.0, 0.0, 0.0, 0.0])
    };
    drop(state);

    let mip_proj_scale = if outer_view.is_primary && bufs.mip_feedback_enabled {
        let vh = extracted_view.viewport.w as f32;
        let fy = extracted_view.clip_from_view.y_axis.y.abs();
        if vh > 0.0 && fy > 0.0 { vh * fy } else { 0.0 }
    } else {
        0.0
    };
    let uniforms = OuterCullUniforms {
        cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, mip_proj_scale],
        hiz_params,
        counts: [
            bufs.instance_high_water,
            MAX_DRAWS_PER_BUCKET,
            MAX_OUTER_CELLS as u32,
            outer_view.slot_mask,
        ],
        cam_planes,
        prev_clip_from_world: prev_vp_mat.to_cols_array_2d(),
    };

    // Dedicated uniform buffer per view role prevents queue.write_buffer overwrite between
    // reflection camera and primary camera within the same command submission.
    let uniform_buf = if outer_view.is_primary {
        &bufs.cull_uniform_primary
    } else {
        &bufs.cull_uniform_secondary
    };
    queue.write_buffer(uniform_buf, 0, pod_bytes(&uniforms));

    let hiz_vid = hiz_view.id();
    let bg_ro = {
        let mut st = bufs.cull_state.lock().unwrap();
        let slot = if outer_view.is_primary {
            &mut st.cull_bg_ro_primary
        } else {
            &mut st.cull_bg_ro_secondary
        };
        if let Some((cached_vid, bg)) = slot.as_ref() {
            if *cached_vid == hiz_vid {
                bg.clone()
            } else {
                let layout_ro = pipeline_cache.get_bind_group_layout(&cull_pipe.layout_ro);
                let bg = device.create_bind_group(
                    "nvf_outer_world_cull_bg_ro",
                    &layout_ro,
                    &BindGroupEntries::sequential((
                        uniform_buf.as_entire_binding(),
                        bufs.instance_buffer.as_entire_binding(),
                        bufs.cell_buffer.as_entire_binding(),
                        hiz_view,
                        bufs.material_buffer.as_entire_binding(),
                    )),
                );
                *slot = Some((hiz_vid, bg.clone()));
                bg
            }
        } else {
            let layout_ro = pipeline_cache.get_bind_group_layout(&cull_pipe.layout_ro);
            let bg = device.create_bind_group(
                "nvf_outer_world_cull_bg_ro",
                &layout_ro,
                &BindGroupEntries::sequential((
                    uniform_buf.as_entire_binding(),
                    bufs.instance_buffer.as_entire_binding(),
                    bufs.cell_buffer.as_entire_binding(),
                    hiz_view,
                    bufs.material_buffer.as_entire_binding(),
                )),
            );
            *slot = Some((hiz_vid, bg.clone()));
            bg
        }
    };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_outer_world_cull");
    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_outer_world_cull"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg_ro, &[]);
        pass.set_bind_group(1, &bufs.cull_bg_rw, &[]);
        let groups = bufs.instance_high_water.div_ceil(64);
        pass.dispatch_workgroups(groups, 1, 1);
    }
    span.end(ctx.command_encoder());
}

fn outer_world_prepass_draw_hook<'a>(
    world: &'a World,
    pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
    view_entity: Entity,
) {
    let Some(bufs) = world.get_resource::<OuterWorldGpuBuffers>() else {
        return;
    };
    if !bufs.is_ready() {
        return;
    }
    let Some(draw_bg) = bufs.draw_bind_group() else {
        return;
    };
    let Some(view_pipelines) = world.get::<OuterWorldViewPipelines>(view_entity) else {
        return;
    };
    let Some(prepass_buckets) = view_pipelines.prepass_buckets else {
        return;
    };
    let Some(prepass_view_bind_group) = world.get_resource::<PrepassViewBindGroup>() else {
        return;
    };
    let Some(view_uniform_offset) = world.get::<ViewUniformOffset>(view_entity) else {
        return;
    };
    let Some(pipeline_cache) = world.get_resource::<PipelineCache>() else {
        return;
    };

    let has_mv = world.get::<MotionVectorPrepass>(view_entity).is_some();
    let prev_view_uniform_offset = world.get::<PreviousViewUniformOffset>(view_entity);
    let (view_bg, view_offsets): (&BindGroup, &[u32]) = match prev_view_uniform_offset {
        Some(prev) if has_mv => {
            let Some(bg) = prepass_view_bind_group.motion_vectors.as_ref() else {
                return;
            };
            (bg, &[view_uniform_offset.offset, prev.offset])
        }
        _ => {
            let Some(bg) = prepass_view_bind_group.no_motion_vectors.as_ref() else {
                return;
            };
            (bg, &[view_uniform_offset.offset])
        }
    };

    pass.set_bind_group(0, view_bg, view_offsets);
    pass.set_bind_group(1, &prepass_view_bind_group.empty_bind_group, &[]);
    pass.set_bind_group(2, draw_bg, &[]);
    pass.set_vertex_buffer(0, bufs.vertex_buffer.slice(..));
    pass.set_index_buffer(bufs.index_buffer.slice(..), IndexFormat::Uint32);

    let indirect_stride =
        MAX_DRAWS_PER_BUCKET as u64 * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64;
    for (b, &pid) in prepass_buckets.iter().enumerate() {
        if let Some(pipeline) = pipeline_cache.get_render_pipeline(pid) {
            pass.set_render_pipeline(pipeline);
            pass.multi_draw_indexed_indirect_count(
                &bufs.indirect_args_buffer,
                b as u64 * indirect_stride,
                &bufs.bucket_counts_buffer,
                (b * 4) as u64,
                MAX_DRAWS_PER_BUCKET,
            );
        }
    }
}

fn outer_world_main_opaque_draw_hook<'a>(
    world: &'a World,
    pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
    view_entity: Entity,
) {
    let Some(bufs) = world.get_resource::<OuterWorldGpuBuffers>() else {
        return;
    };
    if !bufs.is_ready() {
        return;
    }
    let Some(draw_bg) = bufs.draw_bind_group() else {
        return;
    };
    let Some(view_pipelines) = world.get::<OuterWorldViewPipelines>(view_entity) else {
        return;
    };
    let Some(mesh_view_bind_group) = world.get::<MeshViewBindGroup>(view_entity) else {
        return;
    };
    let Some(pipeline_cache) = world.get_resource::<PipelineCache>() else {
        return;
    };

    pass.set_bind_group(
        0,
        &mesh_view_bind_group.main,
        &mesh_view_bind_group.main_offsets,
    );
    pass.set_bind_group(1, &mesh_view_bind_group.binding_array, &[]);
    pass.set_bind_group(2, draw_bg, &[]);
    if view_pipelines.blend_active {
        let Some(blend_bg) = bufs.blend_bind_group() else {
            return;
        };
        pass.set_bind_group(3, blend_bg, &[]);
    }
    pass.set_vertex_buffer(0, bufs.vertex_buffer.slice(..));
    pass.set_index_buffer(bufs.index_buffer.slice(..), IndexFormat::Uint32);

    let indirect_stride =
        MAX_DRAWS_PER_BUCKET as u64 * std::mem::size_of::<DrawIndexedIndirectArgs>() as u64;
    for (b, &pid) in view_pipelines.main_buckets.iter().enumerate() {
        if let Some(pipeline) = pipeline_cache.get_render_pipeline(pid) {
            pass.set_render_pipeline(pipeline);
            pass.multi_draw_indexed_indirect_count(
                &bufs.indirect_args_buffer,
                b as u64 * indirect_stride,
                &bufs.bucket_counts_buffer,
                (b * 4) as u64,
                MAX_DRAWS_PER_BUCKET,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin registration
// ---------------------------------------------------------------------------

pub struct OuterWorldGpuPlugin;

impl Plugin for OuterWorldGpuPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            OUTER_WORLD_CULL_SHADER,
            "outer_world_cull.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            OUTER_WORLD_DRAW_SHADER,
            "outer_world_draw.wesl",
            |s, _| Shader::from_wesl(s, "embedded://nvforever/outer_world_draw.wesl")
        );

        let feedback_bridge = OuterMipFeedbackBridge::default();
        app.insert_resource(feedback_bridge.clone())
            .init_resource::<OuterWorldGpuState>()
            .add_systems(First, sync_outer_world_caps)
            .add_systems(PostUpdate, sync_modified_outer_materials);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(feedback_bridge)
            .init_resource::<ExtractedOuterWorldGpu>()
            .init_gpu_resource::<SpecializedRenderPipelines<OuterWorldMainPipeline>>()
            .init_gpu_resource::<SpecializedRenderPipelines<OuterWorldPrepassPipeline>>()
            .add_systems(
                RenderStartup,
                init_outer_world_gpu
                    .after(MeshPipelineSystems)
                    .after(init_prepass_pipeline),
            )
            .add_systems(ExtractSchedule, extract_outer_world_gpu)
            .add_systems(
                Render,
                (
                    prepare_outer_world_gpu.in_set(RenderSystems::PrepareResources),
                    prepare_outer_world_pipelines.in_set(RenderSystems::Prepare),
                ),
            );
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, size_of};

    fn make_quad_geom(offset: f32) -> Arc<StaticShapeCpu> {
        Arc::new(StaticShapeCpu {
            positions: vec![
                [offset, 0.0, 0.0],
                [offset + 10.0, 0.0, 0.0],
                [offset + 10.0, 10.0, 0.0],
                [offset, 10.0, 0.0],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
            colors: Some(vec![[1.0, 0.5, 0.25, 1.0]; 4]),
            tangents: Some(vec![[1.0, 0.0, 0.0, 1.0]; 4]),
            leaf_corners: None,
            indices: vec![0, 1, 2, 0, 2, 3],
            center: Vec3::new(offset + 5.0, 5.0, 0.0),
            radius: 7.07,
            bounds_pad: 0.0,
        })
    }

    #[test]
    fn gpu_struct_sizes_and_alignment_match_wgsl() {
        assert_eq!(size_of::<GpuOuterVertex>(), 32);
        assert_eq!(align_of::<GpuOuterVertex>(), 4);
        assert_eq!(size_of::<GpuOuterInstance>(), 112);
        assert_eq!(size_of::<GpuOuterInstance>() % 16, 0);
        assert_eq!(size_of::<GpuOuterMaterial>(), 160);
        assert_eq!(size_of::<GpuOuterMaterial>() % 16, 0);
        assert_eq!(size_of::<GpuOuterCell>(), 32);
        assert_eq!(size_of::<GpuOuterCell>() % 16, 0);
        assert_eq!(size_of::<GpuCompactedDraw>(), 8);
        assert_eq!(size_of::<DrawIndexedIndirectArgs>(), 20);
        assert_eq!(size_of::<OuterCullUniforms>(), 208);
        assert_eq!(size_of::<OuterCullUniforms>() % 16, 0);
        assert_eq!(size_of::<OuterTreeWindUniform>(), 64);
        assert_eq!(size_of::<OuterTreeWindUniform>() % 16, 0);
        assert_eq!(size_of::<OuterTerrainBlendUniform>(), 48);
        assert_eq!(size_of::<OuterTerrainBlendUniform>() % 16, 0);
    }

    #[test]
    fn packed_vertex_roundtrip_accuracy() {
        // Test UV f16x2 roundtrip.
        for uv in [
            [0.0, 0.0],
            [1.0, 1.0],
            [-3.25, 12.5],
            [0.3333, 0.6667],
            [100.0, -50.0],
        ] {
            let dec = unpack_f16x2(pack_f16x2(uv));
            assert!((dec[0] - uv[0]).abs() < 0.05, "u mismatch: {uv:?} -> {dec:?}");
            assert!((dec[1] - uv[1]).abs() < 0.05, "v mismatch: {uv:?} -> {dec:?}");
        }

        // Test octahedral normal encoding across all 8 octants + cardinal axes.
        let normals = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.57735, 0.57735, 0.57735],
            [-0.57735, 0.57735, -0.57735],
            [0.6, -0.6, -0.52915],
            [-0.3, -0.8, 0.51962],
        ];
        for n in normals {
            let v = Vec3::from_array(n).normalize();
            let dec = Vec3::from_array(decode_oct_normal(encode_oct_normal(n)));
            let dot = v.dot(dec);
            assert!(dot > 0.9999, "oct normal error for {v:?} -> {dec:?} (dot={dot})");
        }

        // Test tangent snorm4x8 roundtrip.
        let t = Vec3::new(0.6, -0.8, 0.0).normalize();
        let dec_t = unpack_snorm4x8(pack_snorm4x8([t.x, t.y, t.z, -1.0]));
        assert!((dec_t[0] - t.x).abs() < 0.01);
        assert!((dec_t[1] - t.y).abs() < 0.01);
        assert!((dec_t[3] + 1.0).abs() < 0.01);

        // Test vertex color unorm4x8 roundtrip.
        let c = [0.25, 0.5, 0.75, 1.0];
        let dec_c = unpack_unorm4x8(pack_unorm4x8(c));
        for i in 0..4 {
            assert!((dec_c[i] - c[i]).abs() < 0.005);
        }

        // Test full StaticShapeCpu vertex packing.
        let geom = make_quad_geom(12.0);
        let packed = pack_static_shape_vertices(&geom);
        assert_eq!(packed.len(), 4);
        assert_eq!(
            packed[0].flags,
            VERT_FLAG_HAS_UV | VERT_FLAG_HAS_TANGENT | VERT_FLAG_HAS_COLOR
        );
        assert_eq!(packed[0].pos, [12.0, 0.0, 0.0]);
    }

    #[test]
    fn free_list_allocator_coalesces_across_cycles_without_fragmentation() {
        let mut alloc = FreeListAllocator::new(1000);
        for cycle in 0..100 {
            let a = alloc.alloc(200).expect("alloc a");
            let b = alloc.alloc(300).expect("alloc b");
            let c = alloc.alloc(500).expect("alloc c");
            assert_eq!(alloc.used(), 1000);
            assert!(alloc.alloc(1).is_none());
            // Free in scrambled order each cycle to stress left/right/both coalescing.
            match cycle % 3 {
                0 => {
                    alloc.free(b, 300);
                    alloc.free(a, 200);
                    alloc.free(c, 500);
                }
                1 => {
                    alloc.free(c, 500);
                    alloc.free(a, 200);
                    alloc.free(b, 300);
                }
                _ => {
                    alloc.free(a, 200);
                    alloc.free(c, 500);
                    alloc.free(b, 300);
                }
            }
            assert_eq!(alloc.used(), 0);
            assert_eq!(alloc.free_span_count(), 1, "cycle {cycle}: must coalesce back to 1 span");
        }
    }

    #[test]
    fn arena_and_bindless_textures_recycle_with_zero_leaks_across_100_cell_cycles() {
        let mut state = OuterWorldGpuState::with_capacity(true, 256);
        let mut meshes = Assets::<Mesh>::default();
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<NifMaterial>::default();

        // Create 8 meshes, 16 textures, 8 materials (some opaque, some alpha-masked).
        let mesh_ids: Vec<AssetId<Mesh>> = (0..8)
            .map(|_| meshes.add(Mesh::from(Cuboid::default())).id())
            .collect();
        let geoms: Vec<Arc<StaticShapeCpu>> =
            (0..8).map(|i| make_quad_geom(i as f32 * 20.0)).collect();
        let img_handles: Vec<Handle<Image>> =
            (0..16).map(|_| images.add(Image::default())).collect();
        let mat_handles: Vec<Handle<NifMaterial>> = (0..8)
            .map(|i| {
                let mut std = StandardMaterial {
                    base_color_texture: Some(img_handles[i * 2].clone()),
                    normal_map_texture: Some(img_handles[i * 2 + 1].clone()),
                    ..default()
                };
                if i % 2 == 1 {
                    std.alpha_mode = AlphaMode::Mask(0.5);
                    std.double_sided = true;
                }
                materials.add(nvf_assets::nif_material::nif_material(std))
            })
            .collect();

        for cycle in 0..100 {
            let mut active = Vec::new();
            for cell_i in 0..4 {
                let cid = state.alloc_cell().expect("alloc cell");
                let items: Vec<OuterSubmitItem> = (0..8)
                    .map(|k| OuterSubmitItem {
                        ref_id: (cycle * 100 + cell_i * 10 + k) as u32,
                        mesh_id: mesh_ids[k],
                        geom: geoms[k].clone(),
                        material: mat_handles[k].clone(),
                        transform: Affine3A::from_scale_rotation_translation(
                            if k == 7 { Vec3::new(-1.0, 1.0, 1.0) } else { Vec3::ONE },
                            Quat::IDENTITY,
                            Vec3::new(k as f32 * 50.0, cell_i as f32 * 100.0, 0.0),
                        ),
                        cast_shadow: false,
                        blend_eligible: false,
                        tree: None,
                    })
                    .collect();
                let fb = state.add_cell_items(cid, Vec3::ZERO, &items, &materials);
                assert!(fb.is_empty(), "all test items should be GPU-eligible");
                state.update_cell(
                    cid,
                    OuterCellFade::DistantEdge {
                        reach_min: 28_672.0,
                        reach_max: 32_768.0,
                    },
                    false,
                );
                active.push(cid);
            }

            let mid = state.stats();
            assert_eq!(mid.active_cells, 4);
            assert_eq!(mid.active_instances, 32);
            // 8 unique meshes deduplicated across all 4 cells (mesh 7 has flipped winding).
            assert_eq!(mid.unique_geoms, 8);
            assert_eq!(mid.mega_verts_used, 32);
            assert_eq!(mid.mega_indices_used, 48);
            assert_eq!(mid.unique_materials, 8);
            assert_eq!(mid.bindless_textures_used, 16);

            // Drain upload queues each cycle as extraction would.
            if let Ok(mut p) = state.pending.lock() {
                p.vert_uploads.clear();
                p.idx_uploads.clear();
                p.tex_updates.clear();
                p.mat_updates.clear();
                p.inst_updates.clear();
                p.cell_updates.clear();
            }

            for cid in active {
                state.free_cell(cid);
            }
            let end = state.stats();
            assert_eq!(end.active_cells, 0, "cycle {cycle}: cell leak");
            assert_eq!(end.active_instances, 0, "cycle {cycle}: instance leak");
            assert_eq!(end.instance_high_water, 0, "cycle {cycle}: high-water did not shrink");
            assert_eq!(end.unique_geoms, 0, "cycle {cycle}: geom leak");
            assert_eq!(end.mega_verts_used, 0, "cycle {cycle}: vertex arena leak");
            assert_eq!(end.mega_indices_used, 0, "cycle {cycle}: index arena leak");
            assert_eq!(end.unique_materials, 0, "cycle {cycle}: material leak");
            assert_eq!(end.bindless_textures_used, 0, "cycle {cycle}: bindless texture leak");
        }
        assert_eq!(state.vert_alloc.free_span_count(), 1);
        assert_eq!(state.idx_alloc.free_span_count(), 1);
        assert_eq!(state.tex_free.len(), (256 - FIRST_DYNAMIC_TEX_SLOT) as usize);
    }

    #[test]
    fn cell_fade_and_reach_band_encoding() {
        let hidden = OuterCellFade::Hidden.to_gpu_cell(false);
        assert_eq!(hidden.flags, CELL_FLAG_ACTIVE | CELL_FLAG_HIDDEN);

        let ring_own = OuterCellFade::RingOwn(12).to_gpu_cell(true);
        assert_eq!(ring_own.fade_step, 12);
        assert_eq!(ring_own.fade_mode, FADE_MODE_OWN);
        assert_eq!(ring_own.flags, CELL_FLAG_ACTIVE | CELL_FLAG_CASTS_SHADOW);

        let ring_under = OuterCellFade::RingUnder(5).to_gpu_cell(false);
        assert_eq!(ring_under.fade_step, 5);
        assert_eq!(ring_under.fade_mode, FADE_MODE_UNDER);
        assert_eq!(ring_under.flags, CELL_FLAG_ACTIVE);

        let edge = OuterCellFade::DistantEdge {
            reach_min: 45_056.0,
            reach_max: 49_152.0,
        }
        .to_gpu_cell(false);
        assert_eq!(edge.fade_mode, FADE_MODE_EDGE);
        assert_eq!(edge.reach_min, 45_056.0);
        assert_eq!(edge.reach_max, 49_152.0);
        assert_eq!(edge.flags, CELL_FLAG_ACTIVE | CELL_FLAG_IS_DISTANT);

        let dist_under = OuterCellFade::DistantUnder {
            step: 9,
            reach_min: 28_672.0,
            reach_max: 32_768.0,
        }
        .to_gpu_cell(false);
        assert_eq!(dist_under.fade_step, 9);
        assert_eq!(dist_under.fade_mode, FADE_MODE_UNDER);
        assert_eq!(dist_under.flags, CELL_FLAG_ACTIVE | CELL_FLAG_IS_DISTANT);
    }

    #[test]
    fn free_list_allocator_grows_and_coalesces_tail() {
        let mut alloc = FreeListAllocator::new(100);
        let a = alloc.alloc(60).unwrap();
        let b = alloc.alloc(40).unwrap();
        assert_eq!(a, 0);
        assert_eq!(b, 60);
        assert!(!alloc.can_alloc(1));
        alloc.grow(200);
        assert_eq!(alloc.capacity(), 200);
        assert_eq!(alloc.free_span_count(), 1);
        let c = alloc.alloc(50).unwrap();
        assert_eq!(c, 100);
        // Trailing free span [150..200) should coalesce with [200..400) -> [150..400).
        alloc.grow(400);
        assert_eq!(alloc.free_span_count(), 1);
        let d = alloc.alloc(250).unwrap();
        assert_eq!(d, 150);
        assert_eq!(alloc.used(), 400);
    }

    #[test]
    fn outer_world_auto_grows_mega_buffers_and_counts_fallbacks() {
        let mut state = OuterWorldGpuState::with_capacity(true, 64);
        // Shrink initial allocator caps to test auto-grow without allocating huge Vecs.
        state.vert_alloc = FreeListAllocator::new(8);
        state.idx_alloc = FreeListAllocator::new(12);
        state.vert_cap_limit = 32;
        state.idx_cap_limit = 48;

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<NifMaterial>::default();
        let mat_ok = materials.add(nvf_assets::nif_material::nif_material(StandardMaterial::default()));
        let mut env_mat = nvf_assets::nif_material::nif_material(StandardMaterial::default());
        env_mat.extension.env.x = 0.5;
        let mat_env = materials.add(env_mat);

        let cid = state.alloc_cell().unwrap();
        let mut items = Vec::new();
        for i in 0..4 {
            let mid = meshes.add(Mesh::from(Cuboid::default())).id();
            items.push(OuterSubmitItem {
                ref_id: i,
                mesh_id: mid,
                geom: make_quad_geom(i as f32),
                material: mat_ok.clone(),
                transform: Affine3A::IDENTITY,
                cast_shadow: false,
                blend_eligible: false,
                tree: None,
            });
        }
        // Add an ineligible env-mapped item to verify material fallback classification.
        items.push(OuterSubmitItem {
            ref_id: 99,
            mesh_id: meshes.add(Mesh::from(Cuboid::default())).id(),
            geom: make_quad_geom(99.0),
            material: mat_env,
            transform: Affine3A::IDENTITY,
            cast_shadow: false,
            blend_eligible: false,
            tree: None,
        });

        let fb = state.add_cell_items(cid, Vec3::ZERO, &items, &materials);
        assert_eq!(fb, vec![4], "only env-mapped item should fall back; 4 quads auto-grow cleanly");
        let st = state.stats();
        assert_eq!(st.active_instances, 4);
        assert!(st.mega_verts_cap >= 16 && st.vert_grows >= 1);
        assert!(st.mega_indices_cap >= 24 && st.idx_grows >= 1);
        assert_eq!(st.fallbacks.mat_env, 1);
        assert_eq!(st.fallbacks.arena_vert_full, 0);
        assert_eq!(st.fallbacks.arena_idx_full, 0);
    }

    #[test]
    fn decal_env_parallax_and_uv_xform_materials_are_eligible_and_recycle() {
        let mut state = OuterWorldGpuState::with_capacity(true, 64);
        let mut meshes = Assets::<Mesh>::default();
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<NifMaterial>::default();

        let depth_img = images.add(Image::default());
        let mask_img = images.add(Image::default());
        let cube_img = images.add(Image::default());

        let mut decal_mat = nvf_assets::nif_material::nif_material(StandardMaterial {
            uv_transform: Affine2::from_scale(Vec2::splat(2.0)),
            ..default()
        });
        decal_mat.extension.decal = true;
        assert!(OuterWorldGpuState::material_eligible(&decal_mat));

        let mut env_parallax_mat = nvf_assets::nif_material::nif_material(StandardMaterial {
            depth_map: Some(depth_img),
            parallax_depth_scale: 0.05,
            ..default()
        });
        env_parallax_mat.extension.env = Vec4::new(0.8, 1.0, 0.0, 0.0);
        env_parallax_mat.extension.env_how = Vec4::new(0.0, 2.0, 0.0, 1.0);
        env_parallax_mat.extension.env_mask = Some(mask_img);
        env_parallax_mat.extension.env_cube = Some(cube_img);
        assert!(OuterWorldGpuState::material_eligible(&env_parallax_mat));

        let m1 = materials.add(decal_mat);
        let m2 = materials.add(env_parallax_mat);
        let cid = state.alloc_cell().unwrap();
        let items = vec![
            OuterSubmitItem {
                ref_id: 1,
                mesh_id: meshes.add(Mesh::from(Cuboid::default())).id(),
                geom: make_quad_geom(1.0),
                material: m1,
                transform: Affine3A::IDENTITY,
                cast_shadow: false,
                blend_eligible: false,
                tree: None,
            },
            OuterSubmitItem {
                ref_id: 2,
                mesh_id: meshes.add(Mesh::from(Cuboid::default())).id(),
                geom: make_quad_geom(2.0),
                material: m2,
                transform: Affine3A::IDENTITY,
                cast_shadow: true,
                blend_eligible: false,
                tree: None,
            },
        ];
        let fb = state.add_cell_items(cid, Vec3::ZERO, &items, &materials);
        assert!(fb.is_empty(), "decal + env_cube + depth_map + uv_transform must all enter GPU arena");
        assert_eq!(state.cube_by_id.len(), 1);
        assert_eq!(state.tex_by_id.len(), 2);

        state.free_cell(cid);
        assert_eq!(state.cube_by_id.len(), 0, "cube slot leaked");
        assert_eq!(state.tex_by_id.len(), 0, "2D texture slot leaked");
        assert_eq!(state.cube_free.len(), (MAX_BINDLESS_CUBES - FIRST_DYNAMIC_CUBE_SLOT) as usize);
    }

    #[test]
    fn trimmed_bindless_len_tracks_high_water_when_partially_bound() {
        let mut slots: Vec<Option<u32>> = vec![None; 16_384];
        assert_eq!(trimmed_bindless_len(&slots, 3, true), 3);
        assert_eq!(trimmed_bindless_len(&slots, 3, false), 16_384);
        slots[1] = Some(99);
        assert_eq!(trimmed_bindless_len(&slots, 3, true), 3);
        slots[135] = Some(42);
        assert_eq!(trimmed_bindless_len(&slots, 3, true), 136);
        slots[135] = None;
        assert_eq!(trimmed_bindless_len(&slots, 3, true), 3);
    }
}
