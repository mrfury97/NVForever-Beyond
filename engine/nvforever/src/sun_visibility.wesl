// Sun visibility (nvforever sun_visibility.rs, docs/design/sun-visibility.md): a factor
// V in [0, 1] on the outdoor sun's direct light, V = K * Vsolid, with K the cloud
// transmittance and Vsolid the solid occluders' visibility: min(C, T) of the cascade
// shadow C and the terrain visibility T (the darker of the two, at every distance).
//
// Imported by bevy_pbr's `apply_pbr_lighting` (its hook in the vendored pbr_functions.wesl)
// only with the shader def NVF_SUN_VISIBILITY, which the view's pipelines
// have exactly when its mesh view bind group holds bindings 39-42 (bevy_pbr
// mesh_view_bindings.rs `NvfSunVisibilityBindings`). NVF_CLOUD_VISIBILITY and
// NVF_TERRAIN_VISIBILITY switch the two samples on; without them K and T are 1.
//
// Every texture read is textureSampleLevel or textureLoad: the lighting runs in non-uniform
// control flow (per-fragment branches here).

// The cloud shadows from the volumetric clouds' light volume (#3032 stage 2i M2): the shared
// reader of its completed fronts (light_volume_reader.wesl; its header is the contract), only
// with NVF_CLOUD_VOLUME, which the pipelines have exactly when the mesh view layout holds
// bindings 45-46 (without it, the weather-only layout of a small adapter, K is the weather's).
@if(NVF_CLOUD_VOLUME) import nvforever::light_volume_reader::{LightVolumeWindow, lvr_optical_depth};
// The lookups the light in the air shares (sun_visibility_lookup.wesl; #6219).
import nvforever::sun_visibility_lookup::{nvf_cloud_image_transmittance, nvf_cloud_volume_transmittance, nvf_terrain_map_far, nvf_terrain_map_near, nvf_terrain_tan};

// Bevy world axes throughout (y up); positions and heights in game units.
struct NvfSunVisibility {
    // World xz to cloud texture uv: xy scale, zw offset (uv = hit.xz * scale + offset).
    cloud_uv: vec4<f32>,
    // x: the cloud plane's height; y: strength (0 no shadow, 1 the texture's full
    // transmittance); z, w: the sine of the light's elevation from which the cloud shadow
    // starts (z) and at which it is whole (w).
    cloud: vec4<f32>,
    // World xz to terrain map uv: xy scale, zw offset (uv 0..1 inside the map).
    terrain_uv: vec4<f32>,
    // x, y: the far map's uv offset (mask bit 64; 0 without it); z: the map's texel size
    // (world units); w: its side (texels).
    terrain: vec4<f32>,
    // x: near map's height baseline base_y (world units); y: far map's base_y; zw unused.
    terrain_base: vec4<f32>,
    // x: feature mask (1 cloud, 2 terrain, 4 cloud from the light volume, 8 the volume alone:
    // no weather layers where it has no data, 16 / 32 the debug views of the reader's covered share
    // / depth over 8 in place of K, 64 the far terrain map); y: debug view (0 off, 1 cloud K,
    // 2 terrain T, 3 combined V).
    mode: vec4<u32>,
    // The cloud from the light volume (mask bit 4): x its strength (the weather's, the same
    // setting), y, z the sine of the light's elevation from which its shadow starts and at which
    // it is whole; w unused.
    @if(NVF_CLOUD_VOLUME) volume: vec4<f32>,
    // The light volume's fronts as this frame reads them (light_volume_reader.wesl); the CPU
    // writes both in either variant, the weather-only one leaves them out of its view.
    @if(NVF_CLOUD_VOLUME) light_volume: LightVolumeWindow,
}

@group(0) @binding(39) var<uniform> nvf_sun: NvfSunVisibility;
// Cloud transmittance (R: 1 clear, 0 opaque), repeat-wrapped by the sampler.
@group(0) @binding(40) var nvf_cloud_texture: texture_2d<f32>;
// Terrain shadow-height map (#2671, terrain_shadows.rs): Rgba16Float, R the relative shadow
// height (S - base_y), G the caster's horizontal distance / 32, B the ground's relief around
// the texel (world units), A near ground height (H - base_y) or far S_all - base_y. Read with
// textureLoad only (filter comparisons, never S).
@group(0) @binding(41) var nvf_terrain_texture: texture_2d<f32>;
@group(0) @binding(42) var nvf_sun_visibility_sampler: sampler;
// The light volume's near and far front sets (R16Float arrays: the optical depth toward the
// light), sampled with binding 42 inside their windows only (the sampler's repeat never reached);
// stand-ins, never read, while mask bit 4 is clear or a level is absent.
@if(NVF_CLOUD_VOLUME) @group(0) @binding(45) var nvf_light_near: texture_2d_array<f32>;
@if(NVF_CLOUD_VOLUME) @group(0) @binding(46) var nvf_light_far: texture_2d_array<f32>;

// The debug view asked for (NVF_PLAY_DEBUG_SUN_VISIBILITY), 0 when off.
fn nvf_sun_debug_mode() -> u32 {
    return nvf_sun.mode.y;
}

// K from the weather's layers: the share of the sun's light the clouds let through to a
// receiver at P, the light coming from L (unit, towards the light), from the Cloud shadows
// image (sun_visibility_lookup.wesl `nvf_cloud_image_transmittance`).
@if(NVF_CLOUD_VISIBILITY)
fn nvf_cloud_weather(P: vec3<f32>, L: vec3<f32>) -> f32 {
    return nvf_cloud_image_transmittance(nvf_cloud_texture, nvf_sun_visibility_sampler, nvf_sun.cloud_uv, nvf_sun.cloud, P, L);
}

// K (#3032 stage 2i M2): with mask bit 4 clear, the weather's layers exactly as before. With it,
// from the volumetric clouds' light volume where it has data: the transmittance exp(-depth) of
// the optical depth toward the light at P (light_volume_reader.wesl: a receiver under the slab
// floor is projected along L to it, one above it read at its own height), weakened by the same
// strength and faded in over the same low-sun band as the weather's; where the reader covers P
// only in part (a window's guard band, a level fading in) mixed over the weather's K by the
// covered share, and where it has no data the weather's K (with mask bit 8: no shadow instead).
@if(NVF_CLOUD_VISIBILITY && NVF_CLOUD_VOLUME)
fn nvf_cloud_transmittance(P: vec3<f32>, L: vec3<f32>) -> f32 {
    if (nvf_sun.mode.x & 4u) == 0u {
        return nvf_cloud_weather(P, L);
    }
    let only = (nvf_sun.mode.x & 8u) != 0u;
    let up = L.y;
    // A light at or below the low-sun band casts no shadow: answered before the volume's reads
    // when no debug view needs them (#5077; the same K).
    if (nvf_sun.mode.x & 48u) == 0u && up <= nvf_sun.volume.y {
        return 1.0;
    }
    let r = lvr_optical_depth(nvf_light_near, nvf_light_far, nvf_sun_visibility_sampler, nvf_sun.light_volume, P, L);
    // The debug views (NVF_PLAY_DEBUG_CLOUD_SHADOWS_SOURCE=share|depth): the covered share, the
    // depth over 8, in place of K.
    if (nvf_sun.mode.x & 16u) != 0u {
        return r.y;
    }
    if (nvf_sun.mode.x & 32u) != 0u {
        return select(0.0, saturate(r.x / 8.0), r.y > 0.0);
    }
    if up <= nvf_sun.volume.y {
        return 1.0;
    }
    var other = 1.0;
    if r.y < 1.0 && !only {
        other = nvf_cloud_weather(P, L);
    }
    if r.y <= 0.0 {
        return other;
    }
    let faded = nvf_cloud_volume_transmittance(r.x, nvf_sun.volume.x, nvf_sun.volume.y, nvf_sun.volume.z, up);
    return mix(other, faded, r.y);
}

// K without bindings 45-46 (the weather-only layout): the weather's layers (the CPU never sets
// mask bit 4 then).
@if(NVF_CLOUD_VISIBILITY && !NVF_CLOUD_VOLUME)
fn nvf_cloud_transmittance(P: vec3<f32>, L: vec3<f32>) -> f32 {
    return nvf_cloud_weather(P, L);
}

@if(!NVF_CLOUD_VISIBILITY)
fn nvf_cloud_transmittance(P: vec3<f32>, L: vec3<f32>) -> f32 {
    return 1.0;
}

// T: the terrain's visibility of the sun at P, the light from L (unit, towards the light),
// from the terrain shadow map (sun_visibility_lookup.wesl `nvf_terrain_map_near` and
// `nvf_terrain_map_far`: the four texels around P, the receiver's bias, the edge fades, and
// the receiver constants `NVF_TERRAIN_*`). With no map published (mask bit 2 clear: switched
// on, nothing yet) T = 1 before any read. Without the far map (mask bit 64) the near map's
// filtered comparisons faded to 1 by its edge weight w, as before the far map (the light in
// the air's `nvf_terrain_map_visibility`). With it (docs/design/far-shadows.md §4)
// T = mix(T_all, min(T_near, T_out), w): inside the near window the darker of the near map
// and the far map's casters beyond it; past it the far map's every-caster term; across the
// edge band the near term fades toward the far map's every-caster term, never toward 1, so a
// shadow both maps know stays dark through the band (no lit stripe). Inside the near window
// where the near map already gives full shadow, T = 0 before the far map's reads; the light's
// tangent is worked out once for both reads (#8226).
@if(NVF_TERRAIN_VISIBILITY)
fn nvf_terrain_visibility(P: vec3<f32>, L: vec3<f32>) -> f32 {
    if (nvf_sun.mode.x & 2u) == 0u {
        return 1.0;
    }
    let tan_e = nvf_terrain_tan(L);
    let near_t = nvf_terrain_map_near(nvf_terrain_texture, nvf_sun.terrain_uv, nvf_sun.terrain.z, nvf_sun.terrain.w, nvf_sun.terrain_base.x, P, tan_e);
    if (nvf_sun.mode.x & 64u) == 0u {
        return mix(1.0, near_t.x, near_t.y);
    }
    if near_t.y >= 1.0 && near_t.x <= 0.0 {
        return 0.0;
    }
    let far_t = nvf_terrain_map_far(nvf_terrain_texture, nvf_sun.terrain_uv, nvf_sun.terrain.xy, nvf_sun.terrain.z, nvf_sun.terrain.w, nvf_sun.terrain_base.y, P, near_t.y, tan_e);
    return mix(far_t.x, min(near_t.x, far_t.y), near_t.y);
}

@if(!NVF_TERRAIN_VISIBILITY)
fn nvf_terrain_visibility(P: vec3<f32>, L: vec3<f32>) -> f32 {
    return 1.0;
}

// Vsolid from the cascade shadow C and the terrain visibility T: min(C, T), the darker of
// the two [design: the maintainer's decision on #2920, 2026-11-18]. Where both see the same
// ridge the darker one counts once, never C * T (which would square one filtered edge).
// Beyond the last cascade Bevy's C is 1, so T alone; object shadows end where the cascades
// end, as with the row off (no fade-out). Without terrain, or switched on with no map
// published (mask bit 2 clear), C exactly.
@if(NVF_TERRAIN_VISIBILITY)
fn nvf_solid_visibility(cascade: f32, terrain: f32) -> f32 {
    if (nvf_sun.mode.x & 2u) == 0u {
        return cascade;
    }
    return min(cascade, terrain);
}

@if(!NVF_TERRAIN_VISIBILITY)
fn nvf_solid_visibility(cascade: f32, terrain: f32) -> f32 {
    return cascade;
}

// The parts of the sun's visibility at P (light from L, cascade shadow C; view_z, the view
// depth, is not read since the combine takes no distance, and stays for the callers' one
// signature): x K, y T, z Vsolid, w V = K * Vsolid.
fn nvf_sun_visibility_parts(P: vec3<f32>, L: vec3<f32>, cascade_shadow: f32, view_z: f32) -> vec4<f32> {
    let k = nvf_cloud_transmittance(P, L);
    var t = 1.0;
    if cascade_shadow > 0.0 || nvf_sun.mode.y == 2u {
        t = nvf_terrain_visibility(P, L);
    }
    let solid = nvf_solid_visibility(cascade_shadow, t);
    return vec4<f32>(k, t, solid, k * solid);
}

// V, the factor that takes the place of the sun's cascade shadow in its direct light.
fn nvf_sun_visibility(P: vec3<f32>, L: vec3<f32>, cascade_shadow: f32, view_z: f32) -> f32 {
    return nvf_sun_visibility_parts(P, L, cascade_shadow, view_z).w;
}

// The value the debug view shows from the parts: K, T or V.
fn nvf_sun_debug_value(parts: vec4<f32>) -> f32 {
    switch nvf_sun.mode.y {
        case 1u: {
            return parts.x;
        }
        case 2u: {
            return parts.y;
        }
        default: {
            return parts.w;
        }
    }
}
