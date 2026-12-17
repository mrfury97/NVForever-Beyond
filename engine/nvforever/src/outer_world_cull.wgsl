// GPU-driven frustum, radial reach-band fade/dither, and previous-frame Hi-Z occlusion
// culling + 4-bucket `DrawIndexedIndirectArgs` compaction for static outer-world geometry
// (`full_detail.rs` 9x9 + `distant_objects.rs` 12x12, Phase 2 of CPU -> GPU offload).
//
// Buckets (4 contiguous ranges of `u.max_draws_per_bucket` entries each):
//   0: Opaque, back-face culled (no dither, not alpha-tested)
//   1: Opaque, two-sided (no dither, not alpha-tested)
//   2: Alpha-tested OR dither-fading, back-face culled
//   3: Alpha-tested OR dither-fading, two-sided

struct OuterCullUniforms {
    // xyz: camera Bevy world position, w: primary mip-feedback projection scale (viewport_h / tan(fov_y/2)), 0 disables
    cam_pos: vec4<f32>,
    // x: hiz_enabled (>0.5), y: max_mip, z: min_cull_dist, w: depth_bias
    hiz_params: vec4<f32>,
    // x: instance_count (high-water), y: max_draws_per_bucket, z: cell_count, w: flags
    counts: vec4<u32>,
    // Normalized world-space frustum planes: dot(p, n.xyz) + n.w >= 0 inside
    cam_planes: array<vec4<f32>, 6>,
    // Previous-frame clip_from_world matrix for Hi-Z depth pyramid occlusion culling
    prev_clip_from_world: mat4x4<f32>,
}

struct GpuOuterInstance {
    // 3x4 Bevy world-space affine transform (rows 0..2)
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
    // 0..=16 dither steps (`fade::STEPS`)
    fade_step: u32,
    // 0 = Own(k) (fading in), 1 = Under(k) (complement), 2 = Edge (distant at rest)
    fade_mode: u32,
    // Distant radial reach fade band [reach_min, reach_max] in game/Bevy world units
    reach_min: f32,
    reach_max: f32,
    // bit 0: active, bit 1: hidden, bit 2: is_distant, bit 3: casts_shadow
    flags: u32,
    // Seamless-doors place layer slot: 0 = Slot A (layer 0), 1 = Slot B (layer 5), 2 = Slot C (layer 27)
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

struct GpuCompactedDraw {
    instance_id: u32,
    dither_level: i32,
}

// Byte-for-byte mirror of `GpuOuterMaterial` (only texture slot indices are read here).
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

const INST_FLAG_ALPHA_TEST: u32 = 1u << 0u;
const INST_FLAG_TWO_SIDED: u32 = 1u << 1u;
const INST_FLAG_CAST_SHADOW: u32 = 1u << 2u;
const INST_FLAG_ACTIVE: u32 = 1u << 3u;
const INST_FLAG_FLIP_WINDING: u32 = 1u << 4u;
const INST_FLAG_SHADOW_ONLY: u32 = 1u << 5u;
const INST_FLAG_TERRAIN_BLEND: u32 = 1u << 6u;
const INST_FLAG_TREE_WIND: u32 = 1u << 7u;
const INST_FLAG_LEAF_ORDERS: u32 = 1u << 8u;

const CELL_FLAG_ACTIVE: u32 = 1u << 0u;
const CELL_FLAG_HIDDEN: u32 = 1u << 1u;
const CELL_FLAG_IS_DISTANT: u32 = 1u << 2u;

const FADE_MODE_OWN: u32 = 0u;
const FADE_MODE_UNDER: u32 = 1u;
const FADE_MODE_EDGE: u32 = 2u;

const FADE_STEPS: u32 = 16u;

@group(0) @binding(0) var<uniform> u: OuterCullUniforms;
@group(0) @binding(1) var<storage, read> instances: array<GpuOuterInstance>;
@group(0) @binding(2) var<storage, read> cells: array<GpuOuterCell>;
@group(0) @binding(3) var depth_pyramid: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> materials: array<GpuOuterMaterial>;

@group(1) @binding(0) var<storage, read_write> bucket_counts: array<atomic<u32>, 4>;
@group(1) @binding(1) var<storage, read_write> indirect_args: array<DrawIndexedIndirectArgs>;
@group(1) @binding(2) var<storage, read_write> compacted_draws: array<GpuCompactedDraw>;
@group(1) @binding(3) var<storage, read_write> mip_feedback: array<atomic<u32>>;

// Record required texel resolution for a bindless slot with read-before-atomicMax so L2 stays
// contention-free after the first visible instance updates the slot.
fn record_mip_slot(slot: u32, needed_side: u32) {
    if slot >= 3u && slot < arrayLength(&mip_feedback) {
        if needed_side > atomicLoad(&mip_feedback[slot]) {
            atomicMax(&mip_feedback[slot], needed_side);
        }
    }
}

// Exact GPU mirror of `distant_objects::edge_steps(d, reach)`:
// returns 0..=16 steps kept at distance `d` across `[reach_min, reach_max]`.
fn edge_steps(d: f32, reach_min: f32, reach_max: f32) -> u32 {
    if d < reach_min {
        return FADE_STEPS;
    }
    let span = max(reach_max - reach_min, 1.0);
    let hidden = u32(clamp(round(((d - reach_min) / span) * 16.0), 0.0, 16.0));
    return FADE_STEPS - hidden;
}

// Exact 6-plane frustum test against world-space AABB using positive vertex per plane.
fn aabb_in_frustum(aabb_min: vec3<f32>, aabb_max: vec3<f32>) -> bool {
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let p = u.cam_planes[i];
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

// Conservative previous-frame Hi-Z occlusion check against Bevy's min-filtered reverse-Z
// `ViewDepthPyramid` (1.0 = near, 0.0 = infinite far). Returns true ONLY when the closest
// projected AABB corner is strictly farther than all 4 occluder samples of the covering mip quad.
fn aabb_occluded_by_hiz(aabb_min: vec3<f32>, aabb_max: vec3<f32>, radius: f32, dist: f32) -> bool {
    if u.hiz_params.x < 0.5 || dist < u.hiz_params.z || radius >= dist * 0.45 {
        return false;
    }
    // Never Hi-Z cull an AABB containing or nearly touching the camera.
    let cam = u.cam_pos.xyz;
    let pad = vec3<f32>(32.0);
    if all(cam >= aabb_min - pad) && all(cam <= aabb_max + pad) {
        return false;
    }

    var uv_min = vec2<f32>(1.0, 1.0);
    var uv_max = vec2<f32>(0.0, 0.0);
    var max_ndc_z = 0.0;
    for (var i: u32 = 0u; i < 8u; i = i + 1u) {
        let corner = vec3<f32>(
            select(aabb_min.x, aabb_max.x, (i & 1u) != 0u),
            select(aabb_min.y, aabb_max.y, (i & 2u) != 0u),
            select(aabb_min.z, aabb_max.z, (i & 4u) != 0u),
        );
        let clip = u.prev_clip_from_world * vec4<f32>(corner, 1.0);
        if clip.w <= 0.001 {
            return false;
        }
        let inv_w = 1.0 / clip.w;
        let ndc_x = clip.x * inv_w;
        let ndc_y = clip.y * inv_w;
        let ndc_z = clip.z * inv_w;
        let uv = vec2<f32>(ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5);
        uv_min = min(uv_min, uv);
        uv_max = max(uv_max, uv);
        max_ndc_z = max(max_ndc_z, ndc_z);
    }

    // If the box straddled outside the previous frame's viewport, keep it visible to avoid
    // popping during fast camera turns.
    if uv_min.x < 0.0 || uv_min.y < 0.0 || uv_max.x > 1.0 || uv_max.y > 1.0 {
        return false;
    }
    if max_ndc_z >= 1.0 {
        return false;
    }

    let mip0_dims = vec2<f32>(textureDimensions(depth_pyramid, 0));
    let span_px = max((uv_max.x - uv_min.x) * mip0_dims.x, (uv_max.y - uv_min.y) * mip0_dims.y);
    let max_mip = i32(u.hiz_params.y);
    let mip = clamp(i32(ceil(log2(max(span_px, 1.0)))), 0, max_mip);
    let mip_dims = vec2<i32>(textureDimensions(depth_pyramid, mip));
    let dims_f = vec2<f32>(mip_dims);
    let p_min = clamp(vec2<i32>(floor(uv_min * dims_f)), vec2<i32>(0), mip_dims - vec2<i32>(1));
    let p_max = clamp(vec2<i32>(floor(uv_max * dims_f)), vec2<i32>(0), mip_dims - vec2<i32>(1));

    let d00 = textureLoad(depth_pyramid, p_min, mip).r;
    let d10 = textureLoad(depth_pyramid, vec2<i32>(p_max.x, p_min.y), mip).r;
    let d01 = textureLoad(depth_pyramid, vec2<i32>(p_min.x, p_max.y), mip).r;
    let d11 = textureLoad(depth_pyramid, p_max, mip).r;
    let min_occ_depth = min(min(d00, d10), min(d01, d11));

    return (max_ndc_z + u.hiz_params.w) < min_occ_depth;
}

@compute @workgroup_size(64, 1, 1)
fn cs_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= u.counts.x {
        return;
    }

    let inst = instances[idx];
    let inst_flags = bitcast<u32>(inst.world_aabb_max.w);
    if (inst_flags & INST_FLAG_ACTIVE) == 0u
        || (inst_flags & INST_FLAG_SHADOW_ONLY) != 0u
        || inst.index_count == 0u
    {
        return;
    }
    if inst.cell_slot >= u.counts.z {
        return;
    }

    let cell = cells[inst.cell_slot];
    if (cell.flags & CELL_FLAG_ACTIVE) == 0u || (cell.flags & CELL_FLAG_HIDDEN) != 0u {
        return;
    }
    if u.counts.w != 0u && (u.counts.w & (1u << cell.place_slot)) == 0u {
        return;
    }

    // Distance from camera to instance origin (matches Bevy's VisibilityRange distance).
    let inst_origin = vec3<f32>(inst.world_row0.w, inst.world_row1.w, inst.world_row2.w);
    let dist = length(inst_origin - u.cam_pos.xyz);

    // Exact fade / crossfade / radial reach-band dither level.
    // dither_level == 0 -> fully opaque (no dither)
    // dither_level in -15..=-1 -> fading in (`fade::drawn`)
    // dither_level in   1..=15 -> fading out / complement (`fade::complement` / `edge_range`)
    var dither_level: i32 = 0;
    let is_distant = (cell.flags & CELL_FLAG_IS_DISTANT) != 0u;
    if is_distant {
        if dist >= cell.reach_max {
            return;
        }
        let e = edge_steps(dist, cell.reach_min, cell.reach_max);
        if cell.fade_mode == FADE_MODE_EDGE {
            let h = FADE_STEPS - e;
            if h >= FADE_STEPS {
                return;
            }
            dither_level = i32(h);
        } else if cell.fade_mode == FADE_MODE_OWN {
            let eff = min(cell.fade_step, e);
            if eff == 0u {
                return;
            }
            dither_level = select(i32(eff) - 16, 0, eff >= FADE_STEPS);
        } else {
            // FADE_MODE_UNDER (complement capped by reach fade)
            let eff_k = max(cell.fade_step, FADE_STEPS - e);
            if eff_k >= FADE_STEPS {
                return;
            }
            dither_level = i32(eff_k);
        }
    } else {
        if cell.fade_mode == FADE_MODE_OWN {
            if cell.fade_step == 0u {
                return;
            }
            dither_level = select(i32(cell.fade_step) - 16, 0, cell.fade_step >= FADE_STEPS);
        } else {
            // FADE_MODE_UNDER (complement under loaded cell, or rebuilt predecessor)
            if cell.fade_step >= FADE_STEPS {
                return;
            }
            dither_level = i32(cell.fade_step);
        }
    }

    let aabb_min = inst.world_aabb_min.xyz;
    let aabb_max = inst.world_aabb_max.xyz;
    if !aabb_in_frustum(aabb_min, aabb_max) {
        return;
    }

    let center = (aabb_min + aabb_max) * 0.5;
    let center_dist = length(center - u.cam_pos.xyz);
    if aabb_occluded_by_hiz(aabb_min, aabb_max, inst.world_aabb_min.w, center_dist) {
        return;
    }

    // Phase 4 GPU Mip-Feedback (compute-side, zero impact on fragment Early-Z):
    // every visible instance that survived frustum + Hi-Z occlusion culling reports its exact
    // screen-projected texel demand (`2 * projected_px`) for all textures on its material.
    if u.cam_pos.w > 0.0 && inst.material_id < arrayLength(&materials) {
        let radius = inst.world_aabb_min.w;
        let needed_side = select(
            u32(clamp(((radius * u.cam_pos.w) / max(center_dist, 1e-3)) * 2.0, 1.0, 16384.0)),
            16384u,
            center_dist <= radius,
        );
        let mat = materials[inst.material_id];
        record_mip_slot(mat.base_tex_idx, needed_side);
        record_mip_slot(mat.normal_tex_idx, needed_side);
        record_mip_slot(mat.emissive_tex_idx, needed_side);
        record_mip_slot(mat.orm_tex_idx, needed_side);
        record_mip_slot(mat.depth_tex_idx, needed_side);
        record_mip_slot(mat.env_mask_tex_idx, needed_side);
    }

    let is_alpha_or_dither = ((inst_flags & INST_FLAG_ALPHA_TEST) != 0u) || (dither_level != 0);
    let is_two_sided = (inst_flags & INST_FLAG_TWO_SIDED) != 0u;
    let bucket = select(0u, 2u, is_alpha_or_dither) + select(0u, 1u, is_two_sided);

    let local_slot = atomicAdd(&bucket_counts[bucket], 1u);
    if local_slot >= u.counts.y {
        return;
    }

    var first_index = inst.first_index;
    if (inst_flags & INST_FLAG_LEAF_ORDERS) != 0u {
        let d_cam = u.cam_pos.xyz - inst_origin;
        let col0 = vec3<f32>(inst.world_row0.x, inst.world_row1.x, inst.world_row2.x);
        let col1 = vec3<f32>(inst.world_row0.y, inst.world_row1.y, inst.world_row2.y);
        let a = atan2(dot(d_cam, col1), dot(d_cam, col0));
        let k = u32((i32(round(a * (8.0 / 6.28318530718))) % 8 + 8) % 8);
        first_index = inst.first_index + k * inst.index_count;
    }

    let global_slot = bucket * u.counts.y + local_slot;
    compacted_draws[global_slot] = GpuCompactedDraw(idx, dither_level);
    indirect_args[global_slot] = DrawIndexedIndirectArgs(
        inst.index_count,
        1u,
        first_index,
        inst.vertex_offset,
        global_slot,
    );
}
