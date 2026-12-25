enable wgpu_ray_query;

// The solver's bounce light around a point (nvf-rtgi gather.rs `probe`), over the words of tables.rs. Entry points:
// `solve` writes a point's moments and counts, `solve_texture` its four texels of the volume's texture, `replay` what
// each single ray met and brought, all of them `gather`; `reach` a point's hits and backs alone (gather.rs `counted`),
// with the same rays and surfaces and nothing lit; `meetings` the solver's triangle test of point i against primitive i.
//
// Of surfaces in one place the rounding of the structure's distances picks one, and that of the solver's another.
// The triangles near a point (tables.rs `Points`, its packed lists) and all that is about the structure's nearest one
// are decided by the solver's own test, in its own numbers (`meet`), and their alpha by its own weights.
//
// A workgroup is a point: each of its invocations traces every 64th ray, then the first one sums them, always in the
// same order, and writes the point whole.
//
// No value is ever infinite or not a number: tables.rs and live.rs refuse what could make the products and sums here
// overflow, and the guards are at `power` (no pow of 0 or less), `display_linear` (the same), `shading` (a normal that
// vanishes), `lamp_light` (a lamp at the place itself) and the shadow segment's length. The physical source
// (`p.physical`) has no power and no clip: its light is an albedo of at most 2^80 times lamps and directionals of at
// most 1e6 display together (a decoded colour is no more than its display value), x 1.1 x 2.45 at most, below 5e30.
// The window's sun (`p.window`) adds the directionals' display light to the lamps': the same 1e6 bound holds for all
// of them together (tables.rs).

const GROUP: u32 = 64u;
// Corners are within 1e5 (tables.rs).
const FAR: f32 = 1e7;
const NONE: u32 = 0xffffffffu;
const FACE: u32 = 21u;
const LAMP: u32 = 16u;
// Of a lamp's row (tables.rs): the physical source's linear colour.
const LAMP_LINEAR: u32 = 13u;
// The physical light loop's constants (nvf-rtgi light.rs, nvforever lights/display_shader.rs `PHYSICAL_ATTENUATION`,
// `PHYSICAL_SPECULAR_EDITS`).
const PHYSICAL_SCALE: f32 = 0.22;
const PHYSICAL_CORE: f32 = 0.09;
const PHYSICAL_LAMP_GAIN: f32 = 1.1;
const PLACE: u32 = 7u;
// A direction's words (tables.rs): as given, for the moments; as the rays go, for the structure, the triangle test
// and the side met; the shear, the axes and the still ones, the reciprocals.
const DIRECTION: u32 = 13u;
const GIVEN: u32 = 0u;
const ALONG: u32 = 3u;
const SHEAR: u32 = 6u;
const AXES: u32 = 9u;
const INVERSE: u32 = 10u;
const NEAR: u32 = 7u;
const MOMENTS: u32 = 16u;
const ANSWER: u32 = 20u;
const MEETING: u32 = 8u;
// Of a face's material word.
const UV_ZERO: u32 = 0x80000000u;
// Materials' flags.
const BACK_CULLED: u32 = 1u;
const FRONT_CULLED: u32 = 2u;
const DOUBLE_SIDED: u32 = 4u;
const UNLIT: u32 = 8u;
const DISPLAY_COLORS: u32 = 16u;
// Off a surface (along its normal) that the solver's nearest one is no further from; of a ray along it the window is no
// wider than this.
const WINDOW: f32 = 0.02;
const GRAZING: f32 = 1e-3;
const WIDEST: f32 = 4.0;

// live.rs `slot`: words in this order.
struct Params {
    // Of the order: the batch's first point, and how many there are.
    first: u32,
    count: u32,
    rays: u32,
    // The primitives of the first geometry, when there are two.
    opaque: u32,
    textures_at: u32,
    colors_at: u32,
    linear_at: u32,
    directions_at: u32,
    order_at: u32,
    emission: f32,
    // The structure's queries start after this distance: above 0, so that a surface at 0 is not met (bvh.rs `closest`:
    // t > near). The solver's own test meets above 0, as on the CPU.
    near: f32,
    // 0, which no compiler knows (`keep`).
    zero: u32,
    // From a slab of the texture to the next, along z (`solve_texture`).
    slab_step: u32,
    // 1: the exterior window's points ([design], #3009; live.rs `Config::window`). `solve_texture` then writes each
    // point's sky moments into the alphas of slabs 2 and 3 and decides its validity itself (`store_point`), and every
    // lit surface bounces the directionals a shadow ray finds free (`gather`, the window's sun). 0: all is as it was,
    // bit for bit.
    window: u32,
    // 1: the light is the physical source's ([design], #3009; nvf-rtgi `Source::Physical`, live.rs `slots`): a lit
    // surface sends its albedo times the physical light loop's light of the lamps in sight and of the directionals,
    // without an ambient and without a clip (`lamp_physical`, `sun`). 0: all is as it was, bit for bit; every step of
    // the physical source is behind this word.
    physical: u32,
    emission_gain: f32,
}

@group(0) @binding(0) var scene: acceleration_structure;
// What the bottom level structure is built from: three corners a primitive.
@group(0) @binding(1) var<storage, read> corners: array<f32>;
@group(0) @binding(2) var<storage, read> faces: array<u32>;
// Materials, textures, vertex colours, the sRGB table, directions, emission samples, then the 256 linear byte values.
@group(0) @binding(3) var<storage, read> data: array<u32>;
// RGBA8 colour levels, and alpha levels of a byte a texel.
@group(0) @binding(4) var<storage, read> texels: array<u32>;
@group(0) @binding(5) var<storage, read> lights: array<u32>;
// The points, then their order, then the triangles near them, with their boxes.
@group(0) @binding(6) var<storage, read> places: array<u32>;
@group(0) @binding(7) var<uniform> p: Params;
// Moments, answers, meetings, hits and backs, or the points that were not written, by the entry point.
@group(0) @binding(8) var<storage, read_write> out: array<u32>;
// The volume's texture (nvf-rtgi volume.rs), of `solve_texture` alone: write-only, which every device that stores to
// rgba16float allows.
@group(0) @binding(9) var atlas: texture_storage_3d<rgba16float, write>;

fn df(i: u32) -> f32 {
    return bitcast<f32>(data[i]);
}

fn df3(i: u32) -> vec3<f32> {
    return vec3<f32>(df(i), df(i + 1u), df(i + 2u));
}

fn ff(i: u32) -> f32 {
    return bitcast<f32>(faces[i]);
}

fn ff3(i: u32) -> vec3<f32> {
    return vec3<f32>(ff(i), ff(i + 1u), ff(i + 2u));
}

fn lf(i: u32) -> f32 {
    return bitcast<f32>(lights[i]);
}

fn lf3(i: u32) -> vec3<f32> {
    return vec3<f32>(lf(i), lf(i + 1u), lf(i + 2u));
}

fn corner(tri: u32, k: u32) -> vec3<f32> {
    let i = 9u * tri + 3u * k;
    return vec3<f32>(corners[i], corners[i + 1u], corners[i + 2u]);
}

// A part of direction `r`'s row.
fn direction(r: u32, part: u32) -> vec3<f32> {
    return df3(p.directions_at + DIRECTION * r + part);
}

// A primitive's number in the tables.
fn number(geometry: u32, primitive: u32) -> u32 {
    return select(0u, p.opaque, geometry == 1u) + primitive;
}

fn weights(b: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(1.0 - b.x - b.y, b.x, b.y);
}

const MATERIAL_WORDS: u32 = 17u;
const MAX_SIDE: u32 = 16384u;
const MAX_NEAR: u32 = 64u;
const MAX_LIGHTS: u32 = 4096u;

// Complete rows between two word offsets. Check a row number before multiplying it by the stride.
fn rows(first: u32, end: u32, stride: u32) -> u32 {
    return (end - min(first, end)) / stride;
}

fn material(tri: u32) -> u32 {
    let id = faces[tri * FACE] & 0x7fffffffu;
    // Every room has at least one complete material and colour row.
    return min(id, p.textures_at / MATERIAL_WORDS - 1u) * MATERIAL_WORDS;
}

fn colors(tri: u32) -> u32 {
    let id = min(faces[tri * FACE + 1u], rows(p.colors_at, p.linear_at, 12u) - 1u);
    return p.colors_at + id * 12u;
}

fn texture_header(texture: u32) -> u32 {
    if texture == NONE || texture >= rows(p.textures_at, p.colors_at, 8u) {
        return NONE;
    }
    return p.textures_at + texture * 8u;
}

// Check the entire selected level once, before wrap takes a remainder or taps computes an address.
// Alpha offsets count bytes; colour offsets count words.
fn level_fits(size: vec2<u32>, base: u32, shift: u32) -> bool {
    if any(size == vec2<u32>(0u)) || any(size > vec2<u32>(MAX_SIDE)) {
        return false;
    }
    let last = size.x * size.y - 1u;
    return last <= NONE - base && ((base + last) >> shift) < arrayLength(&texels);
}

// ---- The solver's arithmetic.
//
// Sums, differences and products of f32 are rounded to the nearest; what is not given is that a product and a sum stay
// two roundings, or that a rounding error is not simplified away. `keep` keeps them: no compiler knows `zero`.
fn keep(x: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(x) ^ p.zero);
}

fn times(a: f32, b: f32) -> f32 {
    return keep(a * b);
}

// a.x w.x + a.y w.y + a.z w.z, in that order: the solver's blends and dot products.
fn blend(a: vec3<f32>, w: vec3<f32>) -> f32 {
    return keep(keep(times(a.x, w.x) + times(a.y, w.y)) + times(a.z, w.z));
}

fn mix4(w: vec4<f32>, a: vec4<f32>) -> f32 {
    return keep(keep(keep(times(w.x, a.x) + times(w.y, a.y)) + times(w.z, a.z)) + times(w.w, a.w));
}

// A sum or a product, rounded, and what the rounding left out.
fn two_sum(a: f32, b: f32) -> vec2<f32> {
    let s = keep(a + b);
    let c = keep(s - a);
    return vec2<f32>(s, keep(keep(a - keep(s - c)) + keep(b - c)));
}

fn two_product(a: f32, b: f32) -> vec2<f32> {
    let x = times(a, b);
    let c = times(4097.0, a);
    let ah = keep(c - keep(c - a));
    let al = keep(a - ah);
    let d = times(4097.0, b);
    let bh = keep(d - keep(d - b));
    let bl = keep(b - bh);
    let e = keep(keep(keep(keep(times(ah, bh) - x) + times(ah, bl)) + times(al, bh)) + times(al, bl));
    return vec2<f32>(x, e);
}

// a.x b.y - a.y b.x as the solver has it from f64, rounded to the nearest f32. Of the three parts of the sum the two
// lesser ones are rounded to odd, so that the last rounding is the only one.
fn fine(a: vec3<f32>, b: vec3<f32>) -> f32 {
    let x = two_product(a.x, b.y);
    let y = two_product(a.y, b.x);
    let s = two_sum(x.x, -y.x);
    let u = two_sum(x.y, -y.y);
    let v = two_sum(s.y, u.x);
    let w = two_sum(s.x, v.x);
    let l = two_sum(w.y, keep(v.y + u.y));
    var odd = l.x;
    if l.y != 0.0 && (bitcast<u32>(l.x) & 1u) == 0u && l.x != 0.0 {
        // Away from 0 or towards it, to where the rest is.
        odd = bitcast<f32>(select(bitcast<u32>(l.x) - 1u, bitcast<u32>(l.x) + 1u, (l.x > 0.0) == (l.y > 0.0)));
    }
    return keep(w.x + odd);
}

fn edge(a: vec3<f32>, b: vec3<f32>) -> f32 {
    return keep(times(a.x, b.y) - times(a.y, b.x));
}

fn left(n: f32, q: f32, d: f32) -> f32 {
    let x = two_product(q, d);
    return keep(keep(n - x.x) - x.y);
}

// The quotient, rounded to the nearest: WGSL's is 2.5 steps off at most. Neither number is 0 or infinite.
fn quotient(n: f32, d: f32) -> f32 {
    var q = keep(n / d);
    q = keep(q + keep(left(n, q, d) / d));
    let r = left(n, q, d);
    let step_up = keep(bitcast<f32>(bitcast<u32>(q) + 1u) - q);
    if q != 0.0 && abs(r) > times(0.5 * abs(step_up), abs(d)) {
        let up = (r > 0.0) == (d > 0.0);
        q = bitcast<f32>(select(bitcast<u32>(q) - 1u, bitcast<u32>(q) + 1u, up == (q > 0.0)));
    }
    return q;
}

// n / d of a d that is not 0, of an n that may be.
fn share(n: f32, d: f32) -> f32 {
    if n == 0.0 {
        return 0.0;
    }
    return quotient(n, d);
}

// ---- Surfaces.

fn wrap(i: i32, n: i32, how: u32) -> i32 {
    if how == 0u {
        return ((i % n) + n) % n;
    }
    if how == 1u {
        let m = ((i % (2 * n)) + 2 * n) % (2 * n);
        return min(m, 2 * n - 1 - m);
    }
    return clamp(i, 0, n - 1);
}

fn texture_at(tri: u32, m: u32, w: vec3<f32>) -> vec2<f32> {
    let f = tri * FACE;
    if (faces[f] & UV_ZERO) != 0u {
        return vec2<f32>(0.0, 0.0);
    }
    let u = blend(vec3<f32>(ff(f + 14u), ff(f + 16u), ff(f + 18u)), w);
    let v = blend(vec3<f32>(ff(f + 15u), ff(f + 17u), ff(f + 19u)), w);
    // No texel's number is past an i32 (tables.rs).
    let s = keep(keep(times(df(m + 4u), u) + times(df(m + 5u), v)) + df(m + 6u));
    let t = keep(keep(times(df(m + 8u), u) + times(df(m + 9u), v)) + df(m + 10u));
    return vec2<f32>(s, t);
}

struct Taps {
    at: vec4<u32>,
    w: vec4<f32>,
}

// The four texels about a place, from the level's first, and their parts.
fn taps(size: vec2<i32>, bits: u32, uv: vec2<f32>) -> Taps {
    let at = vec2<f32>(keep(times(uv.x, f32(size.x)) - 0.5), keep(times(uv.y, f32(size.y)) - 0.5));
    let low = floor(at);
    let part = vec2<f32>(keep(at.x - low.x), keep(at.y - low.y));
    let x0 = wrap(i32(low.x), size.x, bits & 3u);
    let x1 = wrap(i32(low.x) + 1, size.x, bits & 3u);
    let y0 = wrap(i32(low.y), size.y, (bits >> 2u) & 3u) * size.x;
    let y1 = wrap(i32(low.y) + 1, size.y, (bits >> 2u) & 3u) * size.x;
    let a = keep(1.0 - part.x);
    let b = keep(1.0 - part.y);
    let w = vec4<f32>(times(a, b), times(part.x, b), times(a, part.y), times(part.x, part.y));
    return Taps(vec4<u32>(u32(y0 + x0), u32(y0 + x1), u32(y1 + x0), u32(y1 + x1)), w);
}

// The final 256 words are the correctly rounded linear values byte / 255.
fn bytes_at() -> u32 {
    return arrayLength(&data) - 256u;
}

fn display_linear(c: vec3<f32>) -> vec3<f32> {
    let above = pow(max(c + vec3<f32>(0.055), vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(above, c / 12.92, c <= vec3<f32>(0.04045));
}

fn texel_color(at: u32, lut: u32) -> vec3<f32> {
    let c = texels[at];
    let b = vec3<u32>(c & 255u, (c >> 8u) & 255u, (c >> 16u) & 255u);
    return vec3<f32>(df(lut + b.x), df(lut + b.y), df(lut + b.z));
}

// `at` counts bytes.
fn texel_alpha(at: u32) -> f32 {
    let b = (texels[at >> 2u] >> (8u * (at & 3u))) & 255u;
    return df(bytes_at() + b);
}

// The alpha that is held against the cutoff: the solver's, of the weights `w`.
fn alpha(tri: u32, m: u32, w: vec3<f32>) -> f32 {
    let c = colors(tri);
    let a = times(blend(vec3<f32>(df(c + 3u), df(c + 7u), df(c + 11u)), w), df(m + 3u));
    let t = texture_header(data[m + 11u]);
    if t == NONE {
        return a;
    }
    let size = vec2<u32>(data[t + 1u], data[t + 2u]);
    if !level_fits(size, data[t], 2u) {
        return a;
    }
    let k = taps(vec2<i32>(size), data[t + 6u], texture_at(tri, m, w));
    let at = k.at + vec4<u32>(data[t]);
    return times(a, mix4(k.w, vec4<f32>(texel_alpha(at.x), texel_alpha(at.y), texel_alpha(at.z), texel_alpha(at.w))));
}

// Asked of the second geometry alone. One that is no number stops on the CPU: tables.rs makes it opaque.
fn solid(tri: u32, w: vec3<f32>) -> bool {
    let m = material(tri);
    return alpha(tri, m, w) >= df(m + 7u);
}

fn albedo(tri: u32, m: u32, w: vec3<f32>) -> vec3<f32> {
    let f = colors(tri);
    var c = vec3<f32>(blend(vec3<f32>(df(f), df(f + 4u), df(f + 8u)), w), blend(vec3<f32>(df(f + 1u), df(f + 5u), df(f + 9u)), w), blend(vec3<f32>(df(f + 2u), df(f + 6u), df(f + 10u)), w));
    if (data[m + 12u] & DISPLAY_COLORS) != 0u {
        c = display_linear(c);
    }
    c *= df3(m);
    let t = texture_header(data[m + 11u]);
    if t == NONE {
        return c;
    }
    return textured(tri, m, w, c, t);
}

fn textured(tri: u32, m: u32, w: vec3<f32>, c: vec3<f32>, t: u32) -> vec3<f32> {
    let size = vec2<u32>(data[t + 4u], data[t + 5u]);
    if !level_fits(size, data[t + 3u], 0u) {
        return c;
    }
    let bits = data[t + 6u];
    let k = taps(vec2<i32>(size), bits, texture_at(tri, m, w));
    let at = k.at + vec4<u32>(data[t + 3u]);
    let lut = select(bytes_at(), p.linear_at, (bits & 16u) != 0u);
    let c0 = texel_color(at.x, lut);
    let c1 = texel_color(at.y, lut);
    let c2 = texel_color(at.z, lut);
    let c3 = texel_color(at.w, lut);
    return c * vec3<f32>(mix4(k.w, vec4<f32>(c0.x, c1.x, c2.x, c3.x)), mix4(k.w, vec4<f32>(c0.y, c1.y, c2.y, c3.y)), mix4(k.w, vec4<f32>(c0.z, c1.z, c2.z, c3.z)));
}

fn geometric(tri: u32) -> vec3<f32> {
    return ff3(tri * FACE + 2u);
}

// The interpolated normal, turned towards the ray on a double-sided back.
fn shading(tri: u32, flags: u32, w: vec3<f32>, front: bool) -> vec3<f32> {
    let f = tri * FACE;
    let a = ff3(f + 5u);
    let b = ff3(f + 8u);
    let c = ff3(f + 11u);
    let sum = vec3<f32>(blend(vec3<f32>(a.x, b.x, c.x), w), blend(vec3<f32>(a.y, b.y, c.y), w), blend(vec3<f32>(a.z, b.z, c.z), w));
    let size = length(sum);
    var n = geometric(tri);
    if size > 0.0 {
        n = sum * (1.0 / size);
    }
    if !front && (flags & DOUBLE_SIDED) != 0u {
        return -n;
    }
    return n;
}

fn lift(at: vec3<f32>) -> f32 {
    let a = abs(at);
    return max(0.01, times(4e-6, max(a.x, max(a.y, a.z))));
}

// On the triangle, as the solver has it.
fn on(tri: u32, w: vec3<f32>) -> vec3<f32> {
    let a = corner(tri, 0u);
    let b = corner(tri, 1u);
    let c = corner(tri, 2u);
    return vec3<f32>(blend(vec3<f32>(a.x, b.x, c.x), w), blend(vec3<f32>(a.y, b.y, c.y), w), blend(vec3<f32>(a.z, b.z, c.z), w));
}

// ---- Lights.

// A lamp's display-value light at a surface, nothing in the way (light.rs `Lamp::light`). The GPU may treat subnormal
// values (below f32::MIN_POSITIVE) as zero (WGSL allows it): a lamp's contribution below the smallest normal float, and
// a spot's direction within about 2^-63 units of its lamp, may then be zero here where the CPU has a subnormal value.
// The light differs by less than 1.2e-38 and a lamp or shadow-ray count may differ by such lamps; nothing visible
// changes (tables.rs `LEAST_RANGE`).
fn lamp_light(l: u32, at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let range = lf(l + 3u);
    let d = lf3(l) - at;
    let d2 = blend(d, d);
    let rr = times(range, range);
    // Out of range before any quotient (the solver's 1 - d2 / rr is 0 there): of a tiny range the quotient is far past
    // what the correction of `quotient` can multiply.
    if !(range > 0.0 && rr > 0.0) || d2 >= rr {
        return vec3<f32>(0.0);
    }
    let reach = clamp(keep(1.0 - share(d2, rr)), 0.0, 1.0);
    if reach == 0.0 {
        return vec3<f32>(0.0);
    }
    // The cone's direction is the unit one from the lamp, near it too; none right at it. What faces the lamp is lit
    // by its distance over 0.01 there.
    var toward = vec3<f32>(0.0);
    if d2 > 0.0 {
        toward = -(d * (1.0 / sqrt(d2)));
    }
    let to = d * (1.0 / sqrt(max(d2, 1e-4)));
    let facing = clamp(blend(n, to), 0.0, 1.0);
    var cone = 1.0;
    if lights[l + 7u] != 0u {
        let c = clamp(keep(times(blend(lf3(l + 8u), toward), lf(l + 11u)) + lf(l + 12u)), 0.0, 1.0);
        cone = times(c, c);
    }
    return lf3(l + 4u) * times(times(reach, facing), cone);
}

// The physical light loop's light of a lamp at a surface, nothing in the way, per unit albedo (nvf-rtgi light.rs
// `Lamp::physical_light`, in its order of roundings): out of range where `lamp_light` is, the same cone and facing, the
// windowed inverse square (1 - u^2)_+^2 x 0.22 / (u + 0.09) of u = d^2 / range^2 in place of the game's falloff, the
// decoded colour (tables.rs) times 1.1. Read only where `p.physical` is 1.
fn lamp_physical(l: u32, at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let range = lf(l + 3u);
    let d = lf3(l) - at;
    let d2 = blend(d, d);
    let rr = times(range, range);
    if !(range > 0.0 && rr > 0.0) || d2 >= rr {
        return vec3<f32>(0.0);
    }
    let u = share(d2, rr);
    let w = clamp(keep(1.0 - times(u, u)), 0.0, 1.0);
    if w == 0.0 {
        return vec3<f32>(0.0);
    }
    let att = times(times(w, w), quotient(PHYSICAL_SCALE, keep(u + PHYSICAL_CORE)));
    var toward = vec3<f32>(0.0);
    if d2 > 0.0 {
        toward = -(d * (1.0 / sqrt(d2)));
    }
    let to = d * (1.0 / sqrt(max(d2, 1e-4)));
    let facing = clamp(blend(n, to), 0.0, 1.0);
    var cone = 1.0;
    if lights[l + 7u] != 0u {
        let c = clamp(keep(times(blend(lf3(l + 8u), toward), lf(l + 11u)) + lf(l + 12u)), 0.0, 1.0);
        cone = times(c, c);
    }
    return lf3(l + LAMP_LINEAR) * times(times(times(att, facing), cone), PHYSICAL_LAMP_GAIN);
}

fn directional_count() -> u32 {
    return min(min(lights[3], MAX_LIGHTS), rows(lights[12], min(lights[13], arrayLength(&lights)), 6u));
}

// The directionals alone, in their order (nvf-rtgi light.rs `Lights::sun`).
fn sun(n: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let at = lights[12];
    let count = directional_count();
    for (var k = 0u; k < count; k++) {
        let d = at + 6u * k;
        sum += lf3(d) * clamp(dot(n, lf3(d + 3u)), 0.0, 1.0);
    }
    return sum;
}

// max(s, 0)^2.2, of every positive sum as it is (light.rs `lit`): no pow of 0 or less, whose place takes a 1 that is
// not used. No sum is above 1e6 (tables.rs).
fn power(s: vec3<f32>) -> vec3<f32> {
    let none = s <= vec3<f32>(0.0);
    return select(pow(min(select(s, vec3<f32>(1.0), none), vec3<f32>(1e6)), vec3<f32>(2.2)), vec3<f32>(0.0), none);
}

fn lit(a: vec3<f32>, s: vec3<f32>) -> vec3<f32> {
    return min(a * power(s), vec3<f32>(1.0));
}

// The entries of the lamps that may reach a place: first, end, and the cell (light.rs `Grid::at`). On each axis
// c = (at - min) / side: outside of 0..=cells none; else the cell is c rounded down, and one at `cells` the last.
fn near(at: vec3<f32>) -> vec3<u32> {
    let low = lf3(4u);
    let side = lf(7u);
    let cells = vec3<u32>(lights[8], lights[9], lights[10]);
    // The CPU subdivides the longest axis into 32 cells. Keep the linear cell index in range.
    if any(cells == vec3<u32>(0u)) || any(cells > vec3<u32>(64u)) || !(side > 0.0) {
        return vec3<u32>(0u, 0u, NONE);
    }
    var i = 0u;
    for (var k = 3u; k > 0u; k--) {
        let a = k - 1u;
        let c = share(keep(at[a] - low[a]), side);
        if !(c >= 0.0 && c <= f32(cells[a])) {
            return vec3<u32>(0u, 0u, NONE);
        }
        i = i * cells[a] + min(u32(c), cells[a] - 1u);
    }
    let starts = lights[14];
    let entries = lights[15];
    if i + 1u >= rows(starts, min(entries, arrayLength(&lights)), 1u) {
        return vec3<u32>(0u, 0u, NONE);
    }
    let length = rows(entries, arrayLength(&lights), 1u);
    let first = min(lights[starts + i], length);
    let end = clamp(lights[starts + i + 1u], first, first + min(length - first, MAX_LIGHTS));
    return vec3<u32>(first, end, i);
}

// ---- The solver's triangle test (nvf-rtgi bvh.rs `meet`), in its own order of operations.

struct Meeting {
    met: bool,
    t: f32,
    // The edges' functions and their sum: the weights are the quotients.
    w: vec3<f32>,
    sum: f32,
}

// The triangle and a ray from `o` along direction `r`.
fn meet(tri: u32, o: vec3<f32>, r: u32) -> Meeting {
    let at = p.directions_at + DIRECTION * r;
    let axes = data[at + AXES];
    let x = min(axes & 3u, 2u);
    let y = min((axes >> 2u) & 3u, 2u);
    let z = min((axes >> 4u) & 3u, 2u);
    let shear = df3(at + SHEAR);
    var c: array<vec3<f32>, 3>;
    for (var k = 0u; k < 3u; k++) {
        var v = corner(tri, k) - o;
        v = vec3<f32>(keep(v.x), keep(v.y), keep(v.z));
        c[k] = vec3<f32>(keep(v[x] - times(shear.x, v[z])), keep(v[y] - times(shear.y, v[z])), times(shear.z, v[z]));
    }
    var w = vec3<f32>(edge(c[2], c[1]), edge(c[0], c[2]), edge(c[1], c[0]));
    if any(w == vec3<f32>(0.0)) {
        w = vec3<f32>(fine(c[2], c[1]), fine(c[0], c[2]), fine(c[1], c[0]));
    }
    var out = Meeting(false, 0.0, w, keep(keep(w.x + w.y) + w.z));
    if (any(w < vec3<f32>(0.0)) && any(w > vec3<f32>(0.0))) || out.sum == 0.0 {
        return out;
    }
    let n = keep(keep(times(w.x, c[0].z) + times(w.y, c[1].z)) + times(w.z, c[2].z));
    if n != 0.0 {
        out.t = quotient(n, out.sum);
    }
    // Finite.
    out.met = (bitcast<u32>(out.t) & 0x7f800000u) != 0x7f800000u;
    return out;
}

// The corners' weights as the solver divides them: the alpha test of a candidate and the place of the winner alike.
fn shares(m: Meeting) -> vec3<f32> {
    return vec3<f32>(share(m.w.x, m.sum), share(m.w.y, m.sum), share(m.w.z, m.sum));
}

// Whether a ray from `o` along direction `r` enters the box of a list's triangle (nvf-rtgi bvh.rs `enter`): where a ray
// starts in a surface's plane the solver's tree leaves out what is behind it, though the test would meet it.
fn entered(at: u32, o: vec3<f32>, r: u32) -> bool {
    let d = p.directions_at + DIRECTION * r;
    let still = data[d + AXES] >> 6u;
    let inverse = df3(d + INVERSE);
    let least = vec3<f32>(bitcast<f32>(places[at + 1u]), bitcast<f32>(places[at + 2u]), bitcast<f32>(places[at + 3u]));
    let most = vec3<f32>(bitcast<f32>(places[at + 4u]), bitcast<f32>(places[at + 5u]), bitcast<f32>(places[at + 6u]));
    var first = 0.0;
    var last = 3e38;
    for (var k = 0u; k < 3u; k++) {
        if ((still >> k) & 1u) != 0u {
            if o[k] < least[k] || o[k] > most[k] {
                return false;
            }
            continue;
        }
        let a = times(keep(least[k] - o[k]), inverse[k]);
        let b = times(keep(most[k] - o[k]), inverse[k]);
        first = max(first, min(a, b));
        // 1 + 6e-7.
        last = min(last, times(max(a, b), bitcast<f32>(0x3f800005u)));
    }
    return first <= last;
}

// A shadow segment's direction as the solver's rays take it (bvh.rs `Ray::new`): a part below 1e-20 of the largest is 0.
// Its other rule, a part whose reciprocal overflows, is within this one here: a segment that is traced is longer than
// the lift, 0.01.
fn as_rays_go(d: vec3<f32>) -> vec3<f32> {
    let a = abs(d);
    return select(d, vec3<f32>(0.0), a < vec3<f32>(times(1e-20, max(a.x, max(a.y, a.z)))));
}

// Whether nothing solid, of either side, is met along `start + t d` for t from `first` to `last`, both taken, as the
// hardware takes a query's window.
fn clear_window(start: vec3<f32>, d: vec3<f32>, first: f32, last: f32) -> bool {
    var q: ray_query;
    rayQueryInitialize(&q, scene, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, first, last, start, as_rays_go(d)));
    while rayQueryProceed(&q) {
        let c = rayQueryGetCandidateIntersection(&q);
        if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            if solid(number(c.geometry_index, c.primitive_index), weights(c.barycentrics)) {
                rayQueryConfirmIntersection(&q);
            }
        }
    }
    return rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_NONE;
}

// Ordinary world visibility to a finite light source from a point that is not lifted off a surface (an emission
// sample seen from a probe point, `gather_point`). The open segment excludes rounding at its endpoint.
fn clear_segment(start: vec3<f32>, to: vec3<f32>) -> bool {
    let d = to - start;
    let end = 1.0 - lift(to) / max(length(d), 1e-6);
    if end <= 1e-20 {
        return true;
    }
    let last = bitcast<f32>(bitcast<u32>(end) - 1u);
    return clear_window(start, d, min(p.near, last), last);
}

// Where a shadow ray from a start lifted `l` off a surface begins, of a ray `len` long in units of its direction:
// nothing within half the lift of the start stops it (trace.rs `sees`, #7336). A neighbouring surface's plane through
// the start, where the hit was rounded onto an edge, is met at a distance of about 0 whose sign is the rounding's of
// the triangle test, the hardware's here and the solver's there. The number above half the lift over the length,
// after `near`: the solver's open start.
fn past_half_lift(l: f32, len: f32) -> f32 {
    return max(p.near, bitcast<f32>(bitcast<u32>(times(0.5, l) / len) + 1u));
}

// A lamp's shadow ray from `start`, lifted `l` off a surface, to `to` (trace.rs `sees`): stopped in the open
// (half the lift, end) alone, from `past_half_lift` up to the last number below the end. None is in it where the two
// meet, and of an end at 1e-20 or below nothing is traced: no number below it is taken, nor one that is none.
fn clear_from_lift(start: vec3<f32>, l: f32, to: vec3<f32>) -> bool {
    let d = to - start;
    let len = max(length(d), 1e-6);
    let end = 1.0 - lift(to) / len;
    let begin = past_half_lift(l, len);
    let last = bitcast<f32>(bitcast<u32>(max(end, 1e-20)) - 1u);
    if end <= 1e-20 || begin > last {
        return true;
    }
    return clear_window(start, d, begin, last);
}

// A directional's shadow ray from `start`, lifted `l` off a surface, along `toward` to no end (FAR, past every corner;
// trace.rs `sees_towards`): stopped from `past_half_lift` on, as a lamp's. `toward` must be unit-length (`(0.99, 1.01)`),
// leaving invalid or non-finite directions untraced; with half a lift of 0.2 at most (100,000, the corners' limit) the
// window starts well before FAR, and a non-finite or `> FAR` start (e.g. a `near` past FAR for looking into differences)
// traces nothing rather than an invalid window. The solver has no FAR there.
fn clear_towards_from_lift(start: vec3<f32>, l: f32, toward: vec3<f32>) -> bool {
    let len = length(toward);
    if !(len > 0.99 && len < 1.01) {
        return true;
    }
    let begin = past_half_lift(l, len);
    if !(begin <= FAR) {
        return true;
    }
    return clear_window(start, toward, begin, FAR);
}

// Whether a triangle is one of a list's.
fn listed(tri: u32, list: vec2<u32>) -> bool {
    for (var k = 0u; k < list.y; k++) {
        if places[list.x + NEAR * k] == tri {
            return true;
        }
    }
    return false;
}

// ---- A point's rays.

// What the last ray of `gather` met, for `replay`.
struct Seen {
    // 1 hit, 2 hidden, 4 front, 8 unlit, 16 of the structure's nearest, of which the solver's test met nothing.
    flags: u32,
    tri: u32,
    t: f32,
    w: vec3<f32>,
    at: vec3<f32>,
    start: vec3<f32>,
    light: vec3<f32>,
    cell: u32,
    lamps: u32,
    shadows: u32,
    // The lamps in sight.
    free: u32,
}

struct Part {
    // C0, Cx, Cy, Cz; beside them the hits, the backs, the lamps of the lit hits' cells, the shadow rays.
    c0: vec4<f32>,
    cx: vec4<f32>,
    cy: vec4<f32>,
    cz: vec4<f32>,
    // Of the window alone (`p.window`), else 0: the rays that met nothing, and the sum of their up parts (`sky_of`).
    sky: vec2<f32>,
}

var<private> seen: Seen;
var<workgroup> parts: array<Part, GROUP>;

// Of the rays from a point those from `first`, `step` apart; their sums. `list`: where the triangles near the point
// are (tables.rs `Points`), and how many. Without `shade` only the hits and the backs are counted. Both queries are
// declared here, outside every loop: naga 30 makes one that is declared inside a loop anew each time round, and takes
// none as a parameter.
fn gather(at: vec3<f32>, first: u32, step: u32, list: vec2<u32>, shade: bool) -> Part {
    var rq: ray_query;
    var sq: ray_query;
    var sum = Part(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec2<f32>(0.0));
    for (var r = first; r < p.rays; r += step) {
        // As the rays go for all they meet; as given for the moments.
        let dir = direction(r, ALONG);
        let given = direction(r, GIVEN);
        seen.flags = 0u;
        seen.light = vec3<f32>(0.0);
        var tri = NONE;
        var w = vec3<f32>(0.0);
        var t = 0.0;
        var plain = false;
        // The solver's nearest one so far: its number in the scene's order, its test.
        var order = NONE;
        var best = Meeting(false, 0.0, vec3<f32>(0.0), 0.0);
        var tri_best = NONE;
        // The triangles of the point's list are the solver's test's alone: at a distance of about 0, and at the edges
        // and corners there, the structure's has others.
        for (var i = 0u; i < list.y; i++) {
            let k = places[list.x + NEAR * i];
            if k >= arrayLength(&faces) / FACE || !entered(list.x + NEAR * i, at, r) {
                continue;
            }
            let m = meet(k, at, r);
            let first_of = faces[k * FACE + 20u];
            if m.met && m.t > 0.0 && (order == NONE || m.t < best.t || (m.t == best.t && first_of < order)) {
                if k < p.opaque || solid(k, shares(m)) {
                    best = m;
                    order = first_of;
                    tri_best = k;
                }
            }
        }
        // With such a list every candidate is looked at, for those in it to be passed by.
        rayQueryInitialize(&rq, scene, RayDesc(select(RAY_FLAG_NONE, RAY_FLAG_FORCE_NO_OPAQUE, list.y > 0u), 0xffu, p.near, FAR, at, dir));
        while rayQueryProceed(&rq) {
            let c = rayQueryGetCandidateIntersection(&rq);
            if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
                let k = number(c.geometry_index, c.primitive_index);
                if !listed(k, list) && (k < p.opaque || solid(k, weights(c.barycentrics))) {
                    rayQueryConfirmIntersection(&rq);
                }
            }
        }
        let h = rayQueryGetCommittedIntersection(&rq);
        if h.kind != RAY_QUERY_INTERSECTION_NONE {
            tri = number(h.geometry_index, h.primitive_index);
            w = weights(h.barycentrics);
            t = h.t;
            // All that is in the place of the structure's nearest is tested, for what is nearest by the solver's test;
            // nothing is committed, so that every triangle there is a candidate. Those of the point's list were decided
            // above, with their leaves' boxes.
            let reach = min(WINDOW / max(abs(blend(geometric(tri), dir)), GRAZING), WIDEST);
            var met = false;
            rayQueryInitialize(&sq, scene, RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, 0xffu, 0.0, 2.0 * reach, on(tri, w) - dir * reach, dir));
            while rayQueryProceed(&sq) {
                let c = rayQueryGetCandidateIntersection(&sq);
                if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
                    let k = number(c.geometry_index, c.primitive_index);
                    if listed(k, list) {
                        continue;
                    }
                    let m = meet(k, at, r);
                    if m.met && m.t > 0.0 && (k < p.opaque || solid(k, shares(m))) {
                        met = true;
                        let first_of = faces[k * FACE + 20u];
                        if order == NONE || m.t < best.t || (m.t == best.t && first_of < order) {
                            best = m;
                            order = first_of;
                            tri_best = k;
                        }
                    }
                }
            }
            // Where the test meets none of them the structure's stays, if it is nearer than what is near the point.
            plain = !met && (order == NONE || t < best.t);
        } else if order == NONE {
            // Nothing met, by the structure or the solver's test: open sky, for the window ([design], #3009). The
            // direction as given, as the moments have it; Bevy's world is y up (nvf-rtgi lib.rs).
            if p.window != 0u {
                sum.sky += vec2<f32>(1.0, given.y);
            }
            continue;
        }
        if order != NONE && !plain {
            tri = tri_best;
            w = shares(best);
            t = best.t;
        }
        sum.c0.w += 1.0;
        let m = material(tri);
        let flags = data[m + 12u];
        let front = blend(geometric(tri), dir) < 0.0;
        let hidden = ((flags & BACK_CULLED) != 0u && !front) || ((flags & FRONT_CULLED) != 0u && front);
        // On the triangle, as the solver has it, not along the ray.
        let spot = on(tri, w);
        let g = select(-geometric(tri), geometric(tri), front);
        let l = lift(spot);
        let start = vec3<f32>(keep(spot.x + times(g.x, l)), keep(spot.y + times(g.y, l)), keep(spot.z + times(g.z, l)));
        seen.flags = 1u | select(0u, 2u, hidden) | select(0u, 4u, front) | select(0u, 8u, (flags & UNLIT) != 0u) | select(0u, 16u, plain);
        seen.tri = tri;
        seen.t = t;
        seen.w = w;
        seen.at = spot;
        seen.start = start;
        seen.cell = NONE;
        seen.lamps = 0u;
        seen.shadows = 0u;
        seen.free = 0u;
        if hidden {
            sum.cx.w += 1.0;
            continue;
        }
        if !shade {
            continue;
        }
        let unlit = (flags & UNLIT) != 0u;
        var total_light = vec3<f32>(0.0);
        var under = vec3<f32>(0.0);
        if !unlit {
            let n = shading(tri, flags, w, front);
            let these = near(spot);
            var lamps = vec3<f32>(0.0);
            var shadows = 0u;
            let lamp_count = min(lights[11], rows(lights[13], min(lights[14], arrayLength(&lights)), LAMP));
            for (var k = these.x; k < these.y; k++) {
                let id = lights[lights[15] + k];
                if id >= lamp_count {
                    continue;
                }
                let lamp = lights[13] + id * LAMP;
                var add: vec3<f32>;
                if p.physical != 0u {
                    add = lamp_physical(lamp, spot, n);
                } else {
                    add = lamp_light(lamp, spot, n);
                }
                if all(add == vec3<f32>(0.0)) {
                    continue;
                }
                shadows += 1u;
                if clear_from_lift(start, l, lf3(lamp)) {
                    lamps += add;
                    seen.free += 1u;
                }
            }
            // The window's sun ([design], #3009; nvf-rtgi gather.rs `sunlit`): a shadow ray towards each directional
            // that faces the surface, from where the lamps' leave, to no end (FAR, past every corner), stopped as theirs
            // by the first solid surface of either side; those it finds free join the lamps' side of the difference,
            // which is taken against the ambient alone. Off the window, nothing of it: the directional is in `base`.
            var sunlit = vec3<f32>(0.0);
            if p.window != 0u {
                let suns = lights[12];
                let count = directional_count();
                for (var k = 0u; k < count; k++) {
                    let d = suns + 6u * k;
                    let toward = lf3(d + 3u);
                    let add = lf3(d) * clamp(blend(n, toward), 0.0, 1.0);
                    if all(add == vec3<f32>(0.0)) {
                        continue;
                    }
                    shadows += 1u;
                    if clear_towards_from_lift(start, l, toward) {
                        sunlit += add;
                    }
                }
            }
            sum.cy.w += f32(these.y - these.x);
            sum.cz.w += f32(shadows);
            seen.cell = these.z;
            seen.lamps = these.y - these.x;
            seen.shadows = shadows;
            if p.window != 0u {
                total_light = lamps + sunlit;
                under = lf3(0u);
            } else if p.physical != 0u {
                total_light = lamps + sun(n);
            } else if any(lamps != vec3<f32>(0.0)) {
                total_light = lamps;
                under = lf3(0u) + sun(n);
            }
        }
        // One base sample site across all lighting modes, after the last shadow query.
        var light = vec3<f32>(0.0);
        var a = vec3<f32>(0.0);
        if unlit || any(total_light != vec3<f32>(0.0)) {
            a = albedo(tri, m, w);
            if unlit {
                light = clamp(a, vec3<f32>(0.0), vec3<f32>(1.0)) * p.emission;
            } else if p.physical != 0u {
                light = a * total_light;
            } else {
                light = max(lit(a, under + total_light) - lit(a, under), vec3<f32>(0.0));
            }
        }
        var e = df3(m + 13u);
        if any(e > vec3<f32>(0.0)) {
            if unlit {
                light = vec3<f32>(0.0);
            }
            if p.emission_gain > 0.0 && p.emission_gain <= 4.0 {
                let glow = texture_header(data[m + 16u]);
                if glow != NONE {
                    e = textured(tri, m, w, e, glow);
                }
                if unlit {
                    e = clamp(a * e, vec3<f32>(0.0), vec3<f32>(1.0));
                }
                light += e * p.emission_gain;
                if p.physical == 0u {
                    light = min(light, vec3<f32>(1.0));
                }
            }
        }
        seen.light = light;
        sum.c0 += vec4<f32>(light, 0.0);
        sum.cx += vec4<f32>(light * (2.0 * given.x), 0.0);
        sum.cy += vec4<f32>(light * (2.0 * given.y), 0.0);
        sum.cz += vec4<f32>(light * (2.0 * given.z), 0.0);
    }
    return sum;
}

fn point_of(k: u32) -> u32 {
    return min(places[p.order_at + p.first + k], p.order_at / PLACE - 1u);
}

fn position(point: u32) -> vec3<f32> {
    let i = point * PLACE;
    return vec3<f32>(bitcast<f32>(places[i]), bitcast<f32>(places[i + 1u]), bitcast<f32>(places[i + 2u]));
}

// Where its triangles' list is and how long (tables.rs `Points::words`).
fn near_list(point: u32) -> vec2<u32> {
    let i = point * PLACE + 5u;
    let first = places[i];
    let count = min(min(places[i + 1u], MAX_NEAR), rows(first, arrayLength(&places), NEAR));
    return vec2<u32>(first, count);
}

// One independent emitter sample per lane at most. Its incident radiance is weighted by its projected
// solid angle over the sphere. All ray counts and sky moments still describe only ordinary geometry.
// The directional-ray terms are divided by p.rays in total(), so scale the already integrated term here.
fn gather_point(point: u32, local: u32) -> Part {
    let at = position(point);
    var sum = gather(at, local, GROUP, near_list(point), true);
    let samples_at = p.directions_at + DIRECTION * p.rays;
    let stride = 11u;
    if p.emission_gain <= 0.0 || local >= rows(samples_at, bytes_at(), stride) {
        return sum;
    }
    let row = samples_at + local * stride;
    let source = df3(row);
    let d = source - at;
    let distance2 = dot(d, d);
    if distance2 <= 0.0 {
        return sum;
    }
    let dir = d / sqrt(distance2);
    let facing = dot(df3(row + 4u), -dir);
    let cosine = clamp(select(facing, abs(facing), data[row + 7u] != 0u), 0.0, 1.0);
    let sphere = 12.566371 * distance2;
    let fraction = min(0.5 * sphere, df(row + 3u) * cosine) / sphere;
    if fraction > 0.0 && clear_segment(at, source) {
        let light = df3(row + 8u) * (p.emission_gain * fraction * f32(p.rays));
        sum.c0 += vec4<f32>(light, 0.0);
        sum.cx += vec4<f32>(light * (2.0 * dir.x), 0.0);
        sum.cy += vec4<f32>(light * (2.0 * dir.y), 0.0);
        sum.cz += vec4<f32>(light * (2.0 * dir.z), 0.0);
    }
    return sum;
}

// The workgroup's sums, the light's as means over all rays.
fn total() -> Part {
    var sum = parts[0];
    for (var i = 1u; i < GROUP; i++) {
        sum.c0 += parts[i].c0;
        sum.cx += parts[i].cx;
        sum.cy += parts[i].cy;
        sum.cz += parts[i].cz;
        sum.sky += parts[i].sky;
    }
    let each = vec4<f32>(vec3<f32>(quotient(1.0, f32(p.rays))), 1.0);
    // The window's sums stay sums (`sky_of`).
    return Part(sum.c0 * each, sum.cx * each, sum.cy * each, sum.cz * each, sum.sky);
}

fn put(o: u32, v: vec4<f32>) {
    out[o] = bitcast<u32>(v.x);
    out[o + 1u] = bitcast<u32>(v.y);
    out[o + 2u] = bitcast<u32>(v.z);
    out[o + 3u] = bitcast<u32>(v.w);
}

// C0, hits | Cx, backs | Cy, lamps | Cz, shadow rays: sixteen words a point. live.rs `probes_of`.
@compute @workgroup_size(64)
fn solve(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let point = point_of(group.x);
    parts[local] = gather_point(point, local);
    workgroupBarrier();
    if local == 0u {
        let sum = total();
        let o = MOMENTS * point;
        put(o, sum.c0);
        put(o + 4u, sum.cx);
        put(o + 8u, sum.cy);
        put(o + 12u, sum.cz);
    }
}

// Whether a half float holds each part, and it is a number, of its bits: |x| <= 65504, the largest half, as
// nvf-rtgi volume.rs `to_half` has it. Infinity and what is no number are above it; no compiler takes this as true.
fn halved(v: vec4<f32>) -> bool {
    return all((bitcast<vec4<u32>>(v) & vec4<u32>(0x7fffffffu)) <= vec4<u32>(0x477fe000u));
}

// The window's sky moments of a point's sums ([design], #3009; nvf-rtgi gather.rs `sky` is the reference), with N
// rays, M of which met nothing (by the structure and by the solver's test), d the direction as given, its y Bevy's
// world up:
//   S0   = M / N                          the share of open sky, 0..1
//   S_up = 2 sum over the misses of d.y / N   twice the mean of (miss) x (d.y), -1..1
// The directions are even over the sphere (nvf-rtgi `directions`, a Fibonacci spiral): an open flat ground point
// (all the lower half met, none of the upper) has S0 = 1/2 and S_up = 1/2, exactly so of 256 rays; a point under an
// infinite roof (and over a ground) 0 and 0; a point beside an infinite wall on such a ground about 1/4 and 1/4; a
// point that meets nothing (open air) 1 and 0. A shader's read of a surface facing n, (S0 + S_up n.y) / (1/2 + n.y/2),
// is then 1 on open flat ground whatever n is.
fn sky_of(sum: Part) -> vec2<f32> {
    let each = quotient(1.0, f32(p.rays));
    return vec2<f32>(times(sum.sky.x, each), times(2.0, times(sum.sky.y, each)));
}

// As nvf-rtgi volume.rs packs a point that is reached: C0, 1 | Cx, v | Cy, 0 | Cz, 0 (v the luminance of C0), at the
// point's texel and `slab_step` further along z for each slab (tables.rs `Points::words`). The four are written
// together or not at all: of a point that a half float cannot hold, or that is no number, none is, as the packing
// refuses it on the CPU. One word a point says which: 1 not written. live.rs `skipped_of`. The shell and the points
// that are not reached are never written.
//
// In the window (`p.window`, [design]) the alphas of slabs 2 and 3 are m S0 and m S_up (`sky_of`), and the kernel
// decides m: 0 where more than a quarter of the surfaces met show their back (inside rock, under the terrain: nvf-rtgi
// `Probe::inside`, backs > hits / 4), or where a half float cannot hold the point; 1 else, a point that met nothing
// too (open air, S0 = 1). A point of m = 0 has its four texels written as 0 (the window's texels are reused as it
// moves, so none keeps an old point's light) and its word is 1 (not held) or 2 (inside). live.rs `inside_of`.
fn store_point(point: u32, sum: Part) {
    let c0 = vec4<f32>(sum.c0.xyz, 1.0);
    let cx = vec4<f32>(sum.cx.xyz, blend(sum.c0.xyz, vec3<f32>(0.2126, 0.7152, 0.0722)));
    var cy = vec4<f32>(sum.cy.xyz, 0.0);
    var cz = vec4<f32>(sum.cz.xyz, 0.0);
    var inside = false;
    if p.window != 0u {
        let s = sky_of(sum);
        cy.w = s.x;
        cz.w = s.y;
        // The hits and the backs are whole numbers below 2^24, exact as f32.
        inside = u32(sum.cx.w) > u32(sum.c0.w) / 4u;
    }
    let held = halved(c0) && halved(cx) && halved(cy) && halved(cz);
    out[point] = select(select(1u, 0u, held), 2u, held && inside);
    let xy = places[point * PLACE + 3u];
    let at = vec3<i32>(i32(xy & 0xffffu), i32(xy >> 16u), i32(places[point * PLACE + 4u]));
    let step = vec3<i32>(0, 0, i32(p.slab_step));
    if held && !inside {
        textureStore(atlas, at, c0);
        textureStore(atlas, at + step, cx);
        textureStore(atlas, at + 2 * step, cy);
        textureStore(atlas, at + 3 * step, cz);
    } else if p.window != 0u {
        for (var k = 0; k < 4; k++) {
            textureStore(atlas, at + k * step, vec4<f32>(0.0));
        }
    }
}

@compute @workgroup_size(64)
fn solve_texture(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let point = point_of(group.x);
    parts[local] = gather_point(point, local);
    workgroupBarrier();
    if local == 0u {
        store_point(point, total());
    }
}

// A test aid for `store_point`'s guard, nothing gathered: sums of 0.25 with one channel (C0 to Cz's red, green and
// blue, by the point's number mod 12) the bits the point's word of `out` held before. live.rs `Target::Guard`.
@compute @workgroup_size(64)
fn guard(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= p.count {
        return;
    }
    let point = point_of(id.x);
    var c = array<f32, 12>(0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25);
    c[point % 12u] = bitcast<f32>(out[point]);
    store_point(point, Part(vec4<f32>(c[0], c[1], c[2], 0.0), vec4<f32>(c[3], c[4], c[5], 0.0), vec4<f32>(c[6], c[7], c[8], 0.0), vec4<f32>(c[9], c[10], c[11], 0.0), vec2<f32>(0.0)));
}

// One ray an invocation: ray i % rays of the batch's point i / rays. live.rs `Answer`.
@compute @workgroup_size(64)
fn replay(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= p.count * p.rays {
        return;
    }
    let point = point_of(id.x / p.rays);
    let sum = gather(position(point), id.x % p.rays, p.rays, near_list(point), true);
    let o = (p.first * p.rays + id.x) * ANSWER;
    out[o] = seen.flags;
    out[o + 1u] = seen.tri;
    out[o + 2u] = bitcast<u32>(seen.t);
    put(o + 3u, vec4<f32>(seen.w, seen.at.x));
    put(o + 7u, vec4<f32>(seen.at.yz, seen.start.xy));
    out[o + 11u] = bitcast<u32>(seen.start.z);
    // What the sum got, so that this is the solve's own light.
    put(o + 12u, vec4<f32>(sum.c0.xyz, 0.0));
    out[o + 15u] = seen.cell;
    out[o + 16u] = seen.lamps;
    out[o + 17u] = seen.shadows;
    out[o + 18u] = seen.free;
    out[o + 19u] = 1u;
}

// A point's hits and, of them, the backs: two words a point. live.rs `reach_of`.
@compute @workgroup_size(64)
fn reach(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let point = point_of(group.x);
    parts[local] = gather(position(point), local, GROUP, near_list(point), false);
    workgroupBarrier();
    if local == 0u {
        var hits = 0u;
        var backs = 0u;
        for (var i = 0u; i < GROUP; i++) {
            hits += u32(parts[i].c0.w);
            backs += u32(parts[i].cx.w);
        }
        out[2u * point] = hits;
        out[2u * point + 1u] = backs;
    }
}

// The solver's triangle test of the batch's point i against primitive i, along direction i % rays. live.rs `Meeting`.
@compute @workgroup_size(64)
fn meetings(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= p.count {
        return;
    }
    let point = point_of(id.x);
    let m = meet(point, position(point), point % p.rays);
    let o = point * MEETING;
    out[o] = u32(m.met);
    out[o + 1u] = bitcast<u32>(m.t);
    put(o + 2u, vec4<f32>(m.w, share(m.w.x, m.sum)));
    out[o + 6u] = bitcast<u32>(share(m.w.y, m.sum));
    out[o + 7u] = bitcast<u32>(share(m.w.z, m.sum));
}
