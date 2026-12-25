// Terrain shadow heights (#2671, stage T1; terrain_shadows.rs): for every texel of the sun
// heightfield (sun_heightfield.rs, R height, G 1 valid / 0 invalid, row 0 the southernmost),
// the height S under which a receiver over that texel is in the landscape's shadow:
//   S = max over the texels the march visits of [H(texel) - entry(texel) * tan(elevation)],
// entry the horizontal distance at which the ray towards the light enters that texel. Output
// R = S, G = the horizontal distance (world units) to the texel that gave S, both
// NO_SHADOW / 0 where nothing casts; B = the ground's relief around the texel (`relief`,
// world units; 0 for an invalid texel), for the receivers' bias (stage T2). Plain WGSL (no
// imports, no shader defs), so the module test validates exactly this text.
// terrain_shadows.rs `march_texel` mirrors `march` line for line and `texel_relief`
// mirrors `relief`; change both together.
//
// The far map (docs/design/far-shadows.md, `params.far_map` 1): the same pass on the far
// heightfield, written `out_row` rows down (under the near map in the same target). Its R and
// G are S_out and its caster's distance, from the casters outside the near window
// (`skip_min`..`skip_max`, in this map's texels): for a receiver texel whose centre is inside
// it, the march starts where the ray leaves the skip rectangle. Its A is S_all, from every
// caster; strictly inside the skip rectangle (more than `SKIP_ALL_BORDER` far texels from
// every edge) receivers never read S_all, so A repeats S_out, and only the 2-texel border
// ring feeding the near edge blend marches the short segment before `box_exit` (seeded with
// S_out so nothing beyond `box_exit` is walked twice). With `far_map` 0 and `out_row` 0 (the
// near map) nothing of this runs.

struct Params {
    // Unit horizontal direction towards the light in texel space: x east (+column), y north (+row).
    dir: vec2<f32>,
    // Height lost per texel of horizontal distance: tan(elevation) * texel.
    tan_texel: f32,
    // World units per texel (for G).
    texel: f32,
    // Highest and lowest valid height of the map.
    top: f32,
    bottom: f32,
    // Texels per side.
    side: u32,
    // The most samples per texel (N).
    steps: u32,
    // The first steps' length in texels (retained for Params layout parity).
    step_min: f32,
    // Highest exact max-height mip index (0..=9 for 512x512).
    max_mip: u32,
    // The output row this map's row 0 is written to (0 the near map; the side for the far map).
    out_row: u32,
    // 1 for the far map: A holds S_all, and receivers inside the skip rectangle march twice.
    far_map: u32,
    // The near window in this map's texels (min, max corners); empty (max <= min) for the near map.
    skip_min: vec2<f32>,
    skip_max: vec2<f32>,
    // Row range [row_start, row_end) of this map to march in the current dispatch (time-sliced
    // updates write one horizontal band per frame into the back buffer; 0..side for a full pass).
    row_start: u32,
    row_end: u32,
}

const NO_SHADOW: f32 = -1.0e30;
// Finite Rgba16Float storage sentinel for "no shadow / invalid" (f16 max finite is 65504).
const NO_SHADOW_F16: f32 = -65000.0;
const REL_MIN_F16: f32 = -59000.0;
const MAX_F16: f32 = 65000.0;
// Horizontal caster distance scale for Rgba16Float G channel (dist / 32.0 fits up to 2.08M units).
const INV_DIST_SCALE: f32 = 1.0 / 32.0;
// Small advance past a super-cell exit boundary to enter the next cell cleanly.
const CELL_EPS: f32 = 1.0e-4;
// Upper bound on hierarchical DDA iterations (Tevs 2008 visits ~25-80 cells on typical Mojave rays).
const MAX_ITERS: u32 = 384u;
// Width (far texels) of the inside-skip border ring whose S_all (A) can be sampled across the
// near map's 4-near-texel (= 1 far-texel) edge fade plus 1 texel of bilinear filtering.
const SKIP_ALL_BORDER: f32 = 2.0;

@group(0) @binding(0) var heights: texture_2d<f32>;
@group(0) @binding(1) var shadow_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;

fn encode_height(h: f32, base_y: f32) -> f32 {
    if h <= NO_SHADOW * 0.5 {
        return NO_SHADOW_F16;
    }
    return clamp(h - base_y, REL_MIN_F16, MAX_F16);
}

fn encode_dist(d: f32) -> f32 {
    return clamp(d * INV_DIST_SCALE, 0.0, MAX_F16);
}

// Where the ray from p along d enters and exits the square [cell_min, cell_min + cell_size]
// (texel units): x = entry (>= 0), y = exit.
fn cell_entry_exit(cell_min: vec2<f32>, cell_size: f32, p: vec2<f32>, d: vec2<f32>) -> vec2<f32> {
    var ex = -1.0e30;
    var tx = 1.0e30;
    if abs(d.x) >= 1.0e-6 {
        let a = (cell_min.x - p.x) / d.x;
        let b = (cell_min.x + cell_size - p.x) / d.x;
        ex = min(a, b);
        tx = max(a, b);
    }
    var ey = -1.0e30;
    var ty = 1.0e30;
    if abs(d.y) >= 1.0e-6 {
        let a = (cell_min.y - p.y) / d.y;
        let b = (cell_min.y + cell_size - p.y) / d.y;
        ey = min(a, b);
        ty = max(a, b);
    }
    return vec2<f32>(max(max(ex, ey), 0.0), min(tx, ty));
}

// Horizontal distance (texels) from p along d to the map's edge.
fn edge_distance(p: vec2<f32>, d: vec2<f32>, side: f32) -> f32 {
    var t = 1.0e30;
    if d.x > 1.0e-6 {
        t = min(t, (side - p.x) / d.x);
    } else if d.x < -1.0e-6 {
        t = min(t, -p.x / d.x);
    }
    if d.y > 1.0e-6 {
        t = min(t, (side - p.y) / d.y);
    } else if d.y < -1.0e-6 {
        t = min(t, -p.y / d.y);
    }
    return t;
}

// Whether texel `own`'s centre lies inside the skip rectangle (never for the near map).
fn inside_skip(own: vec2<i32>) -> bool {
    let p = vec2<f32>(own) + vec2<f32>(0.5, 0.5);
    return all(params.skip_max > params.skip_min) && all(p > params.skip_min) && all(p < params.skip_max);
}

// Whether an inside-skip texel lies within `SKIP_ALL_BORDER` far texels of the skip
// rectangle's edge and therefore feeds S_all into the near map's edge-fade bilinear reads.
fn needs_skip_all(own: vec2<i32>) -> bool {
    let p = vec2<f32>(own) + vec2<f32>(0.5, 0.5);
    let margin = vec2<f32>(SKIP_ALL_BORDER, SKIP_ALL_BORDER);
    return any(p < params.skip_min + margin) || any(p > params.skip_max - margin);
}

// Horizontal distance (texels) from p, inside the box [lo, hi], along d to where it leaves it.
fn box_exit(p: vec2<f32>, d: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>) -> f32 {
    var t = 1.0e30;
    if d.x > 1.0e-6 {
        t = min(t, (hi.x - p.x) / d.x);
    } else if d.x < -1.0e-6 {
        t = min(t, (lo.x - p.x) / d.x);
    }
    if d.y > 1.0e-6 {
        t = min(t, (hi.y - p.y) / d.y);
    } else if d.y < -1.0e-6 {
        t = min(t, (lo.y - p.y) / d.y);
    }
    return t;
}

// Hierarchical Tevs 2008 maximum-mipmap DDA march from texel `own`'s centre over ray
// distances `[t_start, t_end)`, seeded with `init_best`: skips empty or provably below-`best`
// 2^level super-cells in O(1) load while descending to mip 0 around real occluders so narrow
// distant ridges are never missed. For the far map's S_out (`t_start` at `box_exit`), no
// caster inside the skip rectangle is scored (a coarse cell reaching back into it only makes
// the skip test more cautious: its entry is earlier, its fall smaller).
fn march_range(own: vec2<i32>, t_start: f32, t_end: f32, init_best: f32) -> vec2<f32> {
    let side = i32(params.side);
    let p = vec2<f32>(own) + vec2<f32>(0.5, 0.5);
    let d = params.dir;
    let reach = min(t_end, min(edge_distance(p, d, f32(params.side)), max(params.top - params.bottom, 0.0) / params.tan_texel));
    var t = t_start;
    var level = 0u;
    var best = init_best;
    var best_t = 0.0;
    for (var iter = 0u; iter < MAX_ITERS; iter = iter + 1u) {
        if t >= reach {
            break;
        }
        if params.top - t * params.tan_texel <= best {
            break;
        }
        let base_c = vec2<i32>(floor(p + t * d));
        if base_c.x < 0 || base_c.y < 0 || base_c.x >= side || base_c.y >= side {
            break;
        }
        let cell_c = vec2<i32>(base_c.x >> level, base_c.y >> level);
        let cell_size = f32(1u << level);
        let ee = cell_entry_exit(vec2<f32>(cell_c) * cell_size, cell_size, p, d);
        let entry = ee.x;
        let fall = entry * params.tan_texel;
        if params.top - fall <= best {
            break;
        }
        let h = textureLoad(heights, cell_c, i32(level));
        if h.g <= 0.5 || (h.r - fall) <= best {
            t = max(ee.y, t) + CELL_EPS;
            if level < params.max_mip {
                level = level + 1u;
            }
        } else if level > 0u {
            level = level - 1u;
        } else {
            if !all(cell_c == own) {
                let s = h.r - fall;
                if s > best {
                    best = s;
                    best_t = entry;
                }
            }
            t = max(ee.y, t) + CELL_EPS;
        }
    }
    if best <= NO_SHADOW {
        return vec2<f32>(NO_SHADOW, 0.0);
    }
    return vec2<f32>(best, best_t * params.texel);
}

// |H(c) - h0| for a valid texel c inside the map; -1 for one outside it or invalid.
fn rise(c: vec2<i32>, h0: f32) -> f32 {
    let side = i32(params.side);
    if c.x < 0 || c.y < 0 || c.x >= side || c.y >= side {
        return -1.0;
    }
    let h = textureLoad(heights, c, 0);
    if h.g <= 0.5 {
        return -1.0;
    }
    return abs(h.r - h0);
}

// The smaller of the height differences to the two neighbours along `along` (one side alone
// when the other is missing, 0 when both are): a uniform slope's rise per texel, but 0 at
// the foot or the top of a cliff, so the bias it gives does not lift a cliff's own shadow
// off the ground at its foot.
fn axis_relief(own: vec2<i32>, along: vec2<i32>, h0: f32) -> f32 {
    let a = rise(own - along, h0);
    let b = rise(own + along, h0);
    if a < 0.0 && b < 0.0 {
        return 0.0;
    }
    if a < 0.0 {
        return b;
    }
    if b < 0.0 {
        return a;
    }
    return min(a, b);
}

// The ground's relief around texel `own` (height h0): the east-west and north-south
// differences summed. On a uniform slope it is the rise per texel, about how far the
// texel's maximum stands above its ground and its neighbours' maxima above a receiver
// between them; the receivers' bias is twice it. It is a heuristic, not an error bound:
// - on terraced ground it can lift a receiver out of a real shadow: sunward maxima 0, 128,
//   256, 384, 384 (constant across rows) under tan(e) = 0.2 give a relief of 128 at the
//   centre of the texel whose maximum is 128, a lift of 2 * 128 + 16 = 272, so a receiver
//   on a flat terrace at 128 is read at 400, above S = 384 - 384 * 0.2 = 307.2 from the
//   uphill 384s (entered 384 units away): lit, though under S (review of f8d532cca,
//   finding 3, derived, not seen in a picture);
// - it sees only the differences between texel maxima: relief inside a texel whose
//   neighbours' maxima are equal gives 0 (a narrow sunlit channel along the light gets no
//   bias while the neighbouring maxima may shade it).
// The bias was chosen against speckle on lit slopes (sun_visibility.rs `lit_slope_has_no_acne`,
// planes only); keeping terrace shadows as well needs better ground-error data than B.
fn relief(own: vec2<i32>, h0: f32) -> f32 {
    return axis_relief(own, vec2<i32>(1, 0), h0) + axis_relief(own, vec2<i32>(0, 1), h0);
}

@compute @workgroup_size(8, 8, 1)
fn produce(@builtin(global_invocation_id) id: vec3<u32>) {
    let row = params.row_start + id.y;
    if id.x >= params.side || row >= params.row_end || row >= params.side {
        return;
    }
    let own = vec2<i32>(i32(id.x), i32(row));
    var result = vec4<f32>(NO_SHADOW, 0.0, 0.0, NO_SHADOW);
    // An invalid receiver texel gets no shadow, no relief, and NO_SHADOW height; every texel
    // gets no shadow when there is no light to march towards (steps 0), while keeping ground
    // elevation in `.w` for volumetric ground-hugging dust and valley mist.
    let h0 = textureLoad(heights, own, 0);
    if h0.g > 0.5 {
        result.z = relief(own, h0.r);
        result.w = h0.r;
        if params.steps > 0u {
            let p = vec2<f32>(own) + vec2<f32>(0.5, 0.5);
            let own_t = cell_entry_exit(vec2<f32>(own), 1.0, p, params.dir).y + CELL_EPS;
            if params.far_map != 0u && inside_skip(own) {
                // Far map inside the near window: R/G hold S_out (casters beyond the near
                // window). Only the 2-far-texel border ring feeding the near edge blend needs
                // S_all, marching only `[own_t, exit_t)` seeded with S_out so nothing beyond
                // `box_exit` is walked twice.
                let exit_t = box_exit(p, params.dir, params.skip_min, params.skip_max);
                let o = march_range(own, max(own_t, exit_t + CELL_EPS), 1.0e30, NO_SHADOW);
                result.x = o.x;
                result.y = o.y;
                if needs_skip_all(own) {
                    let a = march_range(own, own_t, exit_t, o.x);
                    result.w = a.x;
                } else {
                    result.w = o.x;
                }
            } else {
                let m = march_range(own, own_t, 1.0e30, NO_SHADOW);
                result.x = m.x;
                result.y = m.y;
                if params.far_map != 0u {
                    result.w = m.x;
                }
            }
        } else if params.far_map != 0u {
            result.w = NO_SHADOW;
        }
    }
    let base_y = 0.5 * (params.bottom + params.top);
    let encoded = vec4<f32>(
        encode_height(result.x, base_y),
        encode_dist(result.y),
        min(result.z, MAX_F16),
        encode_height(result.w, base_y),
    );
    textureStore(shadow_out, own + vec2<i32>(0, i32(params.out_row)), encoded);
}
