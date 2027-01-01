// Landscape with its first texture layers folded into the base's draw (terrain.rs "One
// draw for the base and its first layers"): the fragment shader of `TerrainMaterial`.
//
// The mesh carries the opacity of up to six layers a vertex (terrain.rs `folded_mesh`):
// the vertex colour's alpha, the second texture coordinate's two numbers, the tangent's
// fourth number, whose size past 1 is the opacity while its sign stays the tangent's
// handedness, and, when the material gives a texture repeat, the first texture
// coordinate's two numbers; the coordinate itself is then the fragment's place in its
// mesh over the repeat, which is the mesh's coordinate but for whole repeats. The surface
// colour and the normal are the base's, blended towards each
// layer's in the layers' order by its opacity, as the layers' own blended draws blended
// their lit colours over the base; then the surface is lit once. A layer texture's alpha
// has no part in it: the original draws the layers opaque whatever it is
// (docs/spec-notes/world.md section 3 "Landscape layers", #3789).
// What follows the lighting is nif_material.wesl's for an opaque lit shape with no emitted
// light: Bevy's ambient specular taken out again, then fog (and tonemapping in a view
// without HDR).
//
// TERRAIN_HEIGHT_BLEND (the Terrain height blending switch, terrain.rs "Height blending",
// [design, #2550]): the same textures, read the same way, but the ordered blend becomes a
// weight for the base and each layer (terrain_weights.wesl), competing by share plus
// height within a depth of the highest score. Height compares raw decoded colour to a
// global (coarsest mip) or local (coarser mip at the same UV) reference, so a layer
// comes in through its stones and clumps first. Without it the path below is the one
// there always was, operation for operation.
//
// TERRAIN_ANTI_TILING (the Terrain anti-tiling switch, terrain.rs "Anti-tiling", [design,
// #2551]): every texture (the base's and the layers', diffuse and normal map) is read at a
// few offset and rotated places (Hex3) hashed from where the fragment lies in the world
// and blended (nvf_assets terrain_sampling.wesl), so its repeat does not show as a grid.
// The surface is set up by nvf_assets terrain_pbr.wesl instead of Bevy's
// pbr_input_from_standard_material (which would read the base once more at the plain
// place). The layers are walked last to first and a texture is read only where its share
// can be above 0; with TERRAIN_HEIGHT_BLEND as well the heights come from those same reads.
// Without it both paths above are as they were.
//
// TERRAIN_PARALLAX (the Terrain parallax switch, terrain.rs "Parallax", [design, #3322];
// only for a material that holds a height map): before the surface is set up, one march over the
// blended depth, each layer's share (ordered shares of the painted opacity) x its own
// set's depth x (1 - its height, as the Terrain parallax contrast row reshapes it, #7403) on
// one fixed step grid, the base likewise (#3846), one
// without a height map adding no depth, moves the texture coordinate; then every texture (the
// base's and the layers',
// diffuse and normal map) is read at the one moved coordinate with the plain coordinate's
// gradients (one unturned tap through the anti-tiling helpers, so filtering does not follow
// the shift's jumps), and the layers are blended with the weights the march used: the
// ordered shares of opacity, or with height blending its weights worked out at the plain
// coordinate. Faded out with distance (the material's values), none
// on a surface seen head-on. Only the main pass; without it every path above is as it was.
// With TERRAIN_ANTI_TILING as well (#7343) the march is `parallax_shift_taps`: the same
// steps over the anti-tiling taps and weights taken once at the plain place, each tap moved
// along its own turned frame; the anti-tiled path's weights are the march's and the drawn
// blend's, and its diffuses and normal maps (and, under Physical lighting, the self-shadow,
// as on the plain path) are read at the moved taps.
// Without TERRAIN_ANTI_TILING nothing of it is compiled: the plain march above is as it was.

import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing, calculate_F0, calculate_tbn_mikktspace, apply_normal_mapping},
    render::pbr_lighting::{EnvBRDFApprox, F_AB},
    render::mesh_view_bindings::{lights, view, globals},
    render::mesh_bindings::mesh,
    render::mesh_functions::get_local_from_world,
    render::pbr_types::{StandardMaterial, STANDARD_MATERIAL_FLAGS_TWO_COMPONENT_NORMAL_MAP},
};
@if(NVF_SURFACE_WEATHER && !SURFACE_BAKE) import nvf_assets::terrain_pbr::wet_ground;
@if(SURFACE_BAKE) import nvforever::terrain_surface::surface_bake;
@if(NVF_SURFACE_BUFFER && !SURFACE_BAKE) import nvf_assets::surface_buffer::{
    nvf_surface_0, nvf_surface_1_with_flags, nvf_surface_2,
    MARK_NONE, FLAG_VALID, FLAG_TERRAIN,
};
@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) import nvf_assets::terrain_macro::terrain_macro_apply;
@if(NVF_PHYSICAL_PBR && NVF_SKYLIGHTING && !SURFACE_BAKE) import nvforever::skylighting_sample::{
    nvf_normal_relief_strength, nvf_cavity_strength, nvf_fidelity_stage,
};
@if(VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(BINDLESS) import bevy_render::bindless::{bindless_textures_2d, bindless_samplers_filtering};
@if(BINDLESS) import bevy_pbr::render::pbr_bindings::{material_indices, material_array};
@if(!BINDLESS) import bevy_pbr::render::pbr_bindings;
@if(TERRAIN_HEIGHT_BLEND || (NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_ANTI_TILING)) import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT;
@if(TERRAIN_HEIGHT_BLEND) import nvforever::terrain_weights::{terrain_height, terrain_ordered_shares, terrain_height_weights};
@if(TERRAIN_PARALLAX && !TERRAIN_HEIGHT_BLEND) import nvforever::terrain_weights::terrain_ordered_shares;
@if(TERRAIN_PARALLAX) import bevy_pbr::render::pbr_functions::calculate_view;
@if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING) import nvf_assets::terrain_sampling::{TerrainFootprint, TerrainTap, TerrainTaps, terrain_sample_diffuse, terrain_sample_normal, terrain_world_normal};
@if(TERRAIN_PARALLAX && TERRAIN_ANTI_TILING) import nvf_assets::terrain_sampling::TerrainTap;
@if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING) import nvf_assets::terrain_pbr::{terrain_pbr_begin, terrain_pbr_occlusion, terrain_base_diffuse, terrain_base_normal, terrain_flip_y, terrain_back_face};
@if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING && BINDLESS) import nvf_assets::terrain_pbr::{terrain_bindless_diffuse, terrain_bindless_normal};
@if(TERRAIN_ANTI_TILING) import nvf_assets::terrain_sampling::{TerrainFootprint, TerrainTaps, terrain_sample_diffuse, terrain_sample_normal, terrain_world_normal};
@if(TERRAIN_ANTI_TILING) import nvf_assets::terrain_pbr::{terrain_footprint, terrain_taps, terrain_pbr_begin, terrain_pbr_occlusion, terrain_base_diffuse, terrain_base_normal, terrain_base_textured, terrain_flip_y, terrain_back_face};
@if(TERRAIN_ANTI_TILING && BINDLESS) import nvf_assets::terrain_pbr::{terrain_bindless_diffuse, terrain_bindless_normal};

struct TerrainLayers {
    // x: how many layers the material holds (0 to 6); y: bit i set when layer i has a
    // normal map (without one its normal is the surface's own), bit 8 + i when layer i
    // has a height map, and bit 14 when the base has one; z: 1 with the burn map;
    // w: feature bits, bit 0 height blending, bit 1 anti-tiling, bit 2 parallax (the
    // pipeline's TERRAIN_HEIGHT_BLEND, TERRAIN_ANTI_TILING and TERRAIN_PARALLAX decide; this
    // records the material's state).
    counts: vec4<u32>,
    // x: world units per texture repeat when the texture coordinate is worked out here and
    // the mesh's holds the fifth and sixth opacities; 0 when the mesh's is the coordinate.
    // y: world units per texture repeat, always (anti-tiling's coordinate).
    // z: the Terrain parallax contrast row's part (terrain.rs TerrainParallaxContrast, 0 to
    // 1, 0 by default), read by the march only (parallax_contrast).
    tile: vec4<f32>,
    // Start-up comparison parameters: depth, gain, source (global 0 / local 1), reserved.
    height: vec4<f32>,
    // Parallax: the march's scale (terrain.rs PARALLAX_SCALE x max(1, k), k the Terrain
    // parallax depth row's factor, 0 to 2; the same for every material with a height map,
    // as each is given the row's factor, so every quadrant marches on one step grid; 0
    // without one), its most steps (terrain.rs PARALLAX_LAYERS x max(1, k)), the distances
    // its fade starts and ends at (terrain.rs PARALLAX_FADE). Below 100 % the scale and
    // steps are the ones without the row; above it they grow with k, so the deepest depth
    // stays within the scale and the steps keep their size.
    parallax: vec4<f32>,
    // Each layer's own depth x k (0 without a height map): layers 0 to 3, then 4 and 5, and
    // the base's in depths_high.z.
    depths_low: vec4<f32>,
    depths_high: vec4<f32>,
}

// The extension's index table (indices 50-70 of TerrainLayers' bindless attribute).
@if(BINDLESS) struct TerrainIndices {
    layers: u32,    // 50
    diffuse0: u32,  // 51
    normal0: u32,   // 52
    diffuse1: u32,  // 53
    normal1: u32,   // 54
    diffuse2: u32,  // 55
    normal2: u32,   // 56
    diffuse3: u32,  // 57
    normal3: u32,   // 58
    diffuse4: u32,  // 59
    normal4: u32,   // 60
    diffuse5: u32,  // 61
    normal5: u32,   // 62
    burn: u32,      // 63
    height0: u32,   // 64
    height1: u32,   // 65
    height2: u32,   // 66
    height3: u32,   // 67
    height4: u32,   // 68
    height5: u32,   // 69
    height_base: u32, // 70
}
@if(BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> terrain_indices: array<TerrainIndices>;
@if(BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> terrain_layers: array<TerrainLayers>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(50) var<uniform> terrain_layer_values: TerrainLayers;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(51) var diffuse0: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(52) var normal0: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(53) var diffuse1: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(54) var normal1: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(55) var diffuse2: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(56) var normal2: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(57) var diffuse3: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(58) var normal3: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(59) var diffuse4: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(60) var normal4: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(61) var diffuse5: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(62) var normal5: texture_2d<f32>;
@if(!BINDLESS) @group(constants::MATERIAL_BIND_GROUP) @binding(63) var burn_map: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(64) var height0: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(65) var height1: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(66) var height2: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(67) var height3: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(68) var height4: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(69) var height5: texture_2d<f32>;
@if(!BINDLESS && TERRAIN_PARALLAX) @group(constants::MATERIAL_BIND_GROUP) @binding(70) var height_base: texture_2d<f32>;

// Scorch (nvf_play grass_fire, docs/design/grass-fire.md): the ground under grass that
// burns turns black and stays so until its cell unloads. The burn map holds a byte per
// 64-unit patch, wrapping every 512: above 0 the patch has caught, and by 0.5 it is fully
// charred. Read between the patches' middles (so the mark has no square edges) and
// broken up with noise at its edge [chosen].
const BURN_PATCH: f32 = 64.0;
const BURN_MAP: i32 = 512;
// How dark scorched ground gets (a factor on its colour) [chosen].
const SCORCHED: f32 = 0.16;

fn burn_texel(instance_index: u32, p: vec2<i32>) -> f32 {
    let t = ((p % BURN_MAP) + BURN_MAP) % BURN_MAP;
    @if(BINDLESS) return textureLoad(bindless_textures_2d[terrain_indices[material_slot(instance_index)].burn], t, 0).r;
    @if(!BINDLESS) return textureLoad(burn_map, t, 0).r;
}

// How scorched the ground is at a point (Bevy world space; game (x, y) is Bevy (x, -z)).
fn scorch(instance_index: u32, world: vec3<f32>) -> f32 {
    let game = vec2<f32>(world.x, -world.z);
    let p = game / BURN_PATCH - 0.5;
    let base = vec2<i32>(floor(p));
    let f = fract(p);
    let a = saturate(burn_texel(instance_index, base) * 2.0);
    let b = saturate(burn_texel(instance_index, base + vec2(1, 0)) * 2.0);
    let c = saturate(burn_texel(instance_index, base + vec2(0, 1)) * 2.0);
    let d = saturate(burn_texel(instance_index, base + vec2(1, 1)) * 2.0);
    let s = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    if s <= 0.0 {
        return 0.0;
    }
    // Value noise about 20 units across, so the edge is ragged.
    let q = game / 20.0;
    let i = floor(q);
    let g = fract(q);
    let h = g * g * (3.0 - 2.0 * g);
    let n = mix(mix(hash2(i), hash2(i + vec2(1.0, 0.0)), h.x), mix(hash2(i + vec2(0.0, 1.0)), hash2(i + vec2(1.0, 1.0)), h.x), h.y);
    return smoothstep(0.2, 0.7, s + (n - 0.5) * 0.45);
}

fn hash2(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// The material's slot in the bindless tables (unused without bindless).
fn material_slot(instance_index: u32) -> u32 {
    return mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
}

fn layer_two_component(counts_y: u32, k: u32) -> bool {
    return ((counts_y >> (16u + k)) & 1u) != 0u;
}

fn layer_normal_flags(base_flags: u32, counts_y: u32, k: u32) -> u32 {
    let cleared = base_flags & ~STANDARD_MATERIAL_FLAGS_TWO_COMPONENT_NORMAL_MAP;
    return select(cleared, cleared | STANDARD_MATERIAL_FLAGS_TWO_COMPONENT_NORMAL_MAP, layer_two_component(counts_y, k));
}

fn layer_counts(instance_index: u32) -> vec4<u32> {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].counts;
    @if(!BINDLESS) return terrain_layer_values.counts;
}

fn layer_tile(instance_index: u32) -> f32 {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].tile.x;
    @if(!BINDLESS) return terrain_layer_values.tile.x;
}

// The texture repeat in world units, whether or not the mesh carries the coordinate.
@if(TERRAIN_ANTI_TILING) fn layer_repeat(instance_index: u32) -> f32 {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].tile.y;
    @if(!BINDLESS) return terrain_layer_values.tile.y;
}

fn standard_material(instance_index: u32) -> StandardMaterial {
    @if(BINDLESS) return material_array[material_indices[material_slot(instance_index)].material];
    @if(!BINDLESS) return pbr_bindings::material;
}

// Layer `k`'s diffuse texture at `uv`, read with the base texture's sampler.
fn layer_diffuse(k: u32, instance_index: u32, uv: vec2<f32>) -> vec4<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.diffuse0;
        if k == 1u { t = i.diffuse1; }
        if k == 2u { t = i.diffuse2; }
        if k == 3u { t = i.diffuse3; }
        if k == 4u { t = i.diffuse4; }
        if k == 5u { t = i.diffuse5; }
        return textureSampleBias(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, view.mip_bias);
    }
    @if(!BINDLESS) {
        if k == 1u { return textureSampleBias(diffuse1, pbr_bindings::base_color_sampler, uv, view.mip_bias); }
        if k == 2u { return textureSampleBias(diffuse2, pbr_bindings::base_color_sampler, uv, view.mip_bias); }
        if k == 3u { return textureSampleBias(diffuse3, pbr_bindings::base_color_sampler, uv, view.mip_bias); }
        if k == 4u { return textureSampleBias(diffuse4, pbr_bindings::base_color_sampler, uv, view.mip_bias); }
        if k == 5u { return textureSampleBias(diffuse5, pbr_bindings::base_color_sampler, uv, view.mip_bias); }
        return textureSampleBias(diffuse0, pbr_bindings::base_color_sampler, uv, view.mip_bias);
    }
}

// Layer `k`'s normal map at `uv`.
fn layer_normal(k: u32, instance_index: u32, uv: vec2<f32>) -> vec3<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.normal0;
        if k == 1u { t = i.normal1; }
        if k == 2u { t = i.normal2; }
        if k == 3u { t = i.normal3; }
        if k == 4u { t = i.normal4; }
        if k == 5u { t = i.normal5; }
        return textureSampleBias(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, view.mip_bias).rgb;
    }
    @if(!BINDLESS) {
        if k == 1u { return textureSampleBias(normal1, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb; }
        if k == 2u { return textureSampleBias(normal2, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb; }
        if k == 3u { return textureSampleBias(normal3, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb; }
        if k == 4u { return textureSampleBias(normal4, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb; }
        if k == 5u { return textureSampleBias(normal5, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb; }
        return textureSampleBias(normal0, pbr_bindings::base_color_sampler, uv, view.mip_bias).rgb;
    }
}

// Layer `k`'s diffuse texture at `uv` with explicit gradients (`dx`, `dy`: the coordinate's
// screen derivatives scaled by the view's mip bias, [`layer_grads`]): the same mip level as
// `layer_diffuse`, and a read that may sit in a branch some fragments of a quad skip (#2868).
fn layer_diffuse_grad(k: u32, instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.diffuse0;
        if k == 1u { t = i.diffuse1; }
        if k == 2u { t = i.diffuse2; }
        if k == 3u { t = i.diffuse3; }
        if k == 4u { t = i.diffuse4; }
        if k == 5u { t = i.diffuse5; }
        return textureSampleGrad(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, dx, dy);
    }
    @if(!BINDLESS) {
        if k == 1u { return textureSampleGrad(diffuse1, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 2u { return textureSampleGrad(diffuse2, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 3u { return textureSampleGrad(diffuse3, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 4u { return textureSampleGrad(diffuse4, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 5u { return textureSampleGrad(diffuse5, pbr_bindings::base_color_sampler, uv, dx, dy); }
        return textureSampleGrad(diffuse0, pbr_bindings::base_color_sampler, uv, dx, dy);
    }
}

// Layer `k`'s normal map at `uv` with explicit gradients, as [`layer_diffuse_grad`].
fn layer_normal_grad(k: u32, instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.normal0;
        if k == 1u { t = i.normal1; }
        if k == 2u { t = i.normal2; }
        if k == 3u { t = i.normal3; }
        if k == 4u { t = i.normal4; }
        if k == 5u { t = i.normal5; }
        return textureSampleGrad(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, dx, dy).rgb;
    }
    @if(!BINDLESS) {
        if k == 1u { return textureSampleGrad(normal1, pbr_bindings::base_color_sampler, uv, dx, dy).rgb; }
        if k == 2u { return textureSampleGrad(normal2, pbr_bindings::base_color_sampler, uv, dx, dy).rgb; }
        if k == 3u { return textureSampleGrad(normal3, pbr_bindings::base_color_sampler, uv, dx, dy).rgb; }
        if k == 4u { return textureSampleGrad(normal4, pbr_bindings::base_color_sampler, uv, dx, dy).rgb; }
        if k == 5u { return textureSampleGrad(normal5, pbr_bindings::base_color_sampler, uv, dx, dy).rgb; }
        return textureSampleGrad(normal0, pbr_bindings::base_color_sampler, uv, dx, dy).rgb;
    }
}

// Height blending's reads beside the ordinary ones. The base's diffuse once more, as
// pbr_input_from_standard_material reads it (same texture, sampler, coordinate and bias:
// texels already in cache), for its colour before the tint, which the height is taken from.
@if(TERRAIN_HEIGHT_BLEND) fn base_diffuse(instance_index: u32, uv: vec2<f32>) -> vec4<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        return textureSampleBias(bindless_textures_2d[material_indices[slot].base_color_texture], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, view.mip_bias);
    }
    @if(!BINDLESS) {
        return textureSampleBias(pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, uv, view.mip_bias);
    }
}

// Only the on variant reads the appended parameters [design, #2550].
@if(TERRAIN_HEIGHT_BLEND) fn height_params(instance_index: u32) -> vec4<f32> {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].height;
    @if(!BINDLESS) return terrain_layer_values.height;
}

// Global: the existing coarsest-mip reference. Local: a coarse spatial reference at
// the same UV, two levels beyond the estimated current LOD, never finer than mip 4.
// Gradients are captured before any divergent control flow in fragment(), and scaled
// by each texture's own dimensions here; explicit-level reads are safe in share branches.
// Where and at which level the reference is read: plain values only, so the bindless
// callers index their texture array themselves (a texture taken out of a binding array
// is never passed to a function: the index's non-uniformity is only known where the
// array is indexed, and drivers have crashed on such arguments) [design, #2550].
@if(TERRAIN_HEIGHT_BLEND) fn height_reference_at(levels: u32, size: vec2<u32>, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, source: f32) -> vec3<f32> {
    let last_mip = f32(levels - 1u);
    var lod = last_mip;
    var coord = vec2(0.5);
    if source > 0.5 {
        let fsize = vec2<f32>(size);
        let gx = dx * fsize;
        let gy = dy * fsize;
        let current_lod = 0.5 * log2(max(max(dot(gx, gx), dot(gy, gy)), 1e-12)) + view.mip_bias;
        lod = min(last_mip, max(4.0, current_lod + 2.0));
        coord = uv;
    }
    return vec3(coord, lod);
}

// The non-bindless reference read (plain texture bindings may be passed).
@if(TERRAIN_HEIGHT_BLEND) fn height_reference(t: texture_2d<f32>, s: sampler, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, source: f32) -> vec3<f32> {
    let at = height_reference_at(textureNumLevels(t), textureDimensions(t, 0), uv, dx, dy, source);
    return textureSampleLevel(t, s, at.xy, at.z).rgb;
}

@if(TERRAIN_HEIGHT_BLEND) fn base_reference(instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, source: f32) -> vec3<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let t = material_indices[slot].base_color_texture;
        let at = height_reference_at(textureNumLevels(bindless_textures_2d[t]), textureDimensions(bindless_textures_2d[t], 0), uv, dx, dy, source);
        return textureSampleLevel(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], at.xy, at.z).rgb;
    }
    @if(!BINDLESS) {
        return height_reference(pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, uv, dx, dy, source);
    }
}

@if(TERRAIN_HEIGHT_BLEND) fn layer_reference(k: u32, instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, source: f32) -> vec3<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.diffuse0;
        if k == 1u { t = i.diffuse1; }
        if k == 2u { t = i.diffuse2; }
        if k == 3u { t = i.diffuse3; }
        if k == 4u { t = i.diffuse4; }
        if k == 5u { t = i.diffuse5; }
        let at = height_reference_at(textureNumLevels(bindless_textures_2d[t]), textureDimensions(bindless_textures_2d[t], 0), uv, dx, dy, source);
        return textureSampleLevel(bindless_textures_2d[t], bindless_samplers_filtering[material_indices[slot].base_color_sampler], at.xy, at.z).rgb;
    }
    @if(!BINDLESS) {
        if k == 1u { return height_reference(diffuse1, pbr_bindings::base_color_sampler, uv, dx, dy, source); }
        if k == 2u { return height_reference(diffuse2, pbr_bindings::base_color_sampler, uv, dx, dy, source); }
        if k == 3u { return height_reference(diffuse3, pbr_bindings::base_color_sampler, uv, dx, dy, source); }
        if k == 4u { return height_reference(diffuse4, pbr_bindings::base_color_sampler, uv, dx, dy, source); }
        if k == 5u { return height_reference(diffuse5, pbr_bindings::base_color_sampler, uv, dx, dy, source); }
        return height_reference(diffuse0, pbr_bindings::base_color_sampler, uv, dx, dy, source);
    }
}

// Phase M1 relief fallbacks when `TERRAIN_HEIGHT_BLEND` is disabled: multi-mip diffuse
// high-pass for plain multi-layer splatting (base + painted layers) and coarsest-mip
// reference luma for anti-tiled terrain (`raw[0..=n]` already fetched). Bindless callers
// index `bindless_textures_2d` directly so drivers never receive an array texture argument.
@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING && !BINDLESS) fn terrain_tex_highpass(t: texture_2d<f32>, s: sampler, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
    let sz = vec2<f32>(textureDimensions(t, 0));
    let max_mip = f32(max(textureNumLevels(t), 1u) - 1u);
    let lod = min(max_mip, max(0.0, 0.5 * log2(max(max(dot(dx * sz, dx * sz), dot(dy * sz, dy * sz)), 1e-12)) + view.mip_bias));
    let fine_l = dot(textureSampleLevel(t, s, uv, lod).rgb, luma_w);
    let coarse_l = dot(textureSampleLevel(t, s, uv, min(max_mip, lod + 2.0)).rgb, luma_w);
    return clamp((fine_l - coarse_l) / max(coarse_l, 0.06), -0.35, 0.35);
}

@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) fn terrain_base_highpass(instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    @if(BINDLESS) {
        let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
        let slot = material_slot(instance_index);
        let tex = material_indices[slot].base_color_texture;
        let smp = material_indices[slot].base_color_sampler;
        let sz = vec2<f32>(textureDimensions(bindless_textures_2d[tex], 0));
        let max_mip = f32(max(textureNumLevels(bindless_textures_2d[tex]), 1u) - 1u);
        let lod = min(max_mip, max(0.0, 0.5 * log2(max(max(dot(dx * sz, dx * sz), dot(dy * sz, dy * sz)), 1e-12)) + view.mip_bias));
        let fine_l = dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], uv, lod).rgb, luma_w);
        let coarse_l = dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], uv, min(max_mip, lod + 2.0)).rgb, luma_w);
        return clamp((fine_l - coarse_l) / max(coarse_l, 0.06), -0.35, 0.35);
    }
    @if(!BINDLESS) {
        return terrain_tex_highpass(pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, uv, dx, dy);
    }
}

@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) fn terrain_layer_highpass(k: u32, instance_index: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    @if(BINDLESS) {
        let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var tex = i.diffuse0;
        if k == 1u { tex = i.diffuse1; }
        if k == 2u { tex = i.diffuse2; }
        if k == 3u { tex = i.diffuse3; }
        if k == 4u { tex = i.diffuse4; }
        if k == 5u { tex = i.diffuse5; }
        let smp = material_indices[slot].base_color_sampler;
        let sz = vec2<f32>(textureDimensions(bindless_textures_2d[tex], 0));
        let max_mip = f32(max(textureNumLevels(bindless_textures_2d[tex]), 1u) - 1u);
        let lod = min(max_mip, max(0.0, 0.5 * log2(max(max(dot(dx * sz, dx * sz), dot(dy * sz, dy * sz)), 1e-12)) + view.mip_bias));
        let fine_l = dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], uv, lod).rgb, luma_w);
        let coarse_l = dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], uv, min(max_mip, lod + 2.0)).rgb, luma_w);
        return clamp((fine_l - coarse_l) / max(coarse_l, 0.06), -0.35, 0.35);
    }
    @if(!BINDLESS) {
        if k == 1u { return terrain_tex_highpass(diffuse1, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 2u { return terrain_tex_highpass(diffuse2, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 3u { return terrain_tex_highpass(diffuse3, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 4u { return terrain_tex_highpass(diffuse4, pbr_bindings::base_color_sampler, uv, dx, dy); }
        if k == 5u { return terrain_tex_highpass(diffuse5, pbr_bindings::base_color_sampler, uv, dx, dy); }
        return terrain_tex_highpass(diffuse0, pbr_bindings::base_color_sampler, uv, dx, dy);
    }
}

@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && TERRAIN_ANTI_TILING && !TERRAIN_HEIGHT_BLEND) fn terrain_base_coarsest_luma(instance_index: u32) -> f32 {
    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let tex = material_indices[slot].base_color_texture;
        let smp = material_indices[slot].base_color_sampler;
        let last_mip = f32(max(textureNumLevels(bindless_textures_2d[tex]), 1u) - 1u);
        return dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], vec2<f32>(0.5), last_mip).rgb, luma_w);
    }
    @if(!BINDLESS) {
        let last_mip = f32(max(textureNumLevels(pbr_bindings::base_color_texture), 1u) - 1u);
        return dot(textureSampleLevel(pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, vec2<f32>(0.5), last_mip).rgb, luma_w);
    }
}

@if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && TERRAIN_ANTI_TILING && !TERRAIN_HEIGHT_BLEND) fn terrain_layer_coarsest_luma(k: u32, instance_index: u32) -> f32 {
    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var tex = i.diffuse0;
        if k == 1u { tex = i.diffuse1; }
        if k == 2u { tex = i.diffuse2; }
        if k == 3u { tex = i.diffuse3; }
        if k == 4u { tex = i.diffuse4; }
        if k == 5u { tex = i.diffuse5; }
        let smp = material_indices[slot].base_color_sampler;
        let last_mip = f32(max(textureNumLevels(bindless_textures_2d[tex]), 1u) - 1u);
        return dot(textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[smp], vec2<f32>(0.5), last_mip).rgb, luma_w);
    }
    @if(!BINDLESS) {
        if k == 1u { let lm = f32(max(textureNumLevels(diffuse1), 1u) - 1u); return dot(textureSampleLevel(diffuse1, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w); }
        if k == 2u { let lm = f32(max(textureNumLevels(diffuse2), 1u) - 1u); return dot(textureSampleLevel(diffuse2, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w); }
        if k == 3u { let lm = f32(max(textureNumLevels(diffuse3), 1u) - 1u); return dot(textureSampleLevel(diffuse3, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w); }
        if k == 4u { let lm = f32(max(textureNumLevels(diffuse4), 1u) - 1u); return dot(textureSampleLevel(diffuse4, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w); }
        if k == 5u { let lm = f32(max(textureNumLevels(diffuse5), 1u) - 1u); return dot(textureSampleLevel(diffuse5, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w); }
        let lm = f32(max(textureNumLevels(diffuse0), 1u) - 1u);
        return dot(textureSampleLevel(diffuse0, pbr_bindings::base_color_sampler, vec2<f32>(0.5), lm).rgb, luma_w);
    }
}

// Parallax's reads and march [design, #3322]. Explicit levels only (the march loops and
// branches per fragment): the level from the footprint taken at the top of fragment(),
// log2 of texture-coordinate units per pixel, and each texture's own size.
@if(TERRAIN_PARALLAX) fn parallax_values(instance_index: u32) -> vec4<f32> {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].parallax;
    @if(!BINDLESS) return terrain_layer_values.parallax;
}

// Each layer's depth over the march's scale, and the base's at index 6 (0 without a height
// map), so a
// layer moves the coordinate as far as its own set's depth asks; with the scale the same
// everywhere, the same layer is marched on the same steps on both sides of a quadrant edge.
@if(TERRAIN_PARALLAX) fn parallax_scales(instance_index: u32, depth: f32) -> array<f32, 7> {
    @if(BINDLESS) let l = terrain_layers[terrain_indices[material_slot(instance_index)].layers];
    @if(!BINDLESS) let l = terrain_layer_values;
    let s = 1.0 / max(depth, 1e-6);
    return array<f32, 7>(l.depths_low.x * s, l.depths_low.y * s, l.depths_low.z * s, l.depths_low.w * s, l.depths_high.x * s, l.depths_high.y * s, l.depths_high.z * s);
}

@if(TERRAIN_PARALLAX) fn parallax_level(size: vec2<u32>, footprint: f32) -> f32 {
    return max(0.0, footprint + log2(f32(max(max(size.x, size.y), 1u))));
}

// The non-bindless read (plain texture bindings may be passed).
@if(TERRAIN_PARALLAX) fn parallax_read(t: texture_2d<f32>, s: sampler, uv: vec2<f32>, footprint: f32) -> vec4<f32> {
    return textureSampleLevel(t, s, uv, parallax_level(textureDimensions(t, 0), footprint));
}

// Layer `k`'s height map (the base's for 6) at `uv`, read with the base texture's sampler. The caller reads
// only those its bits name.
@if(TERRAIN_PARALLAX) fn layer_height(k: u32, instance_index: u32, uv: vec2<f32>, footprint: f32) -> f32 {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var h = i.height0;
        if k == 1u { h = i.height1; }
        if k == 2u { h = i.height2; }
        if k == 3u { h = i.height3; }
        if k == 4u { h = i.height4; }
        if k == 5u { h = i.height5; }
        if k == 6u { h = i.height_base; }
        let level = parallax_level(textureDimensions(bindless_textures_2d[h], 0), footprint);
        return textureSampleLevel(bindless_textures_2d[h], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, level).r;
    }
    @if(!BINDLESS) {
        if k == 1u { return parallax_read(height1, pbr_bindings::base_color_sampler, uv, footprint).r; }
        if k == 2u { return parallax_read(height2, pbr_bindings::base_color_sampler, uv, footprint).r; }
        if k == 3u { return parallax_read(height3, pbr_bindings::base_color_sampler, uv, footprint).r; }
        if k == 4u { return parallax_read(height4, pbr_bindings::base_color_sampler, uv, footprint).r; }
        if k == 5u { return parallax_read(height5, pbr_bindings::base_color_sampler, uv, footprint).r; }
        if k == 6u { return parallax_read(height_base, pbr_bindings::base_color_sampler, uv, footprint).r; }
        return parallax_read(height0, pbr_bindings::base_color_sampler, uv, footprint).r;
    }
}

// The Terrain parallax contrast row's part s (the uniform's tile.z: terrain.rs
// TerrainParallaxContrast, 0 to 1, 0 by default) [design, #7403].
@if(TERRAIN_PARALLAX) fn parallax_contrast(instance_index: u32) -> f32 {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].tile.z;
    @if(!BINDLESS) return terrain_layer_values.tile.z;
}

// How much the contrast curve's power grows over the row's range (terrain.rs
// PARALLAX_CONTRAST_GAIN, whose tests read this line): 2 at 50 %, 3 at 100 %.
const PARALLAX_CONTRAST_GAIN: f32 = 2.0;

// The height `h` (1 the top, 0 the deepest) as the march reads it at the contrast row's part
// `s`: 1 - (1 - h)^(1 + PARALLAX_CONTRAST_GAIN x s). 0 and 1 stay; every height between is
// raised (most around the middle), so the tops widen at the surface and the cracks keep their
// full depth over a narrower floor with steeper walls; nothing is drawn deeper than at 0. At
// s = 0 the select returns `h` itself, bit for bit (terrain.rs `parallax_contrast_height`, its
// CPU statement). Arithmetic on a height already read: no texture read of its own.
@if(TERRAIN_PARALLAX) fn parallax_contrast_height(h: f32, s: f32) -> f32 {
    return select(1.0 - pow(max(1.0 - h, 0.0), 1.0 + PARALLAX_CONTRAST_GAIN * s), h, s <= 0.0);
}

// The march's depth of the blended surface at `uv`, on the march's scale: each of the `n`
// layers' share (index k + 1) and the base's (index 0, its scale at 6, #3846) x its scale x
// (1 - its height map's height, reshaped by the contrast row: parallax_contrast_height). One
// without a height map (scale 0) adds none: flat at the surface, so the shift falls to nothing
// as those with height maps fade out, with no jump at their edges (terrain.rs "Parallax"). The
// one reader of the height maps: the drawn march, its relief search and the self-shadow all
// take their heights here.
@if(TERRAIN_PARALLAX) fn parallax_depth_at(instance_index: u32, uv: vec2<f32>, w: array<f32, 7>, n: u32, scale: array<f32, 7>, footprint: f32) -> f32 {
    var depth = 0.0;
    let contrast = parallax_contrast(instance_index);
    if w[0] > 0.0 && scale[6] > 0.0 {
        depth += w[0] * scale[6] * (1.0 - parallax_contrast_height(layer_height(6u, instance_index, uv, footprint), contrast));
    }
    for (var k = 0u; k < n; k += 1u) {
        if w[k + 1u] > 0.0 && scale[k] > 0.0 {
            depth += w[k + 1u] * scale[k] * (1.0 - parallax_contrast_height(layer_height(k, instance_index, uv, footprint), contrast));
        }
    }
    return depth;
}

// Blended height-map depth over a set of taps, each read at its place moved by `shift` (in
// surface coordinates, turned into the tap's own frame); the cells are not looked up again
// while the coordinate moves. The plain path's self-shadow calls it with one unturned tap
// (`parallax_tap`); under anti-tiling the march (`parallax_shift_taps`) and its self-shadow
// call it with the anti-tiling taps (#7343) [design, #6075].
@if(TERRAIN_PARALLAX) fn parallax_depth_at_taps(instance_index: u32, taps: TerrainTaps, shift: vec2<f32>, w: array<f32, 7>, n: u32, scale: array<f32, 7>, footprint: f32) -> f32 {
    var ts = taps;
    var depth = 0.0;
    for (var j = 0u; j < ts.count; j += 1u) {
        let tap = ts.taps[j];
        if tap.weight > 0.0 {
            depth += tap.weight * parallax_depth_at(instance_index, tap.uv + tap.rotation * shift, w, n, scale, footprint);
        }
    }
    return depth;
}

// The march's grazing parameter, self-shadow clamp, and relief search (terrain.rs
// PARALLAX_GRAZING, PARALLAX_GRAZING_K, PARALLAX_RELIEF_STEPS, whose tests read these lines):
// monotonic offset limiting `denom = sqrt(c^2 + k * (1 - c^2)^2)` stays close to exact ray-cast
// parallax at walking look-down angles and flattens smoothly to a bounded plateau (2x at k=0.25)
// without reversing direction across steep cliff silhouettes [design, #3322 round 2, #6375, #8229].
const PARALLAX_GRAZING: f32 = 0.25;
const PARALLAX_GRAZING_K: f32 = 0.25;
const PARALLAX_RELIEF_STEPS: u32 = 4u;

// Orthonormalize the interpolated MikkTSpace TBN before projecting the view vector for
// parallax (#8229): prevents |N| and |B| shrinkage on steep terrain ridges and cliffs.
@if(TERRAIN_PARALLAX) fn parallax_tangent_view(V: vec3<f32>, tbn: mat3x3<f32>) -> vec3<f32> {
    let n_len2 = dot(tbn[2], tbn[2]);
    if !(n_len2 > 1e-12 && n_len2 < 1e30) {
        return vec3(0.0, 0.0, -1.0);
    }
    let N = tbn[2] * inverseSqrt(n_len2);
    let t_proj = tbn[0] - N * dot(tbn[0], N);
    let t_len2 = dot(t_proj, t_proj);
    if !(t_len2 > 1e-12 && t_len2 < 1e30) {
        return vec3(0.0, 0.0, -1.0);
    }
    let T = t_proj * inverseSqrt(t_len2);
    let handed = select(1.0, -1.0, dot(cross(N, T), tbn[1]) < 0.0);
    let B = handed * cross(N, T);
    return -vec3(dot(V, T), dot(V, B), dot(V, N));
}

// How far the texture coordinate `uv` moves: steep parallax (a linear search through
// layers) with the relief refinement, a binary search between the last two layers
// (Policarpo, Oliveira and Comba, "Real-Time Relief Mapping on Arbitrary Polygonal
// Surfaces", I3D 2005; Bevy's relief method in the vendored parallax_mapping.wesl
// `parallaxed_uv`, as on NIF shapes: the same view vector, frame and signs, and its grazing
// clamp), over the blended depth. The occlusion refinement first written here (one linear
// interpolation between the last two layers, Tatarchuk's parallax occlusion mapping, I3D
// 2006) placed a sharp height map's ridge between two layers' guesses, once per layer,
// instead of at its wall: the stair-stepped, doubled bands of the round-1 pictures. None where the march has
// nothing to move (no depth, faded out, nothing with both a share and a height map, the
// plain place already at the surface) and none head-on (the view vector's tangent part is
// 0). `w`: the base's and the layers' weights worked out at the plain coordinate
// (fragment()), which the drawn blend uses too. The ray is the view's own (Bevy's
// `calculate_view`: one direction in an orthographic view, as the minimap's); the fade goes
// by the distance from the camera.
@if(TERRAIN_PARALLAX) fn parallax_shift(instance_index: u32, uv: vec2<f32>, world: vec4<f32>, tbn: mat3x3<f32>, w: array<f32, 7>, n: u32, footprint: f32) -> vec2<f32> {
    let values = parallax_values(instance_index);
    let fade = 1.0 - smoothstep(values.z, values.w, length(view.world_position.xyz - world.xyz));
    if values.x <= 0.0 || fade <= 0.0 {
        return vec2(0.0);
    }
    let scale = parallax_scales(instance_index, values.x);
    var relief = w[0] > 0.0 && scale[6] > 0.0;
    for (var k = 0u; k < n; k += 1u) {
        if w[k + 1u] > 0.0 && scale[k] > 0.0 {
            relief = true;
        }
    }
    if !relief {
        return vec2(0.0);
    }
    let V = calculate_view(world, view.clip_from_view[3].w == 1.0);
    // Towards the surface, in the orthonormalized tangent frame (#8229).
    let Vt = parallax_tangent_view(V, tbn);
    let steepness = clamp(abs(Vt.z), 0.0, 1.0);
    // More layers the shallower the view; monotonic offset limiting keeps steep views near
    // exact tan(theta) while smoothly flattening to 1 / sqrt(PARALLAX_GRAZING_K) (2x) at the
    // horizon without reversing direction across cliffs (#8229).
    let layer_count = mix(values.y, 1.0, steepness);
    let layer_depth = 1.0 / layer_count;
    let sin2 = max(1.0 - steepness * steepness, 0.0);
    let denom = sqrt(steepness * steepness + PARALLAX_GRAZING_K * sin2 * sin2);
    var delta = values.x * fade * layer_depth * Vt.xy * vec2(1.0, -1.0) / denom;
    var shift = vec2(0.0);
    var current = 0.0;
    var depth = parallax_depth_at(instance_index, uv, w, n, scale, footprint);
    if depth <= 0.0 {
        return vec2(0.0);
    }
    for (var i = 0; depth > current && i <= i32(layer_count); i += 1) {
        current += layer_depth;
        shift += delta;
        depth = parallax_depth_at(instance_index, uv + shift, w, n, scale, footprint);
    }
    // Relief: halve the last layer's step PARALLAX_RELIEF_STEPS times, moving forward while
    // the ray is still above the surface and back once below it, so the coordinate ends
    // within a thirty-second of a step of where the ray meets the surface (a ridge's wall
    // or its top), not between two layers' guesses.
    delta *= 0.5;
    var step_depth = 0.5 * layer_depth;
    shift -= delta;
    current -= step_depth;
    for (var i = 0u; i < PARALLAX_RELIEF_STEPS; i += 1u) {
        depth = parallax_depth_at(instance_index, uv + shift, w, n, scale, footprint);
        delta *= 0.5;
        step_depth *= 0.5;
        if depth > current {
            shift += delta;
            current += step_depth;
        } else {
            shift -= delta;
            current -= step_depth;
        }
    }
    return shift;
}

// The march under anti-tiling (#7343): `parallax_shift` line for line (terrain.rs tests hold
// the two in step; a change to one is made to both), but each depth is read over `taps`,
// the anti-tiling taps and weights taken once at the plain place and kept for the whole
// march (`parallax_depth_at_taps`): within a lattice triangle each tap's place is a rotation
// of the surface coordinate plus an offset, so a surface shift moves tap j by its rotation x
// the shift, and the taps' blend of the layers' depths is one height field to march, the one
// the drawn blend shows. The tap set and its weights do not follow the shift (they would
// change only slightly over a shift of under a lattice side; the weights are continuous, so no
// seam). `w`: the anti-tiled path's weights. Each step costs the live taps' count (1 to 3) x
// the plain march's height reads.
@if(TERRAIN_PARALLAX && TERRAIN_ANTI_TILING) fn parallax_shift_taps(instance_index: u32, taps: TerrainTaps, world: vec4<f32>, tbn: mat3x3<f32>, w: array<f32, 7>, n: u32, footprint: f32) -> vec2<f32> {
    let values = parallax_values(instance_index);
    let fade = 1.0 - smoothstep(values.z, values.w, length(view.world_position.xyz - world.xyz));
    if values.x <= 0.0 || fade <= 0.0 {
        return vec2(0.0);
    }
    let scale = parallax_scales(instance_index, values.x);
    var relief = w[0] > 0.0 && scale[6] > 0.0;
    for (var k = 0u; k < n; k += 1u) {
        if w[k + 1u] > 0.0 && scale[k] > 0.0 {
            relief = true;
        }
    }
    if !relief {
        return vec2(0.0);
    }
    let V = calculate_view(world, view.clip_from_view[3].w == 1.0);
    let Vt = parallax_tangent_view(V, tbn);
    let steepness = clamp(abs(Vt.z), 0.0, 1.0);
    let layer_count = mix(values.y, 1.0, steepness);
    let layer_depth = 1.0 / layer_count;
    let sin2 = max(1.0 - steepness * steepness, 0.0);
    let denom = sqrt(steepness * steepness + PARALLAX_GRAZING_K * sin2 * sin2);
    var delta = values.x * fade * layer_depth * Vt.xy * vec2(1.0, -1.0) / denom;
    var shift = vec2(0.0);
    var current = 0.0;
    var depth = parallax_depth_at_taps(instance_index, taps, shift, w, n, scale, footprint);
    if depth <= 0.0 {
        return vec2(0.0);
    }
    for (var i = 0; depth > current && i <= i32(layer_count); i += 1) {
        current += layer_depth;
        shift += delta;
        depth = parallax_depth_at_taps(instance_index, taps, shift, w, n, scale, footprint);
    }
    delta *= 0.5;
    var step_depth = 0.5 * layer_depth;
    shift -= delta;
    current -= step_depth;
    for (var i = 0u; i < PARALLAX_RELIEF_STEPS; i += 1u) {
        depth = parallax_depth_at_taps(instance_index, taps, shift, w, n, scale, footprint);
        delta *= 0.5;
        step_depth *= 0.5;
        if depth > current {
            shift += delta;
            current += step_depth;
        } else {
            shift -= delta;
            current -= step_depth;
        }
    }
    return shift;
}

// 5-step Tatarchuk tangent-space POM self-shadowing toward the dominant directional light
// under Physical lighting: darkens crevices and lee slopes of rocks, gravel, and ruts at low
// grazing sun angles without affecting display-value mode. It runs only where the parallax
// march runs, from the march's hit: on the plain path through one unturned tap at the moved
// coordinate, under anti-tiling through the anti-tiling taps moved by the march, with the
// anti-tiled path's weights (#7343), so it reads the height field the march met [design, #6075].
@if(TERRAIN_PARALLAX && NVF_PHYSICAL_PBR) fn parallax_shadow_delta(instance_index: u32) -> f32 {
    @if(BINDLESS) return terrain_layers[terrain_indices[material_slot(instance_index)].layers].depths_high.w;
    @if(!BINDLESS) return terrain_layer_values.depths_high.w;
}
@if(TERRAIN_PARALLAX && NVF_PHYSICAL_PBR) fn parallax_self_shadow(instance_index: u32, taps: TerrainTaps, world: vec4<f32>, tbn: mat3x3<f32>, w: array<f32, 7>, n: u32, footprint: f32) -> f32 {
    let shadow_strength = clamp(1.0 + parallax_shadow_delta(instance_index), 0.0, 2.5);
    let values = parallax_values(instance_index);
    let fade = 1.0 - smoothstep(values.z, values.w, length(view.world_position.xyz - world.xyz));
    if shadow_strength <= 0.0 || values.x <= 0.0 || fade <= 0.0 {
        return 1.0;
    }
    let scale = parallax_scales(instance_index, values.x);
    var relief = w[0] > 0.0 && scale[6] > 0.0;
    for (var k = 0u; k < n; k += 1u) {
        if w[k + 1u] > 0.0 && scale[k] > 0.0 {
            relief = true;
        }
    }
    if !relief {
        return 1.0;
    }
    var best_lum = 0.0;
    var sun_dir = vec3<f32>(0.0, 1.0, 0.0);
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        let c = lights.directional_lights[i].color.rgb;
        let lum = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
        if lum > best_lum {
            best_lum = lum;
            sun_dir = lights.directional_lights[i].direction_to_light;
        }
    }
    if best_lum <= 0.0 {
        return 1.0;
    }
    let Lt = vec3<f32>(dot(sun_dir, tbn[0]), dot(sun_dir, tbn[1]), dot(sun_dir, tbn[2]));
    let grazing = smoothstep(0.02, 0.14, Lt.z);
    if grazing <= 0.0 {
        return 1.0;
    }
    let hit_depth = parallax_depth_at_taps(instance_index, taps, vec2<f32>(0.0), w, n, scale, footprint);
    if hit_depth <= 0.02 {
        return 1.0;
    }
    let light_uv_dir = values.x * fade * vec2<f32>(Lt.x, -Lt.y) / max(Lt.z, PARALLAX_GRAZING);
    var max_occ = 0.0;
    for (var s = 1u; s <= 5u; s += 1u) {
        let frac = f32(s) * 0.2;
        let ray_depth = hit_depth * (1.0 - frac);
        let sample_depth = parallax_depth_at_taps(instance_index, taps, light_uv_dir * (hit_depth * frac), w, n, scale, footprint);
        let penumbra = (ray_depth - sample_depth) / max(frac, 0.15);
        max_occ = max(max_occ, penumbra);
    }
    let self_vis = 1.0 - saturate(max_occ * 1.8 * shadow_strength) * fade * grazing;
    return mix(0.10, 1.0, self_vis);
}

// One unturned read at `uv` through the anti-tiling helpers (one tap of weight 1): with a
// footprint of the plain coordinate's gradients, a plain read at a moved place whose
// filtering does not follow the shift's jumps between neighbouring pixels [design, #3322
// review].
@if(TERRAIN_PARALLAX) fn parallax_tap(uv: vec2<f32>) -> TerrainTaps {
    let tap = TerrainTap(uv, mat2x2<f32>(1.0, 0.0, 0.0, 1.0), 1.0);
    return TerrainTaps(array<TerrainTap, 3>(tap, tap, tap), 1u);
}

// Anti-tiling's reads of layer `k`: its diffuse texture with the base texture's sampler
// (as `layer_diffuse`), its normal map decoded by the base material's flags (as the
// ordinary path's apply_normal_mapping does), at every kept tap (terrain_sampling.wesl).
@if(TERRAIN_ANTI_TILING || TERRAIN_PARALLAX) fn layer_diffuse_antitiled(k: u32, instance_index: u32, taps: TerrainTaps, fp: TerrainFootprint) -> vec4<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.diffuse0;
        if k == 1u { t = i.diffuse1; }
        if k == 2u { t = i.diffuse2; }
        if k == 3u { t = i.diffuse3; }
        if k == 4u { t = i.diffuse4; }
        if k == 5u { t = i.diffuse5; }
        return terrain_bindless_diffuse(t, material_indices[slot].base_color_sampler, taps, fp);
    }
    @if(!BINDLESS) {
        if k == 1u { return terrain_sample_diffuse(diffuse1, pbr_bindings::base_color_sampler, taps, fp); }
        if k == 2u { return terrain_sample_diffuse(diffuse2, pbr_bindings::base_color_sampler, taps, fp); }
        if k == 3u { return terrain_sample_diffuse(diffuse3, pbr_bindings::base_color_sampler, taps, fp); }
        if k == 4u { return terrain_sample_diffuse(diffuse4, pbr_bindings::base_color_sampler, taps, fp); }
        if k == 5u { return terrain_sample_diffuse(diffuse5, pbr_bindings::base_color_sampler, taps, fp); }
        return terrain_sample_diffuse(diffuse0, pbr_bindings::base_color_sampler, taps, fp);
    }
}

@if(TERRAIN_ANTI_TILING || TERRAIN_PARALLAX) fn layer_normal_antitiled(k: u32, instance_index: u32, taps: TerrainTaps, fp: TerrainFootprint, two_component: bool, flip_y: bool) -> vec3<f32> {
    @if(BINDLESS) {
        let slot = material_slot(instance_index);
        let i = terrain_indices[slot];
        var t = i.normal0;
        if k == 1u { t = i.normal1; }
        if k == 2u { t = i.normal2; }
        if k == 3u { t = i.normal3; }
        if k == 4u { t = i.normal4; }
        if k == 5u { t = i.normal5; }
        return terrain_bindless_normal(t, material_indices[slot].base_color_sampler, taps, fp, two_component, flip_y);
    }
    @if(!BINDLESS) {
        if k == 1u { return terrain_sample_normal(normal1, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y); }
        if k == 2u { return terrain_sample_normal(normal2, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y); }
        if k == 3u { return terrain_sample_normal(normal3, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y); }
        if k == 4u { return terrain_sample_normal(normal4, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y); }
        if k == 5u { return terrain_sample_normal(normal5, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y); }
        return terrain_sample_normal(normal0, pbr_bindings::base_color_sampler, taps, fp, two_component, flip_y);
    }
}

@fragment
fn fragment(
    vertex: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var in = vertex;
    // Anti-tiling's footprint first, while every fragment of the quad runs (screen
    // derivatives; nothing has been discarded or branched on yet).
    @if(TERRAIN_ANTI_TILING) let fp = terrain_footprint(in.world_position, layer_repeat(in.instance_index), standard_material(in.instance_index).uv_transform);
    // Parallax's footprint, likewise before any branch: log2 of texture-coordinate units per
    // pixel at the plain coordinate (the one worked out below), with the view's mip bias.
    // Its gradients, scaled by the mip bias as anti-tiling's (a gradient read takes no bias of
    // its own), are every later read's.
    @if(TERRAIN_PARALLAX) var parallax_footprint = 0.0;
    @if(TERRAIN_PARALLAX) var parallax_ddx = vec2(0.0);
    @if(TERRAIN_PARALLAX) var parallax_ddy = vec2(0.0);
    @if(TERRAIN_PARALLAX) {
        @if(VERTEX_UVS_A) {
            let parallax_tile = layer_tile(in.instance_index);
            let parallax_local_uv = (get_local_from_world(in.instance_index) * in.world_position).xy / select(1.0, parallax_tile, parallax_tile > 0.0);
            let parallax_raw_uv = select(in.uv, parallax_local_uv, parallax_tile > 0.0);
            let parallax_dx = dpdx(parallax_raw_uv);
            let parallax_dy = dpdy(parallax_raw_uv);
            parallax_footprint = 0.5 * log2(max(max(dot(parallax_dx, parallax_dx), dot(parallax_dy, parallax_dy)), 1e-12)) + view.mip_bias;
            parallax_ddx = parallax_dx * exp2(view.mip_bias);
            parallax_ddy = parallax_dy * exp2(view.mip_bias);
        }
    }
    @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var height_dx = vec2(0.0);
    @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var height_dy = vec2(0.0);
    @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) {
        @if(VERTEX_UVS_A) {
            // Before dither/standard-material discard or any per-fragment branch. Recreate
            // the same UV used below without a branch on the material's tile value.
            // Names of their own: an `@if` block's braces do not make a scope once the WESL
            // conditions are resolved, so `tile` and `uv` below would be defined twice.
            let height_tile = layer_tile(in.instance_index);
            let height_local_uv = (get_local_from_world(in.instance_index) * in.world_position).xy / select(1.0, height_tile, height_tile > 0.0);
            let height_raw_uv = select(in.uv, height_local_uv, height_tile > 0.0);
            let height_uv = (standard_material(in.instance_index).uv_transform * vec3(height_raw_uv, 1.0)).xy;
            height_dx = dpdx(height_uv);
            height_dy = dpdy(height_uv);
        }
    }
    // Local coarse-mip cavity fallback when height blending is off (Phase M1).
    @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING && VERTEX_UVS_A) var cav_dx = vec2<f32>(0.0);
    @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING && VERTEX_UVS_A) var cav_dy = vec2<f32>(0.0);
    @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE && !TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING && VERTEX_UVS_A) {
        let cav_tile = layer_tile(in.instance_index);
        let cav_local_uv = (get_local_from_world(in.instance_index) * in.world_position).xy / select(1.0, cav_tile, cav_tile > 0.0);
        let cav_raw_uv = select(in.uv, cav_local_uv, cav_tile > 0.0);
        let cav_uv = (standard_material(in.instance_index).uv_transform * vec3(cav_raw_uv, 1.0)).xy;
        cav_dx = dpdx(cav_uv);
        cav_dy = dpdy(cav_uv);
    }
    @if(VISIBILITY_RANGE_DITHER) visibility_range_dither(in.position, in.visibility_range_dither);
    // The layers' opacities, taken out of the attributes that carried them, which then
    // hold what the standard material expects: an opaque vertex colour and a tangent of
    // handedness +-1.
    @if(NVF_SURFACE_WEATHER && !SURFACE_BAKE) var weather_colour_depth = 0.0;
    @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) var terrain_relief_h = 0.0;
    var opacity = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    var tint = vec3(1.0);
    @if(VERTEX_COLORS) opacity[0] = in.color.a;
    @if(VERTEX_COLORS) tint = in.color.rgb;
    @if(VERTEX_COLORS) in.color = vec4(in.color.rgb, 1.0);
    @if(VERTEX_UVS_B) opacity[1] = in.uv_b.x;
    @if(VERTEX_UVS_B) opacity[2] = in.uv_b.y;
    @if(VERTEX_TANGENTS) opacity[3] = abs(in.world_tangent.w) - 1.0;
    @if(VERTEX_TANGENTS) in.world_tangent = vec4(in.world_tangent.xyz, sign(in.world_tangent.w));
    // The texture coordinate worked out from the fragment's place in its mesh.
    @if(VERTEX_UVS_A) let tile = layer_tile(in.instance_index);
    @if(VERTEX_UVS_A) if tile > 0.0 {
        opacity[4] = in.uv.x;
        opacity[5] = in.uv.y;
        in.uv = (get_local_from_world(in.instance_index) * in.world_position).xy / tile;
    }
    // Parallax: the coordinate moved before the surface is set up, so the base's read and
    // every later read take the moved place (the landscape's texture transform is the
    // identity, terrain.rs tests). Not with anti-tiling, whose reads take their place from
    // the world, not from `in.uv`: its own march moves its taps (the anti-tiled path below,
    // #7343). The weights are worked out once at the plain place (the painted opacities; with height
    // blending its weights from the texels there, read with the drawn reads' own gradients),
    // and both the march and the drawn blend use them: a layer the height blend leaves out
    // does not move what is drawn, and with no shift the blend is the one without parallax
    // [design, #3322 review].
    @if(TERRAIN_PARALLAX) var parallax_w = array<f32, 7>(1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    @if(TERRAIN_PARALLAX && (NVF_PHYSICAL_PBR || (NVF_SURFACE_WEATHER && !SURFACE_BAKE)) && VERTEX_UVS_A && VERTEX_TANGENTS) var pom_shadow_taps = parallax_tap(vec2<f32>(0.0));
    @if(TERRAIN_PARALLAX && (NVF_PHYSICAL_PBR || (NVF_SURFACE_WEATHER && !SURFACE_BAKE)) && VERTEX_UVS_A && VERTEX_TANGENTS) var pom_shadow_w = array<f32, 7>(1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    @if(TERRAIN_PARALLAX && (NVF_PHYSICAL_PBR || (NVF_SURFACE_WEATHER && !SURFACE_BAKE)) && VERTEX_UVS_A && VERTEX_TANGENTS) var pom_shadow_footprint = 0.0;
    @if(TERRAIN_PARALLAX && TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var parallax_base_cached = vec4<f32>(1.0);
    @if(TERRAIN_PARALLAX && TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var parallax_base_has_cached = false;
    @if(TERRAIN_PARALLAX && TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var parallax_layer_cached = array<vec4<f32>, 6>(vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0));
    @if(TERRAIN_PARALLAX && TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) var parallax_shifted = true;
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING && VERTEX_UVS_A && VERTEX_TANGENTS) {
        let parallax_n = min(layer_counts(in.instance_index).x, 6u);
        var parallax_paint = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for (var k = 0u; k < parallax_n; k += 1u) {
            parallax_paint[k] = saturate(opacity[k]);
        }
        parallax_w = terrain_ordered_shares(parallax_paint, parallax_n);
        @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) {
            // Height blending's weights as its drawn path works them out (the same heights and
            // references), from the plain place's texels. Cache the plain-UV diffuse reads so
            // fragments with zero parallax shift skip a second diffuse fetch [design].
            let parallax_standard = standard_material(in.instance_index);
            let parallax_plain_uv = (parallax_standard.uv_transform * vec3(in.uv, 1.0)).xy;
            let parallax_plain_fp = TerrainFootprint(parallax_plain_uv, parallax_ddx, parallax_ddy);
            let parallax_plain_taps = parallax_tap(parallax_plain_uv);
            let parallax_params = height_params(in.instance_index);
            var parallax_height = array<f32, 7>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            if parallax_w[0] > 0.0 && (parallax_standard.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
                let parallax_base = terrain_base_diffuse(in.instance_index, parallax_standard.flags, parallax_plain_taps, parallax_plain_fp);
                parallax_base_cached = parallax_base;
                parallax_base_has_cached = true;
                parallax_height[0] = terrain_height(parallax_base.rgb, base_reference(in.instance_index, parallax_plain_uv, height_dx, height_dy, parallax_params.z), parallax_params.y);
            }
            for (var k = 0u; k < parallax_n; k += 1u) {
                if parallax_w[k + 1u] > 0.0 {
                    let parallax_texel = layer_diffuse_antitiled(k, in.instance_index, parallax_plain_taps, parallax_plain_fp);
                    parallax_layer_cached[k] = parallax_texel;
                    parallax_height[k + 1u] = terrain_height(parallax_texel.rgb, layer_reference(k, in.instance_index, parallax_plain_uv, height_dx, height_dy, parallax_params.z), parallax_params.y);
                }
            }
            parallax_w = terrain_height_weights(parallax_w, parallax_height, parallax_params.x);
            @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                for (var j = 0u; j <= parallax_n; j += 1u) {
                    terrain_relief_h += parallax_w[j] * parallax_height[j];
                }
            }
        }
        let parallax_delta = parallax_shift(in.instance_index, in.uv, in.world_position, calculate_tbn_mikktspace(in.world_normal, in.world_tangent), parallax_w, parallax_n, parallax_footprint);
        @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) {
            parallax_shifted = any(parallax_delta != vec2(0.0));
        }
        in.uv += parallax_delta;
    }

    @if(!TERRAIN_ANTI_TILING && !TERRAIN_PARALLAX) var pbr_input = pbr_input_from_standard_material(in, is_front);
    @if(TERRAIN_ANTI_TILING) var pbr_input = terrain_pbr_begin(in, is_front, standard_material(in.instance_index));
    // Parallax: the surface set up as anti-tiling sets it up (terrain_pbr.wesl: no read at the
    // plain place), the base's diffuse and normal map read at the moved place with the plain
    // place's gradients, the occlusion from the base's colour (below).
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING) var pbr_input = terrain_pbr_begin(in, is_front, standard_material(in.instance_index));
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING) let parallax_n_pre = pbr_input.N;
    @if(TERRAIN_PARALLAX && VERTEX_UVS_A) let parallax_fp = TerrainFootprint((standard_material(in.instance_index).uv_transform * vec3(in.uv, 1.0)).xy, parallax_ddx, parallax_ddy);
    @if(TERRAIN_PARALLAX && VERTEX_UVS_A) let parallax_taps = parallax_tap(parallax_fp.uv);
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING && (NVF_PHYSICAL_PBR || (NVF_SURFACE_WEATHER && !SURFACE_BAKE)) && VERTEX_UVS_A && VERTEX_TANGENTS) {
        pom_shadow_taps = parallax_taps;
        pom_shadow_w = parallax_w;
        pom_shadow_footprint = parallax_footprint;
    }
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING && VERTEX_UVS_A) {
        let parallax_flags = standard_material(in.instance_index).flags;
        @if(TERRAIN_HEIGHT_BLEND) {
            var base_diff = parallax_base_cached;
            if parallax_shifted || !parallax_base_has_cached {
                base_diff = terrain_base_diffuse(in.instance_index, parallax_flags, parallax_taps, parallax_fp);
            }
            pbr_input.material.base_color = pbr_input.material.base_color * base_diff;
        }
        @if(!TERRAIN_HEIGHT_BLEND) {
            pbr_input.material.base_color = pbr_input.material.base_color * terrain_base_diffuse(in.instance_index, parallax_flags, parallax_taps, parallax_fp);
        }
        @if(VERTEX_TANGENTS && STANDARD_MATERIAL_NORMAL_MAP) {
            pbr_input.N = terrain_world_normal(calculate_tbn_mikktspace(in.world_normal, in.world_tangent), terrain_base_normal(in.instance_index, parallax_flags, parallax_taps, parallax_fp), terrain_back_face(pbr_input, is_front));
        }
    }
    // The occlusion from the base's colour and the normal before any map, as Bevy's set-up
    // takes it on the path without parallax (before the layers are folded in), so a pixel
    // with no shift is shaded the same [design, #3322 review].
    @if(TERRAIN_PARALLAX && !TERRAIN_ANTI_TILING) pbr_input = terrain_pbr_occlusion(pbr_input, parallax_n_pre);
    let counts = layer_counts(in.instance_index);
    @if(VERTEX_UVS_A) {
        let standard = standard_material(in.instance_index);
        let uv = (standard.uv_transform * vec3(in.uv, 1.0)).xy;
        var colour = pbr_input.material.base_color.rgb;
        var normal = pbr_input.N;
        let plain = normalize(pbr_input.world_normal);
        @if(VERTEX_TANGENTS) let tbn = calculate_tbn_mikktspace(in.world_normal, in.world_tangent);
        @if(!TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) {
            // The coordinate's screen derivatives, taken once before the loop (#2868), with the
            // view's mip bias folded in as a scale (a gradient read takes no bias of its own):
            // the mip level textureSampleBias(.., view.mip_bias) picks.
            @if(!TERRAIN_PARALLAX) let bias_scale = exp2(view.mip_bias);
            @if(!TERRAIN_PARALLAX) let uv_dx = dpdx(uv) * bias_scale;
            @if(!TERRAIN_PARALLAX) let uv_dy = dpdy(uv) * bias_scale;
            @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                if (standard.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
                    terrain_relief_h = terrain_base_highpass(in.instance_index, uv, cav_dx, cav_dy);
                }
            }
            for (var k = 0u; k < min(counts.x, 6u); k += 1u) {
                @if(!TERRAIN_PARALLAX) {
                    // A layer of opacity 0 here has a share of 0, which leaves the colour and
                    // the normal as they are: its two reads are skipped (#2868: on an integrated
                    // GPU they were most of the ground's cost, every held layer on every pixel).
                    let o = saturate(opacity[k]);
                    if o > 0.0 {
                        let texel = layer_diffuse_grad(k, in.instance_index, uv, uv_dx, uv_dy);
                        let share = o;
                        var layer_n = plain;
                        @if(VERTEX_TANGENTS) if (counts.y & (1u << k)) != 0u {
                            layer_n = apply_normal_mapping(layer_normal_flags(standard.flags, counts.y, k), tbn, false, is_front, layer_normal_grad(k, in.instance_index, uv, uv_dx, uv_dy));
                        }
                        colour = mix(colour, texel.rgb * tint * standard.base_color.rgb, share);
                        normal = mix(normal, layer_n, share);
                        @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                            terrain_relief_h = mix(terrain_relief_h, terrain_layer_highpass(k, in.instance_index, uv, cav_dx, cav_dy), share);
                        }
                    }
                }
                @if(TERRAIN_PARALLAX) {
                    let share = saturate(opacity[k]);
                    if share > 0.0 {
                        let texel = layer_diffuse_antitiled(k, in.instance_index, parallax_taps, parallax_fp);
                        var layer_n = plain;
                        @if(VERTEX_TANGENTS) if (counts.y & (1u << k)) != 0u {
                            layer_n = terrain_world_normal(tbn, layer_normal_antitiled(k, in.instance_index, parallax_taps, parallax_fp, layer_two_component(counts.y, k), terrain_flip_y(standard.flags)), false);
                        }
                        colour = mix(colour, texel.rgb * tint * standard.base_color.rgb, share);
                        normal = mix(normal, layer_n, share);
                        @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                            terrain_relief_h = mix(terrain_relief_h, terrain_layer_highpass(k, in.instance_index, uv, cav_dx, cav_dy), share);
                        }
                    }
                }
            }
            pbr_input.material.base_color = vec4(colour, 1.0);
            pbr_input.N = normalize(normal);
        }
        @if(TERRAIN_HEIGHT_BLEND && !TERRAIN_ANTI_TILING) {
            let n = min(counts.x, 6u);
            @if(TERRAIN_PARALLAX) {
                // [design] Parallax already computed the exact height-blended weights
                // `parallax_w` at the plain UV above: skip redundant base/layer/reference
                // fetches and only sample diffuse + normal for layers with non-zero weight.
                let f = parallax_w;
                colour = f[0] * colour;
                normal = f[0] * normal;
                for (var k = 0u; k < n; k += 1u) {
                    let wk = f[k + 1u];
                    if wk > 0.0 {
                        var texel = parallax_layer_cached[k];
                        if parallax_shifted {
                            let texel_s = layer_diffuse_antitiled(k, in.instance_index, parallax_taps, parallax_fp);
                            texel = texel_s;
                        }
                        var ln = plain;
                        @if(VERTEX_TANGENTS) if (counts.y & (1u << k)) != 0u {
                            ln = terrain_world_normal(tbn, layer_normal_antitiled(k, in.instance_index, parallax_taps, parallax_fp, layer_two_component(counts.y, k), terrain_flip_y(standard.flags)), false);
                        }
                        colour += wk * (texel.rgb * tint * standard.base_color.rgb);
                        normal += wk * ln;
                    }
                }
                pbr_input.material.base_color = vec4(colour, 1.0);
                pbr_input.N = select(plain, normalize(normal), dot(normal, normal) > 1e-12);
            }
            @if(!TERRAIN_PARALLAX) {
                let params = height_params(in.instance_index);
                let base_raw = base_diffuse(in.instance_index, uv);
                var texels = array<vec4<f32>, 6>(vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0));
                var paint = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                var layer_n = array<vec3<f32>, 6>(plain, plain, plain, plain, plain, plain);
                for (var k = 0u; k < n; k += 1u) {
                    let texel = layer_diffuse(k, in.instance_index, uv);
                    texels[k] = texel;
                    paint[k] = saturate(opacity[k]);
                    @if(VERTEX_TANGENTS) if (counts.y & (1u << k)) != 0u {
                        layer_n[k] = apply_normal_mapping(layer_normal_flags(standard.flags, counts.y, k), tbn, false, is_front, layer_normal(k, in.instance_index, uv));
                    }
                }
                var w = terrain_ordered_shares(paint, n);
                // One reference read per contributing texture, global or local. Heights
                // use raw decoded colour before tint. A base without a texture is flat.
                var height = array<f32, 7>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                if w[0] > 0.0 && (standard.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
                    height[0] = terrain_height(base_raw.rgb, base_reference(in.instance_index, uv, height_dx, height_dy, params.z), params.y);
                }
                for (var k = 0u; k < n; k += 1u) {
                    if w[k + 1u] > 0.0 {
                        height[k + 1u] = terrain_height(texels[k].rgb, layer_reference(k, in.instance_index, uv, height_dx, height_dy, params.z), params.y);
                    }
                }
                let f = terrain_height_weights(w, height, params.x);
                // [design] Reuse pre-tint, reference-relative terrain relief.
                // Negative height is a possible recess. Never darken a flat
                // surface just because the texture itself is dark.
                @if(NVF_SURFACE_WEATHER && !SURFACE_BAKE) if globals.weather_params.y > 0.0 {
                    for (var j = 0u; j <= n; j += 1u) {
                        weather_colour_depth -= f[j] * height[j];
                    }
                }
                @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                    for (var j = 0u; j <= n; j += 1u) {
                        terrain_relief_h += f[j] * height[j];
                    }
                }
                // Colour and normal with the same weights; the normal made unit length once.
                colour = f[0] * colour;
                normal = f[0] * normal;
                for (var k = 0u; k < n; k += 1u) {
                    colour += f[k + 1u] * (texels[k].rgb * tint * standard.base_color.rgb);
                    normal += f[k + 1u] * layer_n[k];
                }
                pbr_input.material.base_color = vec4(colour, 1.0);
                pbr_input.N = select(plain, normalize(normal), dot(normal, normal) > 1e-12);
            }
        }
        @if(TERRAIN_ANTI_TILING) {
            // One set of taps for every texture of the fragment. The layers walked last to
            // first: a layer's ordered share is its painted share x what the later layers
            // leave (terrain_weights.wesl `terrain_ordered_shares`, the same products), so a
            // layer of opacity 0, and everything under a fully covering layer (the base
            // too), is not read. With parallax the taps are moved by its march (below).
            @if(!TERRAIN_PARALLAX) let taps = terrain_taps(fp.uv);
            @if(TERRAIN_PARALLAX) var taps = terrain_taps(fp.uv);
            let n = min(counts.x, 6u);
            let flags = standard.flags;
            let tinted = tint * standard.base_color.rgb;
            var raw = array<vec4<f32>, 7>(vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0));
            var w = array<f32, 7>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            var remaining = 1.0;
            for (var i = i32(n) - 1; i >= 0; i -= 1) {
                if remaining == 0.0 {
                    break;
                }
                let k = u32(i);
                let o = saturate(opacity[k]);
                if o == 0.0 {
                    continue;
                }
                raw[k + 1u] = layer_diffuse_antitiled(k, in.instance_index, taps, fp);
                w[k + 1u] = o * remaining;
                remaining *= 1.0 - o;
            }
            w[0] = remaining;
            if w[0] != 0.0 {
                raw[0] = terrain_base_diffuse(in.instance_index, flags, taps, fp);
            }
            // Final weights: ordered shares, or depth competition using heights from
            // those same raw texels (one global coarsest-mip reference per contributor).
            // Exact zeros skip; tiny shares count [design, #2551].
            var f = w;
            @if(TERRAIN_HEIGHT_BLEND) {
                // Anti-tiling always uses the offset-independent global reference, even
                // when source=local: a local reference would need the same offset taps.
                let anti_params = height_params(in.instance_index);
                var height = array<f32, 7>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                if w[0] != 0.0 && terrain_base_textured(flags) {
                    height[0] = terrain_height(raw[0].rgb, base_reference(in.instance_index, vec2(0.5), vec2(0.0), vec2(0.0), 0.0), anti_params.y);
                }
                for (var k = 0u; k < n; k += 1u) {
                    if w[k + 1u] != 0.0 {
                        height[k + 1u] = terrain_height(raw[k + 1u].rgb, layer_reference(k, in.instance_index, vec2(0.5), vec2(0.0), vec2(0.0), 0.0), anti_params.y);
                    }
                }
                f = terrain_height_weights(w, height, anti_params.x);
                @if(NVF_SURFACE_WEATHER && !SURFACE_BAKE) if globals.weather_params.y > 0.0 {
                    for (var j = 0u; j <= n; j += 1u) {
                        weather_colour_depth -= f[j] * height[j];
                    }
                }
                @if(NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                    for (var j = 0u; j <= n; j += 1u) {
                        terrain_relief_h += f[j] * height[j];
                    }
                }
            }
            @if(!TERRAIN_HEIGHT_BLEND && NVF_PHYSICAL_PBR && !SURFACE_BAKE) {
                let t_luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
                if f[0] != 0.0 && terrain_base_textured(flags) {
                    let ref_l = terrain_base_coarsest_luma(in.instance_index);
                    terrain_relief_h += f[0] * clamp((dot(raw[0].rgb, t_luma_w) - ref_l) / max(ref_l, 0.06), -0.35, 0.35);
                }
                for (var k = 0u; k < n; k += 1u) {
                    if f[k + 1u] != 0.0 {
                        let ref_l = terrain_layer_coarsest_luma(k, in.instance_index);
                        terrain_relief_h += f[k + 1u] * clamp((dot(raw[k + 1u].rgb, t_luma_w) - ref_l) / max(ref_l, 0.06), -0.35, 0.35);
                    }
                }
            }
            // #7343: parallax over the frozen taps. The march reads the plain taps with the
            // weights `f` (the drawn blend's); then every tap moves along its own turned frame,
            // the diffuses that contribute are read again at the moved taps (only when the march
            // moved them), and the normal maps below and the self-shadow read there too. The
            // weights stay the plain place's, as on the plain path [design]. The footprint is
            // the drawn reads' own (log2 of coordinate units per pixel, the mip bias in it).
            // Under the plain march's own defs (VERTEX_UVS_A too, as the self-shadow's taps,
            // weights and footprint are declared under it). Weather and self-shadow
            // both use the moved taps when enabled.
            @if(TERRAIN_PARALLAX && VERTEX_UVS_A && VERTEX_TANGENTS) {
                let anti_footprint = 0.5 * log2(max(max(dot(fp.dx, fp.dx), dot(fp.dy, fp.dy)), 1e-12));
                let anti_shift = parallax_shift_taps(in.instance_index, taps, in.world_position, tbn, f, n, anti_footprint);
                if any(anti_shift != vec2(0.0)) {
                    for (var j = 0u; j < taps.count; j += 1u) {
                        taps.taps[j].uv += taps.taps[j].rotation * anti_shift;
                    }
                    if f[0] != 0.0 {
                        raw[0] = terrain_base_diffuse(in.instance_index, flags, taps, fp);
                    }
                    for (var k = 0u; k < n; k += 1u) {
                        if f[k + 1u] != 0.0 {
                            raw[k + 1u] = layer_diffuse_antitiled(k, in.instance_index, taps, fp);
                        }
                    }
                }
                @if(NVF_PHYSICAL_PBR || (NVF_SURFACE_WEATHER && !SURFACE_BAKE)) {
                    pom_shadow_taps = taps;
                    pom_shadow_w = f;
                    pom_shadow_footprint = anti_footprint;
                }
            }
            // Colour and normal with the same weights; a normal map read only where its
            // texture contributes. Layer normals in the frame the ordinary path uses.
            var colour_sum = vec3(0.0);
            var normal_sum = vec3(0.0);
            if f[0] != 0.0 {
                colour_sum += f[0] * raw[0].rgb * tinted;
                var base_n = plain;
                @if(VERTEX_TANGENTS && STANDARD_MATERIAL_NORMAL_MAP) {
                    base_n = terrain_world_normal(tbn, terrain_base_normal(in.instance_index, flags, taps, fp), terrain_back_face(pbr_input, is_front));
                }
                normal_sum += f[0] * base_n;
            }
            for (var k = 0u; k < n; k += 1u) {
                if f[k + 1u] != 0.0 {
                    colour_sum += f[k + 1u] * raw[k + 1u].rgb * tinted;
                    var layer_n = plain;
                    @if(VERTEX_TANGENTS) if (counts.y & (1u << k)) != 0u {
                        layer_n = terrain_world_normal(tbn, layer_normal_antitiled(k, in.instance_index, taps, fp, layer_two_component(counts.y, k), terrain_flip_y(flags)), false);
                    }
                    normal_sum += f[k + 1u] * layer_n;
                }
            }
            let n_pre = pbr_input.N;
            pbr_input.material.base_color = vec4(colour_sum, 1.0);
            pbr_input.N = select(plain, normalize(normal_sum), dot(normal_sum, normal_sum) > 1e-12);
            pbr_input = terrain_pbr_occlusion(pbr_input, n_pre);
        }
    }
    // [design] Surface bake of a folded base (terrain_surface.rs): its unlit colour.
    @if(SURFACE_BAKE) return surface_bake(pbr_input.material.base_color.rgb);
    @if(!SURFACE_BAKE) {
    if counts.z != 0u {
        let s = scorch(in.instance_index, in.world_position.xyz);
        pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * mix(1.0, SCORCHED, s), 1.0);
    }
    pbr_input.material.base_color.a = 1.0;
    @if(NVF_PHYSICAL_PBR) {
        // Phase M1: live normal-map relief boost + near-field pebble micro-detail + per-texel
        // roughness (0.58-0.96) and crevice diffuse/specular occlusion feeding `nvf_micro_shadow`.
        @if(NVF_SKYLIGHTING) let t_relief = nvf_normal_relief_strength();
        @if(!NVF_SKYLIGHTING) let t_relief = 1.25;
        @if(NVF_SKYLIGHTING) let t_cav_str = nvf_cavity_strength();
        @if(!NVF_SKYLIGHTING) let t_cav_str = 1.0;
        let t_gn_len2 = dot(pbr_input.world_normal, pbr_input.world_normal);
        let t_gn = select(pbr_input.N, pbr_input.world_normal * inverseSqrt(max(t_gn_len2, 1e-12)), t_gn_len2 > 1e-12);
        let t_ndg = dot(pbr_input.N, t_gn);
        if t_ndg > 0.05 && t_relief > 1.001 {
            let t_dev = pbr_input.N - t_gn * t_ndg;
            pbr_input.N = normalize(t_gn * max(t_ndg, 0.10) + t_dev * t_relief);
        }
        let tm = terrain_macro_apply(
            in.world_position.xyz,
            view.world_position.xyz,
            pbr_input.material.base_color.rgb,
            pbr_input.N,
            pbr_input.material.perceptual_roughness,
        );
        pbr_input.material.base_color = vec4(tm.albedo, 1.0);
        pbr_input.N = tm.normal;
        let t_tilt = saturate(1.0 - dot(pbr_input.N, t_gn));
        let t_crevice_h = saturate(-terrain_relief_h * 2.2);
        let t_ridge_h = saturate(terrain_relief_h * 2.2);
        let t_cav_raw = clamp(1.0 - t_crevice_h * 0.42 - saturate(t_tilt * 1.8) * 0.30, 0.40, 1.0) * tm.cavity;
        let t_cav_eff = select(mix(1.0, t_cav_raw, t_cav_str), pow(max(t_cav_raw, 1e-4), t_cav_str), t_cav_str > 1.0);
        pbr_input.diffuse_occlusion *= mix(0.55, 1.0, t_cav_eff);
        pbr_input.specular_occlusion *= mix(0.35, 1.0, t_cav_eff);
        var ridge_polish = 0.10;
        @if(NVF_SKYLIGHTING) if nvf_fidelity_stage() >= 3.0 {
            // Dry ridges should not glint solely because the source texel is bright.
            ridge_polish *= 0.28;
            // Local height contrast uses the already filtered relief signal.
            // Fade with the source relief rather than adding screen-space noise.
            let relief = clamp(t_ridge_h - t_crevice_h, -1.0, 1.0);
            pbr_input.material.base_color = vec4(tm.albedo * (1.0 + 0.12 * relief), 1.0);
        }
        pbr_input.material.perceptual_roughness = clamp(
            tm.roughness + 0.12 * (1.0 - t_cav_eff) - ridge_polish * t_ridge_h * min(t_cav_str, 1.2),
            0.58,
            0.96,
        );
    }

    // Kaplanyan & Hill (2016) Specular AA on desert terrain under Physical lighting so
    // normal-mapped rocky slopes do not glint like wet stone at low grazing sun angles.
    @if(NVF_PHYSICAL_PBR) {
        let t_dndx = dpdx(pbr_input.N);
        let t_dndy = dpdy(pbr_input.N);
        let t_n_var = dot(t_dndx, t_dndx) + dot(t_dndy, t_dndy);
        let t_r = pbr_input.material.perceptual_roughness;
        let t_a = t_r * t_r;
        let t_af = sqrt(clamp(t_a * t_a + clamp(0.25 * t_n_var, 0.0, 0.18), 0.002, 1.0));
        pbr_input.material.perceptual_roughness = clamp(sqrt(t_af), t_r, 0.99);
    }

    @if(TERRAIN_PARALLAX && NVF_PHYSICAL_PBR && VERTEX_UVS_A && VERTEX_TANGENTS) {
        pbr_input.directional_shadow_factor *= parallax_self_shadow(in.instance_index, pom_shadow_taps, in.world_position, calculate_tbn_mikktspace(in.world_normal, in.world_tangent), pom_shadow_w, min(counts.x, 6u), pom_shadow_footprint);
    }
    var out: FragmentOutput;
    @if(NVF_SURFACE_WEATHER && !SURFACE_BAKE) if globals.surface_weather != 0u {
        var relief = vec2(0.0);
        // [design] Reuse the final displaced taps, including anti-tiling rotations.
        // Unit scales measure depth independently of the parallax distance slider.
        @if(TERRAIN_PARALLAX && VERTEX_UVS_A && VERTEX_TANGENTS) if globals.weather_params.w > 0.0 && globals.weather_params.x > 0.0
            && distance(view.world_position, pbr_input.world_position.xyz) < 1950.0
            && all(abs((pbr_input.world_position.xz - globals.weather_grid.xy) * globals.weather_grid.z - 7.5) < vec2(7.5)) {
            var mapped: array<f32, 7>;
            var coverage = 0.0;
            let layer_count = min(counts.x, 6u);
            for (var i = 0u; i <= layer_count; i += 1u) {
                let slot = (i + 6u) % 7u; // Base is slot 6, layers are slots 0..5.
                if (counts.y & (1u << (8u + slot))) != 0u {
                    mapped[slot] = 1.0;
                    coverage += pom_shadow_w[i];
                }
            }
            if coverage > 0.0 {
                let depth = parallax_depth_at_taps(in.instance_index, pom_shadow_taps, vec2(0.0),
                    pom_shadow_w, layer_count, mapped, pom_shadow_footprint);
                relief = vec2(depth - 0.5 * coverage, coverage);
            }
        }
        pbr_input = wet_ground(pbr_input, pbr_input.specular_occlusion, relief, weather_colour_depth);
    }
    out.color = apply_pbr_lighting(pbr_input);
    // Bevy's ambient specular out again in display-value mode, as in nif_material.wesl
    // (the game's ambient light is a flat colour; highlights come from lights).
    @if(!NVF_PHYSICAL_PBR) {
        let m = pbr_input.material;
        let F0 = calculate_F0(m.base_color.rgb, m.metallic, m.reflectance);
        let NdotV = max(dot(pbr_input.N, pbr_input.V), 0.0001);
        let spec = EnvBRDFApprox(F0, F_AB(m.perceptual_roughness, NdotV));
        let spec_occlusion = saturate(dot(F0, vec3(50.0 * 0.33)));
        var ambient_spec = spec * spec_occlusion * lights.ambient_color.rgb * pbr_input.diffuse_occlusion;
        if lights.ambient_color.a < 0.0 {
            ambient_spec *= pow(max(lights.ambient_color.rgb * view.exposure, vec3(1e-6)), vec3(1.2));
        }
        out.color = vec4(max(out.color.rgb - view.exposure * ambient_spec, vec3(0.0)), out.color.a);
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    @if(NVF_SURFACE_BUFFER) {
        out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        out.nvf_surface_1 = nvf_surface_1_with_flags(vec3<f32>(0.0), FLAG_VALID | FLAG_TERRAIN);
        out.nvf_surface_2 = nvf_surface_2(pbr_input.material.base_color.rgb, 0.0);
    }
    return out;
    }
}
