// The thin surface buffer's encoding (#6151, slice S2; nvforever surface_buffer.rs,
// docs/design/graphics-enhanced.md §3.28) [design]: NVForever's own, not a fact about the
// original. Written by the NIF main pass (nif_material.wesl), read by nvforever's passes
// (surface_buffer_view.wesl, surface_buffer_count.wesl, and the reflection pass of a later
// slice). Since #8634 slice a every opaque material of the main opaque pass writes it too
// (the general writer: the normal, roughness and the bounce light's kind, mark 0, W 0). Every
// target is cleared to 0 each frame, and 0 means "no data" in each.
//
// Target 0, `nvf_surface_0` (Rgb10a2Unorm):
// - r, g: the world-space normal the forward shading lit with (pbr_input.N), octahedral
//   (Cigolle et al. 2014, "A Survey of Efficient Representations for Independent Unit
//   Vectors", JCGT 3(2)), each axis from [-1, 1] to [0, 1]: 10 + 10 bits.
// - b: the perceptual roughness the forward shading used (0 to 1): 10 bits.
// - a: the mark (2 bits, k / 3): which cube the forward shading reflected there. 0 no cube
//   (the normal and roughness hold where target 1's kind is above 0); [`MARK_VIEW_CUBE`] the view's
//   reflection cube alone; [`MARK_PROBES`] Bevy's light-probe lookup with room probes in the
//   view (the view's cube, or a room probe whose box holds the fragment blended over it); 3 is
//   kept for a later writer (the sky's diffuse cube along the reflection, which Physical
//   lighting's pairing gives the materials that are not authored).
//
// Target 1, `nvf_surface_1` (Rgba8Unorm):
// - r, g, b: the square root of W, the factor the forward shading multiplied the cube's
//   radiance by on its way into the picture (before the view's exposure): its split-sum
//   weight, the fragment's specular occlusion (the authored mark, the ORM's occlusion, the
//   mesh's share), the screen-space ambient occlusion's factor on the cube's light where that
//   row is on (the lighting's own, nif_material.wesl `nvf_surface_cube_ao`) and the fog's share
//   (`nvf_surface_fog_share`). The square root gives a
//   dielectric's F0 = 0.04 about 51 steps instead of 10. Squared back, W. Zero on non-reflective
//   surfaces (`MARK_NONE`).
// - a: 8-bit material flags (`flags / 255.0`):
//   bit 0 (`FLAG_VALID`): pixel has valid opaque G-buffer data (sky / unwritten = 0)
//   bit 1 (`FLAG_SKIN`): skin / subsurface scattering
//   bit 2 (`FLAG_HAIR`): hair
//   bit 3 (`FLAG_EYE`): eye
//   bit 4 (`FLAG_FOLIAGE`): grass / tree bark / leaves / foliage
//   bit 5 (`FLAG_EMISSIVE`): unlit or non-zero emissive
//   bit 6 (`FLAG_FIRST_PERSON`): first-person arms / weapon
//   bit 7 (`FLAG_TERRAIN`): terrain / landscape
//   (`nvf_surface_bounce` derives the #8634 2-bit bounce kind from these flags: `!FLAG_VALID`
//   or `FLAG_FIRST_PERSON | FLAG_EMISSIVE` -> `KIND_NONE`, `FLAG_FOLIAGE` -> `KIND_FOLIAGE`,
//   else `KIND_SOLID`.)
//
// Target 2, `nvf_surface_2` (Rgba8Unorm):
// - r, g, b: approximate sRGB base/diffuse albedo (`pow(saturate(linear), 1 / 2.2)`).
// - a: metallic (`saturate(metallic)`).

const MARK_NONE: u32 = 0u;
const MARK_VIEW_CUBE: u32 = 1u;
const MARK_PROBES: u32 = 2u;
const MARK_SKY_CUBE: u32 = 3u;

const FLAG_VALID: u32 = 1u;
const FLAG_SKIN: u32 = 2u;
const FLAG_HAIR: u32 = 4u;
const FLAG_EYE: u32 = 8u;
const FLAG_FOLIAGE: u32 = 16u;
const FLAG_EMISSIVE: u32 = 32u;
const FLAG_FIRST_PERSON: u32 = 64u;
const FLAG_TERRAIN: u32 = 128u;

const KIND_NONE: u32 = 0u;
const KIND_FOLIAGE: u32 = 1u;
const KIND_SOLID: u32 = 3u;

// The sign of each axis, 1 for 0.
fn nvf_surface_sign(v: vec2<f32>) -> vec2<f32> {
    return select(vec2(-1.0), vec2(1.0), v >= vec2(0.0));
}

// A unit vector to [0, 1]^2.
fn nvf_surface_encode_normal(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-6);
    let folded = select((1.0 - abs(p.yx)) * nvf_surface_sign(p), p, n.z >= 0.0);
    return saturate(folded * 0.5 + 0.5);
}

// [0, 1]^2 back to a unit vector.
fn nvf_surface_decode_normal(e: vec2<f32>) -> vec3<f32> {
    let f = e * 2.0 - 1.0;
    let z = 1.0 - abs(f.x) - abs(f.y);
    let t = saturate(-z);
    return normalize(vec3(f - t * nvf_surface_sign(f), z));
}

// Linear base/diffuse albedo [0, 1] -> approximate sRGB [0, 1] for 8-bit unorm storage.
fn nvf_surface_encode_albedo(albedo: vec3<f32>) -> vec3<f32> {
    let a = saturate(albedo);
    return select(vec3(0.0), pow(a, vec3(1.0 / 2.2)), a > vec3(0.0));
}

// Approximate sRGB [0, 1] -> linear base/diffuse albedo [0, 1].
fn nvf_surface_decode_albedo(e: vec3<f32>) -> vec3<f32> {
    let a = saturate(e);
    return select(vec3(0.0), pow(a, vec3(2.2)), a > vec3(0.0));
}

// 8-bit material flags <-> [0, 1] unorm.
fn nvf_surface_encode_flags(flags: u32) -> f32 {
    return f32(flags & 0xFFu) / 255.0;
}

fn nvf_surface_decode_flags(t1: vec4<f32>) -> u32 {
    return u32(round(saturate(t1.a) * 255.0));
}

// Whether a pixel has valid opaque G-buffer data (either FLAG_VALID or a reflection mark).
fn nvf_surface_has_data(t0: vec4<f32>, t1: vec4<f32>) -> bool {
    return (nvf_surface_decode_flags(t1) & FLAG_VALID) != 0u || nvf_surface_mark(t0) != MARK_NONE;
}

// Target 0's value.
fn nvf_surface_0(n: vec3<f32>, perceptual_roughness: f32, mark: u32) -> vec4<f32> {
    return vec4(nvf_surface_encode_normal(n), saturate(perceptual_roughness), f32(min(mark, 3u)) / 3.0);
}

// Target 1's value for a weight W (with flags = 0; kept for legacy callers).
fn nvf_surface_1(w: vec3<f32>) -> vec4<f32> {
    return vec4(sqrt(saturate(w)), 0.0);
}

// Target 1's value for a weight W and 8-bit material flags.
fn nvf_surface_1_with_flags(w: vec3<f32>, flags: u32) -> vec4<f32> {
    return vec4(sqrt(saturate(w)), nvf_surface_encode_flags(flags));
}

// Target 2's value: approximate sRGB base/diffuse albedo in RGB and metallic in A.
fn nvf_surface_2(albedo_linear: vec3<f32>, metallic: f32) -> vec4<f32> {
    return vec4(nvf_surface_encode_albedo(albedo_linear), saturate(metallic));
}

// The mark of target 0's value.
fn nvf_surface_mark(t0: vec4<f32>) -> u32 {
    return u32(round(saturate(t0.a) * 3.0));
}

// The bounce light's kind derived from target 1's 8-bit material flags.
fn nvf_surface_bounce(t1: vec4<f32>) -> u32 {
    let flags = nvf_surface_decode_flags(t1);
    if (flags & FLAG_VALID) == 0u || (flags & (FLAG_FIRST_PERSON | FLAG_EMISSIVE)) != 0u {
        return KIND_NONE;
    }
    if (flags & FLAG_FOLIAGE) != 0u {
        return KIND_FOLIAGE;
    }
    return KIND_SOLID;
}

// W of target 1's value.
fn nvf_surface_weight(t1: vec4<f32>) -> vec3<f32> {
    return t1.rgb * t1.rgb;
}

// Linear base/diffuse albedo of target 2's value.
fn nvf_surface_albedo(t2: vec4<f32>) -> vec3<f32> {
    return nvf_surface_decode_albedo(t2.rgb);
}

// Metallic of target 2's value.
fn nvf_surface_metallic(t2: vec4<f32>) -> f32 {
    return saturate(t2.a);
}

// The fog's share of W (the writer, nif_material.wesl) [design: approximate]: the
// post-lighting step F run on white less on black, per channel, held to [0, 1] as W is
// stored: the secant of F from black to white. Exact where F is affine in the colour: indoors
// (a linear mix) and with the fog off (1). Outdoors it is not affine (the game's fog mixes in
// display values, nvforever fog.rs; the aerial perspective adds a term that depends on the
// luminance), and the secant is an approximation of the share of a reflection's change that gets
// worse with the fog's amount (close in light fog; not measured in a run, see the design
// note's limit). A slope at the pixel's own colour was tried and rejected: the reader adds a large
// change (hit less the cube's term), over which the tangent misstates the share on dark glossy
// surfaces, and its value would follow the albedo texture and the TAA jitter, where the secant
// is one value a pixel. The developer views hooked into F's end draw a value independent of
// the colour, so the share is 0 there. CPU mirror: nvforever surface_buffer/reflect.rs
// `fog_share`.
fn nvf_surface_fog_share(f_white: vec3<f32>, f_black: vec3<f32>) -> vec3<f32> {
    return saturate(f_white - f_black);
}
