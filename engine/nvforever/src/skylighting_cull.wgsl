// Phase S2 World-Space Skylighting: GPU compute cull for OuterWorldGpu static casters
// overlapping the camera-centered 512x512 top-down orthographic box.

struct SkylightCullUniform {
    // xy: box min xz, zw: box max xz (Bevy world units)
    box_xz: vec4<f32>,
    // x: y_min, y: y_max, z: caster_count, w: max_draws_per_bucket
    params: vec4<f32>,
    // x: place_slot_mask (bitmask of Slot::A/B/C), y: caster_count (u32), z: max_draws_per_bucket (u32), w: unused
    counts: vec4<u32>,
}

struct GpuOuterInstance {
    world_row0: vec4<f32>,
    world_row1: vec4<f32>,
    world_row2: vec4<f32>,
    world_aabb_min: vec4<f32>,
    world_aabb_max: vec4<f32>,
    first_index: u32,
    index_count: u32,
    vertex_offset: i32,
    material_id: u32,
    cell_slot: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

// Must match `GpuOuterCell` in `outer_world_gpu.rs` & `static_shadow_cull.wgsl` byte-for-byte.
struct GpuOuterCell {
    fade_step: u32,
    fade_mode: u32,
    reach_min: f32,
    reach_max: f32,
    // bit 0: active, bit 1: hidden, bit 2: is_distant, bit 3: casts_shadow
    flags: u32,
    place_slot: u32,
    _pad1: u32,
    _pad2: u32,
}

struct GpuOuterMaterial {
    base_tex_idx: u32,
    normal_tex_idx: u32,
    emissive_tex_idx: u32,
    orm_tex_idx: u32,
    flags: u32,
    metal_gain: f32,
    emissive_exposure_weight: f32,
    depth_tex_idx: u32,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    pbr_params: vec4<f32>,
    uv_xform_0: vec4<f32>,
    uv_xform_1: vec4<f32>,
    env_params: vec4<f32>,
    env_how: vec4<f32>,
    env_mask_tex_idx: u32,
    env_cube_idx: u32,
    _pad0: u32,
    _pad1: u32,
}

struct DrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

const INST_FLAG_ALPHA_TEST: u32 = 1u << 0u;
const INST_FLAG_CAST_SHADOW: u32 = 1u << 2u;
const INST_FLAG_ACTIVE: u32 = 1u << 3u;

const CELL_FLAG_ACTIVE: u32 = 1u << 0u;
const CELL_FLAG_HIDDEN: u32 = 1u << 1u;
const CELL_FLAG_IS_DISTANT: u32 = 1u << 2u;
const CELL_FLAG_CASTS_SHADOW: u32 = 1u << 3u;

const FADE_MODE_OWN: u32 = 0u;
const FADE_MODE_UNDER: u32 = 1u;
const FADE_STEPS: u32 = 16u;

const MAT_FLAG_ALPHA_MASK: u32 = 1u << 8u;
const MAT_FLAG_TREE_LEAVES: u32 = 1u << 22u;

@group(0) @binding(0) var<uniform> cull_u: SkylightCullUniform;
@group(0) @binding(1) var<storage, read> outer_instances: array<GpuOuterInstance>;
@group(0) @binding(2) var<storage, read> outer_cells: array<GpuOuterCell>;
@group(0) @binding(3) var<storage, read> caster_indices: array<u32>;
@group(0) @binding(4) var<storage, read> outer_materials: array<GpuOuterMaterial>;

@group(1) @binding(0) var<storage, read_write> indirect_args: array<DrawIndexedIndirectArgs>;
@group(1) @binding(1) var<storage, read_write> bucket_counts: array<atomic<u32>>;
@group(1) @binding(2) var<storage, read_write> compacted_ids: array<u32>;

@compute @workgroup_size(64, 1, 1)
fn cs_skylight_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= cull_u.counts.y {
        return;
    }
    let inst_id = caster_indices[idx];
    let inst = outer_instances[inst_id];
    let inst_flags = bitcast<u32>(inst.world_aabb_max.w);
    if (inst_flags & INST_FLAG_ACTIVE) == 0u
        || (inst_flags & INST_FLAG_CAST_SHADOW) == 0u
        || inst.index_count == 0u
    {
        return;
    }
    if inst.cell_slot >= arrayLength(&outer_cells) {
        return;
    }
    let cell = outer_cells[inst.cell_slot];
    if (cell.flags & CELL_FLAG_ACTIVE) == 0u
        || (cell.flags & CELL_FLAG_HIDDEN) != 0u
        || (cell.flags & CELL_FLAG_IS_DISTANT) != 0u
        || (cell.flags & CELL_FLAG_CASTS_SHADOW) == 0u
        || cell.place_slot >= 3u
    {
        return;
    }
    if (cell.fade_mode == FADE_MODE_OWN && cell.fade_step == 0u)
        || (cell.fade_mode == FADE_MODE_UNDER && cell.fade_step >= FADE_STEPS)
    {
        return;
    }
    if ((1u << cell.place_slot) & cull_u.counts.x) == 0u {
        return;
    }

    let bmin = inst.world_aabb_min.xyz;
    let bmax = inst.world_aabb_max.xyz;
    if bmax.x < cull_u.box_xz.x || bmin.x > cull_u.box_xz.z
        || bmax.z < cull_u.box_xz.y || bmin.z > cull_u.box_xz.w
        || bmax.y < cull_u.params.x
    {
        return;
    }

    let mat = outer_materials[inst.material_id];
    let is_alpha = (inst_flags & INST_FLAG_ALPHA_TEST) != 0u
        || (mat.flags & (MAT_FLAG_ALPHA_MASK | MAT_FLAG_TREE_LEAVES)) != 0u;
    let bucket = select(0u, 1u, is_alpha);
    let max_per_bucket = cull_u.counts.z;
    let slot = atomicAdd(&bucket_counts[bucket], 1u);
    if slot >= max_per_bucket {
        atomicMin(&bucket_counts[bucket], max_per_bucket);
        return;
    }
    let out_idx = bucket * max_per_bucket + slot;
    compacted_ids[out_idx] = inst_id;
    indirect_args[out_idx] = DrawIndexedIndirectArgs(
        inst.index_count,
        1u,
        inst.first_index,
        inst.vertex_offset,
        out_idx,
    );
}
