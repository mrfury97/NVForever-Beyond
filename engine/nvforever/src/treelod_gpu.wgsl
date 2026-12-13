// GPU-driven distant tree billboard culling, prefix-sum compaction, and DrawIndexedIndirect
// argument generation (treelod_gpu.rs).
//
// Pass 1 (`cull`): tests every uploaded distant tree instance against:
//   - cell square-distance reach (`square_distance(cam_xy, cell, 1) < reach`, exact parity
//     with `treelod::cells_within`)
//   - the 64x64 camera-centered cell fade mask (`fade_step >= FADE_STEPS` -> early cull)
//   - 6 camera frustum planes against the tree's upright bounding box
//   Surviving instances increment their species's atomic `instance_count` and append a
//   12-byte scratch record carrying `(tree_idx, local_idx, species_id | (fade_step << 16))`.
// Pass 2 (`prefix_sum`): computes exclusive `first_instance` offsets across `0..species_count`
//   and writes `DispatchIndirectArgs` for Pass 3 into `meta[1..=3]`.
// Pass 3 (`compact`): indirect-dispatched scatter of surviving instances into the shared
//   `visible_trees` storage buffer read by `tree.wesl` (`TREE_BILLBOARD_GPU`).

struct TreeCullUniforms {
    // x: cam_game_x, y: cam_game_y, z: reach (game units), w: unused
    cam_game_xy_reach: vec4<f32>,
    // x: fade_origin_x, y: fade_origin_y, z: instance_count, w: species_count
    grid_counts: vec4<i32>,
    // Normalized Bevy world-space frustum planes (dot(center, n.xyz) + n.w >= -r)
    cam_planes: array<vec4<f32>, 6>,
}

struct GpuTreeInstance {
    pos_x: f32,
    pos_y: f32,
    pos_z: f32,
    half_width: f32,
    height: f32,
    cell_x: i32,
    cell_y: i32,
    species_id: u32,
}

struct GpuVisibleTree {
    pos_x: f32,
    pos_y: f32,
    pos_z: f32,
    half_width: f32,
    height: f32,
    fade_step: u32,
    _pad0: u32,
    _pad1: u32,
}

struct GpuScratchTree {
    tree_idx: u32,
    local_idx: u32,
    species_and_fade: u32,
}

struct DrawIndexedIndirectArgs {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

const CELL_SIZE: f32 = 4096.0;
const FADE_GRID_SIDE: i32 = 64;
const FADE_STEPS: u32 = 16u;
const MAX_TREE_SPECIES: u32 = 64u;
const MAX_TREE_INSTANCES: u32 = 65536u;

@group(0) @binding(0) var<uniform> u: TreeCullUniforms;
@group(0) @binding(1) var<storage, read> instances: array<GpuTreeInstance>;
@group(0) @binding(2) var<storage, read> cell_fade: array<u32>;

@group(1) @binding(0) var<storage, read_write> indirect_args: array<DrawIndexedIndirectArgs>;
@group(1) @binding(1) var<storage, read_write> scratch: array<GpuScratchTree>;
// cull_meta[0]: total surviving instances written to `scratch`
// cull_meta[1..=3]: DispatchIndirectArgs (groups_x, 1, 1) for `compact`
@group(1) @binding(2) var<storage, read_write> cull_meta: array<atomic<u32>>;
@group(1) @binding(3) var<storage, read_write> visible_trees: array<GpuVisibleTree>;

fn aabb_in_frustum(center: vec3<f32>, extents: vec3<f32>) -> bool {
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let pl = u.cam_planes[i];
        let r = dot(extents, abs(pl.xyz));
        if (dot(center, pl.xyz) + pl.w < -r) {
            return false;
        }
    }
    return true;
}

@compute @workgroup_size(64, 1, 1)
fn cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let instance_count = u32(max(u.grid_counts.z, 0));
    if (idx >= instance_count) {
        return;
    }

    let species_count = min(u32(max(u.grid_counts.w, 0)), MAX_TREE_SPECIES);
    let t = instances[idx];
    if (t.species_id >= species_count) {
        return;
    }

    let reach = u.cam_game_xy_reach.z;
    if (reach <= 0.0) {
        return;
    }

    // Exact match to `lod::square_distance(cam_xy, (cell_x, cell_y), 1) < reach`.
    let x0 = f32(t.cell_x) * CELL_SIZE;
    let y0 = f32(t.cell_y) * CELL_SIZE;
    let dx = max(max(x0 - u.cam_game_xy_reach.x, u.cam_game_xy_reach.x - (x0 + CELL_SIZE)), 0.0);
    let dy = max(max(y0 - u.cam_game_xy_reach.y, u.cam_game_xy_reach.y - (y0 + CELL_SIZE)), 0.0);
    if (dx * dx + dy * dy >= reach * reach) {
        return;
    }

    // Cell fade mask lookup (64x64 grid around camera cell); `fade_step >= 16` means the
    // loaded or full-detail ring cell already draws its 3D trees in full -> early cull.
    var fade_step: u32 = 0u;
    let fx = t.cell_x - u.grid_counts.x;
    let fy = t.cell_y - u.grid_counts.y;
    if (fx >= 0 && fx < FADE_GRID_SIDE && fy >= 0 && fy < FADE_GRID_SIDE) {
        fade_step = cell_fade[u32(fy) * u32(FADE_GRID_SIDE) + u32(fx)];
    }
    if (fade_step >= FADE_STEPS) {
        return;
    }

    // Bevy world-space bounding box matching `game_to_bevy`: (x, z, -y).
    let half_h = 0.5 * t.height;
    let center = vec3<f32>(t.pos_x, t.pos_z + half_h, -t.pos_y);
    let extents = vec3<f32>(t.half_width, half_h, t.half_width);
    if (!aabb_in_frustum(center, extents)) {
        return;
    }

    let local_idx = atomicAdd(&indirect_args[t.species_id].instance_count, 1u);
    let scratch_idx = atomicAdd(&cull_meta[0], 1u);
    if (scratch_idx < MAX_TREE_INSTANCES) {
        scratch[scratch_idx] = GpuScratchTree(
            idx,
            local_idx,
            (t.species_id & 0xFFFFu) | ((fade_step & 0xFFu) << 16u),
        );
    }
}

@compute @workgroup_size(1, 1, 1)
fn prefix_sum() {
    let species_count = min(u32(max(u.grid_counts.w, 0)), MAX_TREE_SPECIES);
    var offset: u32 = 0u;
    for (var s: u32 = 0u; s < species_count; s = s + 1u) {
        let raw_count = atomicLoad(&indirect_args[s].instance_count);
        let remaining = select(0u, MAX_TREE_INSTANCES - offset, offset < MAX_TREE_INSTANCES);
        let clamped = min(raw_count, remaining);
        atomicStore(&indirect_args[s].instance_count, clamped);
        indirect_args[s].first_instance = offset;
        offset = offset + clamped;
    }

    let total_scratch = min(atomicLoad(&cull_meta[0]), MAX_TREE_INSTANCES);
    let groups_x = (total_scratch + 63u) / 64u;
    atomicStore(&cull_meta[1], groups_x);
    atomicStore(&cull_meta[2], 1u);
    atomicStore(&cull_meta[3], 1u);
}

@compute @workgroup_size(64, 1, 1)
fn compact(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let total_scratch = min(atomicLoad(&cull_meta[0]), MAX_TREE_INSTANCES);
    if (idx >= total_scratch) {
        return;
    }

    let s = scratch[idx];
    let species_id = s.species_and_fade & 0xFFFFu;
    let fade_step = (s.species_and_fade >> 16u) & 0xFFu;
    if (species_id >= MAX_TREE_SPECIES) {
        return;
    }

    let count = atomicLoad(&indirect_args[species_id].instance_count);
    if (s.local_idx >= count) {
        return;
    }

    let dst = indirect_args[species_id].first_instance + s.local_idx;
    if (dst >= MAX_TREE_INSTANCES) {
        return;
    }

    let t = instances[s.tree_idx];
    visible_trees[dst] = GpuVisibleTree(
        t.pos_x,
        t.pos_y,
        t.pos_z,
        t.half_width,
        t.height,
        fade_step,
        0u,
        0u,
    );
}
