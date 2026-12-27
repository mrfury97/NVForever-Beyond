// Phase S2 World-Space Skylighting: Top-down orthographic heightmap depth pass
// (Depth32Float, CompareFunction::Greater, clear 0.0 -> highest occluder Y wins).
//
// OuterWorldGpu indirect static casters (`vs_outer_opaque`, `vs_outer_alpha`, `fs_outer_alpha`).

enable wgpu_binding_array;

struct SkylightDrawUniform {
    // xy: snapped ortho center xz, z: 1.0 / world_span, w: unused
    origin_span: vec4<f32>,
    // x: y_min, y: 1.0 / y_range, z, w: unused
    y_params: vec4<f32>,
    // World-space leaf-card basis for top-down view (+X right, -Z up).
    view_right: vec4<f32>,
    view_up: vec4<f32>,
}

struct OuterTreeWind {
    wind: vec4<f32>,
    previous_wind: vec4<f32>,
    time_info: vec4<f32>,
    frame_info: vec4<u32>,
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

const VERT_FLAG_HAS_UV: u32 = 1u << 0u;
const VERT_FLAG_HAS_COLOR: u32 = 1u << 2u;
const VERT_FLAG_HAS_LEAF_CORNER: u32 = 1u << 3u;
const INST_FLAG_TREE_WIND: u32 = 1u << 7u;
const MAT_FLAG_HAS_BASE_TEX: u32 = 1u << 0u;
const MAT_FLAG_ALPHA_MASK: u32 = 1u << 8u;
const MAT_FLAG_UV_XFORM: u32 = 1u << 20u;
const MAT_FLAG_TREE_LEAVES: u32 = 1u << 22u;

@group(0) @binding(0) var<uniform> draw_u: SkylightDrawUniform;
@group(0) @binding(1) var<storage, read> compacted_ids: array<u32>;

@group(1) @binding(0) var<storage, read> outer_instances: array<GpuOuterInstance>;
@group(1) @binding(1) var<storage, read> outer_materials: array<GpuOuterMaterial>;
@group(1) @binding(3) var outer_sampler: sampler;
@group(1) @binding(4) var outer_textures: binding_array<texture_2d<f32>>;
@group(1) @binding(6) var<storage, read> outer_tree_wind: OuterTreeWind;

struct OuterVertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv_f16x2: u32,
    @location(2) normal_oct: u32,
    @location(3) tangent_snorm8x4: u32,
    @location(4) color_rgba8: u32,
    @location(5) v_flags: u32,
}

struct AlphaOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: f32,
    @location(2) @interpolate(flat) material_id: u32,
    @location(3) @interpolate(flat) v_flags: u32,
}

fn world_to_ortho(wp: vec3<f32>) -> vec4<f32> {
    let half_inv = 2.0 * draw_u.origin_span.z;
    let ndc_x = (wp.x - draw_u.origin_span.x) * half_inv;
    let ndc_y = -(wp.z - draw_u.origin_span.y) * half_inv;
    // Clamp top at 1.0 so towers/cliffs taller than y_max saturate at max height instead of clipping.
    let ndc_z = min((wp.y - draw_u.y_params.x) * draw_u.y_params.y, 1.0);
    return vec4<f32>(ndc_x, ndc_y, ndc_z, 1.0);
}

fn outer_world_pos(inst: GpuOuterInstance, v: OuterVertexIn) -> vec3<f32> {
    let p4 = vec4<f32>(v.pos, 1.0);
    var wp = vec3<f32>(
        dot(inst.world_row0, p4),
        dot(inst.world_row1, p4),
        dot(inst.world_row2, p4),
    );
    let inst_flags = bitcast<u32>(inst.world_aabb_max.w);
    if (inst_flags & INST_FLAG_TREE_WIND) != 0u {
        let mat = outer_materials[inst.material_id];
        if (mat.flags & MAT_FLAG_TREE_LEAVES) != 0u && (v.v_flags & VERT_FLAG_HAS_LEAF_CORNER) != 0u {
            // Leaf corners are packed as f16x2 local half-extents (matching `static_shadow_draw.wgsl`).
            let corner = unpack2x16float(v.tangent_snorm8x4);
            let col0 = vec3<f32>(inst.world_row0.x, inst.world_row1.x, inst.world_row2.x);
            let scale = length(col0);
            wp += (draw_u.view_right.xyz * corner.x + draw_u.view_up.xyz * corner.y) * scale;
        }
    }
    return wp;
}

@vertex
fn vs_outer_opaque(
    v: OuterVertexIn,
    @builtin(instance_index) instance_index: u32,
) -> @builtin(position) vec4<f32> {
    let inst = outer_instances[compacted_ids[instance_index]];
    return world_to_ortho(outer_world_pos(inst, v));
}

@vertex
fn vs_outer_alpha(
    v: OuterVertexIn,
    @builtin(instance_index) instance_index: u32,
) -> AlphaOut {
    let inst = outer_instances[compacted_ids[instance_index]];
    let mat = outer_materials[inst.material_id];
    var uv = unpack2x16float(v.uv_f16x2);
    if (mat.flags & MAT_FLAG_UV_XFORM) != 0u {
        uv = vec2<f32>(
            mat.uv_xform_0.x * uv.x + mat.uv_xform_0.z * uv.y + mat.uv_xform_1.x,
            mat.uv_xform_0.y * uv.x + mat.uv_xform_0.w * uv.y + mat.uv_xform_1.y,
        );
    }
    let col = unpack4x8unorm(v.color_rgba8);
    let color_alpha = select(1.0, col.a, (v.v_flags & VERT_FLAG_HAS_COLOR) != 0u);
    return AlphaOut(
        world_to_ortho(outer_world_pos(inst, v)),
        uv,
        color_alpha,
        inst.material_id,
        v.v_flags,
    );
}

@fragment
fn fs_outer_alpha(in: AlphaOut) {
    let ddx_uv = dpdx(in.uv);
    let ddy_uv = dpdy(in.uv);
    let mat = outer_materials[in.material_id];
    if (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u {
        var alpha = mat.base_color.a * in.color_alpha;
        if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && (in.v_flags & VERT_FLAG_HAS_UV) != 0u {
            alpha *= textureSampleGrad(
                outer_textures[mat.base_tex_idx],
                outer_sampler,
                in.uv,
                ddx_uv,
                ddy_uv,
            ).a;
        }
        if alpha < mat.pbr_params.w {
            discard;
        }
    }
}
