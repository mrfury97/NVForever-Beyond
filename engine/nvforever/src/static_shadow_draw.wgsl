// GPU-driven indirect static shadow pass draw shader (Phase 3 of CPU -> GPU offload).
//
// Shares Phase 2's 32-byte packed vertex mega-buffer (`GpuOuterVertex`) and `@group(1)`
// bindless outer-world bind group (`OuterWorldGpuBuffers::draw_bind_group`).
//
// Entry points:
//   - `vs_shadow_opaque`: depth-only vertex shader (buckets 0 & 1; no fragment shader when
//     `WgpuFeatures::DEPTH_CLIP_CONTROL` is available).
//   - `fs_shadow_opaque_emulated`: fallback fragment shader when `DEPTH_CLIP_CONTROL` is
//     unavailable on a directional cascade (`UNCLIPPED_DEPTH_ORTHO_EMULATION`).
//   - `vs_shadow_alpha` + `fs_shadow_alpha`: alpha-masked cutout shadow pass (buckets 2 & 3)
//     sampling `outer_textures[mat.base_tex_idx]` via bindless array.
//   - `fs_shadow_alpha_emulated`: alpha-masked fallback with `frag_depth` emulation.

enable wgpu_binding_array;

struct ShadowDrawUniforms {
    // Reverse-Z clip_from_world matrix for the active shadow view.
    clip_from_world: mat4x4<f32>,
    // x: is_directional (1 = ortho sun cascade, 0 = perspective point/spot),
    // y: emulate_unclipped_depth (1 when device lacks DEPTH_CLIP_CONTROL & directional),
    // z, w: unused
    flags: vec4<u32>,
    // Shadow light view right (+X) and up (+Y) basis vectors in Bevy world space for leaf cards.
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
    // x: perceptual_roughness, y: metallic, z: reflectance, w: alpha_cutoff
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
const MAT_FLAG_TREE_BARK: u32 = 1u << 21u;
const MAT_FLAG_TREE_LEAVES: u32 = 1u << 22u;

const OUTER_TREE_ROCK: f32 = 0.25;
const OUTER_TREE_FLUTTER: f32 = 0.08;
const OUTER_TREE_TILT: f32 = 0.35;

@group(0) @binding(0) var<uniform> view_u: ShadowDrawUniforms;
@group(0) @binding(1) var<storage, read> compacted_instance_ids: array<u32>;

@group(1) @binding(0) var<storage, read> outer_instances: array<GpuOuterInstance>;
@group(1) @binding(1) var<storage, read> outer_materials: array<GpuOuterMaterial>;
@group(1) @binding(3) var outer_sampler: sampler;
@group(1) @binding(4) var outer_textures: binding_array<texture_2d<f32>>;
@group(1) @binding(6) var<storage, read> outer_tree_wind: OuterTreeWind;

struct ShadowVertexInput {
    @location(0) pos: vec3<f32>,
    @location(1) uv_f16x2: u32,
    @location(2) normal_oct: u32,
    @location(3) tangent_snorm8x4: u32,
    @location(4) color_rgba8: u32,
    @location(5) v_flags: u32,
}

struct OpaqueShadowOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) unclipped_depth: f32,
}

struct AlphaShadowOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: f32,
    @location(2) @interpolate(flat) material_id: u32,
    @location(3) @interpolate(flat) v_flags: u32,
    @location(4) unclipped_depth: f32,
}

fn outer_tree_rock(
    inst_origin: vec3<f32>,
    scale: f32,
    local_pos: vec3<f32>,
    motion: vec4<f32>,
    wind: vec4<f32>,
    time: f32,
) -> vec3<f32> {
    let height = max(motion.w, 1e-4);
    let h = clamp(local_pos.z / height, 0.0, 1.5);
    let phase = dot(inst_origin.xz, vec2<f32>(0.0131, 0.0173));
    let t = time * motion.y;
    let swing = 0.5 + 0.35 * sin(t + phase) + 0.15 * sin(2.31 * t + 1.7 * phase);
    return wind.xyz * (wind.w * OUTER_TREE_ROCK * h * h * height * scale * swing);
}

fn transform_world_pos(inst: GpuOuterInstance, v: ShadowVertexInput) -> vec3<f32> {
    let p4 = vec4<f32>(v.pos, 1.0);
    var world_pos = vec3<f32>(
        dot(inst.world_row0, p4),
        dot(inst.world_row1, p4),
        dot(inst.world_row2, p4),
    );
    let inst_flags = bitcast<u32>(inst.world_aabb_max.w);
    if (inst_flags & INST_FLAG_TREE_WIND) != 0u {
        let mat = outer_materials[inst.material_id];
        let inst_origin = vec3<f32>(inst.world_row0.w, inst.world_row1.w, inst.world_row2.w);
        let col0 = vec3<f32>(inst.world_row0.x, inst.world_row1.x, inst.world_row2.x);
        let tree_scale = length(col0);
        world_pos += outer_tree_rock(
            inst_origin,
            tree_scale,
            v.pos,
            mat.env_params,
            outer_tree_wind.wind,
            outer_tree_wind.time_info.x,
        );
        if (mat.flags & MAT_FLAG_TREE_LEAVES) != 0u && (v.v_flags & VERT_FLAG_HAS_LEAF_CORNER) != 0u {
            let corner_uv = unpack2x16float(v.tangent_snorm8x4);
            let phase = dot(v.pos, vec3<f32>(311.7, 173.3, 237.1));
            let r = sin(outer_tree_wind.time_info.x * mat.env_params.z + phase);
            let a = outer_tree_wind.wind.w * OUTER_TREE_TILT * r;
            let c = cos(a);
            let sn = sin(a);
            let corner = vec2<f32>(
                c * corner_uv.x - sn * corner_uv.y,
                sn * corner_uv.x + c * corner_uv.y,
            );
            let size = length(corner_uv);
            world_pos += (view_u.view_right.xyz * corner.x + view_u.view_up.xyz * corner.y) * tree_scale;
            world_pos += outer_tree_wind.wind.xyz * (outer_tree_wind.wind.w * OUTER_TREE_FLUTTER * size * tree_scale * r);
        }
    }
    return world_pos;
}

@vertex
fn vs_shadow_opaque(
    v: ShadowVertexInput,
    @builtin(instance_index) draw_slot: u32,
) -> @builtin(position) vec4<f32> {
    let inst_id = compacted_instance_ids[draw_slot];
    let inst = outer_instances[inst_id];
    let world_pos = transform_world_pos(inst, v);
    return view_u.clip_from_world * vec4<f32>(world_pos, 1.0);
}

@vertex
fn vs_shadow_opaque_emulated(
    v: ShadowVertexInput,
    @builtin(instance_index) draw_slot: u32,
) -> OpaqueShadowOut {
    let inst_id = compacted_instance_ids[draw_slot];
    let inst = outer_instances[inst_id];
    let world_pos = transform_world_pos(inst, v);
    var clip = view_u.clip_from_world * vec4<f32>(world_pos, 1.0);
    let unclipped_z = clip.z;
    if view_u.flags.y != 0u {
        clip.z = min(clip.z, 1.0);
    }
    var out: OpaqueShadowOut;
    out.clip_position = clip;
    out.unclipped_depth = unclipped_z;
    return out;
}

@fragment
fn fs_shadow_opaque_emulated(in: OpaqueShadowOut) -> @builtin(frag_depth) f32 {
    return in.unclipped_depth;
}

@vertex
fn vs_shadow_alpha(
    v: ShadowVertexInput,
    @builtin(instance_index) draw_slot: u32,
) -> AlphaShadowOut {
    let inst_id = compacted_instance_ids[draw_slot];
    let inst = outer_instances[inst_id];
    let world_pos = transform_world_pos(inst, v);
    var clip = view_u.clip_from_world * vec4<f32>(world_pos, 1.0);
    let unclipped_z = clip.z;
    if view_u.flags.y != 0u {
        clip.z = min(clip.z, 1.0);
    }
    var out: AlphaShadowOut;
    out.clip_position = clip;
    var uv = unpack2x16float(v.uv_f16x2);
    let mat = outer_materials[inst.material_id];
    if (mat.flags & MAT_FLAG_UV_XFORM) != 0u {
        uv = vec2<f32>(
            mat.uv_xform_0.x * uv.x + mat.uv_xform_0.z * uv.y + mat.uv_xform_1.x,
            mat.uv_xform_0.y * uv.x + mat.uv_xform_0.w * uv.y + mat.uv_xform_1.y,
        );
    }
    out.uv = uv;
    out.color_alpha = unpack4x8unorm(v.color_rgba8).a;
    out.material_id = inst.material_id;
    out.v_flags = v.v_flags;
    out.unclipped_depth = unclipped_z;
    return out;
}

fn eval_alpha_discard(in: AlphaShadowOut) {
    let ddx_uv = dpdx(in.uv);
    let ddy_uv = dpdy(in.uv);
    let mat = outer_materials[in.material_id];
    if (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u {
        var alpha = mat.base_color.a;
        if (in.v_flags & VERT_FLAG_HAS_COLOR) != 0u {
            alpha *= in.color_alpha;
        }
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

@fragment
fn fs_shadow_alpha(in: AlphaShadowOut) {
    eval_alpha_discard(in);
}

@fragment
fn fs_shadow_alpha_emulated(in: AlphaShadowOut) -> @builtin(frag_depth) f32 {
    eval_alpha_discard(in);
    return in.unclipped_depth;
}
