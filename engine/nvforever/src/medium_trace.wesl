// The volumetric medium's trace pass (medium.rs; #3032, stage 1). Two entries:
// `medium_trace_refined` (the reference mode) casts one ray through the centre of every texel of the
// far buffer; `medium_trace_tiles_refined` (the default) one ray per 2x2 tile of the half-size buffer
// (the tile side, 1 or 2, is `tiles.z`; the buffer's size the CPU's choice), through the corner
// the cast pattern picks this frame, into the trace target of one texel per tile,
// which medium_resolve.wesl rebuilds the buffer from. Both cast with the view's unjittered
// projection after the depth prepass and before the main pass, through the cloud source's march
// (volumetric_clouds_march.wesl `vc_trace_refined`). It writes the gathered light and transmittance
// (target 0, Rgba16Float: rgb the premultiplied colour, a the transmittance) and the
// transmittance-weighted distance (target 1, R32Float; -1 when the ray met nothing). Sky only
// in this stage: the ray is not cut by the scene's depth.
// An engineering choice for the enhanced look, not the original game's.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import nvforever::volumetric_clouds_march::{CloudVolume, MediumRay, MediumSample, vc_trace_refined, vc_view_sample, vc_view_code, vc_dither};
@if(NVF_AERIAL_LUT)
import nvforever::cloud_archetype_march::{ArchAir, nvf_archetype_active, nvf_archetype_air_haze, nvf_archetype_deck_fog, nvf_archetype_over_haze, nvf_trace_archetype_clouds};

// medium.rs MediumTraceUniform: the same fields in the same order.
struct MediumTrace {
    // The camera's rotation times the inverse of its unjittered projection: clip space to a
    // direction in world axes from the camera (no translation, so no precision is lost far
    // from the world's origin).
    world_from_clip: mat4x4<f32>,
    // xyz: the camera's position (Bevy world), w: the cast ray's spread (medium.rs `ray_spread`:
    // the width per unit of distance one cast ray answers for, the buffer's texel times the tile
    // side), handed to the source in `MediumRay`.
    origin: vec4<f32>,
    // x, y: the buffer's size in texels; z: the frame number modulo 64 (the dither's turn);
    // w: the far end of the medium's stretch of each ray (world units).
    grid: vec4<f32>,
    // The default mode's cast pattern: x the phase; y the start offsets (0 turning, 1 fixed,
    // 2 blue, 3 centre: NVF_PLAY_DEBUG_MEDIUM_OFFSETS); z the tile side (1, 2 or 3:
    // NVF_PLAY_DEBUG_MEDIUM_TILE); w is the water plane's height above a mirror eye, zero for the main view.
    tiles: vec4<f32>,
}

@group(0) @binding(0) var<uniform> medium: MediumTrace;
@group(0) @binding(1) var<uniform> volume: CloudVolume;
// The cloud source's generated noise (#3032 stage 2b, cloud_noise.rs): the base scalar, a
// repeating linear sampler, the erosion bands; read with explicit levels.
@group(0) @binding(2) var noise_base: texture_3d<f32>;
@group(0) @binding(3) var noise_sampler: sampler;
@group(0) @binding(4) var noise_erosion: texture_3d<f32>;

@if(NVF_AERIAL_LUT)
struct NvfCloudAerial {
    world_from_clip: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
    weather_fog: vec4<f32>,
    weather_range: vec4<f32>,
    mist: vec4<f32>,
    preset: vec4<f32>,
    // The air's description (physical_aerial.rs `PhysicalAerialUniform`, #6469): rgb the clouds'
    // haze colour, w the sunbeams' g; the aerial table's Mie terms (not read here); the sunbeams'
    // extinction per unit, scale height, optical depth cap and phase cap; their light (w 1) or
    // the clouds' sun colour (w 0). Handed to the march as `ArchAir`. The aerial table's far air
    // floor switch (not read here).
    air_haze: vec4<f32>,
    air_mie: vec4<f32>,
    air_beam: vec4<f32>,
    air_sun: vec4<f32>,
    air_floor: vec4<f32>,
}
@if(NVF_AERIAL_LUT)
@group(1) @binding(0) var<uniform> nvf_aerial: NvfCloudAerial;
@if(NVF_AERIAL_LUT)
@group(1) @binding(1) var nvf_aerial_lut: texture_3d<f32>;
@if(NVF_AERIAL_LUT)
@group(1) @binding(2) var nvf_aerial_sampler: sampler;

// The clouds' own air from the air's description (physical_aerial.rs `PhysicalAerialUniform`,
// #6469): the haze colour and the sunbeams' terms, for the archetype march and the mirror.
@if(NVF_AERIAL_LUT)
fn medium_arch_air() -> ArchAir {
    return ArchAir(nvf_aerial.air_haze, nvf_aerial.air_beam, nvf_aerial.air_sun);
}

struct TraceOutput {
    @location(0) light: vec4<f32>,
    @location(1) hit_distance: f32,
}

// A transmittance from this up stores as one in a half float (1 - 2^-12 rounds to 1).
const F16_ONE_FROM: f32 = 0.99975586;

// A ray's outputs, an empty one canonical where it is written: a transmittance that will store
// as one is written as (0, 0, 0, 1) with the empty distance, so no light stays in a texel that
// hides nothing and bilinear filtering cannot carry it to a neighbour.
fn medium_output(s: MediumSample) -> TraceOutput {
    var out: TraceOutput;
    if s.transmittance >= F16_ONE_FROM {
        out.light = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        out.hit_distance = -1.0;
    } else {
        out.light = vec4<f32>(s.colour, s.transmittance);
        out.hit_distance = s.hit_distance;
    }
    return out;
}

// The unit view ray through the buffer's pixel position `frag` (texel centres at .5).
fn medium_ray_dir(frag: vec2<f32>) -> vec3<f32> {
    let uv = frag / max(medium.grid.xy, vec2<f32>(1.0));
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let p = medium.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(p.xyz / p.w);
}

// The corner (0..side-1 in x and y) of tile `tile` of a buffer of `size` texels cast at `phase`,
// tiles of `side` x `side` (1, 2 or 3) (medium.rs `corner`; medium_resolve.wesl has the same text):
// at side 2 the corners in the order (0,0), (1,0), (1,1), (0,1), the index the phase plus one on
// every other tile in a checkerboard (Bauer 2019, slides 53-54); a tile the buffer's edge cuts
// cycles through the corners it has; at side 1 the one texel.
fn medium_corner(tile: vec2<u32>, size: vec2<u32>, phase: u32, side: u32) -> vec2<u32> {
    let w = clamp(size.x - min(side * tile.x, size.x), 1u, side);
    let h = clamp(size.y - min(side * tile.y, size.y), 1u, side);
    if side == 3u {
        // Orthogonal neighbours keep a full tile's separation along their common axis.
        // The nine phases visit different rows and columns within each three-phase group.
        if w == 3u && h == 3u {
            let p = phase % 9u;
            let col = p % 3u;
            return vec2<u32>((col + tile.y) % 3u, (p / 3u + col + tile.x) % 3u);
        }
        // At the right/bottom boundary cycle over precisely the texels that exist.
        let p = phase % (w * h);
        let col = p % w;
        return vec2<u32>((col + tile.y) % w, (p / w + col + tile.x) % h);
    }
    let k = (phase + ((tile.x + tile.y) & 1u)) & 3u;
    let odd = k & 1u;
    let row = k >> 1u;
    // A full 2x2 tile traverses its second row in reverse. On an edge,
    // alternate along the remaining axis. A 1x1 tile has neither axis.
    let x = select(0u, select(odd, odd ^ row, h == 2u), w == 2u);
    let y = select(0u, select(odd, row, w == 2u), h == 2u);
    return vec2<u32>(x, y);
}

// The march's start offset for a ray of the default mode, 0..1: the R2 low-discrepancy
// sequence over the texel (Roberts, "The Unreasonable Effectiveness of Quasirandom
// Sequences", 2018: the plastic number's additive recurrence), turned by the golden ratio at
// each of the texel's casts in a full tile (every 9 phases at side 3, 4 at side 2, 1 at side 1;
// a clipped edge tile can cast the same texel more than once in that sweep),
// so the history averages different offsets.
// Debug aid NVF_PLAY_DEBUG_MEDIUM_OFFSETS (medium.rs `ray_offset`, the same arithmetic): `fixed`
// keeps the R2 offset of each texel for every cast (no temporal grain, a fixed spatial one);
// `blue` takes interleaved gradient noise of the texel (Jimenez, "Next Generation Post
// Processing in Call of Duty: Advanced Warfare", SIGGRAPH 2014: neighbours' offsets well
// spread) turned by the golden ratio at each cast; `centre` starts every ray at 0.5, the same
// for every texel and cast (#3032 B1b: no offset pattern at all, so what is left of a pattern
// is not the offsets').
fn medium_offset(texel: vec2<u32>, phase: u32, mode: u32, cycle: u32) -> f32 {
    if mode == 3u {
        return 0.5;
    }
    let p = vec2<f32>(texel);
    let turn = 0.6180339887 * f32((phase / max(cycle, 1u)) % 64u);
    if mode == 2u {
        return fract(fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715)))) + turn);
    }
    let spatial = fract(0.5 + p.x * 0.7548776662 + p.y * 0.5698402910);
    if mode == 1u {
        return spatial;
    }
    return fract(spatial + turn);
}

// LAB deckfog [design]: how deep the low air under the clouds is, in world units up, as a share of
// the weather's fog range (its far less its near). The weather's fog stands for that low air: a
// ray climbing out of it takes the fog of the stretch it spends inside, the depth over the ray's
// rise, and none of the rest of its way up (the sky dome takes no distance fog at all and meets
// the fog colour only at its horizon). The stretch is read on the weather's own curve (from the
// fog's near, to its power), as land at that distance takes it. For a fog of 1,000..55,000 at
// power 0.55: a layer 2,700 units deep, so the deck takes about 0.23 of the fog at 35 degrees up,
// 0.30 at 22, 0.40 at 14, 0.72 at 5 and all of it near the horizon, where land at the deck's
// distance takes all of it from about 28 degrees down. Until 2026-12-13 the depth was 0.25 of the
// range (13,500 units, half the way up to such a deck) plus the fog's near: with a power under 1
// the curve gives most of the fog over the first part of the range, so even at deckfog 1 the deck
// took 0.64 of the fog at 35 degrees and 0.82 at 22 (0.90 and all of it at its own distance).
const DECK_FOG_DEPTH: f32 = 0.05;
// LAB overhaze [design]: elevation sine range over which high clouds fade into the low-air path
// length (DECK_FOG_DEPTH). At or below OVER_HAZE_LO (0.22, ~12.7 degrees) the old path runs
// untouched so horizon clouds stay bit-identical; full relief from OVER_HAZE_HI (0.55, ~33.4
// degrees) up to zenith.
const OVER_HAZE_LO: f32 = 0.22;
const OVER_HAZE_HI: f32 = 0.55;

// `deck_fog` (LAB deckfog, 0..1; 0 for anything but the archetype clouds) and `over_haze`
// (LAB overhaze, 0..1; 0 off or non-archetype): how far the clouds' aerial perspective is read at
// the distance the ray spends in the low air (DECK_FOG_DEPTH) instead of at the clouds' own
// distance. `deck_fog` applies across the sky for the overcast/storm share; `over_haze` fades in
// above OVER_HAZE_LO (dir.y = 0.22) to full at OVER_HAZE_HI (0.55), taking `max` with `deck_fog`
// so the two never stack. With `over_haze` 0 (or `dir.y <= 0.22`) the old float operations run
// untouched. Far land keeps its fog: the terrain's aerial perspective (the same LUT, pbr
// `apply_fog`) is not touched.
@if(NVF_AERIAL_LUT)
fn medium_apply_aerial(s: MediumSample, uv: vec2<f32>, view: u32, is_mirror: bool, dir: vec3<f32>, deck_fog: f32, over_haze: f32) -> MediumSample {
    if view != 0u || s.hit_distance <= 0.0 || s.transmittance >= F16_ONE_FROM || nvf_aerial.weather_range.w < 0.5 {
        return s;
    }
    if is_mirror {
        // Mirror rays do not share the main camera's frustum aerial LUT; blend distant reflected
        // clouds smoothly into the clouds' haze colour (the air's description) instead.
        let far_t = smoothstep(100000.0, 440000.0, s.hit_distance) * 0.45;
        let haze_col = nvf_archetype_air_haze(medium_arch_air(), nvf_aerial.preset.xy) * (1.0 - s.transmittance);
        return MediumSample(mix(s.colour, haze_col, far_t), s.transmittance, s.hit_distance);
    }
    let d_max: f32 = max(nvf_aerial.params.x, 1.0);
    var d_air: f32 = s.hit_distance;
    var over_w: f32 = 0.0;
    if over_haze > 0.0 && dir.y > OVER_HAZE_LO {
        over_w = over_haze * smoothstep(OVER_HAZE_LO, OVER_HAZE_HI, dir.y);
    }
    let has_deck: bool = deck_fog > 0.0 && dir.y > 0.0;
    if has_deck || over_w > 0.0 {
        let fog_near: f32 = max(nvf_aerial.weather_fog.w, 0.0);
        let fog_far: f32 = max(nvf_aerial.weather_range.x, fog_near + 1.0);
        let low_air: f32 = max(DECK_FOG_DEPTH * (fog_far - fog_near), 1.0);
        let d_low: f32 = min(s.hit_distance, low_air / max(dir.y, 0.02));
        var relief: f32 = 0.0;
        if has_deck {
            // Faded in over the lowest 0.02 of dir.y (about 1.1 degrees), where the stretch stops
            // shrinking (the max above): no step in the aerial distance at the horizon line seen from
            // high ground; a ray higher than that takes the whole weight, as before.
            relief = deck_fog * smoothstep(0.0, 0.02, dir.y);
        }
        if over_w > 0.0 {
            relief = max(relief, over_w);
        }
        d_air = mix(s.hit_distance, d_low, relief);
    }
    let w = sqrt(clamp(d_air / d_max, 0.0, 1.0));
    let lut = textureSampleLevel(nvf_aerial_lut, nvf_aerial_sampler, vec3<f32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), w), 0.0);
    let near_fade = smoothstep(0.0, 1.0 / 32.0, w);
    let air_t = mix(1.0, clamp(lut.a, 0.0, 1.0), near_fade);
    let air_l = lut.rgb * near_fade;
    return MediumSample(s.colour * air_t + air_l * (1.0 - s.transmittance), s.transmittance, s.hit_distance);
}

@fragment
fn medium_trace_refined(in: FullscreenVertexOutput) -> TraceOutput {
    let dir = medium_ray_dir(in.position.xy);
    var start = 0.0;
    if medium.tiles.w > 0.0 {
        // Only the reflected line of sight from the water surface onward is visible.
        if dir.y <= 0.0 {
            return medium_output(MediumSample(vec3<f32>(0.0), 1.0, -1.0));
        }
        start = medium.tiles.w / dir.y;
    }
    let ray = MediumRay(medium.origin.xyz, dir, start, medium.grid.w, medium.origin.w);
    var s: MediumSample;
    let view = vc_view_code(volume);
    if view == 1u || view == 2u || view == 4u {
        s = vc_view_sample(ray, view, noise_base, noise_sampler, noise_erosion, volume);
    } else {
        // The first prototype's per-pixel start offset, from the same pixel position: at the
        // render size the buffer's texel is the main pass's pixel.
        let dither = vc_dither(in.position.xy, u32(medium.grid.z), volume.flags.y > 0.5);
        var vol = volume;
        var used_arch = false;
        @if(NVF_AERIAL_LUT)
        if nvf_aerial.weather_range.w > 0.5 {
            vol.air_low.w = 0.0;
            if nvf_archetype_active() {
                let a_s = nvf_trace_archetype_clouds(ray.origin, ray.dir, dither, noise_sampler, nvf_aerial.preset.xy, medium_arch_air());
                s = MediumSample(a_s.colour, a_s.transmittance, a_s.hit_distance);
                used_arch = true;
            }
        }
        if !used_arch {
            s = vc_trace_refined(ray, dither, noise_base, noise_sampler, noise_erosion, vol);
        }
        @if(NVF_AERIAL_LUT)
        s = medium_apply_aerial(s, in.position.xy / max(medium.grid.xy, vec2<f32>(1.0)), view, medium.tiles.w > 0.0, dir, select(0.0, nvf_archetype_deck_fog(), used_arch), select(0.0, nvf_archetype_over_haze(), used_arch));
    }
    return medium_output(s);
}

@fragment
fn medium_trace_tiles_refined(in: FullscreenVertexOutput) -> TraceOutput {
    let tile = vec2<u32>(in.position.xy);
    let size = vec2<u32>(max(medium.grid.xy, vec2<f32>(1.0)));
    let phase = u32(medium.tiles.x);
    let side = clamp(u32(medium.tiles.z), 1u, 3u);
    let texel = side * tile + medium_corner(tile, size, phase, side);
    var frag = vec2<f32>(texel) + 0.5;
    // Physical lighting's archetype clouds: each cast of a texel goes through another point of
    // it (the R2 sequence over the casts, turned per texel), so the history's blend averages a
    // dense cloud's edge over the texel instead of keeping one point sample's stair step [design].
    @if(NVF_AERIAL_LUT)
    if nvf_aerial.weather_range.w > 0.5 && nvf_archetype_active() {
        let nth = f32((phase / (side * side)) % 64u) + 1.0;
        let turn = fract(52.9829189 * fract(dot(vec2<f32>(texel), vec2<f32>(0.06711056, 0.00583715))));
        frag += fract(vec2<f32>(0.7548776662, 0.5698402910) * nth + vec2<f32>(turn, turn * 1.7)) - 0.5;
    }
    let ray = MediumRay(medium.origin.xyz, medium_ray_dir(frag), 0.0, medium.grid.w, medium.origin.w);
    var s: MediumSample;
    let view = vc_view_code(volume);
    if view == 1u || view == 2u || view == 4u {
        s = vc_view_sample(ray, view, noise_base, noise_sampler, noise_erosion, volume);
    } else {
        var vol = volume;
        let tile_dither = medium_offset(texel, phase, u32(medium.tiles.y), side * side);
        var used_arch = false;
        @if(NVF_AERIAL_LUT)
        if nvf_aerial.weather_range.w > 0.5 {
            vol.air_low.w = 0.0;
            if nvf_archetype_active() {
                let a_s = nvf_trace_archetype_clouds(ray.origin, ray.dir, tile_dither, noise_sampler, nvf_aerial.preset.xy, medium_arch_air());
                s = MediumSample(a_s.colour, a_s.transmittance, a_s.hit_distance);
                used_arch = true;
            }
        }
        if !used_arch {
            s = vc_trace_refined(ray, tile_dither, noise_base, noise_sampler, noise_erosion, vol);
        }
        @if(NVF_AERIAL_LUT)
        s = medium_apply_aerial(s, frag / max(medium.grid.xy, vec2<f32>(1.0)), view, false, ray.dir, select(0.0, nvf_archetype_deck_fog(), used_arch), select(0.0, nvf_archetype_over_haze(), used_arch));
    }
    return medium_output(s);
}
