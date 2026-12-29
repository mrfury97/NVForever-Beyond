// Entity-less GPU-driven static outer-world renderer (`full_detail.rs` 9x9 +
// `distant_objects.rs` 12x12, Phase 2 of CPU -> GPU offload).
//
// Shared vertex + prepass + main opaque/alpha-mask PBR shader:
//   - `@group(0)` + `@group(1)`: Bevy's own `PrepassViewBindGroup` (in `PREPASS_PIPELINE`)
//     or `MeshViewBindGroup` (in main pass), giving 1:1 lighting, shadows, fog, aerial LUT,
//     AO, Bend screen-space shadows, GI radiance, RTGI volume, and tonemapping parity with
//     `NifMaterial`.
//   - `@group(2)`: persistent outer-world instance SSBO, material SSBO, compacted visible
//     draw SSBO, anisotropic repeat sampler, and ref-counted bindless 2D texture array.

@if(PREPASS_PIPELINE) import bevy_pbr::render::{
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) import bevy_pbr::prepass::bindings as prepass_bindings;

@if(!PREPASS_PIPELINE) import bevy_pbr::render::{
    forward_io::FragmentOutput,
    mesh_view_bindings::{view, lights},
    view_transformations::position_world_to_clip,
    pbr_types,
    pbr_types::PbrInput,
    pbr_functions,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing, calculate_F0},
    pbr_lighting::{EnvBRDFApprox, F_AB},
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
};
@if(!PREPASS_PIPELINE && DISTANCE_FOG) import bevy_pbr::render::{
    mesh_view_bindings::fog,
    mesh_view_types::FOG_MODE_ATMOSPHERIC,
};
@if(!PREPASS_PIPELINE && NVF_RTGI_VOLUME) import nvforever::rtgi_volume::nvf_rtgi_face;
@if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR && NVF_SKYLIGHTING) import nvforever::skylighting_sample::{
    nvf_normal_relief_strength, nvf_cavity_strength, nvf_world_pbr_strength, nvf_foliage_specular_strength,
};
@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) import bevy_pbr::render::mesh_view_bindings::light_probes;
@if(!PREPASS_PIPELINE) import nvf_assets::tone_input::tony_inverse_each;
@if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) import nvf_assets::surface_buffer::{
    nvf_surface_0, nvf_surface_1_with_flags, nvf_surface_2,
    MARK_NONE, FLAG_VALID, FLAG_FOLIAGE, FLAG_EMISSIVE,
};
@if(!PREPASS_PIPELINE && MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) import nvf_assets::nif_surface_bindings::{
    LOOKUP_SUCCESS, LAND_ROUGHNESS, LAND_REFLECTANCE, MeshTerrainInputs,
    mesh_terrain_lookup, mesh_terrain_view, mesh_terrain_shading, mesh_terrain_unlit_view,
    mesh_terrain_diagnostic, mesh_terrain_target_colour, mesh_terrain_target_normal,
    mesh_terrain_blend_normal, mesh_terrain_face_up,
};

enable wgpu_binding_array;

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

struct GpuCompactedDraw {
    instance_id: u32,
    dither_level: i32,
}

const VERT_FLAG_HAS_UV: u32 = 1u << 0u;
const VERT_FLAG_HAS_TANGENT: u32 = 1u << 1u;
const VERT_FLAG_HAS_COLOR: u32 = 1u << 2u;
const VERT_FLAG_HAS_LEAF_CORNER: u32 = 1u << 3u;

const INST_FLAG_TERRAIN_BLEND: u32 = 1u << 6u;
const INST_FLAG_TREE_WIND: u32 = 1u << 7u;

const MAT_FLAG_HAS_BASE_TEX: u32 = 1u << 0u;
const MAT_FLAG_HAS_NORMAL_TEX: u32 = 1u << 1u;
const MAT_FLAG_NORMAL_2CH: u32 = 1u << 2u;
const MAT_FLAG_FLIP_NORMAL_Y: u32 = 1u << 3u;
const MAT_FLAG_SPEC_IN_NORMAL_ALPHA: u32 = 1u << 4u;
const MAT_FLAG_HAS_EMISSIVE_TEX: u32 = 1u << 5u;
const MAT_FLAG_HAS_ORM_TEX: u32 = 1u << 6u;
const MAT_FLAG_UNLIT: u32 = 1u << 7u;
const MAT_FLAG_ALPHA_MASK: u32 = 1u << 8u;
const MAT_FLAG_DOUBLE_SIDED: u32 = 1u << 9u;
const MAT_FLAG_AUTHORED: u32 = 1u << 10u;
const MAT_FLAG_EMISSIVE_BYPASS: u32 = 1u << 11u;
const MAT_FLAG_UNLIT_VERTEX_DISPLAY: u32 = 1u << 12u;
const MAT_FLAG_EMISSIVE_PLAIN: u32 = 1u << 13u;
const MAT_FLAG_FOG_ENABLED: u32 = 1u << 14u;
const MAT_FLAG_ORM_RG: u32 = 1u << 15u;
const MAT_FLAG_DECAL: u32 = 1u << 16u;
const MAT_FLAG_HAS_DEPTH_TEX: u32 = 1u << 17u;
const MAT_FLAG_HAS_ENV_CUBE: u32 = 1u << 18u;
const MAT_FLAG_HAS_ENV_MASK: u32 = 1u << 19u;
const MAT_FLAG_UV_XFORM: u32 = 1u << 20u;
const MAT_FLAG_TREE_BARK: u32 = 1u << 21u;
const MAT_FLAG_TREE_LEAVES: u32 = 1u << 22u;

struct OuterTreeWind {
    wind: vec4<f32>,
    previous_wind: vec4<f32>,
    time_info: vec4<f32>,
    frame_info: vec4<u32>,
}

const OUTER_TREE_ROCK: f32 = 0.25;
const OUTER_TREE_FLUTTER: f32 = 0.08;
const OUTER_TREE_TILT: f32 = 0.35;

@group(2) @binding(0) var<storage, read> outer_instances: array<GpuOuterInstance>;
@group(2) @binding(1) var<storage, read> outer_materials: array<GpuOuterMaterial>;
@group(2) @binding(2) var<storage, read> outer_compacted: array<GpuCompactedDraw>;
@group(2) @binding(3) var outer_sampler: sampler;
@group(2) @binding(4) var outer_textures: binding_array<texture_2d<f32>>;
@group(2) @binding(5) var outer_cubes: binding_array<texture_cube<f32>>;
@group(2) @binding(6) var<storage, read> outer_tree_wind: OuterTreeWind;

struct OuterVertexInput {
    @location(0) pos: vec3<f32>,
    @location(1) uv_f16x2: u32,
    @location(2) normal_oct: u32,
    @location(3) tangent_snorm8x4: u32,
    @location(4) color_rgba8: u32,
    @location(5) v_flags: u32,
}

struct OuterVertexOutput {
    // Invariant across prepass and main pass for Equal-depth early-Z shading.
    @invariant @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) world_tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) @interpolate(flat) material_id: u32,
    @location(6) @interpolate(flat) dither_level: i32,
    @location(7) @interpolate(flat) v_flags: u32,
    @location(8) @interpolate(flat) instance_id: u32,
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) @location(9) previous_world_position: vec3<f32>,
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

fn decode_oct_normal(packed: u32) -> vec3<f32> {
    let f = unpack2x16snorm(packed);
    var n = vec3<f32>(f.x, f.y, 1.0 - abs(f.x) - abs(f.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    let len_sq = dot(n, n);
    return select(vec3<f32>(0.0, 1.0, 0.0), n * inverseSqrt(len_sq), len_sq > 1e-12);
}

@vertex
fn vertex(
    v: OuterVertexInput,
    @builtin(instance_index) compacted_idx: u32,
) -> OuterVertexOutput {
    let cd = outer_compacted[compacted_idx];
    let inst = outer_instances[cd.instance_id];

    let pos4 = vec4<f32>(v.pos, 1.0);
    let base_world_pos = vec3<f32>(
        dot(inst.world_row0, pos4),
        dot(inst.world_row1, pos4),
        dot(inst.world_row2, pos4),
    );
    var world_pos = base_world_pos;

    // Columns of the 3x3 linear transform from the stored 3x4 rows.
    let col0 = vec3<f32>(inst.world_row0.x, inst.world_row1.x, inst.world_row2.x);
    let col1 = vec3<f32>(inst.world_row0.y, inst.world_row1.y, inst.world_row2.y);
    let col2 = vec3<f32>(inst.world_row0.z, inst.world_row1.z, inst.world_row2.z);

    // Cofactor matrix * sign(det) equals proportional inverse-transpose for any invertible
    // affine transform (handles non-uniform scale and negative-determinant mirrors cleanly).
    let cof0 = cross(col1, col2);
    let cof1 = cross(col2, col0);
    let cof2 = cross(col0, col1);
    let det = dot(col0, cof0);
    let det_sign = select(1.0, -1.0, det < 0.0);

    let local_n = decode_oct_normal(v.normal_oct);
    let wn_raw = (cof0 * local_n.x + cof1 * local_n.y + cof2 * local_n.z) * det_sign;
    let wn_len_sq = dot(wn_raw, wn_raw);
    var world_normal = select(vec3<f32>(0.0, 1.0, 0.0), wn_raw * inverseSqrt(wn_len_sq), wn_len_sq > 1e-12);

    let t4 = unpack4x8snorm(v.tangent_snorm8x4);
    let t_len_sq = dot(t4.xyz, t4.xyz);
    let local_t = select(vec3<f32>(1.0, 0.0, 0.0), t4.xyz * inverseSqrt(t_len_sq), t_len_sq > 1e-8);
    let wt_raw = col0 * local_t.x + col1 * local_t.y + col2 * local_t.z;
    let wt_len_sq = dot(wt_raw, wt_raw);
    let wt_dir = select(vec3<f32>(1.0, 0.0, 0.0), wt_raw * inverseSqrt(wt_len_sq), wt_len_sq > 1e-12);
    let t_hand = select(-1.0, 1.0, t4.w >= 0.0) * det_sign;

    let mat = outer_materials[inst.material_id];
    let is_tree_bark = (mat.flags & MAT_FLAG_TREE_BARK) != 0u;
    let is_tree_leaves = (mat.flags & MAT_FLAG_TREE_LEAVES) != 0u;
    let is_tree = is_tree_bark || is_tree_leaves;
    var prev_world_pos = base_world_pos;
    if is_tree {
        let inst_origin = vec3<f32>(inst.world_row0.w, inst.world_row1.w, inst.world_row2.w);
        let tree_scale = length(col0);
        world_pos += outer_tree_rock(
            inst_origin,
            tree_scale,
            v.pos,
            mat.env_params,
            outer_tree_wind.wind,
            outer_tree_wind.time_info.x,
        );
        if is_tree_leaves && (v.v_flags & VERT_FLAG_HAS_LEAF_CORNER) != 0u {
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
            let right = view.world_from_view[0].xyz;
            let up = view.world_from_view[1].xyz;
            world_pos += (right * corner.x + up * corner.y) * tree_scale;
            world_pos += outer_tree_wind.wind.xyz * (outer_tree_wind.wind.w * OUTER_TREE_FLUTTER * size * tree_scale * r);
            @if(!PREPASS_PIPELINE && NVF_CANOPY) {
                world_normal = normalize(world_normal + (right * corner.x + up * corner.y) * (0.28 / max(size, 1.0)));
            }
        }
        @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
            let prev_wind = select(
                outer_tree_wind.wind,
                outer_tree_wind.previous_wind,
                outer_tree_wind.frame_info.x == outer_tree_wind.frame_info.y,
            );
            let prev_time = outer_tree_wind.time_info.y;
            prev_world_pos = base_world_pos + outer_tree_rock(
                inst_origin,
                tree_scale,
                v.pos,
                mat.env_params,
                prev_wind,
                prev_time,
            );
            if is_tree_leaves && (v.v_flags & VERT_FLAG_HAS_LEAF_CORNER) != 0u {
                let corner_uv = unpack2x16float(v.tangent_snorm8x4);
                let pv = prepass_bindings::previous_view_uniforms.view_from_world;
                let rot = transpose(mat3x3<f32>(pv[0].xyz, pv[1].xyz, pv[2].xyz));
                let phase = dot(v.pos, vec3<f32>(311.7, 173.3, 237.1));
                let r = sin(prev_time * mat.env_params.z + phase);
                let a = prev_wind.w * OUTER_TREE_TILT * r;
                let c = cos(a);
                let sn = sin(a);
                let prev_corner = vec2<f32>(
                    c * corner_uv.x - sn * corner_uv.y,
                    sn * corner_uv.x + c * corner_uv.y,
                );
                prev_world_pos += (rot[0] * prev_corner.x + rot[1] * prev_corner.y) * tree_scale;
                prev_world_pos += prev_wind.xyz * (prev_wind.w * OUTER_TREE_FLUTTER * length(corner_uv) * tree_scale * r);
            }
        }
    }

    var clip_pos = position_world_to_clip(world_pos);
    if (mat.flags & MAT_FLAG_DECAL) != 0u {
        // Reverse-Z proportional camera-ward bias (matches `decal_bias` in both prepass and main pass).
        let is_ortho = view.clip_from_view[3].w == 1.0;
        if is_ortho {
            clip_pos.z += 1.5e-4 * clip_pos.w;
        } else {
            clip_pos.z *= 1.00015;
        }
    }
    var uv = unpack2x16float(v.uv_f16x2);
    if (mat.flags & MAT_FLAG_UV_XFORM) != 0u {
        uv = vec2<f32>(
            mat.uv_xform_0.x * uv.x + mat.uv_xform_0.z * uv.y + mat.uv_xform_1.x,
            mat.uv_xform_0.y * uv.x + mat.uv_xform_0.w * uv.y + mat.uv_xform_1.y,
        );
    }

    var out: OuterVertexOutput;
    out.clip_position = clip_pos;
    out.world_position = world_pos;
    out.world_normal = world_normal;
    out.world_tangent = vec4<f32>(wt_dir, t_hand);
    out.uv = uv;
    out.color = unpack4x8unorm(v.color_rgba8);
    out.material_id = inst.material_id;
    out.dither_level = cd.dither_level;
    out.v_flags = v.v_flags;
    @if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR) {
        if is_tree_leaves {
            let h1 = fract(sin(dot(v.pos, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
            let h2 = fract(sin(dot(v.pos, vec3<f32>(39.3468, 11.135, 83.155))) * 24634.6345);
            let luma_v = mix(0.91, 1.09, h1);
            let hue_v = mix(vec3<f32>(1.04, 1.01, 0.94), vec3<f32>(0.95, 1.03, 0.97), h2);
            let base_vc = select(vec4<f32>(1.0), out.color, (v.v_flags & VERT_FLAG_HAS_COLOR) != 0u);
            out.color = vec4<f32>(base_vc.rgb * hue_v * luma_v, base_vc.a);
            out.v_flags |= VERT_FLAG_HAS_COLOR;
        }
    }
    out.instance_id = cd.instance_id;
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) out.previous_world_position = prev_world_pos;
    return out;
}

// Exact 4x4 Bayer threshold map matching `bevy_pbr::render::pbr_functions::visibility_range_dither`.
const OUTER_DITHER_MAP: vec4<u32> = vec4<u32>(
    (0u << 0u) | (8u << 8u) | (2u << 16u) | (10u << 24u),
    (12u << 0u) | (4u << 8u) | (14u << 16u) | (6u << 24u),
    (3u << 0u) | (11u << 8u) | (1u << 16u) | (9u << 24u),
    (15u << 0u) | (7u << 8u) | (13u << 16u) | (5u << 24u),
);

@if(OUTER_ALPHA_OR_DITHER)
fn outer_dither(frag_coord: vec4<f32>, dither: i32) {
    if dither == 0 {
        return;
    }
    if dither <= -16 || dither >= 16 {
        discard;
    }
    let coords = vec2<u32>(floor(frag_coord.xy)) % 4u;
    let threshold = i32((OUTER_DITHER_MAP[coords.y] >> (coords.x * 8u)) & 0xffu);
    if (dither >= 0 && dither + threshold >= 16) || (dither < 0 && 1 + dither + threshold <= 0) {
        discard;
    }
}

// ---------------------------------------------------------------------------
// Prepass fragment entry points
// ---------------------------------------------------------------------------

@if(PREPASS_PIPELINE && !NORMAL_PREPASS && !MOTION_VECTOR_PREPASS && OUTER_ALPHA_OR_DITHER)
@fragment
fn fragment(in: OuterVertexOutput) {
    let mip_scale = exp2(view.mip_bias);
    let ddx_uv = dpdx(in.uv) * mip_scale;
    let ddy_uv = dpdy(in.uv) * mip_scale;
    outer_dither(in.clip_position, in.dither_level);
    let mat = outer_materials[in.material_id];
    if (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u {
        var alpha = mat.base_color.a;
        if (in.v_flags & VERT_FLAG_HAS_COLOR) != 0u {
            alpha *= in.color.a;
        }
        if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && (in.v_flags & VERT_FLAG_HAS_UV) != 0u {
            alpha *= textureSampleGrad(outer_textures[mat.base_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv).a;
        }
        if alpha < mat.pbr_params.w {
            discard;
        }
    }
}

@if(PREPASS_PIPELINE && (NORMAL_PREPASS || MOTION_VECTOR_PREPASS))
struct PrepassFragmentOutput {
    @if(NORMAL_PREPASS)
    @location(0) normal: vec4<f32>,
    @if(MOTION_VECTOR_PREPASS)
    @location(1) motion_vector: vec2<f32>,
}

@if(PREPASS_PIPELINE && (NORMAL_PREPASS || MOTION_VECTOR_PREPASS))
@fragment
fn fragment(
    in: OuterVertexOutput,
    @builtin(front_facing) is_front: bool,
) -> PrepassFragmentOutput {
    @if(OUTER_ALPHA_OR_DITHER) {
        let mip_scale = exp2(view.mip_bias);
        let ddx_uv = dpdx(in.uv) * mip_scale;
        let ddy_uv = dpdy(in.uv) * mip_scale;
        outer_dither(in.clip_position, in.dither_level);
        let mat = outer_materials[in.material_id];
        if (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u {
            var alpha = mat.base_color.a;
            if (in.v_flags & VERT_FLAG_HAS_COLOR) != 0u {
                alpha *= in.color.a;
            }
            if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && (in.v_flags & VERT_FLAG_HAS_UV) != 0u {
                alpha *= textureSampleGrad(outer_textures[mat.base_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv).a;
            }
            if alpha < mat.pbr_params.w {
                discard;
            }
        }
    }

    var out: PrepassFragmentOutput;
    @if(NORMAL_PREPASS) {
        let mat_n = outer_materials[in.material_id];
        let dbl = (mat_n.flags & MAT_FLAG_DOUBLE_SIDED) != 0u;
        let n_flip = select(1.0, -1.0, dbl && !is_front);
        let wn = normalize(in.world_normal) * n_flip;
        out.normal = vec4<f32>(wn * 0.5 + vec3<f32>(0.5), 1.0);
    }
    @if(MOTION_VECTOR_PREPASS) {
        let wp = vec4<f32>(in.world_position, 1.0);
        let prev_wp = vec4<f32>(in.previous_world_position, 1.0);
        let clip_t = view.unjittered_clip_from_world * wp;
        let clip_xy = clip_t.xy / clip_t.w;
        let prev_t = prepass_bindings::previous_view_uniforms.unjittered_clip_from_world * prev_wp;
        let prev_xy = prev_t.xy / prev_t.w;
        out.motion_vector = (clip_xy - prev_xy) * vec2<f32>(0.5, -0.5);
    }
    return out;
}

// ---------------------------------------------------------------------------
// Main opaque / alpha-mask PBR helpers & fragment entry point
// ---------------------------------------------------------------------------

@if(!PREPASS_PIPELINE)
fn outer_view_emissive_scale() -> f32 {
    @if(DISTANCE_FOG) return select(1.0, fog.bi.y, fog.mode == FOG_MODE_ATMOSPHERIC && fog.bi.y > 0.0);
    @if(!DISTANCE_FOG) return 1.0;
}

@if(!PREPASS_PIPELINE)
fn outer_display_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@if(!PREPASS_PIPELINE)
fn outer_hot_light(lit: vec3<f32>, e: vec3<f32>) -> vec3<f32> {
    let hot_share = smoothstep(0.8, 1.5, max(e.r, max(e.g, e.b)));
    var out = lit + e;
    if hot_share > 0.0 {
        let d = min(lit + e, vec3<f32>(0.95));
        let hot = tony_inverse_each(d);
        out = mix(lit + e, hot, hot_share);
    }
    @if(NVF_HDR) out = min(out, vec3<f32>(1.0)) + max(lit + e - vec3<f32>(1.0), vec3<f32>(0.0));
    return out;
}

@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP)
fn outer_view_has_cube() -> bool {
    return light_probes.view_cubemap_index >= 0;
}

@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP)
fn outer_metal_base(base: vec3<f32>, gain: f32, metallic: f32) -> vec3<f32> {
    let brightest = max(max(base.r, base.g), max(base.b, 1e-4));
    let lifted = base * max(min(gain, 1.0 / brightest), 1.0);
    return mix(base, lifted, metallic);
}

@if(!PREPASS_PIPELINE)
fn outer_env_scene_light() -> vec3<f32> {
    if lights.ambient_color.a >= 0.0 {
        return vec3<f32>(1.0);
    }
    var sum = lights.ambient_color.rgb * view.exposure;
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        sum += lights.directional_lights[i].color.rgb * (view.exposure / 3.14159265);
    }
    return clamp(sum, vec3<f32>(0.0), vec3<f32>(1.0));
}

@if(!PREPASS_PIPELINE)
fn outer_env_lookup(v: vec3<f32>, shading: vec3<f32>, interpolated: vec3<f32>, axes: f32, mark: f32) -> vec3<f32> {
    var n = shading;
    if mark > 1.5 {
        let squared = dot(interpolated, interpolated);
        n = select(v, interpolated * inverseSqrt(max(squared, 1e-12)), squared > 1e-12);
    }
    let r = reflect(-v, n);
    if axes > 3.5 {
        return vec3<f32>(r.x, -r.z, r.y);
    } else if axes > 2.5 {
        return vec3<f32>(r.x, r.y, r.z);
    } else if axes > 1.5 {
        return vec3<f32>(r.x, -r.y, -r.z);
    } else if axes > 0.5 {
        return vec3<f32>(-r.x, r.y, -r.z);
    }
    return vec3<f32>(r.x, r.y, -r.z);
}

@if(!PREPASS_PIPELINE)
fn outer_steep_parallax_uv(
    uv: vec2<f32>,
    ddx_uv: vec2<f32>,
    ddy_uv: vec2<f32>,
    view_dir_ts: vec3<f32>,
    depth_tex_idx: u32,
    depth_scale: f32,
    max_layers: f32,
) -> vec2<f32> {
    let layers = clamp(mix(max_layers, 4.0, abs(view_dir_ts.z)), 4.0, 32.0);
    let layer_depth = 1.0 / layers;
    let delta_uv = (view_dir_ts.xy / max(abs(view_dir_ts.z), 0.15)) * depth_scale * layer_depth;
    var cur_uv = uv;
    var cur_layer = 0.0;
    var cur_depth = textureSampleGrad(outer_textures[depth_tex_idx], outer_sampler, cur_uv, ddx_uv, ddy_uv).r;
    var prev_uv = cur_uv;
    var prev_depth = cur_depth;
    let max_steps = u32(layers);
    for (var i = 0u; i < max_steps; i += 1u) {
        if cur_layer >= cur_depth {
            break;
        }
        prev_uv = cur_uv;
        prev_depth = cur_depth;
        cur_uv -= delta_uv;
        cur_depth = textureSampleGrad(outer_textures[depth_tex_idx], outer_sampler, cur_uv, ddx_uv, ddy_uv).r;
        cur_layer += layer_depth;
    }
    let after = cur_depth - cur_layer;
    let before = prev_depth - (cur_layer - layer_depth);
    let denom = after - before;
    let w = select(0.0, clamp(after / denom, 0.0, 1.0), abs(denom) > 1e-5);
    return mix(cur_uv, prev_uv, w);
}

@if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR)
fn outer_grain_hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 1597334677u) ^ (bitcast<u32>(c.y) * 3812015801u);
    h = h * 0x27d4eb2du;
    h = h ^ (h >> 15u);
    return f32(h) * (1.0 / 4294967295.0);
}

@if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR)
fn outer_grain_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = outer_grain_hash(i);
    let b = outer_grain_hash(i + vec2<i32>(1, 0));
    let c = outer_grain_hash(i + vec2<i32>(0, 1));
    let d = outer_grain_hash(i + vec2<i32>(1, 1));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

@if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR)
fn outer_micro_grain(
    uv: vec2<f32>,
    freq: vec2<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    n: vec3<f32>,
) -> vec4<f32> {
    let t_len2 = dot(t, t);
    let b_len2 = dot(b, b);
    if !(t_len2 > 1e-6 && t_len2 < 1e20 && b_len2 > 1e-6 && b_len2 < 1e20) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.5);
    }
    let tn = t * inverseSqrt(t_len2);
    let bn = b * inverseSqrt(b_len2);
    let p = uv * freq;
    let c = outer_grain_noise(p);
    let gx = outer_grain_noise(p + vec2<f32>(0.25, 0.0)) - c;
    let gy = outer_grain_noise(p + vec2<f32>(0.0, 0.25)) - c;
    var bump = -(tn * gx + bn * gy) * 2.5;
    bump -= n * dot(bump, n);
    return vec4<f32>(bump, c);
}

@if(!PREPASS_PIPELINE)
@fragment
fn fragment(
    in: OuterVertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    // Capture screen-space derivatives in uniform control flow before any dither/discard or
    // per-material branch (matches Bevy meshlet `textureSampleGrad` pattern).
    @if(NVF_RTGI_VOLUME) nvf_rtgi_face(in.world_position);
    let mip_scale = exp2(view.mip_bias);
    let ddx_uv = dpdx(in.uv) * mip_scale;
    let ddy_uv = dpdy(in.uv) * mip_scale;
    @if(NVF_PHYSICAL_PBR) let outer_uv_fw = length(fwidth(in.uv));
    @if(MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) let terrain_wdx = dpdx(in.world_position);
    @if(MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) let terrain_wdy = dpdy(in.world_position);
    @if(MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) let terrain_dx = vec2<f32>(terrain_wdx.x, -terrain_wdx.z);
    @if(MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) let terrain_dy = vec2<f32>(terrain_wdy.x, -terrain_wdy.z);

    @if(OUTER_ALPHA_OR_DITHER) outer_dither(in.clip_position, in.dither_level);

    let mat = outer_materials[in.material_id];
    let has_uv = (in.v_flags & VERT_FLAG_HAS_UV) != 0u;
    let has_tangent = (in.v_flags & VERT_FLAG_HAS_TANGENT) != 0u;
    let has_color = (in.v_flags & VERT_FLAG_HAS_COLOR) != 0u;
    let double_sided = (mat.flags & MAT_FLAG_DOUBLE_SIDED) != 0u;
    var is_unlit = (mat.flags & MAT_FLAG_UNLIT) != 0u;
    let is_alpha_mask = (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u;
    let is_authored = (mat.flags & MAT_FLAG_AUTHORED) != 0u;
    let is_tree_leaves = (mat.flags & MAT_FLAG_TREE_LEAVES) != 0u;
    let is_tree = is_tree_leaves || ((mat.flags & MAT_FLAG_TREE_BARK) != 0u);
    let is_ortho = view.clip_from_view[3].w == 1.0;
    let view_vec = pbr_functions::calculate_view(vec4<f32>(in.world_position, 1.0), is_ortho);

    // Steep parallax UV shift when a depth map is bound; alpha-mask cut still uses unshifted UV
    // so main pass matches the depth prepass 1:1 (`nif_material.wesl:1180`).
    var sample_uv = in.uv;
    if !is_unlit && (mat.flags & MAT_FLAG_HAS_DEPTH_TEX) != 0u && has_uv && has_tangent {
        let TBN_p = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
        let v_ts = vec3<f32>(dot(view_vec, TBN_p[0]), dot(view_vec, TBN_p[1]), dot(view_vec, TBN_p[2]));
        sample_uv = outer_steep_parallax_uv(
            in.uv,
            ddx_uv,
            ddy_uv,
            v_ts,
            mat.depth_tex_idx,
            mat.uv_xform_1.z,
            mat.uv_xform_1.w,
        );
    }

    var base_color = mat.base_color;
    var unshifted_alpha = mat.base_color.a;
    if has_color {
        var vcol = in.color;
        if (mat.flags & MAT_FLAG_UNLIT_VERTEX_DISPLAY) != 0u {
            vcol = vec4<f32>(outer_display_to_linear(vcol.rgb), vcol.a);
        }
        base_color *= vcol;
        unshifted_alpha *= vcol.a;
    }
    if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && has_uv {
        let tex_sample = textureSampleGrad(outer_textures[mat.base_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv);
        base_color *= tex_sample;
        if is_alpha_mask {
            if (mat.flags & MAT_FLAG_HAS_DEPTH_TEX) != 0u {
                unshifted_alpha *= textureSampleGrad(outer_textures[mat.base_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv).a;
            } else {
                unshifted_alpha = base_color.a;
            }
        }
    }
    if is_alpha_mask {
        if unshifted_alpha < mat.pbr_params.w {
            discard;
        }
        base_color.a = 1.0;
    } else {
        base_color.a = 1.0;
    }

    var pbr_input: PbrInput = pbr_types::pbr_input_new();
    pbr_input.flags = select(MESH_FLAGS_SHADOW_RECEIVER_BIT, 0u, is_tree_leaves);
    pbr_input.is_orthographic = is_ortho;
    pbr_input.world_position = vec4<f32>(in.world_position, 1.0);
    pbr_input.frag_coord = in.clip_position;
    pbr_input.V = view_vec;

    let n_flip = select(1.0, -1.0, double_sided && !is_front);
    pbr_input.world_normal = in.world_normal * n_flip;
    pbr_input.N = normalize(pbr_input.world_normal);

    var std_flags = pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_OPAQUE;
    if is_alpha_mask {
        std_flags = pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MASK;
    }
    if double_sided {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT;
    }
    if is_unlit {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT;
    }
    if (mat.flags & MAT_FLAG_FOG_ENABLED) != 0u {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
    }
    if (mat.flags & MAT_FLAG_NORMAL_2CH) != 0u {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_TWO_COMPONENT_NORMAL_MAP;
    }
    if (mat.flags & MAT_FLAG_FLIP_NORMAL_Y) != 0u {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_FLIP_NORMAL_MAP_Y;
    }
    if (mat.flags & MAT_FLAG_SPEC_IN_NORMAL_ALPHA) != 0u {
        std_flags |= pbr_types::STANDARD_MATERIAL_FLAGS_SPECULAR_TEXTURE_BIT;
    }

    pbr_input.material.flags = std_flags;
    pbr_input.material.base_color = base_color;
    pbr_input.material.alpha_cutoff = mat.pbr_params.w;
    pbr_input.material.perceptual_roughness = mat.pbr_params.x;
    pbr_input.material.metallic = mat.pbr_params.y;
    pbr_input.material.reflectance = vec3<f32>(mat.pbr_params.z);

    var normal_spec_alpha = 1.0;
    if !is_unlit {
        if (mat.flags & MAT_FLAG_HAS_NORMAL_TEX) != 0u && has_uv {
            let normal_sample = textureSampleGrad(outer_textures[mat.normal_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv);
            normal_spec_alpha = normal_sample.a;
            if has_tangent {
                let TBN = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                pbr_input.N = pbr_functions::apply_normal_mapping(
                    std_flags,
                    TBN,
                    double_sided,
                    is_front,
                    normal_sample.rgb,
                );
            }
            if (mat.flags & MAT_FLAG_SPEC_IN_NORMAL_ALPHA) != 0u {
                // Matches Bevy KHR_materials_specular factor (`pbr_fragment.wesl:278`).
                pbr_input.material.reflectance *= normal_spec_alpha * 0.5;
            }
        }
        if (mat.flags & MAT_FLAG_HAS_ORM_TEX) != 0u && has_uv {
            let orm = textureSampleGrad(outer_textures[mat.orm_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv);
            if (mat.flags & MAT_FLAG_ORM_RG) != 0u {
                pbr_input.material.perceptual_roughness *= orm.r;
                pbr_input.material.metallic *= orm.g;
            } else {
                pbr_input.diffuse_occlusion = vec3<f32>(orm.r);
                pbr_input.material.perceptual_roughness *= orm.g;
                pbr_input.material.metallic *= orm.b;
            }
        }
    }

    pbr_input.material.perceptual_roughness = clamp(pbr_input.material.perceptual_roughness, 0.0, 1.0);

    // Preserve legacy matte tree foliage & bark look in Display mode; Physical PBR uses waxy cuticle below.
    @if(!NVF_PHYSICAL_PBR) {
        if is_tree_leaves {
            pbr_input.material.perceptual_roughness = 1.0;
            pbr_input.material.reflectance = vec3<f32>(0.1);
        } else if (mat.flags & MAT_FLAG_TREE_BARK) != 0u {
            pbr_input.material.perceptual_roughness = 0.9;
            pbr_input.material.reflectance = vec3<f32>(0.2);
        }
    }

    // Phase M1 + M2: env-metal calibration fix, live normal-map relief boost, per-texel
    // multi-mip diffuse cavity AO, 3-layer world procedural PBR separation (`mat._pad0` 1..5,
    // `6` = Layer 1 excluded), close-up tangent-space micro-grain normals, foliage waxy cuticle
    // tuning, and universal Kaplanyan & Hill (2016) Specular AA under Physical PBR.
    @if(NVF_PHYSICAL_PBR) var outer_synth_metal = 0.0;
    @if(NVF_PHYSICAL_PBR) {
        @if(NVF_SKYLIGHTING) let m_relief = nvf_normal_relief_strength();
        @if(!NVF_SKYLIGHTING) let m_relief = 1.25;
        @if(NVF_SKYLIGHTING) let m_cav_str = nvf_cavity_strength();
        @if(!NVF_SKYLIGHTING) let m_cav_str = 1.0;
        @if(NVF_SKYLIGHTING) let m_pbr_str = nvf_world_pbr_strength();
        @if(!NVF_SKYLIGHTING) let m_pbr_str = 1.0;
        @if(NVF_SKYLIGHTING) let m_fol_spec = nvf_foliage_specular_strength();
        @if(!NVF_SKYLIGHTING) let m_fol_spec = 1.0;
        @if(!ENVIRONMENT_MAP) let outer_can_metallic = false;
        @if(ENVIRONMENT_MAP && (NVF_PBR_REFLECT || NVF_PBR_METAL)) let outer_can_metallic = outer_view_has_cube();
        @if(ENVIRONMENT_MAP && !NVF_PBR_REFLECT && !NVF_PBR_METAL) let outer_can_metallic = true;
        var r_cal = pbr_input.material.perceptual_roughness;
        var is_dry_unauthored = false;
        if !is_unlit {
            let gn_len2 = dot(pbr_input.world_normal, pbr_input.world_normal);
            let gn = select(pbr_input.N, pbr_input.world_normal * inverseSqrt(max(gn_len2, 1e-12)), gn_len2 > 1e-12);
            let is_unauthored_world = !is_authored && !is_tree && (mat.flags & MAT_FLAG_DECAL) == 0u && mat._pad0 != 6u;
            // 1. Live normal-map relief boost on un-authored vanilla normals.
            if is_unauthored_world && m_relief > 1.001 {
                let ndg = dot(pbr_input.N, gn);
                if ndg > 0.05 {
                    let dev = pbr_input.N - gn * ndg;
                    pbr_input.N = normalize(gn * max(ndg, 0.10) + dev * m_relief);
                }
            }
            // 2. Per-texel multi-mip diffuse high-pass + normal-tilt cavity AO.
            var m_hp = 0.0;
            var m_cav_eff = 1.0;
            var m_ridge = 0.0;
            if is_unauthored_world {
                if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && has_uv {
                    let tex_sz = vec2<f32>(textureDimensions(outer_textures[mat.base_tex_idx], 0));
                    let mip_lod = max(0.0, log2(max(1.0, max(length(ddx_uv * tex_sz), length(ddy_uv * tex_sz)))));
                    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
                    let fine_l = dot(textureSampleLevel(outer_textures[mat.base_tex_idx], outer_sampler, sample_uv, mip_lod).rgb, luma_w);
                    let coarse_l = dot(textureSampleLevel(outer_textures[mat.base_tex_idx], outer_sampler, sample_uv, mip_lod + 2.0).rgb, luma_w);
                    m_hp = (coarse_l - fine_l) / max(coarse_l, 0.06);
                }
                let n_tilt = saturate(1.0 - dot(pbr_input.N, gn));
                let crevice = saturate(m_hp * 0.85) * 0.45 + saturate(n_tilt * 2.2) * 0.35;
                m_ridge = saturate(-m_hp * 0.75);
                let cav_raw = clamp(1.0 - crevice, 0.40, 1.0);
                m_cav_eff = select(mix(1.0, cav_raw, m_cav_str), pow(max(cav_raw, 1e-4), m_cav_str), m_cav_str > 1.0);
                pbr_input.diffuse_occlusion *= mix(0.45, 1.0, m_cav_eff);
                pbr_input.specular_occlusion *= mix(0.30, 1.0, m_cav_eff);
            }
            // 3. Phase M2 Layer 3 per-pixel material separation (`mat._pad0` class 1..5) + close-up micro-grain.
            var outer_synthesized = false;
            if is_tree_leaves {
                let fol_w = saturate(m_fol_spec);
                let fol_boost = max(m_fol_spec - 1.0, 0.0);
                r_cal = clamp(mix(0.92, r_cal, fol_w) - 0.14 * fol_boost, 0.34, 0.96);
                pbr_input.material.reflectance = vec3<f32>(clamp(mix(0.12, pbr_input.material.reflectance.x, fol_w) + 0.14 * fol_boost, 0.12, 0.62));
            } else if is_unauthored_world && mat._pad0 >= 1u && mat._pad0 <= 5u && m_pbr_str > 1e-4 {
                outer_synthesized = true;
                let pbr_w = saturate(m_pbr_str);
                let pbr_boost = max(m_pbr_str - 1.0, 0.0);
                let grain_scale = 1.0 + 0.6 * pbr_boost;
                let rgb = pbr_input.material.base_color.rgb;
                let cmax = max(rgb.r, max(rgb.g, rgb.b));
                let cmin = min(rgb.r, min(rgb.g, rgb.b));
                let sat = select(0.0, (cmax - cmin) / cmax, cmax > 1e-4);
                let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
                let warm = saturate((rgb.r - rgb.b) / max(cmax, 0.05));
                var spec_m = clamp(0.32 + (-m_hp) * 0.35 + (lum - 0.18) * 0.35, 0.08, 0.75);
                if (mat.flags & MAT_FLAG_SPEC_IN_NORMAL_ALPHA) != 0u && has_uv {
                    spec_m = normal_spec_alpha;
                }
                var has_env_m = false;
                var env_m = 0.0;
                if (mat.flags & MAT_FLAG_HAS_ENV_MASK) != 0u && has_uv {
                    let mask_t = textureSampleGrad(outer_textures[mat.env_mask_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv);
                    if mat.env_params.y > 1.5 {
                        has_env_m = true;
                        env_m = mask_t.a;
                    } else if mat.env_params.y > 0.5 {
                        has_env_m = true;
                        env_m = mask_t.r;
                    }
                }
                var r_tgt = r_cal;
                var f0_refl = pbr_input.material.reflectance.x;
                var metal_tgt = pbr_input.material.metallic;
                let detail_fade = select(0.0, (1.0 - smoothstep(0.0008, 0.0045, outer_uv_fw)) * pbr_w, has_uv);
                if mat._pad0 == 1u {
                    // Class 1: Bare Metal / Weapons / Robots / Corrugated Roofs.
                    let m_raw = select(
                        smoothstep(0.20, 0.74, spec_m),
                        max(smoothstep(0.14, 0.68, env_m), smoothstep(0.35, 0.80, spec_m) * 0.65),
                        has_env_m,
                    );
                    let achrom = 1.0 - smoothstep(0.22, 0.48, sat);
                    let brass = select(0.0, smoothstep(0.35, 0.70, env_m) * smoothstep(0.15, 0.45, lum), has_env_m);
                    let is_warm_diel = smoothstep(0.22, 0.50, sat) * smoothstep(0.20, 0.55, warm) * (1.0 - smoothstep(0.45, 0.78, m_raw));
                    let metal_prob = saturate(m_raw * max(achrom, brass * 0.85) * (1.0 - is_warm_diel));
                    metal_tgt = select(0.0, clamp(0.55 + 0.32 * m_raw + 0.06 * pbr_boost, 0.55, 0.92) * metal_prob, outer_can_metallic);
                    let r_metal = clamp(mix(0.60, 0.24, m_raw) - 0.06 * pbr_boost, 0.18, 0.62);
                    r_tgt = mix(mix(0.88, 0.64, spec_m), r_metal, metal_prob);
                    f0_refl = 0.50;
                    pbr_input.material.base_color = vec4<f32>(
                        mix(rgb, max(rgb, vec3<f32>(0.14)), metal_tgt * 0.65 * pbr_w),
                        pbr_input.material.base_color.a,
                    );
                    if detail_fade > 0.005 && has_tangent {
                        let tbn_g = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                        let gr = outer_micro_grain(sample_uv, vec2<f32>(260.0, 42.0), tbn_g[0], tbn_g[1], pbr_input.N);
                        pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.025 * grain_scale * detail_fade * mix(0.4, 1.0, metal_prob)));
                        r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.10 * grain_scale * detail_fade, 0.18, 0.96);
                    }
                } else if mat._pad0 == 2u {
                    // Class 2: Painted / Weathered Metal & Vehicles.
                    let m_hi = select(smoothstep(0.24, 0.78, spec_m), max(smoothstep(0.18, 0.70, env_m), smoothstep(0.28, 0.78, spec_m)), has_env_m);
                    let bare_trim = m_hi * (1.0 - smoothstep(0.14, 0.26, sat));
                    let glossy_paint = m_hi * smoothstep(0.18, 0.36, sat);
                    metal_tgt = select(0.0, clamp(0.55 + 0.30 * m_hi + 0.06 * pbr_boost, 0.55, 0.88) * bare_trim, outer_can_metallic);
                    let r_paint = clamp(mix(0.48, 0.28, m_hi) - 0.06 * pbr_boost, 0.22, 0.52);
                    let r_trim = clamp(mix(0.52, 0.22, m_hi) - 0.06 * pbr_boost, 0.18, 0.56);
                    r_tgt = mix(mix(mix(0.92, 0.72, spec_m), r_paint, glossy_paint), r_trim, bare_trim);
                    f0_refl = clamp(mix(0.38, 0.54, max(glossy_paint, bare_trim)) + 0.04 * pbr_boost * max(glossy_paint, bare_trim), 0.38, 0.58);
                    pbr_input.material.base_color = vec4<f32>(
                        mix(rgb, max(rgb, vec3<f32>(0.14)), metal_tgt * 0.60 * pbr_w),
                        pbr_input.material.base_color.a,
                    );
                    if detail_fade > 0.005 && has_tangent {
                        let tbn_g = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                        let gr = outer_micro_grain(sample_uv, vec2<f32>(240.0, 48.0), tbn_g[0], tbn_g[1], pbr_input.N);
                        pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.022 * grain_scale * detail_fade));
                        r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.09 * grain_scale * detail_fade, 0.20, 0.96);
                    }
                } else if mat._pad0 == 3u {
                    // Class 3: Wood / Planks / Crates.
                    let m = smoothstep(0.10, 0.75, spec_m);
                    let hw = smoothstep(0.72, 0.90, spec_m) * (1.0 - smoothstep(0.10, 0.20, sat));
                    metal_tgt = select(0.0, hw * clamp(0.45 + 0.12 * pbr_boost, 0.45, 0.55), outer_can_metallic);
                    r_tgt = clamp(mix(0.90, 0.62, m) - 0.06 * pbr_boost * m, 0.52, 0.94);
                    f0_refl = clamp(mix(0.36, 0.48, m) + 0.04 * pbr_boost * m, 0.36, 0.52);
                    if detail_fade > 0.005 && has_tangent {
                        let tbn_g = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                        let gr = outer_micro_grain(sample_uv, vec2<f32>(240.0, 32.0), tbn_g[0], tbn_g[1], pbr_input.N);
                        pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.055 * grain_scale * detail_fade));
                        r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.10 * grain_scale * detail_fade, 0.45, 0.96);
                    }
                } else if mat._pad0 == 4u {
                    // Class 4: Stone / Brick / Concrete / Asphalt / Plaster.
                    let m = smoothstep(0.12, 0.80, spec_m);
                    metal_tgt = 0.0;
                    r_tgt = clamp(mix(0.94, 0.68, m) - 0.06 * pbr_boost * m, 0.58, 0.96);
                    f0_refl = clamp(mix(0.35, 0.48, m) + 0.04 * pbr_boost * m, 0.35, 0.52);
                    if detail_fade > 0.005 && has_tangent {
                        let tbn_g = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                        let gr = outer_micro_grain(sample_uv, vec2<f32>(210.0, 210.0), tbn_g[0], tbn_g[1], pbr_input.N);
                        pbr_input.N = normalize(pbr_input.N + gr.xyz * (0.065 * grain_scale * detail_fade));
                        r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.12 * grain_scale * detail_fade, 0.55, 0.98);
                    }
                } else {
                    // Class 5: Ceramic / Plastic / Rubber.
                    let m = smoothstep(0.20, 0.80, spec_m);
                    let is_rubber = (1.0 - smoothstep(0.18, 0.30, lum)) * (1.0 - smoothstep(0.15, 0.28, sat)) * (1.0 - smoothstep(0.35, 0.55, spec_m));
                    metal_tgt = 0.0;
                    r_tgt = clamp(mix(mix(0.52, 0.22, m), mix(0.84, 0.62, spec_m), is_rubber) - 0.06 * pbr_boost * (1.0 - is_rubber), 0.18, 0.92);
                    f0_refl = clamp(mix(0.52, 0.42, is_rubber) + 0.04 * pbr_boost * (1.0 - is_rubber), 0.40, 0.56);
                    if detail_fade > 0.005 && has_tangent {
                        let tbn_g = pbr_functions::calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
                        let gr = outer_micro_grain(sample_uv, vec2<f32>(280.0, 280.0), tbn_g[0], tbn_g[1], pbr_input.N);
                        pbr_input.N = normalize(pbr_input.N + gr.xyz * (mix(0.006, 0.020, is_rubber) * grain_scale * detail_fade));
                        r_tgt = clamp(r_tgt + (gr.w - 0.5) * 0.06 * grain_scale * detail_fade, 0.18, 0.95);
                    }
                }
                r_cal = mix(r_cal, r_tgt, pbr_w);
                pbr_input.material.reflectance = mix(pbr_input.material.reflectance, vec3<f32>(f0_refl), pbr_w);
                pbr_input.material.metallic = mix(pbr_input.material.metallic, metal_tgt, pbr_w);
                outer_synth_metal = pbr_input.material.metallic;
            }
            // Phase M1 fix: exclude `(mat.flags & MAT_FLAG_HAS_ENV_CUBE) != 0u` from `is_dry_unauthored`
            // (matching `nif_material.wesl`) so env-mapped exterior metals keep metallic sheen.
            is_dry_unauthored = !is_authored
                && !is_tree
                && !outer_synthesized
                && (mat.flags & MAT_FLAG_HAS_ENV_CUBE) == 0u
                && pbr_input.material.metallic < 0.05;
            if is_dry_unauthored {
                if (mat.flags & MAT_FLAG_SPEC_IN_NORMAL_ALPHA) != 0u && has_uv {
                    let mask_r = mix(0.86, r_cal, smoothstep(0.06, 0.78, normal_spec_alpha));
                    r_cal = max(r_cal, mask_r);
                }
                pbr_input.material.reflectance = min(pbr_input.material.reflectance, vec3<f32>(0.47));
            }
            if is_unauthored_world {
                r_cal = clamp(r_cal + 0.12 * (1.0 - m_cav_eff) - 0.08 * m_ridge * min(m_cav_str, 1.2), 0.14, 0.98);
            }
        }
        // Screen-space normal derivatives evaluated in uniform control flow across 2x2 quads
        // (lit and unlit triangles can share a quad boundary in the outer-world mega-draw).
        let desert_dndx = dpdx(pbr_input.N);
        let desert_dndy = dpdy(pbr_input.N);
        let desert_n_var = dot(desert_dndx, desert_dndx) + dot(desert_dndy, desert_dndy);
        if !is_unlit {
            let var_cap = select(0.10, 0.18, is_dry_unauthored);
            let a_aa = r_cal * r_cal;
            let a_filtered = sqrt(clamp(a_aa * a_aa + clamp(0.25 * desert_n_var, 0.0, var_cap), 0.002, 1.0));
            pbr_input.material.perceptual_roughness = clamp(sqrt(a_filtered), r_cal, 0.98);
        }
    }

    // Mesh terrain blend (`nif_surface_bindings.wesl` @group(3)) for eligible active exterior
    // statics, matching `nif_material.wesl:1425-1464`.
    @if(NVF_PBR_REFLECT) var reflect_share = 1.0;
    @if(NVF_PBR_REFLECT && ENVIRONMENT_MAP) let reflect_occ = pbr_input.diffuse_occlusion.x;
    var terrain_emissive_keep = 1.0;
    @if(MESH_TERRAIN_BLEND && OUTER_TERRAIN_BLEND) {
        let inst_flags_tb = bitcast<u32>(outer_instances[in.instance_id].world_aabb_max.w);
        if (inst_flags_tb & INST_FLAG_TERRAIN_BLEND) != 0u {
            let terrain_view = mesh_terrain_view(0u);
            let terrain_unlit = mesh_terrain_unlit_view(terrain_view);
            let terrain_inputs = MeshTerrainInputs(
                distance(view.world_position, in.world_position),
                terrain_dx,
                terrain_dy,
                view.mip_bias,
                mesh_terrain_shading(0u),
                mesh_terrain_face_up(terrain_wdx, terrain_wdy, pbr_input.world_normal),
            );
            let terrain = mesh_terrain_lookup(0u, in.world_position, pbr_input.world_normal, terrain_inputs);
            if terrain_unlit {
                pbr_input.material.base_color = vec4<f32>(
                    mesh_terrain_diagnostic(terrain_view, terrain, pbr_input.material.base_color.rgb),
                    pbr_input.material.base_color.a,
                );
                pbr_input.material.flags = (pbr_input.material.flags | pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT) & ~pbr_types::STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
                is_unlit = true;
                terrain_emissive_keep = 0.0;
            } else if terrain_view == 3u {
                pbr_input.material.base_color = vec4<f32>(
                    mesh_terrain_diagnostic(terrain_view, terrain, pbr_input.material.base_color.rgb),
                    pbr_input.material.base_color.a,
                );
            } else if terrain.status == LOOKUP_SUCCESS && terrain.weight > 0.0 {
                let w = terrain.weight;
                pbr_input.material.base_color = vec4<f32>(
                    mix(pbr_input.material.base_color.rgb, mesh_terrain_target_colour(terrain), w),
                    pbr_input.material.base_color.a,
                );
                if mesh_terrain_shading(0u) == 1u {
                    pbr_input.N = mesh_terrain_blend_normal(pbr_input.N, mesh_terrain_target_normal(terrain), w);
                    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, LAND_ROUGHNESS, w);
                    pbr_input.material.reflectance = mix(pbr_input.material.reflectance, vec3<f32>(LAND_REFLECTANCE), w);
                    pbr_input.material.metallic = mix(pbr_input.material.metallic, 0.0, w);
                    terrain_emissive_keep = 1.0 - w;
                    pbr_input.diffuse_occlusion = mix(pbr_input.diffuse_occlusion, vec3<f32>(1.0), w);
                    pbr_input.specular_occlusion = mix(pbr_input.specular_occlusion, 1.0, w);
                    @if(NVF_PBR_REFLECT) reflect_share = 1.0 - w;
                }
            }
        }
    }

    // Authored material reflection cube hold & specular occlusion weight
    // (matches `nif_material.wesl:1369-1387`).
    @if((NVF_PBR_REFLECT || NVF_PBR_METAL) && !ENVIRONMENT_MAP) {
        if is_authored {
            pbr_input.material.metallic = 0.0;
        }
    }
    @if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) {
        if is_authored && !outer_view_has_cube() {
            pbr_input.material.metallic = 0.0;
        }
    }
    @if(NVF_PBR_REFLECT && ENVIRONMENT_MAP) {
        let reflect_weight = select(0.0, reflect_occ * reflect_share, is_authored && outer_view_has_cube());
        pbr_input.specular_occlusion = pbr_input.specular_occlusion * reflect_weight;
    }

    // Emissive light modulated by surface colour & image-space Emissive Mult
    // (matches `nif_material.wesl:1419-1430`).
    var emissive = mat.emissive;
    if !is_unlit && (mat.flags & MAT_FLAG_HAS_EMISSIVE_TEX) != 0u && has_uv {
        let e_tex = textureSampleGrad(outer_textures[mat.emissive_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv).rgb;
        emissive = vec4<f32>(emissive.rgb * e_tex, emissive.a);
    }
    let emissive_scale = select(outer_view_emissive_scale(), 1.0, (mat.flags & MAT_FLAG_EMISSIVE_BYPASS) != 0u);
    let e_scaled = emissive.rgb * emissive_scale;
    pbr_input.material.emissive = vec4<f32>(e_scaled * pbr_input.material.base_color.rgb * terrain_emissive_keep, mat.emissive_exposure_weight);

    // Leaf cards take the sun's shadow outside the rocking crown sphere (matches `tree.wesl:269-275`).
    @if(NVF_CROWN_SHADOW) {
        if is_tree_leaves && mat.env_how.w > 0.0 {
            let inst_c = outer_instances[in.instance_id];
            let crown_local = mat.env_how.xyz;
            let crown_p4 = vec4<f32>(crown_local, 1.0);
            let crown_world = vec3<f32>(
                dot(inst_c.world_row0, crown_p4),
                dot(inst_c.world_row1, crown_p4),
                dot(inst_c.world_row2, crown_p4),
            );
            let inst_origin = vec3<f32>(inst_c.world_row0.w, inst_c.world_row1.w, inst_c.world_row2.w);
            let col0 = vec3<f32>(inst_c.world_row0.x, inst_c.world_row1.x, inst_c.world_row2.x);
            let tree_scale = length(col0);
            let centre = crown_world + outer_tree_rock(
                inst_origin,
                tree_scale,
                crown_local,
                mat.env_params,
                outer_tree_wind.wind,
                outer_tree_wind.time_info.x,
            );
            pbr_input.nvf_crown = vec4<f32>(centre, mat.env_how.w * tree_scale);
            @if(NVF_PHYSICAL_PBR) {
                // Phase M2: zero-cost radial inner-crown AO from bound crown sphere.
                let crown_r = saturate(distance(pbr_input.world_position.xyz, centre) / max(pbr_input.nvf_crown.w, 1.0));
                pbr_input.diffuse_occlusion *= mix(0.45, 1.0, crown_r);
                pbr_input.specular_occlusion *= mix(0.35, 1.0, crown_r);
            }
        }
    }

    @if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) {
        if is_authored && outer_view_has_cube() {
            pbr_input.material.base_color = vec4<f32>(
                outer_metal_base(pbr_input.material.base_color.rgb, mat.metal_gain, pbr_input.material.metallic),
                pbr_input.material.base_color.a,
            );
        }
    }

    var color: vec4<f32>;
    if !is_unlit {
        @if(!TONEMAP_IN_SHADER) let hot_e = pbr_input.material.emissive.rgb;
        @if(!TONEMAP_IN_SHADER) pbr_input.material.emissive = vec4<f32>(vec3<f32>(0.0), pbr_input.material.emissive.a);
        color = apply_pbr_lighting(pbr_input);
        @if(!NVF_PHYSICAL_PBR) {
            let m = pbr_input.material;
            let F0 = calculate_F0(m.base_color.rgb, m.metallic, m.reflectance);
            let NdotV = max(dot(pbr_input.N, pbr_input.V), 0.0001);
            let spec = EnvBRDFApprox(F0, F_AB(m.perceptual_roughness, NdotV));
            let spec_occlusion = saturate(dot(F0, vec3<f32>(50.0 * 0.33)));
            var ambient_spec = spec * spec_occlusion * lights.ambient_color.rgb * pbr_input.diffuse_occlusion;
            if lights.ambient_color.a < 0.0 {
                ambient_spec *= pow(max(lights.ambient_color.rgb * view.exposure, vec3<f32>(1e-6)), vec3<f32>(1.2));
            }
            color = vec4<f32>(max(color.rgb - view.exposure * ambient_spec, vec3<f32>(0.0)), color.a);
        }
        @if(!TONEMAP_IN_SHADER && !NVF_PHYSICAL_PBR) color = vec4<f32>(outer_hot_light(color.rgb, hot_e), color.a);
        @if(!TONEMAP_IN_SHADER && NVF_PHYSICAL_PBR) color = vec4<f32>(color.rgb + hot_e, color.a);
        if (mat.flags & MAT_FLAG_HAS_ENV_CUBE) != 0u && mat.env_params.x > 0.0 {
            let inst_env = outer_instances[in.instance_id];
            let inst_origin = vec3<f32>(inst_env.world_row0.w, inst_env.world_row1.w, inst_env.world_row2.w);
            var env_fade = 1.0;
            if mat.env_params.w > mat.env_params.z {
                let d_env = distance(view.world_position, inst_origin);
                env_fade = 1.0 - saturate((d_env - mat.env_params.z) / (mat.env_params.w - mat.env_params.z));
            }
            if env_fade > 0.0 {
                let dir = outer_env_lookup(pbr_input.V, pbr_input.N, pbr_input.world_normal, mat.env_how.x, mat.env_how.w);
                var mask = 1.0;
                if (mat.flags & MAT_FLAG_HAS_ENV_MASK) != 0u && has_uv {
                    let mask_tex = textureSampleGrad(outer_textures[mat.env_mask_tex_idx], outer_sampler, sample_uv, ddx_uv, ddy_uv);
                    if mat.env_params.y > 1.5 {
                        mask = mask_tex.a;
                    } else if mat.env_params.y > 0.5 {
                        mask = mask_tex.r;
                    }
                }
                var refl = textureSampleLevel(outer_cubes[mat.env_cube_idx], outer_sampler, dir, 0.0).rgb
                    * mat.env_params.x
                    * mask
                    * env_fade;
                let lit_rgb = color.rgb;
                if mat.env_how.y > 1.5 {
                    refl *= outer_env_scene_light();
                } else if mat.env_how.y > 0.5 {
                    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
                    refl *= saturate(dot(lit_rgb, luma_w) / max(dot(pbr_input.material.base_color.rgb, luma_w), 0.02));
                }
                @if(NVF_PHYSICAL_PBR) {
                    if mat.env_how.z < 0.5 {
                        let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
                        let recv = clamp(dot(lit_rgb, luma_w) / max(dot(pbr_input.material.base_color.rgb, luma_w), 0.04), 0.02, 1.0);
                        let ndotv = max(dot(pbr_input.N, pbr_input.V), 0.0001);
                        let fresnel_w = select(0.35 + 0.65 * pow(1.0 - ndotv, 3.0), 0.08 + 0.92 * pow(1.0 - ndotv, 4.0), mat.env_params.y < 0.5);
                        refl *= recv * fresnel_w;
                    }
                    if !is_authored && mat.env_how.z < 0.5 && outer_synth_metal > 0.15 {
                        refl *= mix(1.0, 0.25, saturate(outer_synth_metal * 1.4));
                    }
                }
                color = vec4<f32>(color.rgb + refl, color.a);
            }
        }
    } else {
        color = pbr_input.material.base_color;
        let unlit_e = pbr_input.material.emissive.rgb;
        if any(unlit_e > vec3<f32>(0.0)) {
            @if(TONEMAP_IN_SHADER) color = vec4<f32>(min(unlit_e, color.rgb), color.a);
            @if(!TONEMAP_IN_SHADER) {
                if (mat.flags & MAT_FLAG_EMISSIVE_PLAIN) != 0u {
                    color = vec4<f32>(unlit_e, color.a);
                } else {
                    color = vec4<f32>(outer_hot_light(vec3<f32>(0.0), unlit_e), color.a);
                }
            }
        }
    }

    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr_input, color);
    @if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) {
        var nvf_flags = FLAG_VALID;
        if (mat.flags & (MAT_FLAG_TREE_BARK | MAT_FLAG_TREE_LEAVES)) != 0u {
            nvf_flags |= FLAG_FOLIAGE;
        }
        if is_unlit || any(e_scaled > vec3<f32>(0.0)) {
            nvf_flags |= FLAG_EMISSIVE;
        }
        out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        out.nvf_surface_1 = nvf_surface_1_with_flags(vec3<f32>(0.0), nvf_flags);
        out.nvf_surface_2 = nvf_surface_2(pbr_input.material.base_color.rgb, pbr_input.material.metallic);
    }
    return out;
}
