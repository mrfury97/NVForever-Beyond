// GPU compute grass scatter, per-tuft frustum/distance/burn/Hi-Z occlusion culling,
// distance-compensated stochastic thinning, front-to-back near/mid ring + LOD1/LOD2 routing,
// prefix-sum compaction, and DrawIndexedIndirect argument generation (grass_gpu.rs).
//
// Placement rules mirror `fnv_world::grass::place_on` bit-for-bit:
//   - World-locked lattice of step `min_size` (`iMinGrassSize`)
//   - Identical Murmur-like hash(gi, gj, form_id ^ rotl16(texture_id), salt)
//   - Quadrant-exact 17x17 bilinear texture coverage (4 quadrants per pair)
//   - 65x65 SW->NE diagonal triangle height + packed unit normal per cell
//   - All 8 GRAS WaterRule modes and slope min/max bounds
//   - Live GrassBurn map culling (skipped dynamically when no fire is active)

struct ScatterUniforms {
    // xyz: camera world pos (Bevy space), w: fade_start (game units)
    cam_pos: vec4<f32>,
    // x: fade_range, y: lod1_distance, z: lod_enabled (>0.5), w: cast_shadows (>0.5)
    fade_lod: vec4<f32>,
    // x: min_size, y: density_scale, z: texture_threshold, w: wind_cull_pad
    grid_params: vec4<f32>,
    // x: thin_start, y: thin_strength (0 = off), z: lod2_distance, w: near_ring_distance
    thin_lod2: vec4<f32>,
    // x: hiz_enabled (>0.5), y: max_mip, z: min_cull_dist, w: depth_bias
    hiz_params: vec4<f32>,
    // x: gi_min, y: gj_min, z: lattice_w, w: lattice_h
    lattice_bounds: vec4<i32>,
    // x: cell_cx_min, y: cell_cy_min, z: num_draw_slots, w: flags (bit 0: has_shadow, bit 1: has_burn)
    cell_lookup_origin: vec4<i32>,
    // Normalized world-space frustum planes (dot(p, n.xyz) + n.w >= -radius)
    cam_planes: array<vec4<f32>, 6>,
    shadow_planes: array<vec4<f32>, 6>,
    // Previous-frame clip_from_world matrix for Hi-Z depth pyramid occlusion culling
    prev_clip_from_world: mat4x4<f32>,
}

struct GpuGrassCell {
    grid_x: i32,
    grid_y: i32,
    water_height: f32,
    has_water: u32,
    pair_start: u32,
    pair_count: u32,
    height_slot: u32,
    is_active: u32,
}

struct GpuGrassPair {
    cell_slot: u32,
    type_idx: u32,
    texture_id: u32,
    cov_slot: u32,
}

struct GpuGrassType {
    form_id: u32,
    density: f32,
    min_slope: f32,
    max_slope: f32,
    water_dist: f32,
    water_rule: u32,
    pos_range: f32,
    height_range: f32,
    color_range: f32,
    flags: u32, // bit 0: uniform_scaling, bit 1: fit_to_slope
    shape_start: u32,
    shape_count: u32,
    tuft_radius: f32,
    tuft_height: f32,
    _pad0: u32,
    _pad1: u32,
}

struct GpuGrassBucket {
    cam_lod0_near_slot: u32,
    cam_lod0_mid_slot: u32,
    cam_lod1_slot: u32,
    cam_lod2_slot: u32,
    shadow_slot: u32,
    flags: u32, // bit 0: has_lod1, bit 1: has_lod2
    _pad0: u32,
    _pad1: u32,
}

// Compact 24-byte packed plant instance (6 x 4B scalars, 50% bandwidth of previous 48B layout,
// doubling visible pool capacity to 1,048,576 plants in the exact same VRAM footprint).
struct GrassPlant {
    pos_x: f32,
    pos_y: f32,
    pos_z: f32,
    // bits 0..15: scale_x in [0..8) u16; bits 16..31: scale_y in [0..8) u16 (0.00012 precision)
    scale_xy: u32,
    // pack2x16snorm(vec2<f32>(normal.x, normal.y))
    normal_xy: u32,
    // bits 0..15: yaw [0..TAU) u16; bits 16..23: linear shade u8; bit 24: fit_to_slope; bit 25: far_lod
    yaw_shade_fit: u32,
}

struct DrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

const CELL_SIZE: f32 = 4096.0;
const HALF_CELL: f32 = 2048.0;
const HEIGHT_SIDE: u32 = 65u;
const HEIGHT_STRIDE: u32 = 4225u; // 65 * 65
const HEIGHT_SPACING: f32 = 64.0; // 4096 / 64
const QUAD_SIDE: u32 = 17u;
const QUAD_SPACING: f32 = 128.0; // 2048 / 16
const COV_U32_STRIDE: u32 = 289u; // 4 * 289 bytes = 1156 bytes = 289 u32s
const CELL_LOOKUP_SIDE: i32 = 16;
const MAX_DRAW_SLOTS: u32 = 1024u;
const MAX_VISIBLE_PLANTS: u32 = 1048576u;
const BURN_PATCH: f32 = 64.0;
const BURN_MAP: i32 = 512;
const TAU: f32 = 6.28318530718;
const RAD_TO_DEG: f32 = 57.2957795131;

// Group 0: Read-only scene/cell/terrain/type data + burn texture + previous-frame Hi-Z pyramid
@group(0) @binding(0) var<uniform> u: ScatterUniforms;
@group(0) @binding(1) var<storage, read> cell_lookup: array<u32>;
@group(0) @binding(2) var<storage, read> cells: array<GpuGrassCell>;
@group(0) @binding(3) var<storage, read> pairs: array<GpuGrassPair>;
@group(0) @binding(4) var<storage, read> types: array<GpuGrassType>;
@group(0) @binding(5) var<storage, read> buckets: array<GpuGrassBucket>;
@group(0) @binding(6) var<storage, read> height_grid: array<vec2<u32>>;
@group(0) @binding(7) var<storage, read> cov_grid: array<u32>;
@group(0) @binding(8) var burn_map: texture_2d<f32>;
@group(0) @binding(9) var depth_pyramid: texture_2d<f32>;

// Group 1: Read-write indirect args, scratch buffers, compact metadata, and final visible plants
@group(1) @binding(0) var<storage, read_write> indirect_args: array<DrawIndexedIndirectArgs>;
@group(1) @binding(1) var<storage, read_write> scratch_plants: array<GrassPlant>;
@group(1) @binding(2) var<storage, read_write> scratch_slots: array<u32>;
@group(1) @binding(3) var<storage, read_write> compact_meta: array<atomic<u32>>;
@group(1) @binding(4) var<storage, read_write> visible_plants: array<GrassPlant>;

fn rotl13(v: u32) -> u32 {
    return (v << 13u) | (v >> 19u);
}

fn grass_hash(a: i32, b: i32, c: u32, salt: u32) -> u32 {
    var h: u32 = 0x9E3779B9u;
    h ^= bitcast<u32>(a) * 0x85EBCA6Bu;
    h = rotl13(h) * 5u + 0xE6546B64u;
    h ^= bitcast<u32>(b) * 0x85EBCA6Bu;
    h = rotl13(h) * 5u + 0xE6546B64u;
    h ^= c * 0x85EBCA6Bu;
    h = rotl13(h) * 5u + 0xE6546B64u;
    h ^= salt * 0x85EBCA6Bu;
    h = rotl13(h) * 5u + 0xE6546B64u;
    h ^= h >> 16u;
    h *= 0x85EBCA6Bu;
    h ^= h >> 13u;
    h *= 0xC2B2AE35u;
    return h ^ (h >> 16u);
}

fn grass_unit(a: i32, b: i32, c: u32, salt: u32) -> f32 {
    return f32(grass_hash(a, b, c, salt) >> 8u) / 16777216.0;
}

fn cov_byte(cov_slot: u32, byte_idx: u32) -> f32 {
    let word = cov_grid[cov_slot * COV_U32_STRIDE + (byte_idx >> 2u)];
    let shift = (byte_idx & 3u) * 8u;
    return f32((word >> shift) & 0xFFu) / 255.0;
}

fn sample_coverage(cov_slot: u32, lx: f32, ly: f32) -> f32 {
    let qx = select(0u, 1u, lx >= HALF_CELL);
    let qy = select(0u, 1u, ly >= HALF_CELL);
    let quad_base = (qy * 2u + qx) * 289u;
    let uu = clamp((lx - f32(qx) * HALF_CELL) / QUAD_SPACING, 0.0, 16.0);
    let vv = clamp((ly - f32(qy) * HALF_CELL) / QUAD_SPACING, 0.0, 16.0);
    let c = min(u32(floor(uu)), 15u);
    let r = min(u32(floor(vv)), 15u);
    let fu = uu - f32(c);
    let fv = vv - f32(r);
    let a00 = cov_byte(cov_slot, quad_base + r * QUAD_SIDE + c);
    let a10 = cov_byte(cov_slot, quad_base + r * QUAD_SIDE + (c + 1u));
    let a01 = cov_byte(cov_slot, quad_base + (r + 1u) * QUAD_SIDE + c);
    let a11 = cov_byte(cov_slot, quad_base + (r + 1u) * QUAD_SIDE + (c + 1u));
    return mix(mix(a00, a10, fu), mix(a01, a11, fu), fv);
}

fn unpack_normal(packed: u32) -> vec3<f32> {
    let xy = unpack2x16snorm(packed);
    let z = sqrt(max(0.0, 1.0 - dot(xy, xy)));
    return vec3<f32>(xy.x, xy.y, z);
}

struct SurfaceSample {
    height: f32,
    normal: vec3<f32>,
}

fn sample_surface(height_slot: u32, lx: f32, ly: f32) -> SurfaceSample {
    let base = height_slot * HEIGHT_STRIDE;
    let fx = clamp(lx / HEIGHT_SPACING, 0.0, 64.0);
    let fy = clamp(ly / HEIGHT_SPACING, 0.0, 64.0);
    let c = min(u32(floor(fx)), 63u);
    let r = min(u32(floor(fy)), 63u);
    let uu = fx - f32(c);
    let vv = fy - f32(r);

    let i00 = base + r * HEIGHT_SIDE + c;
    let i10 = i00 + 1u;
    let i01 = i00 + HEIGHT_SIDE;
    let i11 = i01 + 1u;

    let d00 = height_grid[i00];
    let d10 = height_grid[i10];
    let d01 = height_grid[i01];
    let d11 = height_grid[i11];

    let h00 = bitcast<f32>(d00.x);
    let h10 = bitcast<f32>(d10.x);
    let h01 = bitcast<f32>(d01.x);
    let h11 = bitcast<f32>(d11.x);

    // SW -> NE diagonal triangle rule matching `fnv_world::land_surface::triangle_height`
    var h: f32;
    if uu >= vv {
        h = h00 + uu * (h10 - h00) + vv * (h11 - h10);
    } else {
        h = h00 + vv * (h01 - h00) + uu * (h11 - h01);
    }

    let n00 = unpack_normal(d00.y);
    let n10 = unpack_normal(d10.y);
    let n01 = unpack_normal(d01.y);
    let n11 = unpack_normal(d11.y);
    let n_mix = mix(mix(n00, n10, uu), mix(n01, n11, uu), vv);
    let n_len = length(n_mix);
    let normal = select(vec3<f32>(0.0, 0.0, 1.0), n_mix / n_len, n_len > 1e-6);

    return SurfaceSample(h, normal);
}

fn water_rule_allows(rule: u32, height: f32, amount: f32, water: f32, has_water: bool) -> bool {
    if !has_water {
        // BelowAtLeast (2) and BelowAtMost (3) disallow when there is no water.
        return rule != 2u && rule != 3u;
    }
    let d = height - water;
    switch rule {
        case 0u: { return d >= amount; }                  // AboveAtLeast
        case 1u: { return d >= 0.0 && d <= amount; }      // AboveAtMost
        case 2u: { return -d >= amount; }                 // BelowAtLeast
        case 3u: { return d <= 0.0 && -d <= amount; }     // BelowAtMost
        case 4u: { return abs(d) >= amount; }             // EitherAtLeast
        case 5u: { return abs(d) <= amount; }             // EitherAtMost
        case 6u: { return d <= amount; }                  // EitherAtMostAbove
        case 7u: { return -d <= amount; }                 // EitherAtMostBelow
        default: { return true; }
    }
}

fn burn_at(world_bevy: vec3<f32>) -> f32 {
    let sq = vec2<i32>(floor(vec2<f32>(world_bevy.x, -world_bevy.z) / BURN_PATCH));
    let t = ((sq % BURN_MAP) + BURN_MAP) % BURN_MAP;
    return textureLoad(burn_map, t, 0).r;
}

fn sphere_in_cam_frustum(center: vec3<f32>, radius: f32) -> bool {
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let p = u.cam_planes[i];
        if dot(p.xyz, center) + p.w < -radius {
            return false;
        }
    }
    return true;
}

fn sphere_in_shadow_frustum(center: vec3<f32>, radius: f32) -> bool {
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let p = u.shadow_planes[i];
        if dot(p.xyz, center) + p.w < -radius {
            return false;
        }
    }
    return true;
}

// Conservative previous-frame Hi-Z occlusion check against Bevy's min-filtered reverse-Z
// `ViewDepthPyramid` (1.0 = near, 0.0 = infinite far). Returns true ONLY when the tuft's
// closest AABB corner is strictly farther than the farthest occluder across the covering 2x2 mip quad.
fn sphere_occluded_by_hiz(center: vec3<f32>, radius: f32, dist: f32) -> bool {
    if u.hiz_params.x < 0.5 || dist < u.hiz_params.z || radius >= dist * 0.45 {
        return false;
    }
    var uv_min = vec2<f32>(1.0, 1.0);
    var uv_max = vec2<f32>(0.0, 0.0);
    var max_ndc_z = 0.0;
    for (var i: u32 = 0u; i < 8u; i = i + 1u) {
        let ox = select(-radius, radius, (i & 1u) != 0u);
        let oy = select(-radius, radius, (i & 2u) != 0u);
        let oz = select(-radius, radius, (i & 4u) != 0u);
        let clip = u.prev_clip_from_world * vec4<f32>(center + vec3<f32>(ox, oy, oz), 1.0);
        if clip.w <= 1e-4 {
            return false;
        }
        let ndc = clip.xyz / clip.w;
        if ndc.z >= 1.0 {
            return false;
        }
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        uv_min = min(uv_min, uv);
        uv_max = max(uv_max, uv);
        max_ndc_z = max(max_ndc_z, ndc.z);
    }
    // Keep screen-border tufts conservatively visible so fast camera pans never pop at edges.
    if uv_min.x < 0.015 || uv_min.y < 0.015 || uv_max.x > 0.985 || uv_max.y > 0.985 {
        return false;
    }
    let mip0_size = vec2<f32>(textureDimensions(depth_pyramid, 0));
    let span_px = (uv_max - uv_min) * mip0_size;
    let max_mip = i32(u.hiz_params.y);
    let mip = clamp(i32(ceil(log2(max(max(span_px.x, span_px.y), 1.0)))), 0, max_mip);
    let mip_size = vec2<i32>(textureDimensions(depth_pyramid, mip));
    let max_coord = max(mip_size - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let base = clamp(vec2<i32>(floor(uv_min * vec2<f32>(mip_size))), vec2<i32>(0, 0), max_coord);
    let c1 = min(base + vec2<i32>(1, 0), max_coord);
    let c2 = min(base + vec2<i32>(0, 1), max_coord);
    let c3 = min(base + vec2<i32>(1, 1), max_coord);
    let d0 = textureLoad(depth_pyramid, base, mip).x;
    let d1 = textureLoad(depth_pyramid, c1, mip).x;
    let d2 = textureLoad(depth_pyramid, c2, mip).x;
    let d3 = textureLoad(depth_pyramid, c3, mip).x;
    let occluder_z = min(min(d0, d1), min(d2, d3));
    return max_ndc_z < (occluder_z - u.hiz_params.w);
}

fn pack_plant(
    gx: f32,
    gy: f32,
    gz: f32,
    sx: f32,
    sy: f32,
    normal: vec3<f32>,
    yaw: f32,
    shade: f32,
    fit_to_slope: bool,
    is_far_lod: bool,
) -> GrassPlant {
    let sx_u = u32(clamp(sx / 8.0, 0.0, 1.0) * 65535.0 + 0.5) & 0xFFFFu;
    let sy_u = u32(clamp(sy / 8.0, 0.0, 1.0) * 65535.0 + 0.5) & 0xFFFFu;
    let yaw_u = u32(clamp(yaw / TAU, 0.0, 1.0) * 65535.0 + 0.5) & 0xFFFFu;
    let shade_u = u32(clamp(shade, 0.0, 1.0) * 255.0 + 0.5) & 0xFFu;
    let fit_bit = select(0u, 1u << 24u, fit_to_slope);
    let far_bit = select(0u, 1u << 25u, is_far_lod);
    return GrassPlant(
        gx,
        gy,
        gz,
        sx_u | (sy_u << 16u),
        pack2x16snorm(normal.xy),
        yaw_u | (shade_u << 16u) | fit_bit | far_bit,
    );
}

// Per-thread local batching reduces global scratch atomic contention when a lattice cell
// emits multiple grass types or camera + shadow instances.
const LOCAL_BATCH_CAP: u32 = 6u;

fn flush_local_batch(
    local_plants: ptr<function, array<GrassPlant, 6>>,
    local_slots: ptr<function, array<u32, 6>>,
    local_n: ptr<function, u32>,
) {
    let n = *local_n;
    if n == 0u {
        return;
    }
    let base = atomicAdd(&compact_meta[2u * MAX_DRAW_SLOTS], n);
    for (var i: u32 = 0u; i < n; i = i + 1u) {
        let dst = base + i;
        if dst < MAX_VISIBLE_PLANTS {
            let slot = (*local_slots)[i];
            scratch_plants[dst] = (*local_plants)[i];
            scratch_slots[dst] = slot;
            atomicAdd(&indirect_args[slot].instance_count, 1u);
        }
    }
    *local_n = 0u;
}

@compute @workgroup_size(8, 8, 1)
fn scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lx_idx = i32(gid.x);
    let ly_idx = i32(gid.y);
    if lx_idx >= u.lattice_bounds.z || ly_idx >= u.lattice_bounds.w {
        return;
    }

    let gi = u.lattice_bounds.x + lx_idx;
    let gj = u.lattice_bounds.y + ly_idx;
    let min_size = u.grid_params.x;
    let density_scale = u.grid_params.y;
    if min_size <= 1.0 || density_scale <= 0.0 {
        return;
    }

    let wx_game = (f32(gi) + 0.5) * min_size;
    let wy_game = (f32(gj) + 0.5) * min_size;
    let cx = i32(floor(wx_game / CELL_SIZE));
    let cy = i32(floor(wy_game / CELL_SIZE));

    let dx_cell = cx - u.cell_lookup_origin.x;
    let dy_cell = cy - u.cell_lookup_origin.y;
    if dx_cell < 0 || dx_cell >= CELL_LOOKUP_SIDE || dy_cell < 0 || dy_cell >= CELL_LOOKUP_SIDE {
        return;
    }

    let cell_slot = cell_lookup[u32(dy_cell * CELL_LOOKUP_SIDE + dx_cell)];
    if cell_slot == 0xFFFFFFFFu {
        return;
    }
    let cell = cells[cell_slot];
    if cell.is_active == 0u || cell.grid_x != cx || cell.grid_y != cy {
        return;
    }

    let origin_x = f32(cx) * CELL_SIZE;
    let origin_y = f32(cy) * CELL_SIZE;
    let lx_c = wx_game - origin_x;
    let ly_c = wy_game - origin_y;

    let fade_start = u.cam_pos.w;
    let fade_range = u.fade_lod.x;
    let fade_end = fade_start + fade_range;
    let lod1_dist = u.fade_lod.y;
    let lod_enabled = u.fade_lod.z > 0.5;
    let u_flags = u.cell_lookup_origin.w;
    let cast_shadows = u.fade_lod.w > 0.5 && (u_flags & 1) != 0;
    let has_burn = (u_flags & 2) != 0;
    let tex_thresh = u.grid_params.z;
    let wind_pad = u.grid_params.w;

    let thin_start = u.thin_lod2.x;
    let thin_strength = u.thin_lod2.y;
    let lod2_dist = u.thin_lod2.z;
    let near_ring_dist = u.thin_lod2.w;

    var local_plants: array<GrassPlant, 6>;
    var local_slots: array<u32, 6>;
    var local_n: u32 = 0u;

    for (var pi: u32 = 0u; pi < cell.pair_count; pi = pi + 1u) {
        let pair = pairs[cell.pair_start + pi];
        let g = types[pair.type_idx];
        let seed = g.form_id ^ ((pair.texture_id << 16u) | (pair.texture_id >> 16u));

        let chance = min((min(g.density, 100.0) / 100.0) * density_scale, 1.0);
        if grass_unit(gi, gj, seed, 0u) >= chance {
            continue;
        }

        let r = max(g.pos_range, 0.0);
        let lx = clamp(lx_c + (grass_unit(gi, gj, seed, 1u) * 2.0 - 1.0) * r, 0.0, CELL_SIZE);
        let ly = clamp(ly_c + (grass_unit(gi, gj, seed, 2u) * 2.0 - 1.0) * r, 0.0, CELL_SIZE);

        if sample_coverage(pair.cov_slot, lx, ly) <= tex_thresh {
            continue;
        }

        let surf = sample_surface(cell.height_slot, lx, ly);
        if !water_rule_allows(g.water_rule, surf.height, g.water_dist, cell.water_height, cell.has_water != 0u) {
            continue;
        }

        let slope = acos(clamp(surf.normal.z, -1.0, 1.0)) * RAD_TO_DEG;
        if slope < g.min_slope || slope > g.max_slope {
            continue;
        }

        let gx = origin_x + lx;
        let gy = origin_y + ly;
        let gz = surf.height;
        let foot_bevy = vec3<f32>(gx, gz, -gy);

        let dist = distance(u.cam_pos.xyz, foot_bevy);
        if dist >= fade_end + g.tuft_radius + wind_pad {
            continue;
        }

        // Distance-compensated stochastic thinning: smoothly thins mid/far tufts while widening
        // survivors by sqrt(1 / keep) to preserve full carpet coverage at a fraction of the cost.
        var thin_widen = 1.0;
        if thin_strength > 0.001 && dist > thin_start {
            let denom = max(fade_end - thin_start, 1000.0);
            let t_thin = clamp((dist - thin_start) / denom, 0.0, 1.0);
            let smooth_t = t_thin * t_thin * (3.0 - 2.0 * t_thin);
            let keep = 1.0 - thin_strength * smooth_t;
            if grass_unit(gi, gj, seed, 6u) >= keep {
                continue;
            }
            thin_widen = clamp(inverseSqrt(max(keep, 0.15)), 1.0, 1.75);
        }

        // Skip burn texture fetch completely when no grass fire is active anywhere in the world.
        if has_burn {
            if burn_at(foot_bevy) >= 0.99 {
                continue;
            }
        }

        let up = max(1.0 + (grass_unit(gi, gj, seed, 3u) * 2.0 - 1.0) * g.height_range, 0.05);
        let uniform_scale = (g.flags & 1u) != 0u;
        let fit_to_slope = (g.flags & 2u) != 0u;
        let sx = select(1.0, up, uniform_scale) * thin_widen;
        let sy = up;
        let yaw = grass_unit(gi, gj, seed, 4u) * TAU;
        let shade_raw = clamp(1.0 - grass_unit(gi, gj, seed, 5u) * max(g.color_range, 0.0), 0.0, 1.0);
        let shade = pow(shade_raw, 2.2);

        let cull_center = foot_bevy + vec3<f32>(0.0, 0.5 * g.tuft_height * sy, 0.0);
        let cull_radius = max(g.tuft_radius * sx, 0.65 * g.tuft_height * sy) + wind_pad;

        var in_cam = sphere_in_cam_frustum(cull_center, cull_radius);
        let in_shadow = cast_shadows && sphere_in_shadow_frustum(cull_center, cull_radius);
        if !in_cam && !in_shadow {
            continue;
        }

        // Previous-frame Hi-Z occlusion culling (camera only; shadows still cast from occluded tufts).
        if in_cam && sphere_occluded_by_hiz(cull_center, cull_radius, dist) {
            in_cam = false;
            if !in_shadow {
                continue;
            }
        }

        let use_lod2 = lod_enabled && (dist >= lod2_dist);
        let use_lod1 = lod_enabled && (dist >= lod1_dist);
        let is_near = dist < near_ring_dist;
        let is_far_lod = dist >= max(lod1_dist, 2200.0);

        let plant = pack_plant(gx, gy, gz, sx, sy, surf.normal, yaw, shade, fit_to_slope, is_far_lod);

        for (var si: u32 = 0u; si < g.shape_count; si = si + 1u) {
            let b = buckets[g.shape_start + si];
            let has_lod1 = (b.flags & 1u) != 0u;
            let has_lod2 = (b.flags & 2u) != 0u;
            if in_cam {
                var cam_slot = select(b.cam_lod0_mid_slot, b.cam_lod0_near_slot, is_near);
                if use_lod2 && has_lod2 {
                    cam_slot = b.cam_lod2_slot;
                } else if use_lod1 && has_lod1 {
                    cam_slot = b.cam_lod1_slot;
                }
                if cam_slot < MAX_DRAW_SLOTS {
                    if local_n >= LOCAL_BATCH_CAP {
                        flush_local_batch(&local_plants, &local_slots, &local_n);
                    }
                    local_plants[local_n] = plant;
                    local_slots[local_n] = cam_slot;
                    local_n = local_n + 1u;
                }
            }
            if in_shadow && b.shadow_slot < MAX_DRAW_SLOTS {
                if local_n >= LOCAL_BATCH_CAP {
                    flush_local_batch(&local_plants, &local_slots, &local_n);
                }
                local_plants[local_n] = plant;
                local_slots[local_n] = b.shadow_slot;
                local_n = local_n + 1u;
            }
        }
    }

    flush_local_batch(&local_plants, &local_slots, &local_n);
}

@compute @workgroup_size(1, 1, 1)
fn prefix_sum() {
    let num_slots = min(u32(max(u.cell_lookup_origin.z, 0)), MAX_DRAW_SLOTS);
    var offset: u32 = 0u;
    for (var s: u32 = 0u; s < num_slots; s = s + 1u) {
        let raw_count = atomicLoad(&indirect_args[s].instance_count);
        let remaining = select(0u, MAX_VISIBLE_PLANTS - offset, offset < MAX_VISIBLE_PLANTS);
        let clamped = min(raw_count, remaining);
        atomicStore(&indirect_args[s].instance_count, clamped);
        indirect_args[s].first_instance = offset;
        atomicStore(&compact_meta[s], offset);
        atomicStore(&compact_meta[MAX_DRAW_SLOTS + s], offset + clamped);
        offset = offset + clamped;
    }

    let total_scratch = min(atomicLoad(&compact_meta[2u * MAX_DRAW_SLOTS]), MAX_VISIBLE_PLANTS);
    let groups_x = (total_scratch + 63u) / 64u;
    atomicStore(&compact_meta[2u * MAX_DRAW_SLOTS + 1u], groups_x);
    atomicStore(&compact_meta[2u * MAX_DRAW_SLOTS + 2u], 1u);
    atomicStore(&compact_meta[2u * MAX_DRAW_SLOTS + 3u], 1u);
}

@compute @workgroup_size(64, 1, 1)
fn compact(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let total_scratch = min(atomicLoad(&compact_meta[2u * MAX_DRAW_SLOTS]), MAX_VISIBLE_PLANTS);
    if idx >= total_scratch {
        return;
    }
    let slot = scratch_slots[idx];
    if slot >= MAX_DRAW_SLOTS {
        return;
    }
    let dst = atomicAdd(&compact_meta[slot], 1u);
    let lim = atomicLoad(&compact_meta[MAX_DRAW_SLOTS + slot]);
    if dst < lim {
        visible_plants[dst] = scratch_plants[idx];
    }
}
