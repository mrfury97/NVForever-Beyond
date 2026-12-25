// Physical 32×16×32 frustum Aerial Perspective LUT sampling helper (physical_aerial.rs).
// Imported into `bevy_pbr::pbr_functions` under `@if(DISTANCE_FOG && NVF_AERIAL_LUT)` so distant
// terrain, mountains, water, and world geometry share the exact same atmospheric in-scattering
// and transmittance as volumetric clouds (`medium_trace.wesl`).

struct NvfPhysicalAerialUniform {
    world_from_clip: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
    weather_fog: vec4<f32>,
    weather_range: vec4<f32>,
    mist: vec4<f32>,
    preset: vec4<f32>,
    // The air's description (physical_aerial.rs `PhysicalAerialUniform`, #6469): read by the
    // aerial table and the cloud trace, not here.
    air_haze: vec4<f32>,
    air_mie: vec4<f32>,
    air_beam: vec4<f32>,
    air_sun: vec4<f32>,
    air_floor: vec4<f32>,
}

@group(0) @binding(53) var<uniform> nvf_aerial: NvfPhysicalAerialUniform;
@group(0) @binding(54) var nvf_aerial_lut: texture_3d<f32>;
@group(0) @binding(55) var nvf_aerial_sampler: sampler;

fn nvf_apply_physical_aerial(
    fog_alpha: f32,
    input_color: vec4<f32>,
    fragment_world_position: vec3<f32>,
    distance: f32,
) -> vec4<f32> {
    if nvf_aerial.weather_range.w < 0.5 || fog_alpha <= 0.0 {
        return input_color;
    }
    let clip = nvf_aerial.unjittered_clip_from_world * vec4<f32>(fragment_world_position, 1.0);
    let ndc = clip.xy / max(abs(clip.w), 1e-5);
    let uv = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let d_max = max(nvf_aerial.params.x, 1.0);
    let w = sqrt(clamp(distance / d_max, 0.0, 1.0));
    let lut = textureSampleLevel(nvf_aerial_lut, nvf_aerial_sampler, vec3<f32>(uv, w), 0.0);
    // Smoothly fade from exact identity (T=1, L=0) across slice 0 so near-camera objects stay crisp.
    let near_fade = smoothstep(0.0, 1.0 / 32.0, w);
    let air_t = mix(1.0, clamp(lut.a, 0.0, 1.0), near_fade);
    let air_l = lut.rgb * near_fade;
    return vec4<f32>(input_color.rgb * air_t + air_l, input_color.a);
}
