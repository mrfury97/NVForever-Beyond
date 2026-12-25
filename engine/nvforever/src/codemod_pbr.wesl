// Code Mods 0.3.1 extended PBR fragment shader (codemod_gltf.rs, A1).
//
// Delegates base material setup, alpha discard, lighting, and post-lighting
// processing to Bevy's StandardMaterial pipeline while supporting:
// - independent per-slot KHR_texture_transform affine matrices and UV channels
// - normalTexture.scale
// - occlusionTexture.strength

import bevy_pbr::{
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions,
    render::pbr_functions::{alpha_discard, winding_corrected_front_facing},
    render::pbr_bindings,
    render::pbr_types,
    render::mesh_bindings::mesh,
    render::mesh_view_bindings::view,
};
@if(PREPASS_PIPELINE) import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
};
@else import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    render::pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(BINDLESS) import bevy_pbr::render::pbr_bindings::material_indices;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) import bevy_pbr::ssao::utils::ssao_multibounce;
@if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) import nvf_assets::surface_buffer::{
    nvf_surface_0, nvf_surface_1_with_flags, nvf_surface_2,
    MARK_NONE, FLAG_VALID, FLAG_EMISSIVE,
};

struct CodemodPbrUniform {
    // Each slot packs affine columns + translation + channel:
    // uv0 = (c0.x, c0.y, c1.x, c1.y)
    // uv1 = (tx, ty, uv_channel (0.0 or 1.0), 0.0)
    normal_uv0: vec4<f32>,
    normal_uv1: vec4<f32>,
    mr_uv0: vec4<f32>,
    mr_uv1: vec4<f32>,
    occlusion_uv0: vec4<f32>,
    occlusion_uv1: vec4<f32>,
    emissive_uv0: vec4<f32>,
    emissive_uv1: vec4<f32>,
    // x = normal_scale, y = occlusion_strength, z = bitflags, w = unused
    // bit 0 (1): normal custom uv / scale
    // bit 1 (2): mr custom uv
    // bit 2 (4): occlusion custom uv / strength
    // bit 3 (8): emissive custom uv
    scalars: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> codemod_pbr: CodemodPbrUniform;

fn select_raw_uv(in: VertexOutput, channel: f32) -> vec2<f32> {
@if(VERTEX_UVS && VERTEX_UVS_B)
    if channel >= 0.5 {
        return in.uv_b;
    }
@if(VERTEX_UVS && VERTEX_UVS_A)
    return in.uv;
@else
    return vec2<f32>(0.0, 0.0);
}

fn transform_slot_uv(in: VertexOutput, uv0: vec4<f32>, uv1: vec4<f32>) -> vec2<f32> {
    let raw = select_raw_uv(in, uv1.z);
    return vec2<f32>(
        uv0.x * raw.x + uv0.z * raw.y + uv1.x,
        uv0.y * raw.x + uv0.w * raw.y + uv1.y,
    );
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);
@if(BINDLESS)
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let flags = pbr_input.material.flags;
    let double_sided = (flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
    let is_logically_front = winding_corrected_front_facing(pbr_input.flags, is_front);
    let extra_flags = u32(codemod_pbr.scalars.z + 0.5);
    let mip_bias = view.mip_bias;

@if(VERTEX_UVS) {
    // Emissive custom UV transform
    if (extra_flags & 8u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_EMISSIVE_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        var emissive = pbr_bindings::material_array[material_indices[slot].material].emissive;
        @else
        var emissive = pbr_bindings::material.emissive;
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].emissive_texture];
        @else
        let tex = pbr_bindings::emissive_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].emissive_sampler];
        @else
        let smp = pbr_bindings::emissive_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.emissive_uv0, codemod_pbr.emissive_uv1);
        let sample_rgb = textureSampleBias(tex, smp, coords, mip_bias).rgb;
        pbr_input.material.emissive = vec4<f32>(emissive.rgb * sample_rgb, emissive.a);
    }

    // Metallic/Roughness custom UV transform
    if (extra_flags & 2u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_METALLIC_ROUGHNESS_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        var metallic = pbr_bindings::material_array[material_indices[slot].material].metallic;
        @else
        var metallic = pbr_bindings::material.metallic;
        @if(BINDLESS)
        var roughness = pbr_bindings::material_array[material_indices[slot].material].perceptual_roughness;
        @else
        var roughness = pbr_bindings::material.perceptual_roughness;
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].metallic_roughness_texture];
        @else
        let tex = pbr_bindings::metallic_roughness_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].metallic_roughness_sampler];
        @else
        let smp = pbr_bindings::metallic_roughness_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.mr_uv0, codemod_pbr.mr_uv1);
        let mr = textureSampleBias(tex, smp, coords, mip_bias);
        pbr_input.material.perceptual_roughness = roughness * mr.g;
        pbr_input.material.metallic = metallic * mr.b;
    }

    // Occlusion custom UV transform and/or occlusion_strength
    if (extra_flags & 4u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_OCCLUSION_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].occlusion_texture];
        @else
        let tex = pbr_bindings::occlusion_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].occlusion_sampler];
        @else
        let smp = pbr_bindings::occlusion_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.occlusion_uv0, codemod_pbr.occlusion_uv1);
        let raw_occ = textureSampleBias(tex, smp, coords, mip_bias).r;
        let scaled_occ = mix(1.0, raw_occ, codemod_pbr.scalars.y);
        var diffuse_occ = vec3<f32>(scaled_occ);
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) {
        let ssao_tex_pos = vec2<i32>(in.position.xy - view.viewport.xy);
        let ssao = textureLoad(screen_space_ambient_occlusion_texture, ssao_tex_pos, 0i).r;
        let ssao_mb = ssao_multibounce(ssao, pbr_input.material.base_color.rgb);
        diffuse_occ = min(diffuse_occ, ssao_mb);
}
        pbr_input.diffuse_occlusion = diffuse_occ;
    }
}

@if(VERTEX_UVS && VERTEX_TANGENTS && STANDARD_MATERIAL_NORMAL_MAP && (!PREPASS_PIPELINE || NORMAL_PREPASS_OR_DEFERRED_PREPASS)) {
    if (extra_flags & 1u) != 0u {
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].normal_map_texture];
        @else
        let tex = pbr_bindings::normal_map_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].normal_map_sampler];
        @else
        let smp = pbr_bindings::normal_map_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.normal_uv0, codemod_pbr.normal_uv1);
        var nt = textureSampleBias(tex, smp, coords, mip_bias).rgb * 2.0 - 1.0;
        nt = normalize(vec3<f32>(nt.xy * codemod_pbr.scalars.x, nt.z));
        let TBN = pbr_functions::calculate_tbn_mikktspace(pbr_input.world_normal, in.world_tangent);
        pbr_input.N = pbr_functions::apply_normal_mapping(
            flags,
            TBN,
            double_sided,
            is_logically_front,
            nt * 0.5 + 0.5,
        );
    }
}

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

@if(PREPASS_PIPELINE)
    let out = deferred_output(in, pbr_input);
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
@if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) {
    var nvf_flags = FLAG_VALID;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u || any(pbr_input.material.emissive.rgb > vec3<f32>(0.0)) {
        nvf_flags |= FLAG_EMISSIVE;
    }
    out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
    out.nvf_surface_1 = nvf_surface_1_with_flags(vec3<f32>(0.0), nvf_flags);
    out.nvf_surface_2 = nvf_surface_2(pbr_input.material.base_color.rgb, pbr_input.material.metallic);
}
    return out;
}
