// Periodic 256x256 GPU Blurred Cloud Shadow Field (cloud_archetypes.rs; Bauer, SIGGRAPH 2019,
// slides 33-36) [documented: cited
// paper]. Clean-room implementation for Physical lighting only.
//
// Parameterized in map-UV space [0, 1)^2 so shadows drift pixel-rigidly with the clouds, wrap
// seamlessly across ARCHETYPE_WORLD_SPAN, and capture long-range cloud-on-cloud shadows at low
// sun without camera-motion swimming or per-ray shadow flicker.
//
// Channels stored in `shadow_out` (RGBA16Float):
// - R: macro optical depth toward light_dir from h_norm = 0.06 to 1.0
// - G: macro optical depth toward light_dir from h_norm = 0.36 to 1.0
// - B: macro optical depth toward light_dir from h_norm = 0.68 to 1.0
// - A: macro vertical sky-occlusion optical depth straight up from h_norm = 0.06 to 1.0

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

const SHADOW_SIZE: u32 = 256u;
const ARCH_LIP: f32 = 780.0;
const ARCH_RAMP_FLOOR: f32 = 0.15;
const ARCH_EDGE_FALLBACK: f32 = 0.45;
// cloud_archetype_march.wesl `ARCH_EDGE_THIN`.
const ARCH_EDGE_THIN: f32 = 0.85;
const ARCH_DETAIL_GAIN: f32 = 1.6;
// cloud_archetype_march.wesl `ARCH_VAPOUR_FADE`.
const ARCH_VAPOUR_FADE: f32 = 0.1;

@group(0) @binding(0) var<uniform> vc_arch: CloudArchetypeUniform;
@group(0) @binding(1) var vc_archetypes: texture_2d_array<f32>;
@group(0) @binding(2) var vc_height_lut: texture_2d<f32>;
@group(0) @binding(3) var vc_repeat_sampler: sampler;
@group(0) @binding(4) var vc_clamp_sampler: sampler;
@group(0) @binding(5) var shadow_out: texture_storage_2d<rgba16float, write>;

fn shadow_sample_cells(uv: vec2<f32>) -> vec3<f32> {
    let w = vc_arch.weights;
    var pvr = vec3<f32>(0.0);
    var w_cells = 0.0;
    if w.x > 0.005 {
        pvr += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 0, 1.0).rgb;
        w_cells += w.x;
    }
    if w.y > 0.005 {
        pvr += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 1, 1.0).rgb;
        w_cells += w.y;
    }
    if w_cells <= 0.0 {
        return vec3<f32>(0.0);
    }
    return pvr / w_cells;
}

// The same as in cloud_archetype_march.wesl, word for word (test `per_cloud_terms_are_shared`).
// LAB per-cloud values [design]: value noise on a lattice of ARCH_CLOUD_CELLS cells across the
// archetype maps' repeat (13: about 21,500 units, a cloud's size), read in the maps' own drifting coordinates
// (`uv`, the lean included, the bulge left out), so a cloud carries its values as it drifts. The
// weights stay flat over the middle 60 % around each lattice point and blend between 0.3 and 0.7
// of a cell, so a cloud mostly holds one value and one over a border blends, with no seam; the
// lattice wraps with the maps. An integer hash only, no texture. Three independent values, -1..1.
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

// One cloud's edge terms: the LAB centre values (lab9) moved within the range (lab12.x, varsoft;
// its other three components unused, 0) by the cloud's own values. The range at 0 skips the hash and gives each
// term its centre value as the march read it before the per-cloud ranges existed. The body terms likewise (lab14; all 0:
// density multiplier 1, warp factor 1, the coarse shape lookup's share `shapemix`, no lattice):
// `dens` the cloud's density multiplier (vardens), `carve` its own value for the carve's swing
// (varcarve), `warp` its shapewarp factor (varwarp), `mix_share` its shapemix (varmix).
struct ArchEdge {
    feather: f32,
    vapour: f32,
    toe: f32,
    dens: f32,
    carve: f32,
    warp: f32,
    mix_share: f32,
}

fn arch_edge_terms(uv: vec2<f32>) -> ArchEdge {
    var e: ArchEdge;
    e.dens = 1.0;
    e.carve = 0.0;
    e.warp = 1.0;
    e.mix_share = vc_arch.lab11.x;
    if any(vc_arch.lab14 != vec4<f32>(0.0)) {
        let cw = arch_cloud_vars_salted(uv, 1u);
        e.dens = 1.0 - vc_arch.lab14.x * (0.5 + 0.5 * cw.x);
        e.carve = cw.y;
        e.warp = max(1.0 + vc_arch.lab14.z * cw.z, 0.0);
        if vc_arch.lab14.w > 0.0 {
            let cm = arch_cloud_vars_salted(uv, 2u);
            e.mix_share = clamp(vc_arch.lab11.x * (1.0 + vc_arch.lab14.w * cm.x), 0.0, 1.0);
        }
    }
    e.vapour = max(vc_arch.lab9.y, 0.0);
    if all(vc_arch.lab12 == vec4<f32>(0.0)) {
        e.feather = vc_arch.lab9.x;
        e.toe = max(vc_arch.lab9.z, 0.02);
        return e;
    }
    let cv = arch_cloud_vars(uv);
    // varsoft (x): edge softness.
    e.feather = clamp(vc_arch.lab9.x * (1.0 + 0.7 * vc_arch.lab12.x * cv.x), 0.0, 1.0);
    e.toe = max(vc_arch.lab9.z * (1.0 + 0.5 * vc_arch.lab12.x * cv.x), 0.02);
    return e;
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
// cloud_archetype_march.wesl): eases the small remaining cell share smoothly to zero over
// ARCH_CELLS_FULL..ARCH_CELLS_CUT so heavy overcast skips unused cell work 1:1 with the march.
const ARCH_CELLS_FULL: f32 = 0.88;
const ARCH_CELLS_CUT: f32 = 0.95;

fn shadow_macro_sigma(uv: vec2<f32>, h_norm: f32) -> f32 {
    if h_norm <= 0.0 || h_norm >= 1.0 {
        return 0.0;
    }
    let domain_h = max(vc_arch.domain.y, 1.0);
    let above = h_norm * domain_h;
    let inv_span = vc_arch.map_xform.z;
    let w = vc_arch.weights;
    let w_deck = clamp(w.z + w.w, 0.0, 1.0);

    var sigma_cells = 0.0;
    if w_deck < ARCH_CELLS_CUT {
        let lean_uv = vec2<f32>(1.0, 0.55) * (4200.0 * h_norm * inv_span);
        let pv = shadow_sample_cells(uv + lean_uv);
        let p_b = clamp(0.5 + (pv.x - 0.5) * vc_arch.shape.x, 0.0, 1.0);
        let thr = vc_arch.shape.y;
        let inv_w = 1.0 / max(vc_arch.shape.z, 0.01);
        // Exact early-out before `arch_cloud_form`'s hashes (matching cloud_archetype_march.wesl).
        let d_hi = (p_b - thr) * inv_w + 0.35 * clamp(vc_arch.lab17.x, 0.0, 1.0) + 0.55 * clamp(vc_arch.lab17.y, 0.0, 1.0) + 1e-3;
        if d_hi > select(0.0, -0.5, vc_arch.lab17.w > 0.0) {
            let form = arch_cloud_form(uv + lean_uv);
            // LAB fragments: the pieces read at the cells' own level here (1), as the march reads them
            // one level above its map's.
            let d_cap0 = (p_b - thr) * inv_w - form.x;
            let d_cap = arch_frag_cap(uv + lean_uv, d_cap0, 1.0);
            // A fragment (a piece the ring cut outside a cloud's own outline, `d_cap0` under 0): the
            // march draws it where the shape and detail noise dip under their means, so the means a
            // cloud body is carved by here would take all of it (its profile is at most 0.5). It is
            // carved by a third of them, so its shadow keeps about what the march shows [design;
            // the share a guess, not measured]. 1 for every cloud body (always without `fragments`).
            let frag_k = select(1.0, 0.35, d_cap0 <= 0.0);
            // LAB varheight: the cloud's height over its raised base, as arch_density_cells reads it.
            var raise = 0.0;
            if d_cap > 0.0 {
                raise = arch_cloud_raise(uv);
            }
            let above_c = above - raise * domain_h;
            if d_cap > 0.0 && above_c > 0.0 {
                let h_c = select(h_norm, above_c / domain_h, raise > 0.0);
                let tower_exp = max(vc_arch.lab8.x, 0.25);
                let vig = pow(clamp(pv.y, 0.0, 1.0), tower_exp);
                let regime = clamp(pv.z, 0.0, 1.0);
                let top = clamp(mix(vc_arch.shape2.x, vc_arch.shape2.y, vig) * mix(0.84, 1.18, regime) * form.y, 0.06, 1.0);
                let top_c = select(top, min(top, 1.0 - raise), raise > 0.0);
                let h_local = h_c / top_c;
                if h_local < 1.0 {
                    let row = clamp(mix(vc_arch.shape2.z, vc_arch.shape2.w, vig) + (regime - 0.5) * 0.44, 0.0, 1.0);
                    let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_local, (4.5 + row * 3.0) / 8.0), 0.0);
                    let lip = clamp(1.0 - above_c / ARCH_LIP, 0.0, 1.0);
                    // An enlarged cloud closes at its top as in arch_density_cells (not a fragment).
                    let close_k = select(0.0, max(-form.x, 0.0), d_cap0 > 0.0);
                    let d_prof = min(d_cap - (1.0 - thr) * inv_w * max(lut.r, 0.55 * lip * lip) - close_k * lut.r, 1.0);
                    if d_prof > 0.0 {
                        let z_soft = max(0.35 + 1.4 * lut.g, 1.0);
                        // Mean shape removal (~0.46) and mean detail removal (carve.yz) so the macro
                        // shadow matches the average extinction of the 3D-carved cloud volume. The LAB
                        // edge and variety terms as arch_density_cells applies them (lab9, lab10.zw).
                        let edge = arch_edge_terms(uv + lean_uv);
                        let carve_k = max(1.0 + vc_arch.lab10.z * mix(2.0 * regime - 1.0, edge.carve, vc_arch.lab14.y), 0.2);
                        let c_s = vc_arch.carve.x * carve_k * 0.46 * frag_k;
                        let raw1 = (d_prof - c_s) / max(z_soft - c_s, ARCH_RAMP_FLOOR);
                        let vapour = edge.vapour * smoothstep(0.0, ARCH_VAPOUR_FADE, d_prof);
                        if raw1 > -vapour {
                            let s1 = clamp(raw1, 0.0, 1.0);
                            let wisp = lut.b;
                            let f_bil = clamp(0.5 + 0.8 * s1 - 1.2 * wisp, 0.0, 1.0);
                            let n_d = mix(vc_arch.carve.y, vc_arch.carve.z, f_bil);
                            let c_d = mix(0.60, 0.80, wisp) * n_d * (ARCH_DETAIL_GAIN * vc_arch.lab1.x) * frag_k;
                            let s2raw = (min(raw1, 1.0) - c_d) / max(1.0 - vc_arch.lab5.z * c_d, 0.25);
                            let s2 = clamp(s2raw, 0.0, 1.0);
                            if s2raw > -vapour {
                                var z_edge = select(
                                    select(ARCH_EDGE_FALLBACK, vc_arch.lab0.y, vc_arch.lab0.y > 0.0),
                                    clamp(1.4 * lut.g, 0.22, 1.0),
                                    vc_arch.lab0.y < 0.0,
                                );
                                if vc_arch.lab7.z > 0.0 && vc_arch.lab7.w > 0.0 {
                                    let regime_soft = smoothstep(0.55, 0.95, regime) * 0.14;
                                    let edge_h = mix(vc_arch.lab7.w, vc_arch.lab7.z, smoothstep(0.06, 0.55, h_local)) + regime_soft;
                                    let body_firm = smoothstep(0.10, 0.55, d_cap);
                                    z_edge = clamp(mix(max(vc_arch.lab7.w, ARCH_EDGE_THIN), edge_h, body_firm), 0.10, 1.0);
                                }
                                if edge.feather > 0.0 {
                                    z_edge = mix(max(z_edge, ARCH_EDGE_THIN), z_edge, smoothstep(0.0, edge.feather, s2));
                                }
                                let z_c = max(z_edge, 0.05);
                                let s3 = clamp((s2raw + vapour * z_c) / (z_c * (1.0 + vapour)), 0.0, 1.0);
                                sigma_cells = vc_arch.ground_bounce.w * exp2(-vc_arch.carve.w * (1.0 - s3))
                                    * smoothstep(0.0, edge.toe, s3) * smoothstep(0.0, 600.0, above_c) * edge.dens * arch_thin_keep(d_cap);
                            }
                        }
                    }
                }
            }
        }
        sigma_cells *= (1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck));
    }

    var sigma_deck = 0.0;
    if w_deck > ARCH_DECK_CUT {
        let cov_gain = mix(0.76, 1.18, smoothstep(0.08, 0.90, vc_arch.map_xform.w));
        let w_storm = clamp(w.w / w_deck, 0.0, 1.0);
        let lean_uv = vec2<f32>(1.0, 0.55) * (2400.0 * h_norm * inv_span);
        let d_uv = uv + lean_uv;
        var m = vec3<f32>(0.0);
        if w.z > ARCH_DECK_LAYER_CUT * w_deck {
            let d = textureSampleLevel(vc_archetypes, vc_repeat_sampler, d_uv, 2, 1.0).rgb;
            m += (w.z / w_deck) * vec3<f32>(clamp(d.r * cov_gain, 0.0, 1.0), d.g, d.b);
        }
        if w.w > ARCH_DECK_LAYER_CUT * w_deck {
            let a = textureSampleLevel(vc_archetypes, vc_repeat_sampler, d_uv, 3, 1.0).rgb;
            m += (w.w / w_deck) * vec3<f32>(clamp(a.r * cov_gain, 0.0, 1.0), a.g, a.b);
        }
        var cov = clamp(m.x, 0.0, 1.0);
        // LAB relief and lidcap (lab18.xw; both 0: as before), as arch_density_deck applies them.
        var above_d = above;
        var h_d = h_norm;
        var top_k = 1.0;
        if vc_arch.lab18.x > 0.0 || vc_arch.lab18.w > 0.0 {
            let deck = arch_deck_terms(arch_deck_relief(d_uv));
            above_d = above + deck.x;
            h_d = clamp(above_d / domain_h, 0.0, 1.0);
            top_k = deck.y;
            cov = cov * deck.z;
        }
        // LAB relief: closed before the slab's top, and its base fade from the floor, as
        // arch_density_deck has them.
        let h_top = min(1.0, (domain_h + (above_d - above)) / domain_h);
        let base_lo = max(-(above_d - above), 0.0);
        let local_top = min(max(mix(0.24, 1.0, m.y) * top_k, 0.16), h_top);
        if cov > 0.02 && h_d < local_top {
            let h_local = clamp(h_d / local_top, 0.0, 1.0);
            let lut_v = (0.5 + clamp(m.z, 0.0, 1.0) * 3.0) / 8.0;
            let height_profile = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_local, lut_v), 0.0).r;
            let d_prof = clamp(cov * height_profile * 1.12, 0.0, 1.0);
            let ov_k = clamp(vc_arch.flash.w, 0.25, 2.5);
            let c_s = mix(0.48, 0.54, w_storm) * clamp(0.65 + 0.35 * ov_k, 0.5, 1.4) * 0.46;
            let s1 = clamp((d_prof - c_s) / max(1.0 - 0.65 * c_s, 0.25), 0.0, 1.0);
            if s1 > 0.0 {
                let wisp = clamp(1.0 - smoothstep(0.05, 0.42, h_local), 0.0, 1.0) * 0.65 + (1.0 - smoothstep(0.15, 0.60, s1)) * 0.35;
                let f_bil = clamp(0.55 + 0.65 * s1 - 0.90 * wisp, 0.0, 1.0);
                let n_d = mix(vc_arch.carve.y, vc_arch.carve.z, f_bil);
                let c_d = mix(0.38, 0.68, wisp) * n_d * (ARCH_DETAIL_GAIN * 0.72 * vc_arch.lab1.x);
                let s2 = clamp((s1 - c_d) / max(1.0 - 0.55 * c_d, 0.28), 0.0, 1.0);
                if s2 > 0.0 {
                    let z_edge = mix(0.76, 0.42, smoothstep(0.14, 0.68, cov));
                    let s3 = clamp(s2 / z_edge, 0.0, 1.0);
                    let deck_stops = max(vc_arch.carve.w * 0.84, 3.2);
                    sigma_deck = vc_arch.ground_bounce.w * 1.18 * exp2(-deck_stops * (1.0 - s3))
                        * smoothstep(0.0, 0.08, s3) * smoothstep(base_lo, base_lo + 500.0, above);
                }
            }
        }
        // LAB storm (lab18.z; 0 off): the scud's mean, a quarter of its band [design: a guess at the
        // share its cut leaves].
        if cov > 0.02 {
            sigma_deck += vc_arch.ground_bounce.w * 0.8 * 0.25 * arch_scud_band(above, cov, w_storm);
        }
    }

    return (1.0 - w_deck) * sigma_cells + arch_deck_gain(w_deck) * sigma_deck;
}

fn march_sun_slice(uv0: vec2<f32>, h0: f32, steps: u32) -> f32 {
    let domain_h = max(vc_arch.domain.y, 1.0);
    let inv_span = vc_arch.map_xform.z;
    let ldir = vc_arch.light_dir.xyz;
    // Clamp sun elevation slightly above horizontal so low-sun rays exit cleanly within ~150k units.
    let ly = max(ldir.y, 0.10);
    let horiz = ldir.xz;
    let h_span = max(1.0 - h0, 0.01);
    let total_dist = min((h_span * domain_h) / ly, 150000.0);
    let ds = total_dist / f32(steps);
    let step_uv = horiz * (ds * inv_span);
    let step_h = (ly * ds) / domain_h;
    var tau = 0.0;
    for (var i: u32 = 0u; i < steps; i++) {
        let f = f32(i) + 0.5;
        let h = h0 + step_h * f;
        if h >= 1.0 {
            break;
        }
        let uv = uv0 + step_uv * f;
        tau += shadow_macro_sigma(uv, h) * ds;
    }
    return tau;
}

@compute @workgroup_size(8, 8, 1)
fn shadow_march(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= SHADOW_SIZE || gid.y >= SHADOW_SIZE {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + 0.5) / f32(SHADOW_SIZE);
    let tau_low = march_sun_slice(uv, 0.06, 16u);
    let tau_mid = march_sun_slice(uv, 0.36, 12u);
    let tau_high = march_sun_slice(uv, 0.68, 8u);

    // Vertical column optical depth straight up from base (for smooth sky ambient occlusion).
    let domain_h = max(vc_arch.domain.y, 1.0);
    let up_steps = 10u;
    let dh = 0.94 / f32(up_steps);
    let dy = dh * domain_h;
    var tau_up = 0.0;
    for (var i: u32 = 0u; i < up_steps; i++) {
        let h = 0.06 + (f32(i) + 0.5) * dh;
        tau_up += shadow_macro_sigma(uv, h) * dy;
    }
    textureStore(shadow_out, vec2<i32>(gid.xy), vec4<f32>(tau_low, tau_mid, tau_high, tau_up));
}

// Separable 9-tap periodic Gaussian blur (sigma ~ 2.0 texels ~ 2,200 u at 280k span).
@group(0) @binding(6) var blur_in: texture_2d<f32>;
@group(0) @binding(7) var blur_out: texture_storage_2d<rgba16float, write>;

fn blur_1d(gid: vec2<u32>, axis: vec2<i32>) {
    if gid.x >= SHADOW_SIZE || gid.y >= SHADOW_SIZE {
        return;
    }
    let weights = array<f32, 5>(0.2026, 0.1790, 0.1240, 0.0672, 0.0285);
    let n = i32(SHADOW_SIZE);
    let base = vec2<i32>(gid);
    var acc = textureLoad(blur_in, base, 0) * weights[0];
    for (var k: i32 = 1; k <= 4; k++) {
        let p = (base + axis * k + vec2<i32>(n)) % vec2<i32>(n);
        let m = (base - axis * k + vec2<i32>(n)) % vec2<i32>(n);
        acc += (textureLoad(blur_in, p, 0) + textureLoad(blur_in, m, 0)) * weights[k];
    }
    textureStore(blur_out, base, acc);
}

@compute @workgroup_size(8, 8, 1)
fn shadow_blur_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    blur_1d(gid.xy, vec2<i32>(1, 0));
}

@compute @workgroup_size(8, 8, 1)
fn shadow_blur_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    blur_1d(gid.xy, vec2<i32>(0, 1));
}
