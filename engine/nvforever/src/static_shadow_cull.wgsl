// Batched single-pass multi-view GPU-driven static shadow culling + 4-bucket
// `DrawIndexedIndirectArgs` compaction (Phase 3 optimization of CPU -> GPU offload).
//
// Reads a compact `shadow_caster_indices` SSBO (skipping all 12x12 distant and non-shadow
// outer-world instances) and loads each caster's `GpuOuterInstance` + `GpuOuterCell` ONCE
// into registers, testing all active shadow views in the current batch in a single compute
// dispatch with a single compute-to-draw barrier instead of per-view GPU pipeline flushes.
//
// Per-view buckets (4 contiguous ranges of `batch.max_draws_per_bucket` entries each):
//   0: Opaque, back-face culled (depth-only vertex shader)
//   1: Opaque, two-sided (depth-only vertex shader)
//   2: Alpha-tested, back-face culled (alpha-mask fragment discard)
//   3: Alpha-tested, two-sided (alpha-mask fragment discard)

struct ShadowBatchHeader {
    // x: caster_count (length of shadow_caster_indices)
    // y: view_count (number of views in this batch, 1..=MAX_BATCHED_SHADOW_VIEWS)
    // z: view_base (starting index in `cull_views` SSBO for this batch)
    // w: max_draws_per_bucket
    counts: vec4<u32>,
    // x: cell_count (MAX_OUTER_CELLS), y/z/w: unused
    limits: vec4<u32>,
}

struct ShadowCullView {
    // 6 inward-facing normalized world-space frustum planes: dot(p, n.xyz) + n.w >= 0 inside.
    // For directional cascades, plane 4 (near) is (0, 0, 0, 1e30) so casters between the sun
    // and the cascade near plane are never culled.
    frustum_planes: array<vec4<f32>, 6>,
    // xyz: point/spot light world position, w: light range (0.0 for directional lights)
    light_pos_range: vec4<f32>,
    // x: min_radius (small-caster texel cutoff for directional cascades; 0.0 for point/spot)
    // y: fixture_radius (128.0 for point/spot matching light_shadows::FIXTURE_RADIUS; 0.0 for dir)
    // z: fixture_margin_sq (256.0 = 16^2 for point/spot matching FIXTURE_MARGIN; 0.0 for dir)
    // w: unused
    params: vec4<f32>,
    // x: bits 0..2 = place_slot_mask (Slot A/B/C), bit 3 = is_directional; y/z/w: unused
    flags: vec4<u32>,
}

struct GpuOuterInstance {
    world_row0: vec4<f32>,
    world_row1: vec4<f32>,
    world_row2: vec4<f32>,
    // xyz: world AABB min, w: world bounding sphere radius
    world_aabb_min: vec4<f32>,
    // xyz: world AABB max, w: bitcast<f32>(flags)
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

struct GpuOuterCell {
    fade_step: u32,
    fade_mode: u32,
    reach_min: f32,
    reach_max: f32,
    // bit 0: active, bit 1: hidden, bit 2: is_distant, bit 3: casts_shadow
    flags: u32,
    // Seamless-doors place slot: 0 = Slot A (layer 0), 1 = Slot B (layer 5), 2 = Slot C (layer 27)
    place_slot: u32,
    _pad1: u32,
    _pad2: u32,
}

struct DrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

const INST_FLAG_ALPHA_TEST: u32 = 1u << 0u;
const INST_FLAG_TWO_SIDED: u32 = 1u << 1u;
const INST_FLAG_CAST_SHADOW: u32 = 1u << 2u;
const INST_FLAG_ACTIVE: u32 = 1u << 3u;

const CELL_FLAG_ACTIVE: u32 = 1u << 0u;
const CELL_FLAG_HIDDEN: u32 = 1u << 1u;
const CELL_FLAG_IS_DISTANT: u32 = 1u << 2u;
const CELL_FLAG_CASTS_SHADOW: u32 = 1u << 3u;

const FADE_MODE_OWN: u32 = 0u;
const FADE_MODE_UNDER: u32 = 1u;
const FADE_STEPS: u32 = 16u;

@group(0) @binding(0) var<uniform> batch: ShadowBatchHeader;
@group(0) @binding(1) var<storage, read> shadow_caster_indices: array<u32>;
@group(0) @binding(2) var<storage, read> instances: array<GpuOuterInstance>;
@group(0) @binding(3) var<storage, read> cells: array<GpuOuterCell>;
@group(0) @binding(4) var<storage, read> cull_views: array<ShadowCullView>;

@group(1) @binding(0) var<storage, read_write> bucket_counts: array<atomic<u32>>;
@group(1) @binding(1) var<storage, read_write> indirect_args: array<DrawIndexedIndirectArgs>;
@group(1) @binding(2) var<storage, read_write> compacted_instance_ids: array<u32>;

fn aabb_in_frustum(planes: array<vec4<f32>, 6>, aabb_min: vec3<f32>, aabb_max: vec3<f32>) -> bool {
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let p = planes[i];
        let pv = vec3<f32>(
            select(aabb_min.x, aabb_max.x, p.x >= 0.0),
            select(aabb_min.y, aabb_max.y, p.y >= 0.0),
            select(aabb_min.z, aabb_max.z, p.z >= 0.0),
        );
        if dot(p.xyz, pv) + p.w < 0.0 {
            return false;
        }
    }
    return true;
}

@compute @workgroup_size(64, 1, 1)
fn cs_shadow_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let caster_i = gid.x;
    if caster_i >= batch.counts.x {
        return;
    }

    let idx = shadow_caster_indices[caster_i];
    let inst = instances[idx];
    let inst_flags = bitcast<u32>(inst.world_aabb_max.w);
    if (inst_flags & INST_FLAG_ACTIVE) == 0u
        || (inst_flags & INST_FLAG_CAST_SHADOW) == 0u
        || inst.index_count == 0u
    {
        return;
    }
    if inst.cell_slot >= batch.limits.x {
        return;
    }

    let cell = cells[inst.cell_slot];
    if (cell.flags & CELL_FLAG_ACTIVE) == 0u
        || (cell.flags & CELL_FLAG_HIDDEN) != 0u
        || (cell.flags & CELL_FLAG_CASTS_SHADOW) == 0u
        || (cell.flags & CELL_FLAG_IS_DISTANT) != 0u
        || cell.place_slot >= 3u
    {
        return;
    }

    // Skip ring cells that are completely hidden by their fade or covered by a loaded cell.
    if (cell.fade_mode == FADE_MODE_OWN && cell.fade_step == 0u)
        || (cell.fade_mode == FADE_MODE_UNDER && cell.fade_step >= FADE_STEPS)
    {
        return;
    }

    let place_bit = 1u << cell.place_slot;
    let world_radius = inst.world_aabb_min.w;
    let aabb_min = inst.world_aabb_min.xyz;
    let aabb_max = inst.world_aabb_max.xyz;
    let is_alpha = (inst_flags & INST_FLAG_ALPHA_TEST) != 0u;
    let is_two_sided = (inst_flags & INST_FLAG_TWO_SIDED) != 0u;
    let bucket = select(0u, 2u, is_alpha) + select(0u, 1u, is_two_sided);

    let view_count = batch.counts.y;
    let view_base = batch.counts.z;
    let max_draws = batch.counts.w;

    for (var v: u32 = 0u; v < view_count; v = v + 1u) {
        let view = cull_views[view_base + v];

        // Seamless-doors place layer isolation (Slot A/B/C).
        if (view.flags.x & place_bit) == 0u {
            continue;
        }

        // Small-caster texel cutoff for directional cascades (`nvf_small_caster_texels`).
        if world_radius < view.params.x {
            continue;
        }

        // Point / spot lights: sphere-vs-AABB range rejection + lamp fixture proximity skip
        // (mirrors `light_shadows::skip_fixtures` with FIXTURE_RADIUS=128, FIXTURE_MARGIN=16).
        let light_range = view.light_pos_range.w;
        if light_range > 0.0 {
            let light_pos = view.light_pos_range.xyz;
            let clamped = clamp(light_pos, aabb_min, aabb_max);
            let diff = light_pos - clamped;
            let dist_sq = dot(diff, diff);
            if dist_sq > light_range * light_range {
                continue;
            }
            if view.params.y > 0.0 && world_radius <= view.params.y && dist_sq <= view.params.z {
                continue;
            }
        }

        if !aabb_in_frustum(view.frustum_planes, aabb_min, aabb_max) {
            continue;
        }

        let count_idx = v * 4u + bucket;
        let local_slot = atomicAdd(&bucket_counts[count_idx], 1u);
        if local_slot >= max_draws {
            continue;
        }

        let global_slot = count_idx * max_draws + local_slot;
        compacted_instance_ids[global_slot] = idx;
        indirect_args[global_slot] = DrawIndexedIndirectArgs(
            inst.index_count,
            1u,
            inst.first_index,
            inst.vertex_offset,
            global_slot,
        );
    }
}
