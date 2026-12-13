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
@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) import bevy_pbr::render::mesh_view_bindings::light_probes;
@if(!PREPASS_PIPELINE) import nvf_assets::tone_input::tony_inverse_each;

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
    _pad: u32,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    // x: perceptual_roughness, y: metallic, z: reflectance, w: alpha_cutoff
    pbr_params: vec4<f32>,
}

struct GpuCompactedDraw {
    instance_id: u32,
    dither_level: i32,
}

const VERT_FLAG_HAS_UV: u32 = 1u << 0u;
const VERT_FLAG_HAS_TANGENT: u32 = 1u << 1u;
const VERT_FLAG_HAS_COLOR: u32 = 1u << 2u;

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

@group(2) @binding(0) var<storage, read> outer_instances: array<GpuOuterInstance>;
@group(2) @binding(1) var<storage, read> outer_materials: array<GpuOuterMaterial>;
@group(2) @binding(2) var<storage, read> outer_compacted: array<GpuCompactedDraw>;
@group(2) @binding(3) var outer_sampler: sampler;
@group(2) @binding(4) var outer_textures: binding_array<texture_2d<f32>>;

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
    let world_pos = vec3<f32>(
        dot(inst.world_row0, pos4),
        dot(inst.world_row1, pos4),
        dot(inst.world_row2, pos4),
    );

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
    let world_normal = select(vec3<f32>(0.0, 1.0, 0.0), wn_raw * inverseSqrt(wn_len_sq), wn_len_sq > 1e-12);

    let t4 = unpack4x8snorm(v.tangent_snorm8x4);
    let t_len_sq = dot(t4.xyz, t4.xyz);
    let local_t = select(vec3<f32>(1.0, 0.0, 0.0), t4.xyz * inverseSqrt(t_len_sq), t_len_sq > 1e-8);
    let wt_raw = col0 * local_t.x + col1 * local_t.y + col2 * local_t.z;
    let wt_len_sq = dot(wt_raw, wt_raw);
    let wt_dir = select(vec3<f32>(1.0, 0.0, 0.0), wt_raw * inverseSqrt(wt_len_sq), wt_len_sq > 1e-12);
    let t_hand = select(-1.0, 1.0, t4.w >= 0.0) * det_sign;

    var out: OuterVertexOutput;
    out.clip_position = position_world_to_clip(world_pos);
    out.world_position = world_pos;
    out.world_normal = world_normal;
    out.world_tangent = vec4<f32>(wt_dir, t_hand);
    out.uv = unpack2x16float(v.uv_f16x2);
    out.color = unpack4x8unorm(v.color_rgba8);
    out.material_id = inst.material_id;
    out.dither_level = cd.dither_level;
    out.v_flags = v.v_flags;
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
        // Static outer-world geometry never moves: previous_world_position == world_position.
        let wp = vec4<f32>(in.world_position, 1.0);
        let clip_t = view.unjittered_clip_from_world * wp;
        let clip_xy = clip_t.xy / clip_t.w;
        let prev_t = prepass_bindings::previous_view_uniforms.unjittered_clip_from_world * wp;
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
@fragment
fn fragment(
    in: OuterVertexOutput,
    @builtin(front_facing) is_front: bool,
) -> @location(0) vec4<f32> {
    // Capture screen-space derivatives in uniform control flow before any dither/discard or
    // per-material branch (matches Bevy meshlet `textureSampleGrad` pattern).
    @if(NVF_RTGI_VOLUME) nvf_rtgi_face(in.world_position);
    let mip_scale = exp2(view.mip_bias);
    let ddx_uv = dpdx(in.uv) * mip_scale;
    let ddy_uv = dpdy(in.uv) * mip_scale;

    @if(OUTER_ALPHA_OR_DITHER) outer_dither(in.clip_position, in.dither_level);

    let mat = outer_materials[in.material_id];
    let has_uv = (in.v_flags & VERT_FLAG_HAS_UV) != 0u;
    let has_tangent = (in.v_flags & VERT_FLAG_HAS_TANGENT) != 0u;
    let has_color = (in.v_flags & VERT_FLAG_HAS_COLOR) != 0u;
    let double_sided = (mat.flags & MAT_FLAG_DOUBLE_SIDED) != 0u;
    let is_unlit = (mat.flags & MAT_FLAG_UNLIT) != 0u;
    let is_alpha_mask = (mat.flags & MAT_FLAG_ALPHA_MASK) != 0u;
    let is_authored = (mat.flags & MAT_FLAG_AUTHORED) != 0u;

    var base_color = mat.base_color;
    if has_color {
        var vcol = in.color;
        if (mat.flags & MAT_FLAG_UNLIT_VERTEX_DISPLAY) != 0u {
            vcol = vec4<f32>(outer_display_to_linear(vcol.rgb), vcol.a);
        }
        base_color *= vcol;
    }
    if (mat.flags & MAT_FLAG_HAS_BASE_TEX) != 0u && has_uv {
        base_color *= textureSampleGrad(outer_textures[mat.base_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv);
    }
    if is_alpha_mask {
        if base_color.a < mat.pbr_params.w {
            discard;
        }
        base_color.a = 1.0;
    } else {
        base_color.a = 1.0;
    }

    var pbr_input: PbrInput = pbr_types::pbr_input_new();
    pbr_input.flags = MESH_FLAGS_SHADOW_RECEIVER_BIT;
    pbr_input.is_orthographic = view.clip_from_view[3].w == 1.0;
    pbr_input.world_position = vec4<f32>(in.world_position, 1.0);
    pbr_input.frag_coord = in.clip_position;
    pbr_input.V = pbr_functions::calculate_view(pbr_input.world_position, pbr_input.is_orthographic);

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
            let normal_sample = textureSampleGrad(outer_textures[mat.normal_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv);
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
            let orm = textureSampleGrad(outer_textures[mat.orm_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv);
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

    // Dry desert roughness calibration + Kaplanyan & Hill Specular AA under Physical PBR
    // (matches `nif_material.wesl:1140-1172`).
    @if(NVF_PHYSICAL_PBR) {
        let desert_dndx = dpdx(pbr_input.N);
        let desert_dndy = dpdy(pbr_input.N);
        let desert_n_var = dot(desert_dndx, desert_dndx) + dot(desert_dndy, desert_dndy);
        if !is_authored && !is_unlit && pbr_input.material.metallic < 0.05 {
            var r_cal = pbr_input.material.perceptual_roughness;
            if (mat.flags & MAT_FLAG_SPEC_IN_NORMAL_ALPHA) != 0u && has_uv {
                let mask_r = mix(0.94, r_cal, smoothstep(0.10, 0.85, normal_spec_alpha));
                r_cal = max(r_cal, mask_r);
            }
            let a_aa = r_cal * r_cal;
            let a_filtered = sqrt(clamp(a_aa * a_aa + clamp(0.25 * desert_n_var, 0.0, 0.18), 0.002, 1.0));
            pbr_input.material.perceptual_roughness = clamp(sqrt(a_filtered), r_cal, 0.98);
            pbr_input.material.reflectance = min(pbr_input.material.reflectance, vec3<f32>(0.38));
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
        let reflect_occ = pbr_input.diffuse_occlusion.x;
        let reflect_weight = select(0.0, reflect_occ, is_authored && outer_view_has_cube());
        pbr_input.specular_occlusion = pbr_input.specular_occlusion * reflect_weight;
    }

    // Emissive light modulated by surface colour & image-space Emissive Mult
    // (matches `nif_material.wesl:1419-1430`).
    var emissive = mat.emissive;
    if !is_unlit && (mat.flags & MAT_FLAG_HAS_EMISSIVE_TEX) != 0u && has_uv {
        let e_tex = textureSampleGrad(outer_textures[mat.emissive_tex_idx], outer_sampler, in.uv, ddx_uv, ddy_uv).rgb;
        emissive = vec4<f32>(emissive.rgb * e_tex, emissive.a);
    }
    let emissive_scale = select(outer_view_emissive_scale(), 1.0, (mat.flags & MAT_FLAG_EMISSIVE_BYPASS) != 0u);
    let e_scaled = emissive.rgb * emissive_scale;
    pbr_input.material.emissive = vec4<f32>(e_scaled * pbr_input.material.base_color.rgb, mat.emissive_exposure_weight);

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

    return main_pass_post_lighting_processing(pbr_input, color);
}
