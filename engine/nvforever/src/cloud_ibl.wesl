// Cloud-Aware Physical Sky IBL Compute Shaders (physical_ibl.rs; Bauer, SIGGRAPH 2019,
// slides 66-68) [documented:
// cited paper]. Clean-room implementation for Physical lighting outdoors only.
//
// Three compute entry points update the persistent EnvironmentMapLight cubemaps in-place:
// 1. `cloud_ibl_compose` (32x32x6): composites a lightweight 10-step macro volumetric cloud
//    + 8 km cirrus pass over the CPU-synthesized clear-sky+ground `base_sky` cubemap,
//    attenuating the specular sun disc/aureole by actual cloud transmittance along each ray.
// 2. `cloud_ibl_diffuse` (16x16x6): 32-tap cosine-weighted Fibonacci hemisphere irradiance
//    convolution matching `physical_ibl.rs::convolve_diffuse`.
// 3. `cloud_ibl_specular` (mips 1..4): GGX importance-sampled specular prefilter matching
//    `physical_ibl.rs::prefilter_specular`.

struct CloudIblUniform {
    // rgb: physical direct sun colour; w: diffuse sky_lut boost (0.85 when physical sky LUT active, else 1.0).
    sun_color: vec4<f32>,
    // xyz: unit sun direction; w: > 0.5 outdoors.
    sun_dir: vec4<f32>,
    // xyz: camera world position (Bevy); w: specular mip level (1..4) for `cloud_ibl_specular`.
    cam_mip: vec4<f32>,
}

struct CloudArchetypeUniform {
    weights: vec4<f32>,
    map_xform: vec4<f32>,
    domain: vec4<f32>,
    light_dir: vec4<f32>,
    sun_color: vec4<f32>,
    sky_upper: vec4<f32>,
    sky_horizon: vec4<f32>,
    ground_bounce: vec4<f32>,
    flash: vec4<f32>,
    flash_pos: vec4<f32>,
    wind: vec4<f32>,
    shape: vec4<f32>,
    shape2: vec4<f32>,
    carve: vec4<f32>,
    lab0: vec4<f32>,
    lab1: vec4<f32>,
    lab2: vec4<f32>,
    lab3: vec4<f32>,
    lab4: vec4<f32>,
    lab5: vec4<f32>,
    lab6: vec4<f32>,
    lab7: vec4<f32>,
    lab8: vec4<f32>,
    lab9: vec4<f32>,
    lab10: vec4<f32>,
    lab11: vec4<f32>,
    lab12: vec4<f32>,
    pad13: vec4<f32>,
    lab14: vec4<f32>,
    lab15: vec4<f32>,
    lab16: vec4<f32>,
    lab17: vec4<f32>,
    lab18: vec4<f32>,
    lab19: vec4<f32>,
    lab20: vec4<f32>,
    lab21: vec4<f32>,
}

// Pass 1 bindings (@group(0): IBL compose inputs/outputs, @group(1): CloudArchetypeGpu).
@group(0) @binding(0) var<uniform> ibl: CloudIblUniform;
@group(0) @binding(1) var base_sky: texture_cube<f32>;
@group(0) @binding(2) var cube_sampler: sampler;
@group(0) @binding(3) var env_diff_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var env_spec_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(5) var target_spec_mip0: texture_storage_2d_array<rgba16float, write>;

@group(1) @binding(0) var<uniform> vc_arch: CloudArchetypeUniform;
@group(1) @binding(1) var vc_archetypes: texture_2d_array<f32>;
@group(1) @binding(2) var vc_height_lut: texture_2d<f32>;
@group(1) @binding(3) var vc_curl_map: texture_2d<f32>;
@group(1) @binding(4) var vc_repeat_sampler: sampler;
@group(1) @binding(5) var vc_clamp_sampler: sampler;
@group(1) @binding(6) var vc_shape_volume: texture_3d<f32>;
@group(1) @binding(7) var vc_detail_volume: texture_3d<f32>;
@group(1) @binding(8) var vc_shadow_field: texture_2d<f32>;

const IBL_TAU: f32 = 6.28318530718;
const IBL_GOLDEN_ANGLE: f32 = 2.3999632;
const IBL_SPEC_MIPS: u32 = 5u;
const IBL_LIP: f32 = 780.0;
const IBL_RAMP_FLOOR: f32 = 0.15;


// The same as in cloud_archetype_march.wesl, word for word (test `per_cloud_terms_are_shared`).
// LAB per-cloud values [design]: value noise on a lattice of ARCH_CLOUD_CELLS cells across the
// archetype maps' repeat, read in the maps' own drifting coordinates (the lean included), so a cloud, its
// shadow and its share of the sky light take the same values. An integer hash only, no texture.
fn arch_hash3(x: u32, y: u32) -> vec3<f32> {
    var h = (x * 0x8da6b343u) ^ (y * 0xd8163841u) ^ 0x2c1b3c6du;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return vec3<f32>(vec3<u32>(h & 1023u, (h >> 11u) & 1023u, (h >> 21u) & 1023u)) * (2.0 / 1023.0) - 1.0;
}

// LAB: one deal of the lattice's values. Deal 0 with salt 0 is `arch_hash3` itself (the values
// before the day keys); a salt gives each cloud a further independent set (1 its body, 2 its
// shape), a deal each day its own (lab15, cloud_archetypes.rs `day_deal_terms`).
fn arch_hash3_deal(x: u32, y: u32, deal: u32, salt: u32) -> vec3<f32> {
    return arch_hash3(x ^ (deal * 0x9e3779b9u) ^ (salt * 0x632be5abu), y + deal * 0x85ebca6bu + salt * 0x27d4eb2fu);
}

// The per-cloud lattice's cells across the maps' repeat (cloud_archetypes.rs `CLOUD_CELLS`).
const ARCH_CLOUD_CELLS: f32 = 13.0;

// `ramp`: where between two lattice points (in cells) the value turns from one to the other.
fn arch_lattice(uv: vec2<f32>, deal: u32, salt: u32, ramp: vec2<f32>) -> vec3<f32> {
    let n = ARCH_CLOUD_CELLS;
    let q = fract(uv) * n;
    let cell = min(floor(q), vec2<f32>(n - 1.0));
    let f = smoothstep(vec2<f32>(ramp.x), vec2<f32>(ramp.y), q - cell);
    let ni = u32(n);
    let c0 = vec2<u32>(cell);
    let c1 = (c0 + vec2<u32>(1u)) % vec2<u32>(ni);
    let v0 = mix(arch_hash3_deal(c0.x, c0.y, deal, salt), arch_hash3_deal(c1.x, c0.y, deal, salt), f.x);
    let v1 = mix(arch_hash3_deal(c0.x, c1.y, deal, salt), arch_hash3_deal(c1.x, c1.y, deal, salt), f.x);
    return mix(v0, v1, f.y);
}

// A cloud's set `salt` of values on the day: the day's deal, turned toward the next day's between
// 21:00 and midnight (lab15.z; the lattice read twice only then).
fn arch_cloud_vars_ramp(uv: vec2<f32>, salt: u32, ramp: vec2<f32>) -> vec3<f32> {
    var v = arch_lattice(uv, u32(vc_arch.lab15.x), salt, ramp);
    if vc_arch.lab15.z > 0.0 {
        v = mix(v, arch_lattice(uv, u32(vc_arch.lab15.y), salt, ramp), vc_arch.lab15.z);
    }
    return v;
}

// The values flat within 0.3 of a cell of each lattice point, turning between.
fn arch_cloud_vars_salted(uv: vec2<f32>, salt: u32) -> vec3<f32> {
    return arch_cloud_vars_ramp(uv, salt, vec2<f32>(0.3, 0.7));
}

fn arch_cloud_vars(uv: vec2<f32>) -> vec3<f32> {
    return arch_cloud_vars_salted(uv, 0u);
}

// LAB thinfade (lab16.x; 0 off) [design]: the share of a column's extinction it keeps by its
// coarse thickness, the map's height over the threshold `d_cap` (0 at a cloud's outline, rising
// smoothly toward its middle; the column's top and its reach across the sky grow with it): from
// `1 - thinfade` at the outline to all of it at `thinstart` (lab16.y) and beyond. Thin outlying
// pieces, small clouds and the low outer ring of big ones let the sky through; the cores of big
// clouds keep their density and their shading. Smooth in space (the map is), so no edge noise.
fn arch_thin_keep(d_cap: f32) -> f32 {
    return 1.0 - vc_arch.lab16.x * (1.0 - smoothstep(0.0, max(vc_arch.lab16.y, 0.05), d_cap));
}

// LAB varsize, tufts, varflat (lab17.xyz; all 0: no shift, factor 1, no lattice) [design]: x a
// shift of the cloud's threshold in units of the coverage window (positive: smaller) and y a factor
// on its column's top. varsize: from the cloud's third set of values (salt 3), up to 0.35 of the
// window either way. tufts: about that share of the sky's clouds shrinks toward its peaks by
// 0.55 (1 - tufts) of the window, the rest grow by 0.55 tufts (the sky's cover about kept), so one
// sky holds small tufts and long merged banks; at 1 every cloud is a tuft and nothing moves. Which
// clouds are tufts comes from the smooth field (`arch_raise_field`, channel y: 70,000-unit cells),
// not from a cloud's own values: the step from tuft to full cloud runs ARCH_TUFT_W either side of
// `arch_tuft_mid(tufts)` in the field's 0..1 value, so the shift changes by at most 0.3125 of the
// window across 5,000 units of ground anywhere (cloud_archetypes.rs `tuft_gradient_bound`): a whole
// cloud shrinks together, one at a region's border is a little smaller on one side, never cut.
// Until 2026-12-13 it was the cloud's own value with a step 0.24 wide, crossed within about 1,400
// units of ground, which cut a cloud's extent with a near-vertical face. `arch_tuft_mid` is the
// field's value with about `tufts` of the sky below it (fitted, within 0.07 for tufts 0.1..0.9),
// -ARCH_TUFT_W at 0 and 1 + ARCH_TUFT_W at 1, so no cloud moves at either end. varflat: from the
// cloud's own values, the top times 1 - 0.55 varflat sqrt(u), most clouds low and wide, the base
// where it was (the height profile is the same function of the height over the top).
const ARCH_TUFT_W: f32 = 0.2;

fn arch_tuft_mid(tufts: f32) -> f32 {
    let d = tufts - 0.5;
    return 0.5 + d * (0.5 + 3.6 * d * d);
}

fn arch_cloud_form(uv: vec2<f32>) -> vec2<f32> {
    if all(vc_arch.lab17.xyz == vec3<f32>(0.0)) {
        return vec2<f32>(0.0, 1.0);
    }
    let cf = arch_cloud_vars_salted(uv, 3u);
    let tufts = clamp(vc_arch.lab17.y, 0.0, 1.0);
    var tuft_shift = 0.0;
    if tufts > 0.0 {
        let mid = arch_tuft_mid(tufts);
        let tuft_u = 0.5 + 0.5 * clamp(arch_raise_field(uv).y, -1.0, 1.0);
        tuft_shift = 0.55 * (1.0 - smoothstep(mid - ARCH_TUFT_W, mid + ARCH_TUFT_W, tuft_u) - tufts);
    }
    let shift = clamp(vc_arch.lab17.x, 0.0, 1.0) * 0.35 * cf.x + tuft_shift;
    let flat_k = 1.0 - 0.55 * clamp(vc_arch.lab17.z, 0.0, 1.0) * sqrt(max(0.5 + 0.5 * cf.z, 0.0));
    return vec2<f32>(shift, flat_k);
}

// LAB fragments (lab17.w; 0 off, no read) [design]: small detached pieces near larger clouds. In a
// ring just outside a cloud's outline (its height over the threshold `d_cap` between -0.5 and
// -0.06 of the window, none at the outline itself so the pieces stand apart) a finer octave of the
// same percentile map cuts small pieces: the map at 3.16 times the frequency, turned by an integer
// matrix (so it repeats and drifts with the maps), its top `0.45 fragments` share. Returns the
// piece's height over the threshold (at most 0.5: small, low and thin) where it beats `d_cap`.
// One more read of the maps (per layer in play), in the ring only.
fn arch_frag_cap(uv: vec2<f32>, d_cap: f32, mip: f32) -> f32 {
    if vc_arch.lab17.w <= 0.0 || d_cap > 0.0 || d_cap <= -0.5 {
        return d_cap;
    }
    let ring = smoothstep(-0.5, -0.32, d_cap) * (1.0 - smoothstep(-0.16, -0.06, d_cap));
    if ring <= 0.0 {
        return d_cap;
    }
    let uv2 = vec2<f32>(3.0 * uv.x + uv.y, 3.0 * uv.y - uv.x) + vec2<f32>(0.373, 0.619);
    let w = vc_arch.weights;
    var pf = 0.0;
    var wf = 0.0;
    if w.x > 0.005 {
        pf += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv2, 0, mip).r;
        wf += w.x;
    }
    if w.y > 0.005 {
        pf += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv2, 1, mip).r;
        wf += w.y;
    }
    if wf <= 0.0 {
        return d_cap;
    }
    let thr_f = 1.0 - 0.45 * clamp(vc_arch.lab17.w, 0.0, 1.0);
    let f = (pf / wf - thr_f) / max(1.0 - thr_f, 0.05);
    return max(d_cap, 0.5 * ring * f);
}

// Scalar first channel of `arch_hash3_deal(x, y, 0u, salt)` for `arch_value2` (bit-identical to
// `arch_hash3_deal(x, y, 0u, salt).x` without unpacking the two unused channels).
fn arch_hash1_salt(x: u32, y: u32, salt: u32) -> f32 {
    var h = ((x ^ (salt * 0x632be5abu)) * 0x8da6b343u)
        ^ ((y + salt * 0x27d4eb2fu) * 0xd8163841u)
        ^ 0x2c1b3c6du;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h & 1023u) * (2.0 / 1023.0) - 1.0;
}

// LAB deck relief and lid (lab18.x relief, lab18.w lidcap; both 0: no hash) [design]: smooth
// value noise in -1..1 on the unit torus, on a lattice of `n` cells (whole numbers) a side, the
// lattice hash's first value (`salt`, deal 0) at the corners (smooth, unlike the per-cloud
// lattice's plateaus).
fn arch_value2(uv: vec2<f32>, n: vec2<f32>, salt: u32) -> f32 {
    let q = fract(uv) * n;
    let c = min(floor(q), n - vec2<f32>(1.0));
    let f = q - c;
    let s = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let ni = vec2<u32>(n);
    let c0 = vec2<u32>(c);
    let c1 = (c0 + vec2<u32>(1u)) % ni;
    let a = arch_hash1_salt(c0.x, c0.y, salt);
    let b = arch_hash1_salt(c1.x, c0.y, salt);
    let d = arch_hash1_salt(c0.x, c1.y, salt);
    let e = arch_hash1_salt(c1.x, c1.y, salt);
    return mix(mix(a, b, s.x), mix(d, e, s.x), s.y);
}

// The overcast and storm deck's relief field at map coordinates `uv` (the deck's own lean, no
// bulge, so it moves with the deck), about -1..1: two octaves of `arch_value2` whose lattices of 6
// by 15 and 14 by 33 cells are laid on coordinates turned by integer matrices (so the field wraps
// with the maps): rolls about 47,000 by 19,000 and 20,000 by 8,500 units, a few kilometres.
fn arch_deck_relief(uv: vec2<f32>) -> f32 {
    if vc_arch.lab18.x <= 0.0 && vc_arch.lab18.w <= 0.0 {
        return 0.0;
    }
    let r = vec2<f32>(uv.x + uv.y, uv.y);
    let r2 = vec2<f32>(uv.x - uv.y, uv.x + 2.0 * uv.y) + vec2<f32>(0.31, 0.17);
    return 0.65 * arch_value2(r, vec2<f32>(6.0, 15.0), 5u) + 0.35 * arch_value2(r2, vec2<f32>(14.0, 33.0), 6u);
}

// LAB deck terms at the relief `rel` (lab18; relief and lidcap 0: 0, 1, 1) [design]: x how far the
// deck's profile is read higher (world units: its base and top come down by it), y its local
// top's factor, z its cover's factor. relief: thick parts (rel over 0) come down by up to 2,600
// units, reach up to 40 % higher and hold up to 25 % more cover; thin parts the reverse, their
// cover down by up to half (a thick deck's cover is mostly held at 1, so only thinning shows:
// thinner, lighter places between the rolls). lidcap: above cloud amount 0.85 the thinnest few
// percent (rel under about -0.55) keep 1 - 0.4 lidcap of their cover: brighter patches, not gaps.
fn arch_deck_terms(rel: f32) -> vec3<f32> {
    let k = vc_arch.lab18.x * rel;
    var cov_k = 1.0 + select(0.50, 0.25, k > 0.0) * k;
    if vc_arch.lab18.w > 0.0 {
        let lid = vc_arch.lab18.w * smoothstep(0.85, 0.95, vc_arch.map_xform.w) * (1.0 - smoothstep(-0.65, -0.45, rel));
        cov_k = cov_k * (1.0 - 0.4 * lid);
    }
    return vec3<f32>(2600.0 * k, 1.0 + 0.40 * k, cov_k);
}

// LAB storm (lab18.z; 0 off) [design]: the share of the slab's lowest 2,700 units that the storm's
// torn low pieces (scud) may fill at the height `above`, under storm deck (its share `w_storm`) of
// cover `cov`: under thick deck only, from 150 to 2,700 units over the floor.
fn arch_scud_band(above: f32, cov: f32, w_storm: f32) -> f32 {
    if vc_arch.lab18.z <= 0.0 || w_storm <= 0.0 {
        return 0.0;
    }
    return vc_arch.lab18.z * w_storm * smoothstep(0.5, 0.9, cov) * smoothstep(150.0, 700.0, above) * (1.0 - smoothstep(1900.0, 2700.0, above));
}

// LAB varheight (lab19.x; 0 off, nothing read) [design]: the fair and broken clouds' base raised
// by a smooth field over the sky, up to ARCH_RAISE_SPAN of the slab at 1 (3,640 units on the fair
// slab of 26,000), less as the overcast and storm deck takes the sky (times 1 - 0.6 its weight).
// The field (`arch_raise_field`) is value noise on a coarse lattice of ARCH_RAISE_CELLS cells a side
// across the maps' repeat (70,000 units), salt 4 channel x (channel y is the tufts', z unused), the
// turn a smoothstep over the whole cell, linear in the value: the base changes by at most 1.5 sqrt 2 x span x slab per cell, 551 units across
// 5,000 units of ground on the fair slab (cloud_archetypes.rs `raise_gradient_bound`), a gently
// tilted base at worst, never a cliff. Until 2026-12-13 it was one value per cloud (the per-cloud
// lattice with a turn in a tenth of a cell) up to 0.40 of the slab, which cut a cloud lying across
// a border with a vertical step of up to 10,400 units. The cloud keeps its own height above its
// raised base unless that would pass the slab's top; then it is squeezed into the slab above its
// base (the callers' `top_c`), so no tower is clipped. Returns the raise as a share of the slab.
// `uv` the column's own map position, without the lean, so a column has one raise at every height.
// The same text in the march, the shadow field and the cloud IBL; cloud_archetypes.rs
// `raise_field` and `cloud_raise` on the CPU.
const ARCH_RAISE_CELLS: f32 = 4.0;
const ARCH_RAISE_SPAN: f32 = 0.14;

fn arch_raise_lattice(uv: vec2<f32>, deal: u32) -> vec3<f32> {
    let n = ARCH_RAISE_CELLS;
    let q = fract(uv) * n;
    let cell = min(floor(q), vec2<f32>(n - 1.0));
    let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), q - cell);
    let ni = u32(n);
    let c0 = vec2<u32>(cell);
    let c1 = (c0 + vec2<u32>(1u)) % vec2<u32>(ni);
    let v0 = mix(arch_hash3_deal(c0.x, c0.y, deal, 4u), arch_hash3_deal(c1.x, c0.y, deal, 4u), f.x);
    let v1 = mix(arch_hash3_deal(c0.x, c1.y, deal, 4u), arch_hash3_deal(c1.x, c1.y, deal, 4u), f.x);
    return mix(v0, v1, f.y);
}

// The day's field, turned toward the next day's between 21:00 and midnight (lab15.z), -1..1 in each
// channel: x the varheight raise, y the tufts (other bits of the same hash, so independent of x).
fn arch_raise_field(uv: vec2<f32>) -> vec3<f32> {
    var v = arch_raise_lattice(uv, u32(vc_arch.lab15.x));
    if vc_arch.lab15.z > 0.0 {
        v = mix(v, arch_raise_lattice(uv, u32(vc_arch.lab15.y)), vc_arch.lab15.z);
    }
    return v;
}

fn arch_cloud_raise(uv: vec2<f32>) -> f32 {
    if vc_arch.lab19.x <= 0.0 {
        return 0.0;
    }
    let v = arch_raise_field(uv).x;
    let deck = clamp(vc_arch.weights.z + vc_arch.weights.w, 0.0, 1.0);
    return clamp(vc_arch.lab19.x, 0.0, 1.0) * ARCH_RAISE_SPAN * (1.0 - 0.6 * deck) * (0.5 + 0.5 * clamp(v, -1.0, 1.0));
}

// Matches `physical_ibl.rs::sample_cube_dir` + `cube_to_world`.
fn ibl_face_world_dir(u: f32, v: f32, face: u32) -> vec3<f32> {
    let sc = 2.0 * u - 1.0;
    let tc = 2.0 * v - 1.0;
    var d = vec3<f32>(0.0, 1.0, 0.0);
    if face == 0u {
        d = vec3<f32>(1.0, -tc, -sc);
    } else if face == 1u {
        d = vec3<f32>(-1.0, -tc, sc);
    } else if face == 2u {
        d = vec3<f32>(sc, 1.0, tc);
    } else if face == 3u {
        d = vec3<f32>(sc, -1.0, -tc);
    } else if face == 4u {
        d = vec3<f32>(sc, -tc, 1.0);
    } else {
        d = vec3<f32>(-sc, -tc, -1.0);
    }
    let n = normalize(d);
    return vec3<f32>(n.x, n.y, -n.z);
}

fn ibl_world_to_cube(w_dir: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(w_dir.x, w_dir.y, -w_dir.z);
}

fn ibl_hg(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_t, 0.015);
    return (1.0 - g2) / (denom * sqrt(denom));
}

fn ibl_shell_roots(origin: vec3<f32>, dir: vec3<f32>, target_h: f32) -> vec3<f32> {
    let twice_r = 2.0 * max(vc_arch.domain.z, 1.0);
    let a = dot(dir.xz, dir.xz) / twice_r;
    let b = dir.y;
    let c = (origin.y - vc_arch.domain.x) - target_h;
    if abs(a) < 1e-10 {
        if abs(b) < 1e-6 {
            return vec3<f32>(0.0);
        }
        let t = -c / b;
        return vec3<f32>(1.0, t, t);
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return vec3<f32>(0.0);
    }
    let s = sqrt(disc);
    let inv = 0.5 / a;
    let r0 = (-b - s) * inv;
    let r1 = (-b + s) * inv;
    return vec3<f32>(1.0, min(r0, r1), max(r0, r1));
}

fn ibl_above(pos: vec3<f32>, cam_xz: vec2<f32>) -> f32 {
    let d = pos.xz - cam_xz;
    let drop = dot(d, d) / (2.0 * max(vc_arch.domain.z, 1.0));
    return pos.y - vc_arch.domain.x + drop;
}

// The overcast and storm deck's share of the clouds' extinction at its weight `w_deck`:
// cloud_archetype_march.wesl `arch_deck_gain`, the same function (the deck fades out over
// ARCH_DECK_CUT..ARCH_DECK_FULL instead of going at the cut) [design, #5492].
const ARCH_DECK_CUT: f32 = 0.005;
const ARCH_DECK_FULL: f32 = 0.02;

fn arch_deck_gain(w_deck: f32) -> f32 {
    return w_deck * smoothstep(ARCH_DECK_CUT, ARCH_DECK_FULL, w_deck);
}

// A layer of the deck is read while its share of the deck's weight is over ARCH_DECK_LAYER_CUT:
// cloud_archetype_march.wesl's gate, the same value (a layer a weather change leaves behind is no
// longer read once it cannot matter; the cover moves by less than the gate when it goes).
const ARCH_DECK_LAYER_CUT: f32 = 0.005;

// Symmetric upper cutoff for the cell path under a heavy overcast/storm deck (matching
// cloud_archetype_march.wesl and cloud_shadow_field.wesl).
const ARCH_CELLS_FULL: f32 = 0.88;
const ARCH_CELLS_CUT: f32 = 0.95;

// Fast macro cloud density + height fraction matching `cloud_shadow_field.wesl::shadow_macro_sigma`
// (2D archetype maps + height LUT only — exact at 32x32 cubemap angular resolution).
fn ibl_macro_density(pos: vec3<f32>, cam_xz: vec2<f32>) -> vec2<f32> {
    let domain_h = max(vc_arch.domain.y, 1.0);
    let above = ibl_above(pos, cam_xz);
    if above <= 0.0 || above >= domain_h {
        return vec2<f32>(0.0);
    }
    let h_norm = above / domain_h;
    let inv_span = vc_arch.map_xform.z;
    let base_uv = pos.xz * inv_span + vc_arch.map_xform.xy;
    let w = vc_arch.weights;
    let w_deck = clamp(w.z + w.w, 0.0, 1.0);

    var sigma_cells = 0.0;
    if w_deck < ARCH_CELLS_CUT {
        let lean_uv = vec2<f32>(1.0, 0.55) * (4200.0 * h_norm * inv_span);
        let uv_c = base_uv + lean_uv;
        var pvr = vec3<f32>(0.0);
        var w_cells = 0.0;
        if w.x > 0.005 {
            pvr += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 0, 2.0).rgb;
            w_cells += w.x;
        }
        if w.y > 0.005 {
            pvr += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 1, 2.0).rgb;
            w_cells += w.y;
        }
        if w_cells > 0.0 {
            let pv = pvr / w_cells;
            let p_b = clamp(0.5 + (pv.x - 0.5) * vc_arch.shape.x, 0.0, 1.0);
            let thr = vc_arch.shape.y;
            let inv_w = 1.0 / max(vc_arch.shape.z, 0.01);
            // LAB varsize/tufts/varflat as arch_density_cells applies them (the fragments are finer
            // than this table's faces and are left out).
            let form = arch_cloud_form(uv_c);
            let d_cap = (p_b - thr) * inv_w - form.x;
            // LAB varheight: the cloud's height over its raised base, as arch_density_cells reads it.
            var raise = 0.0;
            if d_cap > 0.0 {
                raise = arch_cloud_raise(base_uv);
            }
            let above_c = above - raise * domain_h;
            if d_cap > 0.0 && above_c > 0.0 {
                let h_c = select(h_norm, above_c / domain_h, raise > 0.0);
                let tower_exp = max(vc_arch.lab8.x, 0.25);
                let vig = pow(clamp(pv.y, 0.0, 1.0), tower_exp);
                let top = max(mix(vc_arch.shape2.x, vc_arch.shape2.y, vig) * form.y, 0.06);
                let top_c = select(top, min(top, 1.0 - raise), raise > 0.0);
                let h_in = h_c / top_c;
                if h_in < 1.0 {
                    let row = mix(vc_arch.shape2.z, vc_arch.shape2.w, vig);
                    let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_in, (4.5 + row * 3.0) / 8.0), 0.0);
                    let base_d = d_cap - lut.r;
                    if base_d > 0.0 {
                        // LAB carvevar (lab10.z; 0 off) and the cloud's own body terms (varcarve,
                        // vardens) as arch_density_cells applies them. The LAB edge terms are finer
                        // than this table's 32x32 faces and are left out (`ibl_body_terms`: the body
                        // lattice alone, not the edge and shapemix lattices `arch_edge_terms` reads).
                        let edge = ibl_body_terms(uv_c);
                        let carve_k = max(1.0 + vc_arch.lab10.z * mix(2.0 * clamp(pv.z, 0.0, 1.0) - 1.0, edge.carve, vc_arch.lab14.y), 0.2);
                        let c_s = vc_arch.carve.x * carve_k * mix(1.0, 0.55, smoothstep(0.0, 0.25, h_in));
                        let s_post = max(base_d - c_s * 0.48, 0.0);
                        let cap_s = max(1.0 - lut.r, 0.05);
                        let norm_s = clamp(s_post / cap_s, 0.0, 1.0);
                        let det_mean = mix(vc_arch.carve.y, vc_arch.carve.z, lut.b);
                        let det_cut = (1.6 * vc_arch.lab1.x) * (1.0 - det_mean) * 0.55;
                        let s_final = clamp(norm_s - det_cut * (1.0 - norm_s), 0.0, 1.0);
                        let ramp = mix(IBL_RAMP_FLOOR, 1.0, smoothstep(0.0, 0.50, s_final));
                        let base_fade = smoothstep(0.0, IBL_LIP, above_c);
                        let top_fade = smoothstep(0.0, IBL_LIP, (top_c - h_c) * domain_h);
                        let mantle = exp2(-vc_arch.carve.w * (1.0 - ramp));
                        sigma_cells = vc_arch.ground_bounce.w * mantle * base_fade * top_fade * edge.dens * arch_thin_keep(d_cap);
                    }
                }
            }
        }
        sigma_cells *= (1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck));
    }

    var sigma_deck = 0.0;
    if w_deck > ARCH_DECK_CUT {
        let lean_uv = vec2<f32>(1.0, 0.55) * (2400.0 * h_norm * inv_span);
        let uv_d = base_uv + lean_uv;
        let cov_gain = mix(0.76, 1.18, smoothstep(0.08, 0.90, vc_arch.map_xform.w));
        var m = vec3<f32>(0.0);
        if w.z > ARCH_DECK_LAYER_CUT * w_deck {
            let d = textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_d, 2, 2.0).rgb;
            m += (w.z / w_deck) * vec3<f32>(clamp(d.r * cov_gain, 0.0, 1.0), d.g, d.b);
        }
        if w.w > ARCH_DECK_LAYER_CUT * w_deck {
            let a = textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_d, 3, 2.0).rgb;
            m += (w.w / w_deck) * vec3<f32>(clamp(a.r * cov_gain, 0.0, 1.0), a.g, a.b);
        }
        // LAB relief and lidcap (lab18.xw; both 0: as before), as arch_density_deck applies them.
        var above_d = above;
        var h_d = h_norm;
        var top_k = 1.0;
        if vc_arch.lab18.x > 0.0 || vc_arch.lab18.w > 0.0 {
            let deck = arch_deck_terms(arch_deck_relief(uv_d));
            above_d = above + deck.x;
            h_d = clamp(above_d / domain_h, 0.0, 1.0);
            top_k = deck.y;
            m.x = m.x * deck.z;
        }
        if m.x > 0.02 {
            // LAB relief: closed before the slab's top, and its base fade from the floor, as
            // arch_density_deck has them.
            let h_top = min(1.0, (domain_h + (above_d - above)) / domain_h);
            let base_lo = max(-(above_d - above), 0.0);
            let local_top = min(max(mix(0.24, 1.0, m.y) * top_k, 0.16), h_top);
            let h_in = h_d / local_top;
            if h_in < 1.0 {
                let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_in, (0.5 + clamp(m.z, 0.0, 1.0) * 3.0) / 8.0), 0.0);
                let prof = lut.r;
                if prof > 0.01 {
                    let s_eff = clamp(m.x * prof - 0.18, 0.0, 1.0);
                    let base_fade = smoothstep(base_lo, base_lo + 900.0, above);
                    let top_fade = smoothstep(0.0, 1100.0, (local_top - h_d) * domain_h);
                    let ramp = mix(0.18, 1.0, smoothstep(0.0, 0.55, s_eff));
                    let stops = clamp(vc_arch.carve.w * 0.72, 2.2, 4.0);
                    let deck_scale = mix(0.68, 0.95, clamp(w.w / w_deck, 0.0, 1.0));
                    sigma_deck = vc_arch.ground_bounce.w * deck_scale * exp2(-stops * (1.0 - ramp)) * base_fade * top_fade;
                }
            }
            // LAB storm (lab18.z; 0 off): the scud's mean, as the shadow field.
            sigma_deck += vc_arch.ground_bounce.w * 0.8 * 0.25 * arch_scud_band(above, clamp(m.x, 0.0, 1.0), clamp(w.w / w_deck, 0.0, 1.0));
        }
    }

    return vec2<f32>((1.0 - w_deck) * sigma_cells + arch_deck_gain(w_deck) * sigma_deck, h_norm);
}

// cloud_archetype_march.wesl `arch_edge_terms`'s `dens` and `carve` alone, by the same expressions:
// the two terms the table uses (the edge terms are finer than its faces), without the per-cloud
// edge lattice and the shapemix lattice.
struct IblBody {
    dens: f32,
    carve: f32,
}

fn ibl_body_terms(uv: vec2<f32>) -> IblBody {
    var e: IblBody;
    e.dens = 1.0;
    e.carve = 0.0;
    if any(vc_arch.lab14 != vec4<f32>(0.0)) {
        let cw = arch_cloud_vars_salted(uv, 1u);
        e.dens = 1.0 - vc_arch.lab14.x * (0.5 + 0.5 * cw.x);
        e.carve = cw.y;
    }
    return e;
}

// LAB deckshade (lab18.y; 0 off): cloud_archetype_march.wesl `arch_deck_shade`, the same function
// (the centre tap given from the read the light already made at the same place).
const ARCH_SHADE_REACH: f32 = 18000.0;

fn arch_deck_shade(uv: vec2<f32>, here_a: f32) -> f32 {
    let r = ARCH_SHADE_REACH * vc_arch.map_xform.z;
    var here = here_a;
    if here < 0.0 {
        here = textureSampleLevel(vc_shadow_field, vc_repeat_sampler, uv, 0.0).a;
    }
    let around = 0.25 * (textureSampleLevel(vc_shadow_field, vc_repeat_sampler, uv + vec2<f32>(r, 0.4 * r), 0.0).a
        + textureSampleLevel(vc_shadow_field, vc_repeat_sampler, uv + vec2<f32>(-0.4 * r, r), 0.0).a
        + textureSampleLevel(vc_shadow_field, vc_repeat_sampler, uv + vec2<f32>(-r, -0.4 * r), 0.0).a
        + textureSampleLevel(vc_shadow_field, vc_repeat_sampler, uv + vec2<f32>(0.4 * r, -r), 0.0).a);
    let rel = (here - around) / max(around, 2.0);
    return mix(1.0, clamp(1.0 - rel, 0.4, 1.6), clamp(vc_arch.lab18.y, 0.0, 1.0));
}

fn ibl_trace_clouds(origin: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    if dir.y <= 0.005 || vc_arch.sky_upper.w < 0.5 || vc_arch.map_xform.w <= 0.002 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let domain_h = max(vc_arch.domain.y, 1.0);
    let max_dist = min(vc_arch.domain.w, 460000.0);
    let r_bot = ibl_shell_roots(origin, dir, 0.0);
    let r_top = ibl_shell_roots(origin, dir, domain_h);
    if r_bot.x < 0.5 || r_bot.z <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let t_start = max(select(r_bot.y, r_bot.z, r_bot.y <= 0.0), 0.0);
    var t_end = max_dist;
    if r_top.x > 0.5 && r_top.z > t_start {
        t_end = min(select(r_top.y, r_top.z, r_top.y <= t_start), max_dist);
    }

    let cos_t = clamp(dot(dir, vc_arch.light_dir.xyz), -1.0, 1.0);
    let day = smoothstep(0.05, 0.55, vc_arch.light_dir.w);
    let night_w = 1.0 - smoothstep(0.02, 0.25, vc_arch.light_dir.w);
    let overcast_w = clamp(vc_arch.weights.z + vc_arch.weights.w, 0.0, 1.0);
    let sunup = smoothstep(0.0, 0.35, vc_arch.light_dir.y);
    let inv_span = vc_arch.map_xform.z;
    let reach = max(vc_arch.lab0.z, 0.05);
    let b2 = mix(vc_arch.lab0.w, min(vc_arch.lab0.w, 0.17), night_w);
    let p0 = min(ibl_hg(cos_t, vc_arch.lab3.x), vc_arch.lab3.w);
    let p1 = min(ibl_hg(cos_t, min(vc_arch.lab3.y, 0.25)), vc_arch.lab3.w);
    let flash_peak = max(vc_arch.flash.r, max(vc_arch.flash.g, vc_arch.flash.b));

    var accum = vec3<f32>(0.0);
    var trans = 1.0;

    if t_end > t_start + 50.0 {
        let steps = 10u;
        let dt = (t_end - t_start) / f32(steps);
        for (var i: u32 = 0u; i < steps; i++) {
            if trans < 0.02 {
                break;
            }
            let t = t_start + (f32(i) + 0.5) * dt;
            let pos = origin + dir * t;
            let samp = ibl_macro_density(pos, origin.xz);
            let sigma = samp.x * smoothstep(max_dist, max_dist * 0.72, t);
            if sigma > 1e-6 {
                let h_norm = samp.y;
                let sh_uv = pos.xz * inv_span + vc_arch.map_xform.xy;
                let sh = textureSampleLevel(vc_shadow_field, vc_repeat_sampler, sh_uv, 0.0);
                var tau_macro = 0.0;
                if h_norm <= 0.06 {
                    tau_macro = sh.r;
                } else if h_norm <= 0.36 {
                    tau_macro = mix(sh.r, sh.g, (h_norm - 0.06) / 0.30);
                } else if h_norm <= 0.68 {
                    tau_macro = mix(sh.g, sh.b, (h_norm - 0.36) / 0.32);
                } else {
                    tau_macro = mix(sh.b, 0.0, (h_norm - 0.68) / 0.32);
                }
                let tau_sun = tau_macro * reach;
                let tau_up = sh.a * pow(max(1.0 - h_norm, 0.0), 1.25) * max(vc_arch.lab2.y, 0.05);
                let sky_ao = mix(0.28, 1.0, exp(-0.42 * tau_up));
                let back = vc_arch.lab2.x * 0.65 * mix(1.0, 0.52, night_w);
                let two = max(p0, back) * exp(-tau_sun) + vc_arch.lab3.z * max(p1, back) * exp(-b2 * tau_sun)
                    + vc_arch.lab7.y * exp(-vc_arch.lab7.x * tau_sun);
                let direct = vc_arch.sun_color.rgb * (0.29 * two * vc_arch.lab1.z);
                let zenith_amb = vc_arch.sky_upper.rgb * (0.35 + 0.65 * h_norm) * sky_ao * 0.80;
                let ring_amb = vc_arch.sky_horizon.rgb * (1.0 - 0.55 * h_norm) * mix(0.35, 1.0, exp(-0.35 * tau_sun))
                    * mix(0.45, 0.14, smoothstep(0.55, 1.0, sunup));
                let ground_amb = vc_arch.ground_bounce.rgb * (0.05 * (1.0 - h_norm));
                let amb_gain = mix(2.2 * pow(0.13, sunup), 1.35, night_w) * vc_arch.lab1.y;
                // Known limit: cloud_archetype_march.wesl's cells take their sky light times
                // exp(-ambk tau) (lab5.y, shipped 0.18) and the ground bounce times `ground`
                // (lab4.z, shipped 1.4) by 0.5..1; this light takes neither (no shade from below,
                // a fixed 0.60 for the bounce) [code], so the scene's light from cloud bases is
                // presumably somewhat brighter than the clouds drawn [hypothesis: not measured].
                // Not matched: that would change the scene's lighting, not yet looked at [design].
                let cell_lit = direct + (zenith_amb * 1.15 + ring_amb * 0.90 + ground_amb * 0.60) * amb_gain;
                let ov_sky = mix(vc_arch.sky_horizon.rgb, vc_arch.sky_upper.rgb, 0.45 + 0.30 * h_norm);
                let ov_occ = mix(0.28, 1.0, exp(-0.44 * tau_sun * 0.72)) * mix(0.42, 1.0, sky_ao);
                var ov_lit = direct * 1.05 + ov_sky * (0.60 + 0.55 * h_norm) * ov_occ * 0.64;
                // LAB deckshade and storm (lab18.yz; 0 off): as cloud_archetype_march.wesl darkens the
                // deck (the storm share's light, and its floor by the height in the slab here, the
                // lowest 12 %; the scud is in the density's mean only). Without a deck the mix
                // below takes `cell_lit` alone: skipped.
                if (vc_arch.lab18.y > 0.0 || vc_arch.lab18.z > 0.0) && overcast_w > ARCH_DECK_CUT {
                    let w_storm_l = clamp(vc_arch.weights.w / max(vc_arch.weights.z + vc_arch.weights.w, 1e-5), 0.0, 1.0);
                    let floor_k = 1.0 - 0.40 * vc_arch.lab18.z * w_storm_l * (1.0 - smoothstep(0.0, 0.12, h_norm));
                    let storm_k = 1.0 - 0.30 * vc_arch.lab18.z * w_storm_l;
                    var shade = 1.0;
                    if vc_arch.lab18.y > 0.0 {
                        shade = arch_deck_shade(sh_uv, sh.a);
                    }
                    ov_lit = ov_lit * (shade * floor_k * storm_k);
                }
                var lit = mix(cell_lit, ov_lit, overcast_w);
                if flash_peak > 1e-4 {
                    let d_f = length(vc_arch.flash_pos.xyz - pos);
                    lit += vc_arch.flash.rgb * (0.16 + 1.8 * exp(-d_f * max(vc_arch.flash_pos.w, 1e-6)));
                }
                let step_t = exp(-sigma * dt);
                accum += trans * (1.0 - step_t) * lit;
                trans *= step_t;
            }
        }
    }

    // Analytical 8 km cirrus veil contribution for upper-hemisphere sky IBL.
    let cirrus_strength = vc_arch.sky_horizon.w;
    if trans > 0.05 && cirrus_strength > 0.01 && dir.y > 0.02 {
        let rc = ibl_shell_roots(origin, dir, domain_h + 20000.0);
        if rc.x > 0.5 && rc.z > 0.0 {
            let tc = select(rc.y, rc.z, rc.y <= 0.0);
            if tc > 0.0 && tc < 420000.0 {
                let hit_xz = (origin + dir * tc).xz;
                let uv_c = hit_xz * 0.68 * inv_span + vc_arch.map_xform.xy;
                let w = vc_arch.weights;
                var c_a = 0.0;
                if w.x > 0.005 { c_a += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 0, 2.0).a; }
                if w.y > 0.005 { c_a += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 1, 2.0).a; }
                if w.z > 0.005 { c_a += w.z * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 2, 2.0).a; }
                if w.w > 0.005 { c_a += w.w * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv_c, 3, 2.0).a; }
                let alpha = clamp(c_a * cirrus_strength * 0.42 * vc_arch.lab5.w * smoothstep(420000.0, 190000.0, tc), 0.0, 0.35);
                if alpha > 1e-4 {
                    let ph_c = min(mix(0.62, ibl_hg(cos_t, 0.64), 0.50), 2.8);
                    let c_col = vc_arch.sun_color.rgb * (0.58 * ph_c) + mix(vc_arch.sky_horizon.rgb, vc_arch.sky_upper.rgb, 0.45) * 0.42;
                    accum += trans * c_col * alpha;
                    trans *= (1.0 - alpha);
                }
            }
        }
    }

    // Clamp to keep half-float cubemap finite and well-behaved for GGX prefiltering.
    return vec4<f32>(clamp(accum, vec3<f32>(0.0), vec3<f32>(256.0)), clamp(trans, 0.0, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cloud_ibl_compose(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= 32u || gid.y >= 32u || gid.z >= 6u {
        return;
    }
    let u = (f32(gid.x) + 0.5) / 32.0;
    let v = (f32(gid.y) + 0.5) / 32.0;
    let dir = ibl_face_world_dir(u, v, gid.z);
    let base = textureSampleLevel(base_sky, cube_sampler, ibl_world_to_cube(dir), 0.0).rgb;

    let horizon_vis = smoothstep(-0.08, 0.15, ibl.sun_dir.y);
    let ground_mask = smoothstep(-0.05, 0.02, dir.y);
    let cos_s = clamp(dot(dir, ibl.sun_dir.xyz), 0.0, 1.0);
    let aureole = 0.22 * pow(cos_s, 12.0) + 1.2 * pow(cos_s, 64.0);
    let disc = smoothstep(0.9985, 0.9996, cos_s) * 8.0;
    let sun_term = ibl.sun_color.rgb * (horizon_vis * ground_mask * (aureole + disc));

    let clouds = ibl_trace_clouds(ibl.cam_mip.xyz, dir);
    let cloud_t = clouds.a;
    let cloud_rgb = clouds.rgb;

    let overcast_cover = clamp((vc_arch.weights.z + vc_arch.weights.w) * vc_arch.map_xform.w, 0.0, 1.0);
    let ground_atten = select(1.0, mix(1.0, 0.78, overcast_cover), dir.y < 0.0);

    let diff_col = max((base * ibl.sun_color.w * ground_atten) * cloud_t + cloud_rgb * 0.85, vec3<f32>(0.0));
    let spec_col = max((base * ground_atten) * cloud_t + cloud_rgb + sun_term * cloud_t, vec3<f32>(0.0));

    let px = vec2<i32>(gid.xy);
    let layer = i32(gid.z);
    textureStore(env_diff_out, px, layer, vec4<f32>(diff_col, 1.0));
    textureStore(env_spec_out, px, layer, vec4<f32>(spec_col, 1.0));
    textureStore(target_spec_mip0, px, layer, vec4<f32>(spec_col, 1.0));
}

// Pass 2 & 3 bindings (@group(0): shared uniform + sampler at 0 & 2, source cube at 6, dst array at 7).
@group(0) @binding(6) var conv_src: texture_cube<f32>;
@group(0) @binding(7) var conv_dst: texture_storage_2d_array<rgba16float, write>;

fn ibl_tangent_basis(n: vec3<f32>) -> mat2x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let bt = vec3<f32>(b, s + n.y * n.y * a, -n.y);
    return mat2x3<f32>(t, bt);
}

fn ibl_radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = (bits_in << 16u) | (bits_in >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064e-10;
}

@compute @workgroup_size(8, 8, 1)
fn cloud_ibl_diffuse(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= 16u || gid.y >= 16u || gid.z >= 6u {
        return;
    }
    let u = (f32(gid.x) + 0.5) / 16.0;
    let v = (f32(gid.y) + 0.5) / 16.0;
    let n = ibl_face_world_dir(u, v, gid.z);
    let basis = ibl_tangent_basis(n);
    let t = basis[0];
    let b = basis[1];
    var sum = vec3<f32>(0.0);
    for (var i: u32 = 0u; i < 32u; i++) {
        let r2 = (f32(i) + 0.5) / 32.0;
        let sin_theta = sqrt(r2);
        let cos_theta = sqrt(max(1.0 - r2, 0.0));
        let phi = f32(i) * IBL_GOLDEN_ANGLE;
        let l = normalize(t * (sin_theta * cos(phi)) + b * (sin_theta * sin(phi)) + n * cos_theta);
        sum += textureSampleLevel(conv_src, cube_sampler, ibl_world_to_cube(l), 0.0).rgb;
    }
    textureStore(conv_dst, vec2<i32>(gid.xy), i32(gid.z), vec4<f32>(sum / 32.0, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cloud_ibl_specular(@builtin(global_invocation_id) gid: vec3<u32>) {
    let mip = u32(round(ibl.cam_mip.w));
    let side = max(32u >> mip, 1u);
    if gid.x >= side || gid.y >= side || gid.z >= 6u {
        return;
    }
    let u = (f32(gid.x) + 0.5) / f32(side);
    let v = (f32(gid.y) + 0.5) / f32(side);
    let n = ibl_face_world_dir(u, v, gid.z);
    let pr = f32(mip) / f32(IBL_SPEC_MIPS - 1u);
    let alpha = max(pr * pr, 0.045 * 0.045);
    let a2 = alpha * alpha;
    var sample_count = 64u;
    if mip == 1u {
        sample_count = 32u;
    } else if mip == 2u {
        sample_count = 48u;
    }
    let basis = ibl_tangent_basis(n);
    let t = basis[0];
    let b = basis[1];
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i: u32 = 0u; i < sample_count; i++) {
        let xi_u = f32(i) / f32(sample_count);
        let xi_v = ibl_radical_inverse_vdc(i);
        let phi = IBL_TAU * xi_u;
        let cos_theta = sqrt(max((1.0 - xi_v) / (1.0 + (a2 - 1.0) * xi_v), 0.0));
        let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
        let h = t * (sin_theta * cos(phi)) + b * (sin_theta * sin(phi)) + n * cos_theta;
        let l = normalize(2.0 * dot(n, h) * h - n);
        let ndl = max(dot(n, l), 0.0);
        if ndl > 0.0 {
            sum += textureSampleLevel(conv_src, cube_sampler, ibl_world_to_cube(l), 0.0).rgb * ndl;
            weight += ndl;
        }
    }
    let out_col = select(
        textureSampleLevel(conv_src, cube_sampler, ibl_world_to_cube(n), 0.0).rgb,
        sum / weight,
        weight > 0.0,
    );
    textureStore(conv_dst, vec2<i32>(gid.xy), i32(gid.z), vec4<f32>(out_col, 1.0));
}
