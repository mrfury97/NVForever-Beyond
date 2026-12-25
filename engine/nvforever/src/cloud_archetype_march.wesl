// Physical Volumetric Cloud Raymarch & 8 km Cirrus Layer (cloud_archetypes.rs;
// Bauer, SIGGRAPH 2019, slides
// 14–18, 28–35, 64) [documented: cited paper]. Clean-room implementation for Physical
// lighting only; display-value / Enhanced lighting never binds or executes this module.
//
// Reads:
// - `@group(2) @binding(0)`: `CloudArchetypeUniform` (weights, drift/span, domain, physical lighting)
// - `@group(2) @binding(1)`: 512×512×4 RGBA8 weather-archetype cloud map array (fair and broken layers:
//   R=percentile P, G=vigour V, A=cirrus; overcast and storm layers: R=cov, G=top, B=type, A=cirrus)
// - `@group(2) @binding(2)`: 128×8 RGBA8 height LUT: rows 0..3 height-density / softness / curl-wisp /
//   ambient (overcast and storm), rows 4..7 threshold raise / softness / wisp share / ambient (fair and broken)
// - `@group(2) @binding(3)`: 256x256 RGBA8 tileable 2D displacement map with its level chain: RG a
//   divergence-free curl vector, B and A two independent smooth fBm fields (read by the high layer
//   and curl/warp helpers)
// - `@group(2) @binding(4)`: repeat trilinear sampler
// - `@group(2) @binding(5)`: clamp-to-edge linear sampler
// - `@group(2) @binding(6)`: 128^3 R8 shape volume of the fair and broken layers (what is removed)
// - `@group(2) @binding(7)`: 64^3 RGBA8 detail volume of the fair and broken layers (what is
//   removed: R and G wisps, B and A billows); both read with the trace's sampler, which repeats
//   in all three axes
// - `@group(2) @binding(8)`: 256x256 RGBA16Float periodic blurred cloud shadow field

struct CloudArchetypeUniform {
    // [w0_fair, w1_broken, w2_overcast, w3_storm], sum == 1.0 (generic WTHR metrics).
    weights: vec4<f32>,
    // xy: wrapped drift UV, z: 1.0 / ARCHETYPE_WORLD_SPAN, w: live WTHR cover amount [0, 1].
    map_xform: vec4<f32>,
    // x: cloud base altitude (Bevy y), y: layer thickness, z: bent shell radius R, w: horizon fade end.
    domain: vec4<f32>,
    // xyz: unit light direction (sun or moon), w: daylight visibility [0, 1].
    light_dir: vec4<f32>,
    // rgb: physical direct sun/moon colour, w: elapsed clock (seconds) for subtle convective boil.
    sun_color: vec4<f32>,
    // rgb: physical zenith sky colour, w: active (> 0.5).
    sky_upper: vec4<f32>,
    // rgb: physical horizon sky colour, w: cirrus intensity [0, 1].
    sky_horizon: vec4<f32>,
    // rgb: warm Mojave desert ground-bounce radiance, w: extinction density multiplier.
    ground_bounce: vec4<f32>,
    // rgb: linear lightning flash glow from `SkyState::flash`, w: overcast/storm billow gain.
    flash: vec4<f32>,
    // xyz: world-space center of active lightning strike inside the cloud shell (Bauer 2019 slide 40),
    // w: inverse exponential decay radius.
    flash_pos: vec4<f32>,
    // xy: the map's drift in world units, not wrapped to the map's span (wrapped far beyond it),
    // for the noise and the curl, whose periods do not divide the span; zw unused.
    wind: vec4<f32>,
    // The fair and broken layers (cloud_archetypes.rs `shape_params`): y the threshold on their
    // percentile map, z the window over which the coverage rises above it; x the contrast of
    // the blended percentile (1.0); w unused.
    shape: vec4<f32>,
    // The fair and broken layers: xy the column's top at vigour 0 and 1 (a share of the layer),
    // zw the cloud type (height-LUT row, 0..1) at vigour 0 and 1.
    shape2: vec4<f32>,
    // The fair and broken layers: x how far the shape noise carves, y and z the detail volume's
    // means as wisps and as billows (what the taps without a detail lookup use), w the stops
    // between the thinnest density and the core.
    carve: vec4<f32>,
    // LAB (NVF_CLOUD_LAB): x light model (0 slab, 1 octave sum, 2 two octaves with a
    // back-scatter floor), y the edge ramp when > 0, z the sun march's reach, w the second
    // octave's share of the optical depth.
    lab0: vec4<f32>,
    // LAB: x detail carve gain, y ambient gain, z direct gain, w the height bend's gain.
    lab1: vec4<f32>,
    // LAB: x the back-scatter floor of light 2, y the reach of the taps straight up and down,
    // z the curl displacement's gain, w the sky light left under the thickest cloud.
    lab2: vec4<f32>,
    // LAB light 2: x and y the two octaves' lobes (g), z the second octave's weight, w the
    // cap on a lobe's peak toward the sun.
    lab3: vec4<f32>,
    // LAB light 2: gains on the zenith, the horizon ring, the ground and the low-sun veil.
    lab4: vec4<f32>,
    // LAB: x the in-cloud step as a share of the base step, y how fast the depth toward the
    // sun also dims the ambient, z the detail carve's rescale (0 a plain difference, 1 a full
    // rescale), w the cirrus layer's strength.
    lab5: vec4<f32>,
    // LAB: x cirrus mip delta, y cirrus bend gain, z shadow mode (0 legacy 6-tap, 1 blurred shadow
    // field + 2 local taps, 2 blurred shadow field + 1 local tap), w local billow shadow gain.
    lab6: vec4<f32>,
    // LAB: x 3rd deep diffusion octave attenuation (att2), y 3rd octave weight (w2),
    // z crown edge ramp (edgetop), w base edge ramp (edgebot).
    lab7: vec4<f32>,
    // LAB: x vigour tower exponent (tower), y shape-volume vertical stretch (yshape),
    // z phase mode (0 dual HG, 1 Draine + soft g1), w far horizon haze assist (farhaze).
    lab8: vec4<f32>,
    // LAB edges (cloud_archetypes.rs `EdgeLab`; each 0 is off, the toe 0.10 the off one): x the
    // feather (feather), y the vapour (vapour), z the toe (toe); w unused (0).
    lab9: vec4<f32>,
    // LAB: xy unused (0), z the carve's swing with the regime (carvevar), w the bulge's move of the
    // shape lookup (shapewarp).
    lab10: vec4<f32>,
    // LAB: x the coarser shape lookup's share (shapemix; 0 no read), y its scale (shapescale); zw 0.
    lab11: vec4<f32>,
    // LAB per-cloud range (0 every cloud alike): x varsoft; yzw unused (0).
    lab12: vec4<f32>,
    // x LAB softshade (`arch_light_tap_dist`), y LAB fringe (`arch_density_cells`),
    // z LAB overhaze (`nvf_archetype_over_haze` -> medium_trace.wesl `medium_apply_aerial`),
    // w LAB highbreak (`arch_eval_high` / `arch_high_cell_density_soft`). The slot keeps the
    // slots after it in their places.
    pad13: vec4<f32>,
    // LAB per-cloud body (0 every cloud alike, no second lattice): x the depth of the thinning
    // (vardens), y the carve's own share (varcarve), z varwarp, w varmix.
    lab14: vec4<f32>,
    // LAB day deal (dayvar; all 0 off): x the day's deal, y the next day's, z the turn toward it.
    lab15: vec4<f32>,
    // LAB thickness (0 off): x the thin parts' fade (thinfade), y where it ends (thinstart); zw 0.
    lab16: vec4<f32>,
    // LAB form (0 off): x varsize, y tufts, z varflat, w fragments.
    lab17: vec4<f32>,
    // LAB deck (0 off): x relief, y deckshade, z storm, w lidcap.
    lab18: vec4<f32>,
    // LAB: x varheight (0 off); the high layer: y its amount (0 off), z its scale, w its wispiness.
    lab19: vec4<f32>,
    // LAB high layer (all 0 off): xy its drift (world units), z high (the cirrus veil's fade);
    // w deckfog (0 off; read by medium_trace.wesl through `nvf_archetype_deck_fog`).
    lab20: vec4<f32>,
    // LAB: x the high layer's form centre for the day (0 cirrocumulus cells .. 0.5 mixed cells
    // dissolving downwind into fibres .. 1 cirrus fibres; 0 with the layer off); y underlight
    // (0 off: `arch_under_light`); z the high layer's second drift phase's fade, w its side
    // (both 0 away from a wrap of the drift and with the layer off; #8209).
    lab21: vec4<f32>,
}

struct ArchCloudSample {
    colour: vec3<f32>,
    transmittance: f32,
    hit_distance: f32,
}

// The air's terms the clouds read (physical_aerial.rs `PhysicalAerialUniform` air_haze, air_beam
// and air_sun, filled by physical_aerial/medium.rs `CloudAir`, #6469), handed in by
// medium_trace.wesl: `haze` rgb the colour far clouds fade toward (before the preset's grade),
// w the sunbeams' Henyey-Greenstein g; `beam` x the beams' air's extinction per game unit at the
// eye, y its scale height (game units), z the optical depth cap, w the phase cap; `sun` rgb the
// beams' light when w > 0.5, else the clouds' own sun colour (`vc_arch.sun_color`).
struct ArchAir {
    haze: vec4<f32>,
    beam: vec4<f32>,
    sun: vec4<f32>,
}

@group(2) @binding(0) var<uniform> vc_arch: CloudArchetypeUniform;
@group(2) @binding(1) var vc_archetypes: texture_2d_array<f32>;
@group(2) @binding(2) var vc_height_lut: texture_2d<f32>;
@group(2) @binding(3) var vc_curl_map: texture_2d<f32>;
@group(2) @binding(4) var vc_repeat_sampler: sampler;
@group(2) @binding(5) var vc_clamp_sampler: sampler;
@group(2) @binding(6) var vc_shape_volume: texture_3d<f32>;
@group(2) @binding(7) var vc_detail_volume: texture_3d<f32>;
@group(2) @binding(8) var vc_shadow_field: texture_2d<f32>;

const ARCH_PI: f32 = 3.14159265;

fn nvf_archetype_active() -> bool {
    return vc_arch.sky_upper.w > 0.5 && vc_arch.map_xform.w > 0.002;
}

// The sky's light from above on the clouds (zenith and horizon colours), graded by a visual
// preset's sky brightness and saturation (`sky_preset`: x brightness, y saturation, both 1
// unchanged) once at the start of `nvf_trace_archetype_clouds`, as volumetric_clouds.rs `inputs`
// grades the light from above for the plain volume and sky.rs `apply_sky_color_preset` the dome.
// The ground's bounce, the sun and moon on the clouds and the clouds' own colour are not graded.
// The cloud IBL (cloud_ibl.wesl) reads the ungraded uniform: physical_ibl.rs scales the whole
// environment map by the preset instead (`ibl_preset_scale`). [design, #5593]
var<private> arch_sky_upper: vec3<f32>;
var<private> arch_sky_horizon: vec3<f32>;

fn arch_sky_grade(rgb: vec3<f32>, sky_preset: vec2<f32>) -> vec3<f32> {
    if sky_preset.x == 1.0 && sky_preset.y == 1.0 {
        return rgb;
    }
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return max(vec3<f32>(luma) + (rgb - vec3<f32>(luma)) * sky_preset.y, vec3<f32>(0.0)) * sky_preset.x;
}

// The colour far clouds fade toward (`air.haze`), graded by the preset as the sky's light from
// above is: the mirror's far clouds blend into it (medium_trace.wesl `medium_apply_aerial`).
fn nvf_archetype_air_haze(air: ArchAir, sky_preset: vec2<f32>) -> vec3<f32> {
    return arch_sky_grade(air.haze.rgb, sky_preset);
}

// LAB deckfog (lab20.w; 0 off): how far the clouds' aerial perspective (medium_trace.wesl
// `medium_apply_aerial`) is read at the low air's stretch of the ray instead of the clouds' whole
// distance, 0..1, times the deck's share of the sky: a fair sky takes its fog as with deckfog 0, a
// full overcast or storm deck the key's whole value [design: the fair skies were tuned with it at 0,
// the rain and overcast deck at 1].
fn nvf_archetype_deck_fog() -> f32 {
    return clamp(vc_arch.lab20.w, 0.0, 1.0) * arch_deck_share();
}

// LAB overhaze (pad13.z; 0 off): overhead aerial-haze relief for high clouds (medium_trace.wesl
// `medium_apply_aerial`), 0..1; 0 leaves the old path untouched.
fn nvf_archetype_over_haze() -> f32 {
    return clamp(vc_arch.pad13.z, 0.0, 1.0);
}

// Bent spherical shell height above the cloud base (`y_above`), matching NVForever's horizon bend.
fn arch_above(pos: vec3<f32>, cam_xz: vec2<f32>) -> f32 {
    let d = pos.xz - cam_xz;
    let drop = dot(d, d) / (2.0 * max(vc_arch.domain.z, 1.0));
    return pos.y - vc_arch.domain.x + drop;
}

// Solve curved shell intersection `arch_above(origin + t * dir) == target_h` -> (has_hit, t0, t1).
fn arch_shell_roots(origin: vec3<f32>, dir: vec3<f32>, target_h: f32) -> vec3<f32> {
    let twice_r = 2.0 * max(vc_arch.domain.z, 1.0);
    let a = dot(dir.xz, dir.xz) / twice_r;
    let b = dir.y;
    let c = (origin.y - vc_arch.domain.x) - target_h;
    if abs(a) < 1e-10 {
        if abs(b) < 1e-6 {
            return vec3<f32>(0.0, 0.0, 0.0);
        }
        let t = -c / b;
        return vec3<f32>(1.0, t, t);
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let s = sqrt(disc);
    let inv = 0.5 / a;
    let r0 = (-b - s) * inv;
    let r1 = (-b + s) * inv;
    return vec3<f32>(1.0, min(r0, r1), max(r0, r1));
}

fn arch_remap(v: f32, lo: f32, hi: f32) -> f32 {
    return clamp((v - lo) / max(hi - lo, 1e-4), 0.0, 1.0);
}

// Henyey-Greenstein phase function normalized so isotropic == 1.0 (4*pi*p).
// Draine's phase function at Jendersie and d'Eon's fit for 10 um droplets (g 0.5557, alpha
// 21.99), isotropic = 1: the wide lobe of cloud droplets, peak 14 toward the sun.
fn arch_draine(mu: f32) -> f32 {
    let d = 1.3088 - 1.1114 * mu;
    return 0.6912 / (d * sqrt(d)) * (1.0 + 21.99 * mu * mu) / 12.857;
}

fn arch_hg(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_t, 0.015);
    return (1.0 - g2) / (denom * sqrt(denom));
}

// Sample the crossfaded 512×512×4 weather-archetype cloud map at world XZ with explicit mip.
fn arch_sample_map(world_xz: vec2<f32>, mip: f32) -> vec4<f32> {
    let uv = world_xz * vc_arch.map_xform.z + vc_arch.map_xform.xy;
    let w = vc_arch.weights;
    var acc = vec4<f32>(0.0);
    if w.x > 0.005 {
        acc += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 0, mip);
    }
    if w.y > 0.005 {
        acc += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 1, mip);
    }
    if w.z > 0.005 {
        acc += w.z * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 2, mip);
    }
    if w.w > 0.005 {
        acc += w.w * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 3, mip);
    }
    return acc;
}

// LAB storm (lab18.z; 0 off) [design]: the deck path's result with the scud `scud` added to the
// deck's own extinction `sigma`, the height `h` and the ambient lift `amb` moved toward the scud's
// by its share of the extinction: the floor of the profile (0, where the storm's floor darkening
// is whole) and ARCH_SCUD_AMB, so the torn pieces under the deck, lit only by what comes through
// it, read darker than the underside behind them. With no scud exactly (sigma, h, amb).
const ARCH_SCUD_AMB: f32 = 0.15;
// The deck's billow and detail lookups' domain warp: the field's repeat in world units and its
// reach in world units across the ground [design].
const ARCH_DECK_WARP: f32 = 230000.0;
const ARCH_DECK_WARP_AMP: f32 = 6000.0;
// The scud lookup's domain warp: the field's repeat in world units (no whole multiple of the
// scud's 14,250-unit repeat) and its reach in units of the shape volume [design].
const ARCH_SCUD_WARP: f32 = 91500.0;
const ARCH_SCUD_WARP_AMP: f32 = 0.35;

fn arch_scud_out(sigma: f32, scud: f32, h: f32, amb: f32) -> vec3<f32> {
    if scud <= 0.0 {
        return vec3<f32>(sigma, h, amb);
    }
    let share = scud / (sigma + scud);
    return vec3<f32>(sigma + scud, h * (1.0 - share), mix(amb, ARCH_SCUD_AMB, share));
}

// Thin-medium overcast and storm deck density (`weights.z` overcast + `weights.w` storm),
// carved with the same 128^3 shape + 64^3 detail + 256^2 curl volumes and exponential
// optical-depth ramp as the cell path so storm/overcast ceilings share coherent 3D billow relief,
// dark rain-belly volume, and luminous silver sun-breaks.
fn arch_density_deck(
    pos: vec3<f32>,
    cam_xz: vec2<f32>,
    dist: f32,
    detailed: bool,
    noise_sampler: sampler,
) -> vec3<f32> {
    let domain_h = max(vc_arch.domain.y, 1.0);
    let above = arch_above(pos, cam_xz);
    if above <= 0.0 || above >= domain_h {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    let h_norm = above / domain_h;
    let w = vc_arch.weights;
    let w_deck = max(w.z + w.w, 1e-5);
    let w_storm = clamp(w.w / w_deck, 0.0, 1.0);

    let lean = vec2<f32>(1.0, 0.55) * (2400.0 * h_norm);
    let map_mip = clamp(log2(max(dist / 220000.0, 1.0)), 0.0, 2.5);
    let bulge = textureSampleLevel(
        vc_curl_map,
        vc_repeat_sampler,
        (pos.xz * 0.55 + pos.y * vec2<f32>(0.7, -0.6) + vc_arch.wind.xy) * (1.0 / 54000.0),
        2.0 + map_mip,
    ).rg * 2.0 - 1.0;
    let uv = (pos.xz + lean + bulge * (2200.0 * smoothstep(0.0, 0.25, h_norm))) * vc_arch.map_xform.z + vc_arch.map_xform.xy;
    let cov_gain = mix(0.76, 1.18, smoothstep(0.08, 0.90, vc_arch.map_xform.w));
    var m = vec3<f32>(0.0);
    if w.z > ARCH_DECK_LAYER_CUT * w_deck {
        let d = textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 2, map_mip).rgb;
        m += (w.z / w_deck) * vec3<f32>(clamp(d.r * cov_gain, 0.0, 1.0), d.g, d.b);
    }
    if w.w > ARCH_DECK_LAYER_CUT * w_deck {
        let a = textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 3, map_mip).rgb;
        m += (w.w / w_deck) * vec3<f32>(clamp(a.r * cov_gain, 0.0, 1.0), a.g, a.b);
    }
    var cov = clamp(m.x, 0.0, 1.0);
    // LAB relief and lidcap (lab18.xw; both 0: as before, no hash): the profile read `deck.x`
    // higher (the base and the top come down by it), the top and the cover scaled, by the relief
    // field at the deck's own coordinates (the lean, not the bulge: the shadow field's).
    var above_d = above;
    var h_d = h_norm;
    var top_k = 1.0;
    if vc_arch.lab18.x > 0.0 || vc_arch.lab18.w > 0.0 {
        let deck = arch_deck_terms(arch_deck_relief((pos.xz + lean) * vc_arch.map_xform.z + vc_arch.map_xform.xy));
        above_d = above + deck.x;
        h_d = clamp(above_d / domain_h, 0.0, 1.0);
        top_k = deck.y;
        cov = cov * deck.z;
    }
    if cov <= 0.02 {
        return vec3<f32>(0.0, h_norm, 1.0);
    }
    // LAB storm (lab18.z; 0 off, no read): torn low pieces (scud) in the slab's lowest 2,700 units
    // under thick storm deck: the shape volume read finer (2.3 times across, 3 times up) and
    // drifting faster, its low values (what is removed least) cut into pieces [design].
    var scud = 0.0;
    let scud_band = arch_scud_band(above, cov, w_storm);
    if scud_band > 0.0 {
        let foot_s = max(dist * ARCH_FOOT_PER_UNIT, 1.0);
        let adv_s = vec3<f32>(vc_arch.wind.x * 1.6, -vc_arch.sun_color.w * 30.0, vc_arch.wind.y * 1.6);
        // The shape volume repeats every 32,768 units, so read 2.3 times across it repeats every
        // 14,250 units of ground: low over the horizon, where many repeats stand side by side, the
        // same tufts showed again and again. A slow field (the curl map over ARCH_SCUD_WARP units,
        // incommensurate with that repeat) moves the lookup by up to ARCH_SCUD_WARP_AMP of the
        // volume (about 5,000 units of ground as set; read at level 4 the field's finer octaves
        // average out, so about half that at most [hypothesis]), more than a tuft is wide, so neighbours a repeat
        // apart differ; the noise and its cut are the same, so the band holds as much scud as before.
        let scud_warp = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pos.xz + adv_s.xz) * (1.0 / ARCH_SCUD_WARP) + vec2<f32>(0.61, 0.29), 4.0).rg * 2.0 - 1.0;
        let q_s = (pos + adv_s) * vec3<f32>(2.3, 3.0, 2.3) * ARCH_INV_SHAPE + vec3<f32>(0.21, 0.47, 0.83)
            + vec3<f32>(scud_warp.x, 0.0, scud_warp.y) * ARCH_SCUD_WARP_AMP;
        let n_sc = textureSampleLevel(vc_shape_volume, noise_sampler, q_s, clamp(log2(foot_s * 2.3 / ARCH_SHAPE_TEXEL), 0.0, 5.0)).r;
        scud = vc_arch.ground_bounce.w * 0.8 * scud_band * (1.0 - smoothstep(0.26, 0.40, n_sc));
    }
    // LAB relief: a deck whose profile is read lower (thin rolls) or taller (`top_k` over 1) closes
    // before the slab's top: its top held to where the profile stands at `above = domain_h`, so the
    // column ends in its own top fade, not in the slab's ceiling (1 without relief: unchanged).
    let h_top = min(1.0, (domain_h + (above_d - above)) / domain_h);
    let local_top = min(max(mix(0.24, 1.0, m.y) * top_k, 0.16), h_top);
    if h_d >= local_top {
        return arch_scud_out(0.0, scud, 1.0, 1.0);
    }
    let h_local = clamp(h_d / local_top, 0.0, 1.0);

    // Rows 0..3 of the height LUT: R profile, G softness, B curl weight, A ambient lift.
    let lut_v = (0.5 + clamp(m.z, 0.0, 1.0) * 3.0) / 8.0;
    let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_local, lut_v), 0.0);
    let amb_h = lut.a;
    let d_prof = clamp(cov * lut.r * 1.12, 0.0, 1.0);
    if d_prof <= 0.015 {
        return arch_scud_out(0.0, scud, h_local, amb_h);
    }

    // Broad undulating storm/overcast billows from the 128^3 shape volume.
    let ov_k = clamp(vc_arch.flash.w, 0.25, 2.5);
    let adv0 = vec3<f32>(vc_arch.wind.x + lean.x, -vc_arch.sun_color.w * 16.0, vc_arch.wind.y + lean.y);
    // The deck's billows and base undulation come from the shape volume read at 0.82 of its
    // frequency (a repeat of 39,960 units across the ground) and its detail at 0.82 (19,980): near
    // the horizon, where many repeats stand side by side, the deck's lower edge showed the same
    // scalloped lumps at an even spacing. A slow field (the curl map over ARCH_DECK_WARP units, no
    // whole multiple of either repeat or of the maps' 280,000) moves both lookups by up to
    // ARCH_DECK_WARP_AMP units across the ground as set (read at level 4 the field's finer octaves
    // average out, so about half that at most [hypothesis]), more than a lump is wide, so neighbours a repeat
    // apart differ; the noise and its cuts are the same, so the deck's look and darkness are kept.
    let deck_warp = (textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pos.xz + adv0.xz) * (1.0 / ARCH_DECK_WARP) + vec2<f32>(0.23, 0.71), 4.0).rg * 2.0 - 1.0) * ARCH_DECK_WARP_AMP;
    let adv = adv0 + vec3<f32>(deck_warp.x, 0.0, deck_warp.y);
    let foot = max(dist * ARCH_FOOT_PER_UNIT, 1.0);
    let shape_mip = clamp(log2(foot / ARCH_SHAPE_TEXEL), 0.0, 5.0);
    let n_s = textureSampleLevel(
        vc_shape_volume,
        noise_sampler,
        (pos + adv) * vec3<f32>(0.82, 0.90, 0.82) * ARCH_INV_SHAPE,
        shape_mip,
    ).r;
    let c_s = mix(0.48, 0.54, w_storm) * clamp(0.65 + 0.35 * ov_k, 0.5, 1.4) * n_s;
    let s1 = clamp((d_prof - c_s) / max(1.0 - 0.65 * c_s, 0.25), 0.0, 1.0);
    if s1 <= 0.0 {
        return arch_scud_out(0.0, scud, h_local, amb_h);
    }

    // Turbulent 64^3 billow & wisp underside carving (footprint-matched mip, zero 32^3 erosion).
    var s2 = s1;
    {
        let wisp = clamp(1.0 - smoothstep(0.05, 0.42, h_local), 0.0, 1.0) * 0.65 + (1.0 - smoothstep(0.15, 0.60, s1)) * 0.35;
        let f_bil = clamp(0.55 + 0.65 * s1 - 0.90 * wisp, 0.0, 1.0);
        var n_d = mix(vc_arch.carve.y, vc_arch.carve.z, f_bil);
        let detail_mip = log2(foot / ARCH_DETAIL_TEXEL) + vc_arch.wind.z;
        if detailed && detail_mip < 4.5 {
            var pd = pos + adv;
            let curl_mip = clamp(log2(foot / ARCH_CURL_TEXEL) + 0.5, 0.0, 6.0);
            let c_xz = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pd.xz + pos.y * vec2<f32>(0.5, 0.4)) * ARCH_INV_CURL, curl_mip).rg * 2.0 - 1.0;
            let body_keep = mix(0.18, 0.85, wisp);
            pd += vec3<f32>(c_xz.x, 0.0, c_xz.y) * (ARCH_WISP_AMP * 0.55 * body_keep);
            let e = textureSampleLevel(vc_detail_volume, noise_sampler, pd * (0.82 * ARCH_INV_DETAIL), max(detail_mip, 0.0));
            let live = mix(mix(e.r, e.g, ARCH_DETAIL_WISP_MIX), mix(e.b, e.a, ARCH_DETAIL_BILLOW_MIX), f_bil);
            n_d = mix(live, n_d, smoothstep(3.0, 4.5, detail_mip));
        }
        let c_d = mix(0.38, 0.68, wisp) * n_d * (ARCH_DETAIL_GAIN * 0.72 * vc_arch.lab1.x);
        s2 = clamp((s1 - c_d) / max(1.0 - 0.55 * c_d, 0.28), 0.0, 1.0);
    }

    // Thin-medium exponential extinction: soft translucent silver breaks where cov is low,
    // weighty turbulent rain-bellies where cov is thick, with undulating cloud base relief so
    // overhead overcast decks never cut off along a flat ceiling plane.
    let z_edge = mix(0.76, 0.44, smoothstep(0.14, 0.68, cov));
    let s3 = clamp(s2 / z_edge, 0.0, 1.0);
    let deck_stops = max(vc_arch.carve.w * 0.86, 3.2);
    let base_undulate = mix(1400.0, 2400.0, w_storm) * n_s;
    // The base fade, read on the slab's own height: where the relief lowers the deck by more than
    // its undulation, the fade starts at the slab's floor instead of below it, so a roll that comes
    // down ends in its fade, not cut flat by the floor (without relief, or lowered less: the same
    // fade as before, `smoothstep(base_undulate, base_undulate + 1500, above_d)`).
    let base_lo = max(base_undulate - (above_d - above), 0.0);
    let sigma = vc_arch.ground_bounce.w * 1.15 * exp2(-deck_stops * (1.0 - s3))
        * smoothstep(0.0, 0.08, s3) * smoothstep(base_lo, base_lo + 1500.0, above);
    return arch_scud_out(sigma, scud, h_local, amb_h);
}

// The fair and broken layers' percentile P, vigour V, and spatial regime R at world XZ, as
// (x, y, z): the two layers mixed by their weights (zero when neither is in play).
fn arch_sample_cells(world_xz: vec2<f32>, mip: f32) -> vec3<f32> {
    let uv = world_xz * vc_arch.map_xform.z + vc_arch.map_xform.xy;
    let w = vc_arch.weights;
    var pvr = vec3<f32>(0.0);
    var w_cells: f32 = 0.0;
    if w.x > 0.005 {
        pvr += w.x * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 0, mip).rgb;
        w_cells += w.x;
    }
    if w.y > 0.005 {
        pvr += w.y * textureSampleLevel(vc_archetypes, vc_repeat_sampler, uv, 1, mip).rgb;
        w_cells += w.y;
    }
    if w_cells <= 0.0 {
        return vec3<f32>(0.0);
    }
    return pvr / w_cells;
}

// One repeat and one texel of the shape volume (128 a side), the detail volume (64 a side) and
// the curl map (256 a side), in world units [design].
const ARCH_INV_SHAPE: f32 = 1.0 / 32768.0;
const ARCH_SHAPE_TEXEL: f32 = 256.0;
const ARCH_INV_DETAIL: f32 = 1.0 / 16384.0;
const ARCH_DETAIL_TEXEL: f32 = 256.0;
const ARCH_INV_CURL: f32 = 1.0 / 32768.0;
const ARCH_CURL_TEXEL: f32 = 128.0;
// The width one sample stands for, per unit of distance: the trace's texel angle at the
// two-fifths buffer (about 110 units at 35,000), until the trace passes its own [design].
const ARCH_FOOT_PER_UNIT: f32 = 0.0032;
// How far the curl map moves the detail lookup where the wisp share is 1, in world units;
// a quarter of it on firm crowns [design; doubled with the thin medium, lab w1].
const ARCH_WISP_AMP: f32 = 1700.0;
// The share of the ramp from a cloud's edge to its core over which a tuft reaches the core's
// extinction [design: tuned by eye, lab f1 and f2, 0.3 to 0.5 gives tufted margins and deep middles,
// 1.0 a soft blur]. With the thin medium this does not make a surface: the core's mean
// free path is about 530 units (cloud_archetypes.rs: 1 / 0.00190 on the fair layer, 1 / 0.00178
// = 560 on the broken one).
const ARCH_EDGE: f32 = 0.45;
// The ramp of small detached pieces (thin bodies, `d_cap` low) when `edgetop`/`edgebot` are on, and
// the soft end the LAB feather relaxes every ramp's outer part toward [design: tuned by eye].
const ARCH_EDGE_THIN: f32 = 0.85;
// The detail carve's gain [design: tuned by eye, lab t4, w1]: with it the detail tears thin density
// into tufts; in the body the rescale leaves most of the density.
const ARCH_DETAIL_GAIN: f32 = 1.6;
// The share of the detail's G in its wisp value and of A in its billow value; the means in
// `carve.yz` are measured with the same two (cloud_noise.rs) [design].
const ARCH_DETAIL_WISP_MIX: f32 = 0.45;
const ARCH_DETAIL_BILLOW_MIX: f32 = 0.40;
// Below this height over the layer's floor only strong columns reach down: the base's lip, in
// world units, so clouds of every size share one base level [design].
const ARCH_LIP: f32 = 780.0;
// The shortest ramp from a cloud's edge to its core, in units of the profile D [design].
const ARCH_RAMP_FLOOR: f32 = 0.15;
// The share of the profile D over which the LAB vapour fades in from the profile's contour [design:
// a tenth, narrower than the vapour's own reach of about 0.2 of D at the shipped 0.3].
const ARCH_VAPOUR_FADE: f32 = 0.1;
// LAB fringe (pad13.y; 0 off, 1 shipped: "full edge fill", against the curled wisps, hooked tufts,
// at cloud edges seen from below) [design]: in the outer edge band (`raw1` below `ARCH_FRINGE_HI`,
// full at or below `ARCH_FRINGE_LO`) replace the mip-0 wisp channels' thin |perlin| sheets with a
// coarser-mip (`+ ARCH_FRINGE_MIP`) mix of the detail volume's wisp and billow channels
// (`ARCH_FRINGE_BILLOW` billow share), each centred on its own mean (`carve.y`, `carve.z`) and
// re-centred on `carve.y` at contrast `ARCH_FRINGE_CONTRAST`. Sampling coarser merges the 12-cell
// Worley spheres (A) that beaded into detached popcorn and blurs away the fine zero-crossing
// sheets (G) that curled into hooks, while keeping irregular 4-cell Perlin + merged billow breakup
// with softer effective variance (so detached outliers fade out through the vapour/toe falloff
// instead of clamping to 0 as firm balls) and preserving the far-mip mean. Curl is kept at
// `ARCH_FRINGE_CURL_KEEP` to shear the coarse clumps into torn shreds without hooking. Detail
// reads per detailed sample [code]: the body (`fringe_w` 0) 1, the old read; the band
// (`fringe_w > 0`) 2, the fine read and the coarse one, except where the band is full
// (`fringe_w` 1: fringe 1, `raw1` at or under the cut) and the billow share `f_bil` is 0, where
// the fine read is weighed by 0 and skipped: 1, the coarse read alone. Zero extra reads and exact
// old float ops when `fringe == 0`.
const ARCH_FRINGE_LO: f32 = 0.0;
const ARCH_FRINGE_HI: f32 = 0.28;
const ARCH_FRINGE_MIP: f32 = 1.5;
const ARCH_FRINGE_BILLOW: f32 = 0.50;
const ARCH_FRINGE_CONTRAST: f32 = 1.35;
const ARCH_FRINGE_CURL_KEEP: f32 = 0.45;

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

// The fair and broken layers [design]. Returns vec3(extinction, local height 0..1, ambient lift).
//  1. The map's percentile P against the threshold the weather's cloud amount sets.
//  2. Height raises the threshold (the height LUT's R): low down every column above the cut
//     exists and neighbours share one flat base; higher only the map's peaks remain, so a
//     column's top is the map's relief.
//  3. The shape noise is the floor of a rescale: what is deep inside stays whole whatever the
//     noise, the rest breaks into heaps.
//  4. The detail noise erodes thin density only (it leaves 1 at 1): wisps (the detail's R and
//     G, their lookup drawn out by the curl map) where the density is thin and low, billows (B
//     and A) where it is dense and high.
//  5. The result s maps to extinction exponentially, so a ramp that is even in space is even in
//     optical depth: the thin outer part of a cloud is see-through, not a hard edge.
// `detailed` false (far and upward light taps): the detail noise at its mean, no lookup.
// Both volumes store what is removed. Every lookup takes the level of the sample's footprint.
// The shared base and erosion textures are not read here. No coverage floor: a cell just over
// the threshold starts at the thinnest extinction and fades in.
fn arch_density_cells(
    pos: vec3<f32>,
    cam_xz: vec2<f32>,
    dist: f32,
    detailed: bool,
    noise_sampler: sampler,
) -> vec3<f32> {
    let domain_h = max(vc_arch.domain.y, 1.0);
    let above = arch_above(pos, cam_xz);
    if above <= 0.0 || above >= domain_h {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    let h_norm = above / domain_h;
    // Tops lead downwind: the map and the noise take the same offset, so they lean together.
    let lean = vec2<f32>(1.0, 0.55) * (4200.0 * h_norm);

    // 1. The map.
    let map_mip = clamp(log2(max(dist / 220000.0, 1.0)), 0.0, 2.5);
    // The map is the same all the way up a column, so a cloud cut from it alone is an
    // extrusion with upright walls. A slow curl field that turns with height moves the lookup
    // sideways: bulges, overhangs and undercut flanks.
    let bulge = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pos.xz * 0.6 + pos.y * vec2<f32>(0.9, -0.7) + vc_arch.wind.xy) * (1.0 / 49152.0), 2.0 + map_mip).rg * 2.0 - 1.0;
    let map_xz = pos.xz + lean + bulge * (3200.0 * vc_arch.lab1.w * smoothstep(0.0, 0.25, h_norm));
    let pv = arch_sample_cells(map_xz, map_mip);
    let p_b = clamp(0.5 + (pv.x - 0.5) * vc_arch.shape.x, 0.0, 1.0);
    let thr = vc_arch.shape.y;
    let inv_w = 1.0 / max(vc_arch.shape.z, 0.01);
    // LAB varsize/tufts/varflat: this cloud's threshold shift and top factor (0 and 1 without);
    // LAB fragments: small pieces in the ring outside the outline (`d_cap` itself without).
    let cloud_uv = (pos.xz + lean) * vc_arch.map_xform.z + vc_arch.map_xform.xy;
    // Exact early-out before the form's hashes: the shift `form.x` is never under
    // -0.35 varsize - 0.55 tufts (`arch_cloud_form`), so `d_cap` before the fragments is at most
    // `d_hi` (1e-3 over, for rounding). At or under 0 the column is empty, and with the fragments on
    // at or under -0.5, where `arch_frag_cap` leaves it so: the same return as below.
    let d_hi = (p_b - thr) * inv_w + 0.35 * clamp(vc_arch.lab17.x, 0.0, 1.0) + 0.55 * clamp(vc_arch.lab17.y, 0.0, 1.0) + 1e-3;
    if d_hi <= select(0.0, -0.5, vc_arch.lab17.w > 0.0) {
        return vec3<f32>(0.0, h_norm, 1.0);
    }
    let form = arch_cloud_form(cloud_uv);
    let d_cap0 = (p_b - thr) * inv_w - form.x;
    let d_cap = arch_frag_cap(map_xz * vc_arch.map_xform.z + vc_arch.map_xform.xy, d_cap0, map_mip + 1.0);
    if d_cap <= 0.0 {
        return vec3<f32>(0.0, h_norm, 1.0);
    }
    // LAB varheight (lab19.x; 0: the slab's own heights, no lattice): this cloud's height over its
    // raised base as a share of the slab (`h_c`) and in world units (`above_c`).
    var h_c = h_norm;
    var above_c = above;
    let raise = arch_cloud_raise(pos.xz * vc_arch.map_xform.z + vc_arch.map_xform.xy);
    if raise > 0.0 {
        above_c = above - raise * domain_h;
        if above_c <= 0.0 {
            return vec3<f32>(0.0, h_norm, 1.0);
        }
        h_c = above_c / domain_h;
    }

    // 2. The contour stack (modulated by the independent spatial regime channel B so a single
    // clear sky organically mixes flat-bottomed humilis, towering congestus, and softer lifted
    // corridors via smooth density attenuation — never a hard mid-domain cutoff that aliases steps).
    let tower_exp = max(vc_arch.lab8.x, 0.25);
    let vig = pow(clamp(pv.y, 0.0, 1.0), tower_exp);
    let regime = clamp(pv.z, 0.0, 1.0);
    let top = clamp(mix(vc_arch.shape2.x, vc_arch.shape2.y, vig) * mix(0.84, 1.18, regime) * form.y, 0.06, 1.0);
    // LAB varheight: a raised cloud keeps its height unless it would pass the slab's top.
    let top_c = select(top, min(top, 1.0 - raise), raise > 0.0);
    let h_local = h_c / top_c;
    if h_local >= 1.0 {
        return vec3<f32>(0.0, 1.0, 1.0);
    }
    let row = clamp(mix(vc_arch.shape2.z, vc_arch.shape2.w, vig) + (regime - 0.5) * 0.44, 0.0, 1.0);
    // Rows 4..7 of the height LUT: R the raise, G the softness z, B the wisp share, A the ambient lift.
    let lut = textureSampleLevel(vc_height_lut, vc_clamp_sampler, vec2<f32>(h_local, (4.5 + row * 3.0) / 8.0), 0.0);
    let amb_h = lut.a;
    let lip = clamp(1.0 - above_c / ARCH_LIP, 0.0, 1.0);
    // Held just over one: a profile far above the softness pinned the body at full density
    // whatever the shape noise read, and the crowns came out as smooth pillows.
    // A cloud the form enlarges (`form.x` under 0: varsize, tufts) takes the enlargement at its
    // base and none at its top (the height table's R reaches 1 there), so its column still closes
    // at h_local 1 as an unshifted cloud's does, instead of being sliced flat by the top's cut.
    // Unchanged where the form shrinks a cloud or is off, and on a detached fragment (`d_cap0` at or
    // under 0: its `d_cap` is the fragment's own, which never took the enlargement).
    let close_k = select(0.0, max(-form.x, 0.0), d_cap0 > 0.0);
    let d_prof = min(d_cap - (1.0 - thr) * inv_w * max(lut.r, 0.55 * lip * lip) - close_k * lut.r, 1.0);
    if d_prof <= 0.0 {
        return vec3<f32>(0.0, h_local, amb_h);
    }
    // The softness: firm crowns, torn bases (the map's lee-side channel is not built yet).
    // Never under one: with (d - c) / (z - c), any profile at or above z is full density
    // whatever the noise reads, so a softness below the profile's ceiling leaves nothing to carve.
    let z_soft = max(0.35 + 1.4 * lut.g, 1.0);
    let wisp = lut.b;

    // This cloud's edge terms (LAB; the centre values while every per-cloud range is 0).
    let edge = arch_edge_terms(cloud_uv);

    // 3. The shape noise.
    let adv = vec3<f32>(vc_arch.wind.x + lean.x, -vc_arch.sun_color.w * 18.0, vc_arch.wind.y + lean.y);
    let foot = max(dist * ARCH_FOOT_PER_UNIT, 1.0);
    let shape_mip = clamp(log2(foot / ARCH_SHAPE_TEXEL), 0.0, 5.0);
    let y_stretch = max(vc_arch.lab8.y, 0.35);
    var shape_pos = pos + adv;
    // LAB shapewarp (lab10.w, world units; 0 off): the slow bulge field moves the shape lookup too,
    // so the heaps' cells shear and merge instead of repeating at one size. No extra read. LAB
    // varwarp: each cloud its own share of it (`edge.warp`, 1 without).
    if vc_arch.lab10.w > 0.0 {
        shape_pos += vec3<f32>(bulge.x, 0.0, bulge.y) * (vc_arch.lab10.w * edge.warp);
    }
    let shape_q = shape_pos * vec3<f32>(1.0, y_stretch, 1.0);
    var n_s = textureSampleLevel(vc_shape_volume, noise_sampler, shape_q * ARCH_INV_SHAPE, shape_mip).r;
    // LAB shapemix (lab11.x; 0 off and no read): a second lookup of the shape volume at shapescale
    // (lab11.y) of its frequency, turned and offset, mixed in where the regime is high, so the sky
    // holds heaps of two sizes. One more read per density sample (the light's taps too) when on.
    // Its share is 0 (and the read skipped) where the regime is at or under 0.25 or the cloud's own
    // share is 0: mix(n_s, n_big, 0) is n_s.
    let mix_k = clamp(edge.mix_share, 0.0, 1.0) * smoothstep(0.25, 0.75, regime);
    if vc_arch.lab11.x > 0.0 && mix_k > 0.0 {
        let k = clamp(vc_arch.lab11.y, 0.2, 0.9);
        let q2 = vec3<f32>(0.8 * shape_q.x - 0.6 * shape_q.z, shape_q.y, 0.6 * shape_q.x + 0.8 * shape_q.z) * (ARCH_INV_SHAPE * k)
            + vec3<f32>(0.37, 0.11, 0.73);
        let mip2 = clamp(log2(foot * k / ARCH_SHAPE_TEXEL), 0.0, 5.0);
        let n_big = textureSampleLevel(vc_shape_volume, noise_sampler, q2, mip2).r;
        // LAB varmix: each cloud its own share (`edge.mix_share`, shapemix without).
        n_s = mix(n_s, n_big, mix_k);
    }
    // LAB carvevar (lab10.z; 0 off): the carve swings with the regime, so some stretches of sky
    // hold big merged heaps (less carve) and others small broken ones (more carve). LAB varcarve
    // (lab14.y; 0 the regime alone): that share of the swing follows the cloud's own value.
    let carve_k = max(1.0 + vc_arch.lab10.z * mix(2.0 * regime - 1.0, edge.carve, vc_arch.lab14.y), 0.2);
    let c_s = vc_arch.carve.x * carve_k * n_s;
    let raw1 = (d_prof - c_s) / max(z_soft - c_s, ARCH_RAMP_FLOOR);
    // LAB vapour (lab9.y; 0 off): thin vapour reaches past the noise's cut by this share of the ramp
    // (step 5), instead of the cut being where the density starts.
    // It fades out over the last ARCH_VAPOUR_FADE of the profile, so the vapour ends at 0 on the
    // profile's own contour (`d_prof` 0, where the column ends) instead of in a step there.
    let vapour = edge.vapour * smoothstep(0.0, ARCH_VAPOUR_FADE, d_prof);
    if raw1 <= -vapour {
        return vec3<f32>(0.0, h_local, amb_h);
    }
    let s1 = clamp(raw1, 0.0, 1.0);

    // 4. The detail noise: the core is untouched by it, so the core skips it (and the curl map).
    // `s2raw` is the result before the clamp: under 0 outside the cut, where the LAB vapour reaches.
    var s2raw = min(raw1, 1.0);
    var n_d_billow = vc_arch.carve.z;
    {
        // Dense and high: billows. Thin and low: wisps.
        let f_bil = clamp(0.5 + 0.8 * s1 - 1.2 * wisp, 0.0, 1.0);
        var n_d = mix(vc_arch.carve.y, vc_arch.carve.z, f_bil);
        let detail_mip = log2(foot / ARCH_DETAIL_TEXEL) + vc_arch.wind.z;
        if detailed && detail_mip < 4.5 {
            var pd = pos + adv;
            // Two planes of the curl map (across the ground and upright): one plane alone is the
            // same all the way up a column and combs the wisps into vertical streaks.
            // Dense crowns take less curl warp (shape.w = bodywarp) so billows stay sculpted
            // while thin bases and fringes keep wispy shear.
            let curl_mip = clamp(log2(foot / ARCH_CURL_TEXEL) + 0.5, 0.0, 6.0);
            let c_xz = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (pd.xz + pos.y * vec2<f32>(0.55, 0.45)) * ARCH_INV_CURL, curl_mip).rg * 2.0 - 1.0;
            let c_xy = textureSampleLevel(vc_curl_map, vc_repeat_sampler, vec2<f32>(pd.x + pd.z * 0.5, pd.y) * ARCH_INV_CURL, curl_mip).rg * 2.0 - 1.0;
            var body_keep: f32 = max(mix(vc_arch.shape.w, 1.0, wisp) * (1.0 - 0.55 * s1 * (1.0 - wisp)), 0.0);
            let fringe: f32 = clamp(vc_arch.pad13.y, 0.0, 1.0);
            var fringe_w: f32 = 0.0;
            if fringe > 0.0 {
                fringe_w = fringe * (1.0 - smoothstep(ARCH_FRINGE_LO, ARCH_FRINGE_HI, raw1));
                if fringe_w > 0.0 {
                    body_keep = body_keep * mix(1.0, ARCH_FRINGE_CURL_KEEP, fringe_w);
                }
            }
            pd += vec3<f32>(c_xz.x + 0.5 * c_xy.x, 0.25 * c_xy.y, c_xz.y) * (ARCH_WISP_AMP * vc_arch.lab2.z * body_keep);
            let detail_lod: f32 = max(detail_mip, 0.0);
            var live: f32 = 0.0;
            if fringe_w > 0.0 {
                let e_c: vec4<f32> = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod + ARCH_FRINGE_MIP);
                let w_c: f32 = mix(e_c.r, e_c.g, ARCH_DETAIL_WISP_MIX);
                let b_c: f32 = mix(e_c.b, e_c.a, ARCH_DETAIL_BILLOW_MIX);
                let delta_c: f32 = mix(w_c - vc_arch.carve.y, b_c - vc_arch.carve.z, ARCH_FRINGE_BILLOW);
                let w_fringe: f32 = clamp(vc_arch.carve.y + delta_c * ARCH_FRINGE_CONTRAST, 0.0, 1.0);
                // The fine read enters `live` by (1 - fringe_w) (its wisp, through `w_use`) and by
                // f_bil (its billow): with the band full (fringe 1, raw1 at or under the cut) and no
                // billow share (f_bil 0: there wisp 5/12 or more) both are 0 and the read is
                // skipped, so the band's outer part takes the one coarse read. `live` is then
                // `w_fringe`: what mix(mix(w_raw, w_fringe, 1.0), b_raw, 0.0) gives by WGSL's
                // `x * (1 - t) + y * t` [code]; a backend that forms mix as `x + t * (y - x)` may
                // have rounded it to within one ulp of it [hypothesis].
                if fringe_w >= 1.0 && f_bil <= 0.0 {
                    live = w_fringe;
                } else {
                    let e = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod);
                    let w_raw: f32 = mix(e.r, e.g, ARCH_DETAIL_WISP_MIX);
                    let b_raw: f32 = mix(e.b, e.a, ARCH_DETAIL_BILLOW_MIX);
                    let w_use: f32 = mix(w_raw, w_fringe, fringe_w);
                    live = mix(w_use, b_raw, f_bil);
                }
            } else {
                let e = textureSampleLevel(vc_detail_volume, noise_sampler, pd * ARCH_INV_DETAIL, detail_lod);
                live = mix(mix(e.r, e.g, ARCH_DETAIL_WISP_MIX), mix(e.b, e.a, ARCH_DETAIL_BILLOW_MIX), f_bil);
            }
            n_d = mix(live, n_d, smoothstep(3.0, 4.5, detail_mip));
        }
        n_d_billow = n_d;
        let c_d = mix(0.60, 0.80, wisp) * n_d * (ARCH_DETAIL_GAIN * vc_arch.lab1.x);
        // The billows crease full-density crowns too (the divisor no longer cancels the carve there).
        s2raw = (s2raw - c_d) / max(1.0 - vc_arch.lab5.z * c_d, 0.25);
    }
    let s2 = clamp(s2raw, 0.0, 1.0);

    // 5. Extinction: each step of s the same factor; the last of it eased to zero; the base fades in.
    // LAB: edgetop/edgebot (> 0) ramp smoothly from soft frayed bases to crisp convective crowns
    // on thick bodies (d_cap high), while small outer/detached fragments (d_cap low) keep a wide
    // translucent ramp so thin edge pieces vary in opacity instead of clamping to opaque cutouts.
    var z_edge = select(select(ARCH_EDGE, vc_arch.lab0.y, vc_arch.lab0.y > 0.0), clamp(1.4 * lut.g, 0.22, 1.0), vc_arch.lab0.y < 0.0);
    if vc_arch.lab7.z > 0.0 && vc_arch.lab7.w > 0.0 {
        let regime_soft = smoothstep(0.55, 0.95, regime) * 0.14;
        let edge_h = mix(vc_arch.lab7.w, vc_arch.lab7.z, smoothstep(0.06, 0.55, h_local)) + regime_soft;
        let body_firm = smoothstep(0.10, 0.55, d_cap);
        z_edge = clamp(mix(max(vc_arch.lab7.w, ARCH_EDGE_THIN), edge_h, body_firm), 0.10, 1.0);
    }
    // LAB feather (lab9.x; 0 off): where the density is under the feather, the ramp relaxes toward
    // the thin pieces' soft one, so a firm crown keeps its firm core and gains a wide, faint margin.
    if edge.feather > 0.0 {
        z_edge = mix(max(z_edge, ARCH_EDGE_THIN), z_edge, smoothstep(0.0, edge.feather, s2));
    }
    // With the LAB vapour the ramp starts `vapour` of itself outside the cut (0: the shipped s2 / z).
    let z_c = max(z_edge, 0.05);
    let s3 = clamp((s2raw + vapour * z_c) / (z_c * (1.0 + vapour)), 0.0, 1.0);
    // Preserve 3D internal cauliflower density variation inside dense cloud bodies (where s3
    // would otherwise clamp flat to 1.0) while leaving thin outer wisps (s3 < 0.25) untouched,
    // and vary the base ramp with the 128^3 shape field for real hanging underside lobes.
    let core_w = smoothstep(0.25, 0.90, s3);
    let core_mod = mix(1.0, clamp(1.50 - 0.56 * n_s - 0.54 * n_d_billow, 0.34, 1.42), core_w);
    let base_ramp = mix(420.0, 2200.0, n_s);
    // LAB toe (lab9.z, shipped 0.10; per cloud in `edge`): the share of the ramp over which the
    // thinnest density eases in. LAB vardens: the cloud's own density multiplier (`edge.dens`, 1
    // without). LAB thinfade: thin columns keep only part of it (`arch_thin_keep`, 1 without).
    let sigma = vc_arch.ground_bounce.w * exp2(-vc_arch.carve.w * (1.0 - s3)) * core_mod
        * smoothstep(0.0, edge.toe, s3) * smoothstep(0.0, base_ramp, above_c) * edge.dens * arch_thin_keep(d_cap);
    return vec3<f32>(sigma, h_local, amb_h);
}

// The share of the sky the overcast and storm layers hold: their density is the deck path's,
// the fair and broken layers' the cell path's.
fn arch_deck_share() -> f32 {
    return clamp(vc_arch.weights.z + vc_arch.weights.w, 0.0, 1.0);
}

// The overcast and storm deck's share of the clouds' extinction at its weight `w_deck`
// (`arch_deck_share`): the weight, eased to 0 over ARCH_DECK_CUT..ARCH_DECK_FULL, under which the
// deck is not traced. The deck is optically thick, so a share of its extinction at the cut (0.005)
// was still a pale veil over the whole sky, and it went in one frame when a fade took the weight
// under the cut (about 80 % into a stretched fade from rain to clear) [design, #5492]. The weight
// itself from ARCH_DECK_FULL up: a steady deck is as before. cloud_shadow_field.wesl and
// cloud_ibl.wesl have the same function; a test in cloud_archetypes.rs checks the three agree.
const ARCH_DECK_CUT: f32 = 0.005;
const ARCH_DECK_FULL: f32 = 0.02;

fn arch_deck_gain(w_deck: f32) -> f32 {
    return w_deck * smoothstep(ARCH_DECK_CUT, ARCH_DECK_FULL, w_deck);
}

// A layer of the deck (overcast `w.z`, storm `w.w`) is read while its share of the deck's weight
// is over ARCH_DECK_LAYER_CUT. The CPU eases the weights exponentially (`slew_toward`), so a layer a
// weather change leaves behind never reaches exactly 0: gated at `> 0.0` it was read on every deck
// sample for good. The deck's cover is the layers' maps weighted by their shares (`w.z / w_deck`,
// `w.w / w_deck`) and each map value is in 0..1, so dropping a layer under the gate moves the
// normalised cover (and its other two channels) by less than the gate: no visible step [hypothesis].
// Anything the old absolute gate (`w.z > 0.005`) read is still read (`w_deck <= 1`). After a 30 s
// change from storm to overcast the storm layer's gate closes just after the fade ends, the weights
// following a fade closely (about 65 s after it began with the 9 s ease alone; cloud_archetypes.rs
// `the_deck_fades_out_at_its_cut`) [design]. The same gate in
// cloud_shadow_field.wesl and cloud_ibl.wesl.
const ARCH_DECK_LAYER_CUT: f32 = 0.005;

// Symmetric upper cutoff for the cell path under a heavy overcast/storm deck: eases the small
// remaining cell share smoothly to zero over ARCH_CELLS_FULL..ARCH_CELLS_CUT so heavy overcast
// skies (e.g. amount 0.80, w_deck ~ 0.96) skip the full 3D cell evaluation when its contribution
// under an opaque deck is negligible, without any step during weather transitions.
const ARCH_CELLS_FULL: f32 = 0.88;
const ARCH_CELLS_CUT: f32 = 0.95;

fn arch_cells_gain(w_deck: f32) -> f32 {
    return (1.0 - w_deck) * (1.0 - smoothstep(ARCH_CELLS_FULL, ARCH_CELLS_CUT, w_deck));
}

// Returns vec3(extinction_density, local_h_norm, ambient_height_lift): the cell path and the
// deck path mixed by the deck's share of the weights; the height and the lift are those of
// whichever path gave the density.
fn arch_sample_density(
    pos: vec3<f32>,
    cam_xz: vec2<f32>,
    dist: f32,
    detailed: bool,
    noise_sampler: sampler,
) -> vec3<f32> {
    let w_deck = arch_deck_share();
    if w_deck <= ARCH_DECK_CUT {
        return arch_density_cells(pos, cam_xz, dist, detailed, noise_sampler);
    }
    if w_deck >= ARCH_CELLS_CUT {
        let deck = arch_density_deck(pos, cam_xz, dist, detailed, noise_sampler);
        if w_deck >= 0.995 {
            return deck;
        }
        let scale = mix(w_deck, 1.0, smoothstep(ARCH_CELLS_CUT, 0.995, w_deck));
        return vec3<f32>(scale * deck.x, deck.y, deck.z);
    }
    let above_mix = arch_above(pos, cam_xz);
    let cell_base_blend = mix(1.0, smoothstep(0.0, 2200.0, above_mix), smoothstep(0.20, 0.55, w_deck));
    let cell_w = arch_cells_gain(w_deck) * cell_base_blend;
    var cells = vec3<f32>(0.0, 0.0, 1.0);
    if cell_w > 1e-4 {
        cells = arch_density_cells(pos, cam_xz, dist, detailed, noise_sampler);
    }
    let deck = arch_density_deck(pos, cam_xz, dist, detailed, noise_sampler);
    let part_cells = cell_w * cells.x;
    let part_deck = arch_deck_gain(w_deck) * deck.x;
    let total = part_cells + part_deck;
    if total <= 1e-9 {
        return vec3<f32>(0.0, mix(cells.y, deck.y, w_deck), mix(cells.z, deck.z, w_deck));
    }
    return vec3<f32>(total, (part_cells * cells.yz + part_deck * deck.yz) / total);
}

// LAB deckshade (lab18.y; 0 off: 1, nothing read) [design]: the deck's light factor at map
// coordinates `uv` from the column above the point against its neighbourhood. A thick deck's
// underside is lit by the diffuse light coming through it, which falls with the column's depth
// and never runs out (the light model's own terms saturate there: every exp(-tau) is ~0, so the
// shipped deck reads one value whatever its thickness). `here` the column's optical depth (the
// shadow field's A), `around` the mean of four columns ARCH_SHADE_REACH away; `rel` the column's
// excess over them, and the light times 1 - rel held to 0.4..1.6 at deckshade 1: a column 40 %
// thicker than around it reads at 0.6, one 40 % thinner at 1.4. Relative, so the mean light stays
// about as before whatever the deck's own thickness. Four more reads of the field, and a fifth for
// `here` unless the caller has it (`here_a`, the field's A at `uv`; under 0 when not read).
// cloud_ibl.wesl has the same function and gives it the tap its light read at the same place.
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

// LAB underlight (lab21.y; 0 off, not called) [design]: the overcast and storm deck's underside
// light of its own. Under a thick deck every term of the light model saturates (each exp(-tau)
// toward the sun is ~0, the sky light is cut by the column above to its floor several times
// over), so the underside reads one near-black value however thick or thin the deck is above
// it [observed in stills of a thick deck without fog, 2026-12-13]. What lights a thick layer's underside
// is the diffuse light coming through it, which falls with the optical depth of the column
// above as 1 / (1 + 3/4 (1 - g) tau) and never runs out [hypothesis: the two-stream form for a
// thick layer that scatters without absorbing, g about 0.85 for cloud droplets; constants not
// checked against a source]. Its light at the top is stood for by the sky's colour
// (`sky_top`: the weather's own colour for its overcast as seen from below), relative to a column
// of ARCH_UNDER_REF, held to 0.3..1.6 (dark grey under the thickest parts, pale where thin),
// plus a tenth of the horizon's colour reaching in from the sides, the same everywhere, so the
// lowest pieces, with the most cloud above them, read mostly by it and darker than the base
// behind them. `tau_above` the column's depth above the point (the shadow field's A, less with
// the height in the slab). Times `underlight` (0..2, 1 as designed).
const ARCH_UNDER_K: f32 = 0.11;
const ARCH_UNDER_REF: f32 = 20.0;

fn arch_under_light(tau_above: f32, sky_top: vec3<f32>) -> vec3<f32> {
    let t_rel = (1.0 + ARCH_UNDER_K * ARCH_UNDER_REF) / (1.0 + ARCH_UNDER_K * max(tau_above, 0.0));
    return clamp(vc_arch.lab21.y, 0.0, 2.0) * (sky_top * clamp(t_rel, 0.30, 1.6) + arch_sky_horizon * 0.10);
}

// LAB softshade (pad13.x; 0 the point tap as before, and shipped: no visible difference in
// from-below sweeps [observed: stills of 13 Dec 2026, softshade 0 against 0.45]): the footprint the
// medium-scale sun-ward light tap reads the clouds at. That tap stands for the light coming
// through about ARCH_TAP_CONE of its 1,400 units of cloud, but read at the view's own level of
// detail it is a point. The cause the key was made for [hypothesis: read from the shader, not
// isolated in a capture]: where the tap crosses a smooth lobe's surface (its shape alone, no
// detail) the light steps from lit to fully shaded (its optical depth, times the billow gain,
// takes the light to a few percent), and the step traces the lobe's surface as a long crisp curve
// inside a cloud seen from below. Read at a footprint as wide as the tap's own distance (the shape volume a
// level of about 2.5 coarser at 1,400 units, the maps' a level coarser), the tap's density changes
// over about its own distance, so the terminator turns over some 1,400 units instead of a few
// hundred. The detailed near tap (480 units) is not changed: it carries the fine billow relief.
// The fair and broken skies only: the overcast and storm deck (approved with the point tap) keeps
// it, by the deck's share of the sky.
const ARCH_TAP_CONE: f32 = 1.0;

fn arch_light_tap_dist(dist: f32, sd: f32) -> f32 {
    // Off (pad13.x at or under 0, as shipped): the mix's weight below is 0 and it gives `dist + sd`
    // exactly (`x * (1 - 0) + y * 0`, or `x + 0 * (y - x)`), so the cone is not worked out.
    if vc_arch.pad13.x <= 0.0 {
        return dist + sd;
    }
    let cone = ARCH_TAP_CONE * sd / ARCH_FOOT_PER_UNIT;
    return mix(dist + sd, max(dist + sd, cone), clamp(vc_arch.pad13.x, 0.0, 1.0) * (1.0 - arch_deck_share()));
}

// Ray-invariant lighting terms computed once per pixel before the march loop so `arch_eval_light`
// avoids recomputing phase functions, `pow(...)`, and uniform-only blends on every lit step.
struct ArchRayLight {
    day: f32,
    night_w: f32,
    w_deck: f32,
    ao_floor: f32,
    overcast_w: f32,
    fair_w: f32,
    sky_top: vec3<f32>,
    low_sun: f32,
    sun_veil: f32,
    sunset_graze: f32,
    p0: f32,
    p1: f32,
    night_soft: f32,
    b2_eff: f32,
    amb_gain: f32,
    ring_sun_w: f32,
    zen_k: f32,
    gnd_k: f32,
    day_veil_term: f32,
    c4: f32,
    c5: f32,
    c16: f32,
    wisp_fwd: f32,
    ov_fwd: f32,
    ov_k: f32,
    w_storm_l: f32,
    storm_k: f32,
    flash_peak: f32,
}

fn arch_prepare_ray_light(cos_t: f32) -> ArchRayLight {
    var rl: ArchRayLight;
    let day = smoothstep(0.25, 0.85, vc_arch.light_dir.w);
    let night_w = (1.0 - day) * (1.0 - smoothstep(0.02, 0.25, vc_arch.light_dir.w));
    let sunup = day * smoothstep(0.0, 0.40, vc_arch.light_dir.y);
    let w_deck = arch_deck_share();
    let overcast_w = clamp(vc_arch.weights.z + vc_arch.weights.w * 0.35, 0.0, 1.0);
    let low_sun = smoothstep(0.60, 0.04, vc_arch.light_dir.y);
    let c_pos = max(cos_t, 0.0);
    let c2 = c_pos * c_pos;
    let c4 = c2 * c2;
    let c8 = c4 * c4;
    let sunset_graze = smoothstep(0.18, 0.0, vc_arch.light_dir.y)
        * smoothstep(-0.085, -0.025, vc_arch.light_dir.y)
        * clamp(vc_arch.wind.w, 0.0, 2.5);
    var p0 = 0.0;
    var p1 = 0.0;
    if vc_arch.lab8.z >= 0.5 {
        p0 = min(arch_draine(cos_t), vc_arch.lab3.w);
        p1 = min(arch_hg(cos_t, min(vc_arch.lab3.y, 0.25)), vc_arch.lab3.w);
    } else {
        p0 = min(arch_hg(cos_t, vc_arch.lab3.x), vc_arch.lab3.w);
        p1 = min(arch_hg(cos_t, vc_arch.lab3.y), vc_arch.lab3.w);
    }
    let b2 = vc_arch.lab0.w;
    let sunup_amb = max(sunup, clamp(sunset_graze * 0.78, 0.0, 1.0));
    let w_storm_l = clamp(vc_arch.weights.w / max(vc_arch.weights.z + vc_arch.weights.w, 1e-5), 0.0, 1.0);

    rl.day = day;
    rl.night_w = night_w;
    rl.w_deck = w_deck;
    rl.ao_floor = select(mix(mix(mix(0.50, 0.22, sunup), 0.42, night_w), 0.20, w_deck), vc_arch.lab2.w, vc_arch.lab2.w >= 0.0);
    rl.overcast_w = overcast_w;
    rl.fair_w = clamp(vc_arch.weights.x, 0.0, 1.0);
    rl.sky_top = mix(arch_sky_horizon, arch_sky_upper, 0.56);
    rl.low_sun = low_sun;
    rl.sun_veil = c2 * c_pos * low_sun * (1.0 - overcast_w * 0.60);
    rl.sunset_graze = sunset_graze;
    rl.p0 = p0;
    rl.p1 = p1;
    rl.night_soft = mix(mix(0.45, 1.0, smoothstep(0.25, 0.92, cos_t)), 1.0, max(day, sunset_graze));
    rl.b2_eff = mix(b2, min(b2, 0.17), night_w);
    rl.amb_gain = mix(2.2 * pow(0.13, sunup_amb), 1.35, night_w) * vc_arch.lab1.y;
    rl.ring_sun_w = mix(mix(0.62, 0.14, smoothstep(0.55, 1.0, sunup)), 0.42, night_w);
    rl.zen_k = mix(1.5, 1.12, max(sunup_amb, night_w)) * vc_arch.lab4.x;
    rl.gnd_k = mix(1.0, 0.5, max(sunup, night_w)) * vc_arch.lab4.z;
    rl.day_veil_term = 0.20 * rl.sun_veil * mix(1.0, 0.52, day);
    rl.c4 = c4;
    rl.c5 = c4 * c_pos;
    rl.c16 = c8 * c8;
    rl.wisp_fwd = 0.42 + 0.38 * c_pos;
    rl.ov_fwd = 0.65 + 0.75 * c_pos;
    rl.ov_k = clamp(vc_arch.flash.w, 0.25, 2.5);
    rl.w_storm_l = w_storm_l;
    rl.storm_k = 1.0 - 0.30 * vc_arch.lab18.z * w_storm_l;
    rl.flash_peak = max(vc_arch.flash.r, max(vc_arch.flash.g, vc_arch.flash.b));
    return rl;
}

// Blurred macro Cloud Shadow Field + 1-2 short unjittered local billow taps (or legacy 6-tap
// sun shadow march via shadow=0) + multi-scattering cloud lighting.
fn arch_eval_light(
    pos: vec3<f32>,
    dir: vec3<f32>,
    cam_xz: vec2<f32>,
    dist: f32,
    sigma: f32,
    h_local: f32,
    amb_h: f32,
    cos_t: f32,
    jitter: f32,
    rl: ArchRayLight,
    local_taps: bool,
    noise_sampler: sampler,
) -> vec3<f32> {
    let ldir = vc_arch.light_dir.xyz;
    var tau_sun = 0.0;
    var tau_up = 0.0;
    var tau_macro_dbg = 0.0;
    var tau_local_ao = 0.0;
    // The shadow field's A at the sample's own column, when read below (for `arch_deck_shade`).
    var here_a = -1.0;
    if vc_arch.lab6.z >= 0.5 {
        // Blurred macro Cloud Shadow Field + 1-2 short unjittered local billow taps
        // (Bauer 2019 slides 33-36): eliminates 6-tap shadow shimmer inside dark bellies, adds
        // long-range cloud-on-cloud shadows, and drops lighting lookups from 8 to 2-3 per step.
        let domain_h = max(vc_arch.domain.y, 1.0);
        let inv_span = vc_arch.map_xform.z;
        let billow_g = max(vc_arch.lab6.w, 0.0);
        let reach = max(vc_arch.lab0.z, 0.05);
        var tau_local = 0.0;
        var handoff = 0.0;
        if local_taps {
            // Local high-frequency cauliflower billow self-shadowing (zero per-frame random jitter).
            let sd0 = 480.0;
            let s0 = arch_sample_density(pos + ldir * sd0, cam_xz, dist + sd0, true, noise_sampler).x;
            tau_local = s0 * 800.0;
            handoff = 1200.0;
            if vc_arch.lab6.z < 1.5 {
                // Medium-scale puff-on-puff shadow uses `detailed = false` (128^3 shape volume only),
                // skipping 2x curl + 64^3 detail fetches while keeping crisp sculpted billow contrast.
                let sd1 = 1400.0;
                let s1 = arch_sample_density(pos + ldir * sd1, cam_xz, arch_light_tap_dist(dist, sd1), false, noise_sampler).x;
                tau_local += s1 * 1250.0;
                handoff = 2200.0;
            }
        }
        // Blurred macro shadow shifted past the local taps so near & far don't double-count.
        let far_p = pos + ldir * handoff;
        let far_h = clamp(arch_above(far_p, cam_xz) / domain_h, 0.0, 1.0);
        let sh_uv = far_p.xz * inv_span + vc_arch.map_xform.xy;
        let sh = textureSampleLevel(vc_shadow_field, vc_repeat_sampler, sh_uv, 0.0);
        var tau_macro = 0.0;
        if far_h <= 0.06 {
            tau_macro = sh.r;
        } else if far_h <= 0.36 {
            tau_macro = mix(sh.r, sh.g, (far_h - 0.06) / 0.30);
        } else if far_h <= 0.68 {
            tau_macro = mix(sh.g, sh.b, (far_h - 0.36) / 0.32);
        } else {
            tau_macro = mix(sh.b, 0.0, (far_h - 0.68) / 0.32);
        }
        tau_macro_dbg = tau_macro * reach;
        tau_sun = tau_local * billow_g + tau_macro * reach;
        // Bauer 2019 slide 36: reuse the local high-frequency density taps to occlude ambient
        // skylight inside shadowed cloud bellies for crisp 3D billow crevices.
        tau_local_ao = tau_local * 0.45;

        // Smooth macro sky occlusion from above + local 3D billow crevice occlusion.
        let h_here = clamp(arch_above(pos, cam_xz) / domain_h, 0.0, 1.0);
        let sh_here = textureSampleLevel(vc_shadow_field, vc_repeat_sampler, pos.xz * inv_span + vc_arch.map_xform.xy, 0.0);
        here_a = sh_here.a;
        let up_r = max(vc_arch.lab2.y, 0.05);
        tau_up = sh_here.a * pow(max(1.0 - h_here, 0.0), 1.25) * up_r + tau_local_ao;
    } else {
        // Legacy 6-tap sun shadow march + 2 vertical taps (kept selectable via shadow=0).
        let edges = array<f32, 7>(0.0, 180.0, 500.0, 1200.0, 2800.0, 6400.0, 14000.0);
        let far_scale = mix(1.0, 0.75, rl.w_deck);
        let reach = max(vc_arch.lab0.z, 0.05) * mix(1.5, 1.0, rl.w_deck);
        for (var k: u32 = 0u; k < 6u; k++) {
            let near_j = fract(jitter + f32(k) * 0.61803399);
            let sd = reach * mix(edges[k], edges[k + 1u], select(mix(0.5, near_j, 0.15), near_j, k < 3u));
            let sp = pos + ldir * sd;
            let near_tap = k < 3u;
            let s_samp = arch_sample_density(sp, cam_xz, dist + sd, near_tap, noise_sampler);
            tau_sun += s_samp.x * select(far_scale, 1.0, near_tap) * reach * (edges[k + 1u] - edges[k]);
        }
        let up_r = max(vc_arch.lab2.y, 0.05) * mix(4.0, 1.0, rl.w_deck);
        let up_a = arch_sample_density(pos + vec3<f32>(0.0, 700.0 * up_r, 0.0), cam_xz, dist, false, noise_sampler);
        let up_b = arch_sample_density(pos + vec3<f32>(0.0, 2400.0 * up_r, 0.0), cam_xz, dist, false, noise_sampler);
        tau_up = (up_a.x * 1400.0 + up_b.x * 2600.0) * 0.58 * up_r;
        tau_macro_dbg = tau_sun;
    }
    let dens_norm = clamp(sigma / max(vc_arch.ground_bounce.w, 1e-7), 0.0, 1.4);
    // Sculpted 3D billow relief inside shadowed bellies (denser hanging puffs shade deeper into
    // cool crevices while recessed pockets between puffs admit soft filtered skylight).
    let puff_ao = mix(1.0, clamp(1.18 - 0.42 * dens_norm, 0.64, 1.18), 0.75) * mix(0.76, 1.06, exp(-0.55 * tau_local_ao));
    let sky_ao = mix(rl.ao_floor, 1.0, exp(-0.6 * tau_up)) * puff_ao;

    var final_lit = vec3<f32>(0.0);
    if vc_arch.lab0.x >= 1.5 {
        // Two octaves of direct light [documented: Bauer 2019, slides 28-30]: the first by the
        // full depth toward the sun, the second by a share of it with a wider lobe; dense cloud
        // never scatters less than a floor toward any side. Thin cloud in the sun takes the most
        // light and the thick middle the least: the bright margin and the dark core of a cloud
        // seen from the ground [design: tuned by eye, lab w1, w2].
        let tau_eff = tau_sun * mix(1.0, 0.44, clamp(rl.sunset_graze * 1.35 * (1.0 - 0.50 * amb_h), 0.0, 0.85));
        let back = vc_arch.lab2.x * mix(0.38, 1.0, arch_remap(dens_norm, 0.04, 0.55)) * mix(1.0, 0.52, rl.night_w);
        let thin_sun = (1.0 - smoothstep(0.04, 0.50, dens_norm)) * exp(-0.85 * tau_eff);
        let wisp_trans = thin_sun * rl.wisp_fwd;
        let deep_ms = vc_arch.lab7.y * exp(-vc_arch.lab7.x * tau_eff) * mix(1.0, 1.35, rl.night_w);
        var lunar_glow = 0.0;
        var night_veil = 0.0;
        if rl.night_w > 0.0 {
            let moon_rim = rl.c4 * exp(-0.38 * tau_eff);
            let moon_corona = rl.c16 * exp(-0.20 * tau_eff);
            lunar_glow = rl.night_w * (moon_rim * 1.65 + moon_corona * 3.10);
            night_veil = rl.c5 * exp(-0.32 * tau_eff) * rl.night_w * 0.55;
        }
        let veil = vc_arch.sun_color.rgb * ((rl.day_veil_term + night_veil) * vc_arch.lab4.w);

        var cells_out = vec3<f32>(0.0);
        if rl.overcast_w < 1.0 {
            let two = (max(rl.p0, back) * exp(-tau_eff) + vc_arch.lab3.z * max(rl.p1, back) * exp(-rl.b2_eff * tau_eff) + wisp_trans) * rl.night_soft + lunar_glow + deep_ms;
            let zenith_amb = arch_sky_upper * (0.35 + 0.65 * amb_h) * sky_ao * 0.80;
            let ground_amb = vc_arch.ground_bounce.rgb * (0.05 * (1.0 - amb_h));
            let ring_cells = arch_sky_horizon * (1.0 - 0.55 * amb_h) * mix(0.35, 1.0, exp(-0.35 * tau_eff)) * rl.ring_sun_w;
            let cell_amb = (zenith_amb * rl.zen_k + ring_cells * vc_arch.lab4.y + ground_amb * rl.gnd_k) * exp(-vc_arch.lab5.y * tau_eff);
            cells_out = vc_arch.sun_color.rgb * (0.2875 * two * vc_arch.lab1.z) + cell_amb * rl.amb_gain + veil;
        }
        if rl.overcast_w > 1e-4 {
            // Overcast & storm deck lighting unified on the same blurred Cloud Shadow Field + 3-octave
            // Draine scattering: heavy cool slate-grey rain bellies with 3D underside billow relief
            // contrasted against luminous silver sun-breaks (ground bounce restrained to prevent beige wash).
            let tau_ov = tau_eff * 0.72;
            let ov_break = smoothstep(2.6, 0.22, tau_ov) * rl.ov_fwd;
            let ov_two = (max(rl.p0, back * 0.85) * exp(-tau_ov)
                + vc_arch.lab3.z * max(rl.p1, back * 0.85) * exp(-rl.b2_eff * tau_ov)
                + wisp_trans * 1.15
                + ov_break * 0.55 * rl.ov_k) * rl.night_soft + lunar_glow * 0.65 + deep_ms * 1.35;
            let ov_sky = mix(arch_sky_horizon, arch_sky_upper, 0.45 + 0.30 * amb_h);
            let ov_puff = mix(0.68, 1.32, 1.0 - smoothstep(0.06, 0.86, dens_norm));
            let ov_occ = mix(0.24, 1.0, exp(-0.44 * tau_ov)) * mix(0.42, 1.0, sky_ao) * ov_puff;
            let ov_amb = ov_sky * (0.50 + 0.55 * amb_h + 0.65 * ov_break) * ov_occ
                + vc_arch.ground_bounce.rgb * (0.06 * (1.0 - amb_h) * ov_occ);
            let ov_lit = vc_arch.sun_color.rgb * (0.31 * ov_two * vc_arch.lab1.z) + ov_amb * (0.64 * vc_arch.lab1.y) + veil * 0.75;
            cells_out = select(mix(cells_out, ov_lit, rl.overcast_w), ov_lit, rl.overcast_w >= 1.0);
        }
        // LAB underlight (lab21.y; 0 off) [design]: `arch_under_light`, the deck's share of the
        // light the larger of it and the model's own (sunlit breaks and thin parts keep theirs),
        // before deckshade and storm darken the deck's share below. `tau_up` less its local taps:
        // the column above the point only. Gated at ARCH_DECK_CUT (not > 0.0) because exponential
        // weight slewing never reaches exact zero after a deck clears.
        if vc_arch.lab21.y > 0.0 && rl.w_deck > ARCH_DECK_CUT {
            let under = arch_under_light(tau_up - tau_local_ao, rl.sky_top);
            cells_out = mix(cells_out, max(cells_out, under), rl.w_deck);
        }
        // LAB deckshade (lab18.y; 0 off) [design]: `arch_deck_shade`. LAB storm (lab18.z): the
        // storm share's light up to 30 % darker, its floor (the lowest 30 % of its profile, and the
        // scud: `arch_scud_out`) up to 40 % more, so a rain deck reads darker than an overcast
        // one in the same light. Gated at ARCH_DECK_CUT so cleared fair skies skip the 4 shadow
        // reads after a weather transition.
        if (vc_arch.lab18.y > 0.0 || vc_arch.lab18.z > 0.0) && rl.w_deck > ARCH_DECK_CUT {
            let floor_k = 1.0 - 0.40 * vc_arch.lab18.z * rl.w_storm_l * (1.0 - smoothstep(0.0, 0.30, h_local));
            let storm_k = rl.storm_k;
            var shade = 1.0;
            if vc_arch.lab18.y > 0.0 {
                shade = arch_deck_shade(pos.xz * vc_arch.map_xform.z + vc_arch.map_xform.xy, here_a);
            }
            cells_out = cells_out * mix(1.0, shade * floor_k * storm_k, arch_deck_share());
        }
        if vc_arch.lab0.x > 9.5 {
            // LAB debug views: 10 second octave sun, 11 sky_ao, 12 sigma share, 13 macro shadow field.
            let b2 = vc_arch.lab0.w;
            var dbg = exp(-b2 * tau_sun);
            if vc_arch.lab0.x > 10.5 { dbg = sky_ao; }
            if vc_arch.lab0.x > 11.5 { dbg = clamp(sigma / max(vc_arch.ground_bounce.w, 1e-7), 0.0, 1.0); }
            if vc_arch.lab0.x > 12.5 { dbg = exp(-b2 * tau_macro_dbg); }
            cells_out = vec3<f32>(dot(vc_arch.sun_color.rgb, vec3<f32>(0.3333)) * 0.30 * dbg);
        }
        final_lit = cells_out;
    } else {
        // Legacy lab light modes (light=0 slab model, light=1 3-octave HG deck model).
        var ms_direct = 0.0;
        var att = 1.0;
        var contrib = 1.0;
        var ecc = 1.0;
        for (var oct: u32 = 0u; oct < 3u; oct++) {
            let ph = mix(arch_hg(cos_t, 0.78 * ecc), arch_hg(cos_t, -0.32 * ecc), 0.22);
            ms_direct += contrib * exp(-tau_sun * att) * ph;
            att *= 0.34;
            contrib *= 0.52;
            ecc *= 0.55;
        }
        ms_direct = min(ms_direct * 0.56, 3.6);
        let away_sun = clamp(0.5 - 0.5 * cos_t, 0.0, 1.0);
        let powder = min(mix(1.0, 2.0 * (1.0 - exp(-2.0 * tau_sun)), 0.45 * away_sun), 1.35);
        let direct = vc_arch.sun_color.rgb * (0.98 * ms_direct * powder);
        let thin_break = smoothstep(3.0, 0.35, tau_sun) * rl.overcast_w;
        let upper_amb = rl.sky_top * mix(mix(0.06, 0.32, rl.overcast_w), mix(0.80, 0.96, rl.overcast_w), amb_h) * (0.52 + 0.85 * thin_break);
        let dusk_glow = arch_sky_horizon * (1.0 - rl.day) * mix(0.9, 0.25, amb_h);
        let lower_amb = dusk_glow + vc_arch.ground_bounce.rgb * mix(mix(0.46, 0.10, rl.fair_w), 0.10, amb_h);
        let occ_floor = mix(mix(0.44, 0.18, rl.fair_w), 0.20, rl.overcast_w);
        let occ_k = mix(0.45, 0.44, rl.overcast_w);
        let core_occ = mix(occ_floor, 1.0, exp(-occ_k * tau_sun));
        let deck_ambient = (upper_amb + lower_amb) * core_occ
            + vc_arch.sun_color.rgb * (0.50 * thin_break + 0.34 * rl.sun_veil);
        let zenith_amb = arch_sky_upper * (0.35 + 0.65 * amb_h) * sky_ao * 0.80;
        let ring_amb = arch_sky_horizon * (1.0 - 0.55 * amb_h) * mix(0.35, 1.0, exp(-0.35 * tau_sun)) * mix(0.50, 0.08 + 0.10 * rl.low_sun, rl.day);
        let ground_amb = vc_arch.ground_bounce.rgb * (0.05 * (1.0 - amb_h));
        let fair_ambient = zenith_amb + ring_amb + ground_amb + vc_arch.sun_color.rgb * (0.20 * rl.sun_veil);
        let ambient = mix(fair_ambient, deck_ambient, rl.overcast_w);
        let fair_level = 1.0 - rl.overcast_w;
        let deck_lit = direct * mix(1.0, 0.85, fair_level) + ambient * mix(1.0, mix(1.0, 0.52, rl.day), fair_level);
        var cells_out = vec3<f32>(0.0);
        if vc_arch.lab0.x < 0.5 {
            let dn = arch_sample_density(pos - vec3<f32>(0.0, 1800.0, 0.0), cam_xz, dist, false, noise_sampler);
            let tau_col = tau_up + dn.x * 3600.0 + sigma * 800.0;
            let sun_s = vc_arch.sun_color.rgb * 0.42;
            let a2 = 0.22;
            let build = (1.0 - 0.8 * exp(-tau_col / 1.5)) * (1.0 - 0.7 * exp(-tau_sun));
            let cell_direct = 0.25 * arch_draine(cos_t) * exp(-tau_sun)
                + build * (1.69 * arch_hg(cos_t, 0.40) * exp(-0.40 * tau_sun) + 1.51 * arch_hg(cos_t, 0.15) * exp(-a2 * tau_sun));
            let w_up = (0.14 * (tau_col - tau_up) + 0.6667) / (0.14 * tau_col + 1.3333);
            let t_gc = vec3<f32>(0.80, 0.72, 0.58);
            let ground_l = dot(vc_arch.ground_bounce.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
            let amb_lower = mix(vc_arch.ground_bounce.rgb, vec3<f32>(ground_l), 0.4) * t_gc * (0.42 * 0.55) + arch_sky_horizon * (vec3<f32>(1.0) - t_gc);
            let amb_upper = 0.5 * (arch_sky_upper + arch_sky_horizon);
            let deep = sun_s * (0.22 * max(vc_arch.light_dir.y, 0.0) * (1.0 - exp(-a2 * tau_sun)));
            cells_out = 0.42 * (sun_s * cell_direct + w_up * (amb_upper + deep) + (1.0 - w_up) * amb_lower);
        } else {
            cells_out = direct * (0.85 * vc_arch.lab1.z) + fair_ambient * (mix(1.0, 0.52, rl.day) * vc_arch.lab1.y);
        }
        final_lit = mix(cells_out, deck_lit, rl.overcast_w);
    }
    if rl.flash_peak > 1e-4 {
        // Bauer 2019 slide 40: localized 3D point-light illumination inside the storm cloud volume
        // driven solely by the live WTHR/scripted `SkyState::flash`, plus a gentle storm-deck bounce
        // so neighboring clouds catch the stroke naturally without fighting scripted bolts.
        let to_flash = vc_arch.flash_pos.xyz - pos;
        let d_flash = length(to_flash);
        let l_flash = to_flash / max(d_flash, 1.0);
        let cos_f = clamp(dot(dir, l_flash), -1.0, 1.0);
        let core_atten = exp(-d_flash * max(vc_arch.flash_pos.w, 1e-6));
        let phase_f = mix(0.38, min(arch_hg(cos_f, 0.50), 4.0), 0.55);
        let local_trans = exp(-tau_local_ao * 0.42);
        let local_glow = core_atten * phase_f * local_trans * 2.6;
        let deck_bounce = 0.16 * exp(-tau_up * 0.22);
        return final_lit + vc_arch.flash.rgb * (local_glow + deck_bounce);
    }
    return final_lit;
}

// Analytical 8 km high-altitude feathery desert cirrus filaments (1 shell hit, zero marble curl!).
fn arch_eval_cirrus(
    origin: vec3<f32>,
    dir: vec3<f32>,
    cos_t: f32,
) -> vec4<f32> {
    let cirrus_strength = vc_arch.sky_horizon.w;
    if cirrus_strength <= 0.01 || dir.y <= 0.012 {
        return vec4<f32>(0.0);
    }
    let alt_cirrus = vc_arch.domain.y + 20000.0;
    let roots = arch_shell_roots(origin, dir, alt_cirrus);
    if roots.x < 0.5 || roots.z <= 0.0 {
        return vec4<f32>(0.0);
    }
    let t = select(roots.y, roots.z, roots.y <= 0.0);
    if t <= 0.0 || t > 420000.0 {
        return vec4<f32>(0.0);
    }
    let hit_pos = origin + dir * t;
    let mip = clamp(log2(max(t / 260000.0, 1.0)), 0.0, 1.8);
    // Non-aligned jet-stream scale (0.68x) with ZERO tight swirl distortion so ice filaments
    // stay long, feathery, and straight-combed overhead.
    // A slow curl bends the filaments and breaks them into patches (straight ones read as
    // contrails) [design].
    let c_curl = textureSampleLevel(vc_curl_map, vc_repeat_sampler, (hit_pos.xz + vc_arch.wind.xy / 0.68) / 150000.0, 1.0).rg * 2.0 - 1.0;
    let c_patch = smoothstep(0.35, 0.70, textureSampleLevel(vc_curl_map, vc_repeat_sampler, (hit_pos.xz + vc_arch.wind.xy / 0.68) / 310000.0 + vec2<f32>(0.37, 0.11), 2.0).r);
    // Feathery cirrus streaks sampled crisply near mip 0.5 (cirmip adjusts relative to it).
    let m = arch_sample_map((hit_pos.xz + c_curl * (2100.0 * vc_arch.lab6.y)) * 0.68, max(mip + 0.5 + vc_arch.lab6.x, 0.0));
    let horizon_fade = smoothstep(420000.0, 190000.0, t) * smoothstep(0.012, 0.08, dir.y);
    // Smooth quadratic feathering at low density prevents a visible contour step at the f16 cutoff.
    let soft_a = m.a * smoothstep(0.015, 0.22, m.a);
    let alpha = clamp(soft_a * cirrus_strength * 0.56 * vc_arch.lab5.w * c_patch * horizon_fade, 0.0, 0.40);
    if alpha <= 1e-5 {
        return vec4<f32>(0.0);
    }
    let ph_cirrus = mix(0.62, arch_hg(cos_t, 0.64), 0.50);
    let night_c = 1.0 - smoothstep(0.02, 0.25, vc_arch.light_dir.w);
    let moon_cirrus = 0.20 + 4.0 * pow(max(cos_t, 0.0), 3.0) + 7.5 * pow(max(cos_t, 0.0), 12.0);
    let ph_c = mix(min(ph_cirrus, 2.8), moon_cirrus, night_c);
    var col = vc_arch.sun_color.rgb * (0.58 * ph_c) + mix(arch_sky_horizon, arch_sky_upper, 0.45) * 0.42;
    let flash_peak = max(vc_arch.flash.r, max(vc_arch.flash.g, vc_arch.flash.b));
    if flash_peak > 1e-4 {
        let d_f = length(vc_arch.flash_pos.xyz - hit_pos);
        col += vc_arch.flash.rgb * (0.12 + 0.35 * exp(-d_f * max(vc_arch.flash_pos.w, 1e-6)));
    }
    return vec4<f32>(col * alpha, alpha);
}

// LAB high (lab19.y its amount, 0 off and no read; lab19.z its scale; lab19.w its wispiness;
// lab20.xy its own drift in world units, lab21.zw its second phase's fade and side around a wrap
// of the drift; lab21.x the day's form; lab15 the day's deal) [design]:
// thin high cloud well above the slab, 16,000 units over its top (under the cirrus veil's 20,000),
// drawn by the march's own pass: one shell hit and 1 read on clear sky (+1 on the evening turn);
// in a pure cirrocumulus patch 3 curl-map and 2 detail reads, in a pure fibre patch 5 and 2, in a
// mixed patch where cells dissolve downwind into fibres 6 and 4; with `highwisp` strictly between
// 0 and 1 (as shipped) the upwind patch read adds 1 in the pure patches too; on the evening turn
// +1 per patch read (+2 in a mixed patch); no self-shadow and nothing
// on the ground; within a few minutes of the cloud clock around a wrap of its drift (#8209) the
// layer is read twice, the second time half a drift cycle on, and the two mixed. No periodic carrier (no sin/cos/fract stripes): the macro patch envelope blends
// `vc_curl_map` A and B feathered by mid-scale fBm (unwarped), and the interior is built from
// layered non-harmonic noise octaves with only gentle wind-aligned shear and broad undulation:
// - Cirrocumulus cells (`form` -> 0): two slightly fanned, offset reads of `vc_detail_volume` B and A
//   (3D Worley billows at 4+8 and 12 cells/repeat across non-harmonic repeats `ARCH_HIGH_CELL_COARSE`
//   and `ARCH_HIGH_CELL_FINE`, kept at constant `ARCH_HIGH_CELL_ROUND_*` 1.10x and 1.05x stretch and
//   `ARCH_HIGH_CELL_SHEAR_*` 600 by 150-unit warp so mixed days never divide large drifted coordinates
//   by a spatially varying stretch), modulated across each
//   patch by `vc_curl_map` A (cell size) and B (loose clustering and uneven gaps) with a smooth
//   threshold-free remap, varying veil-to-dapple contrast, and fine-cell erosion at the margins so
//   patches fray into isolated soft tufts.
// - Cirrus fibres (`form` -> 1): three anisotropic wind-aligned scales stretched 3.75x, 5.5x and
//   4.25x along the upper wind with slight fanning (0 deg, +6.5 deg, -5.5 deg) from
//   `vc_detail_volume` B/A (Worley spindles) and `vc_curl_map` A/B (smooth brushed fBm), rotated
//   into each scale's fanned frame before adding purely along-strand shear and per-strand stagger
//   (zero across-strand bending), plus an upwind mid-scale read so strands start with a denser
//   generating head and thin downwind.
// - Mixed days (`highwisp` around 0.5): an upwind macro read shifts `form` toward fibres on the
//   downwind half of each patch so cells dissolve into streaming fibres downwind.
// Fine octaves fade smoothly with projected footprint `foot_h` toward the horizon. Opacity stays
// capped at ARCH_HIGH_ALPHA_MAX (0.35), lit front-on with a forward lobe, warm low-sun tint,
// no dark base, and floored above the sky behind the ray.
const ARCH_HIGH_ALT: f32 = 16000.0;
// Half a cycle of the high layer's drift, world units: where its second phase stands from the
// first: `HIGH_DRIFT_PER_SEC * HIGH_DRIFT_CYCLE / 2` (cloud_archetypes.rs `high_drift`, its
// tests hold the two equal; #8209).
const ARCH_HIGH_PHASE_STEP: vec2<f32> = vec2<f32>(-2016000.0, 1296000.0);
// Non-harmonic repeats (world units at highscale 1) for cirrocumulus cells and anisotropic cirrus
// fibres, along-strand shear and stagger amplitudes, and peak opacity cap [design].
const ARCH_HIGH_CELL_COARSE: f32 = 28000.0;
const ARCH_HIGH_CELL_FINE: f32 = 15400.0;
const ARCH_HIGH_FIBRE_MAIN: f32 = 15000.0;
const ARCH_HIGH_FIBRE_LONG: f32 = 24500.0;
const ARCH_HIGH_FIBRE_SHEET: f32 = 34000.0;
// The three fibre scales' length along the wind over their width (half of the original 7.5, 11
// and 8.5; were 5.0, 7.3 and 5.7) [design].
const ARCH_HIGH_FIBRE_ASPECT_MAIN: f32 = 3.75;
const ARCH_HIGH_FIBRE_ASPECT_LONG: f32 = 5.5;
const ARCH_HIGH_FIBRE_ASPECT_SHEET: f32 = 4.25;
// Purely along-strand shear and mid-scale per-strand phase/length stagger for fibres (zero
// across-strand warp so strands stay unbent; was 1500 along by 350 across) [design].
const ARCH_HIGH_SHEAR_ALONG: f32 = 1500.0;
const ARCH_HIGH_FIBRE_STAGGER: f32 = 1200.0;
const ARCH_HIGH_CELL_NUDGE_ALONG: f32 = 150.0;
// The cells' own constant shear and stretch: round dapples under a 4 : 1 directional warp
// (never even all round, which curled the lattice into loops, and never varied spatially with
// `w_fib`, which divided large drifted coordinates by a moving denominator and drew concentric
// contour ribs on mixed days) [design: tuned by eye from stills, 13 Dec 2026].
const ARCH_HIGH_CELL_SHEAR_ALONG: f32 = 600.0;
const ARCH_HIGH_CELL_SHEAR_ACROSS: f32 = 150.0;
const ARCH_HIGH_CELL_ROUND_COARSE: f32 = 1.10;
const ARCH_HIGH_CELL_ROUND_FINE: f32 = 1.05;
const ARCH_HIGH_ALPHA_MAX: f32 = 0.35;
// LAB highbreak (pad13.w; 0 off, the old path bit for bit, 1 shipped; no extra read at any value)
// [design]:
// seen from below, the patches of the high layer's cells were overlapping round discs of one size
// (each from one fine cell layer, eroded at the margin into a tuft of its own and squared to a
// firm rim) on a continuous pale haze, which read as procedural noise. `arch_high_cell_density_soft`
// changes two things. The margin: the erosion field takes `ARCH_HIGH_SOFT_ERODE_COARSE` of the
// coarser cells, so the tufts at a patch's margin come in mixed sizes and join; its window is
// wider (`ARCH_HIGH_SOFT_ERODE_LO`..`HI`), so a tuft thins out instead of ending at a rim; and the
// squaring at the margin drops to `ARCH_HIGH_SOFT_SQUARE`. The interior: the fine term moves
// `ARCH_HIGH_SOFT_FLAKE` of the way to the overlap of the two fine layers (`min(c_mid, c_fine)`:
// two inverted Worley reads at non-harmonic scales, rotated against each other), so a flake
// stands where both are high, smaller and irregular, and a disc of one layer alone no longer
// does; the fill threshold's lower edge rises by `ARCH_HIGH_SOFT_GAP`, so sky shows between the
// flakes; and the haze under them keeps `ARCH_HIGH_SOFT_VEIL` of its density. Every term is
// scaled by `keep_fine`: with `keep_fine` 0 (cells too far to resolve, the horizon) the function
// equals `arch_high_cell_density`, at the margin and in the interior alike. No texture read is
// added.
const ARCH_HIGH_SOFT_ERODE_COARSE: f32 = 0.6;
const ARCH_HIGH_SOFT_ERODE_LO: f32 = 0.06;
const ARCH_HIGH_SOFT_ERODE_HI: f32 = 0.94;
const ARCH_HIGH_SOFT_SQUARE: f32 = 0.15;
const ARCH_HIGH_SOFT_FLAKE: f32 = 0.8;
const ARCH_HIGH_SOFT_GAP: f32 = 0.08;
const ARCH_HIGH_SOFT_VEIL: f32 = 0.45;

// The high layer's shell hit along the ray, or -1 (looking down, or beyond 420,000 units).
fn arch_high_hit(origin: vec3<f32>, dir: vec3<f32>) -> f32 {
    if dir.y <= 0.012 {
        return -1.0;
    }
    let roots = arch_shell_roots(origin, dir, vc_arch.domain.y + ARCH_HIGH_ALT);
    if roots.x < 0.5 || roots.z <= 0.0 {
        return -1.0;
    }
    let t = select(roots.y, roots.z, roots.y <= 0.0);
    if t <= 0.0 || t > 420000.0 {
        return -1.0;
    }
    return t;
}

// The day's place on the field of patches for a deal (0: none): a step of the R2 sequence.
fn arch_high_day(deal: f32) -> vec2<f32> {
    return fract(vec2<f32>(deal * 0.7548777, deal * 0.5698403));
}

// Map the day's form centre, uncorrelated sky variation (`pc.b - pc.a`), downwind patch gradient
// (`downwind` in -1..1, positive on the downwind half so cells dissolve into fibres downwind),
// and `highwisp` (0 pure cirrocumulus cells, 0.5 the day's own, 1 pure cirrus fibres) into [0, 1]
// [design].
fn arch_high_form(day_form: f32, wisp: f32, sky_var: f32, downwind: f32) -> f32 {
    let base = clamp(day_form + 0.25 * sky_var + 0.28 * downwind, 0.0, 1.0);
    return select(
        mix(base, 1.0, (wisp - 0.5) * 2.0),
        mix(0.0, base, wisp * 2.0),
        wisp < 0.5,
    );
}

// Smooth threshold-free cirrocumulus density in [0, 1] from layered non-harmonic cellular billows
// (`cell_big`, `cell_mid`, `cell_med2`, `cell_fine`), modulated across the patch by larger fBm for
// varying cell size (`size_noise`), loose band grouping / uneven gaps (`cluster_noise`), and
// veil-to-dapple contrast (`contrast_noise`), with fine-scale margin erosion into soft isolated
// tufts and footprint-aware horizon softening [design].
fn arch_high_cell_density(
    env: f32,
    cell_big: f32,
    cell_mid: f32,
    cell_med2: f32,
    cell_fine: f32,
    size_noise: f32,
    cluster_noise: f32,
    contrast_noise: f32,
    foot_h: f32,
    scale: f32,
) -> f32 {
    let keep_fine = 1.0 - smoothstep(320.0 * scale, 1050.0 * scale, foot_h);
    let keep_coarse = 1.0 - smoothstep(900.0 * scale, 2600.0 * scale, foot_h);
    let c_big = mix(0.5, cell_big, keep_coarse);
    let c_med2 = mix(0.5, cell_med2, keep_coarse);
    let c_mid = mix(0.5, cell_mid, keep_fine);
    let c_fine = mix(0.5, cell_fine, keep_fine);

    let size_mod = smoothstep(0.18, 0.82, size_noise);
    let group_mix = 0.35 + 0.35 * smoothstep(0.20, 0.80, cluster_noise);
    let coarse_c = mix(c_med2, c_big, group_mix);
    let fine_c = mix(c_fine, c_mid, group_mix);
    let raw_cell = mix(coarse_c, fine_c, 0.22 + 0.56 * size_mod);

    let fill_shift = (cluster_noise - 0.5) * 0.14;
    let c_soft = smoothstep(0.16, 0.84, raw_cell + fill_shift);
    let margin = 1.0 - smoothstep(0.14, 0.72, env);
    let c_puff = mix(c_soft, c_soft * c_soft, 0.30 + 0.55 * margin);

    let fine_erode_raw = smoothstep(0.16, 0.80, 0.55 * c_fine + 0.45 * c_mid);
    let margin_erode = mix(1.0, fine_erode_raw, margin * 0.82 * keep_fine);
    let tufts = c_puff * margin_erode;

    let tex_contrast = mix(0.28, 0.94, smoothstep(0.18, 0.82, contrast_noise)) * (0.25 + 0.75 * keep_coarse);
    let veil_base = env * env * mix(0.52, 0.12, tex_contrast);
    let clump_gain = mix(0.45, 0.96, tex_contrast) * (0.68 + 0.52 * cluster_noise);
    return clamp(veil_base + env * clump_gain * tufts, 0.0, 1.0);
}

// The cells' density made airy (`highbreak`, pad13.w): `arch_high_cell_density` with the margin
// softened (scaled by the margin) and the interior broken into flakes with sky between them, all
// scaled by `keep_fine` (see ARCH_HIGH_SOFT_* above). Where the cells are not resolved it returns
// `arch_high_cell_density`'s value [design].
fn arch_high_cell_density_soft(
    env: f32,
    cell_big: f32,
    cell_mid: f32,
    cell_med2: f32,
    cell_fine: f32,
    size_noise: f32,
    cluster_noise: f32,
    contrast_noise: f32,
    foot_h: f32,
    scale: f32,
) -> f32 {
    let keep_fine: f32 = 1.0 - smoothstep(320.0 * scale, 1050.0 * scale, foot_h);
    let keep_coarse: f32 = 1.0 - smoothstep(900.0 * scale, 2600.0 * scale, foot_h);
    let c_big: f32 = mix(0.5, cell_big, keep_coarse);
    let c_med2: f32 = mix(0.5, cell_med2, keep_coarse);
    let c_mid: f32 = mix(0.5, cell_mid, keep_fine);
    let c_fine: f32 = mix(0.5, cell_fine, keep_fine);

    let size_mod: f32 = smoothstep(0.18, 0.82, size_noise);
    let group_mix: f32 = 0.35 + 0.35 * smoothstep(0.20, 0.80, cluster_noise);
    let coarse_c: f32 = mix(c_med2, c_big, group_mix);
    let fine_c: f32 = mix(c_fine, c_mid, group_mix);
    let flake: f32 = min(c_mid, c_fine);
    let fine_use: f32 = mix(fine_c, flake, ARCH_HIGH_SOFT_FLAKE * keep_fine);
    let raw_cell: f32 = mix(coarse_c, fine_use, 0.22 + 0.56 * size_mod);

    let fill_shift: f32 = (cluster_noise - 0.5) * 0.14;
    let c_soft: f32 = smoothstep(0.16 + ARCH_HIGH_SOFT_GAP * keep_fine, 0.84, raw_cell + fill_shift);
    let margin: f32 = 1.0 - smoothstep(0.14, 0.72, env);
    let square: f32 = 0.30 + margin * mix(0.55, ARCH_HIGH_SOFT_SQUARE, keep_fine);
    let c_puff: f32 = mix(c_soft, c_soft * c_soft, square);

    let erode_fine: f32 = 0.55 * c_fine + 0.45 * c_mid;
    let erode_src: f32 = mix(erode_fine, coarse_c, ARCH_HIGH_SOFT_ERODE_COARSE);
    let erode_raw: f32 = smoothstep(ARCH_HIGH_SOFT_ERODE_LO, ARCH_HIGH_SOFT_ERODE_HI, erode_src);
    let margin_erode: f32 = mix(1.0, erode_raw, margin * 0.82 * keep_fine);
    let tufts: f32 = c_puff * margin_erode;

    let tex_contrast: f32 = mix(0.28, 0.94, smoothstep(0.18, 0.82, contrast_noise)) * (0.25 + 0.75 * keep_coarse);
    let veil_base: f32 = env * env * mix(0.52, 0.12, tex_contrast) * mix(1.0, ARCH_HIGH_SOFT_VEIL, keep_fine);
    let clump_gain: f32 = mix(0.45, 0.96, tex_contrast) * (0.68 + 0.52 * cluster_noise);
    return clamp(veil_base + env * clump_gain * tufts, 0.0, 1.0);
}

// Anisotropic cirrus fibre density in [0, 1] from three fanned non-harmonic wind-stretched noise
// scales (`s1_b`/`s1_a` primary 3.75x spindles, `s2_b`/`s2_a` longer 5.5x fanned spindles,
// `s3_a`/`s3_b` 4.25x brushed fBm sheets) plus upwind-correlated head/tail modulation (`head_noise`
// here vs `tail_noise` upwind) so strands start denser at their head and thin downwind, with
// varying veil-to-strand contrast and footprint-aware horizon softening [design].
fn arch_high_fibre_density(
    env: f32,
    s1_b: f32,
    s1_a: f32,
    s2_b: f32,
    s2_a: f32,
    s3_a: f32,
    s3_b: f32,
    head_noise: f32,
    tail_noise: f32,
    var_noise: f32,
    contrast_noise: f32,
    foot_h: f32,
    scale: f32,
) -> f32 {
    let keep_f_fine = 1.0 - smoothstep(320.0 * scale, 1050.0 * scale, foot_h);
    let keep_f_mid = 1.0 - smoothstep(750.0 * scale, 2300.0 * scale, foot_h);
    let s1_broad = smoothstep(0.18, 0.86, mix(0.5, s1_b, keep_f_mid));
    let s1_fine = smoothstep(0.18, 0.90, mix(0.5, s1_a, keep_f_fine));
    let s2_broad = smoothstep(0.20, 0.86, mix(0.5, s2_b, keep_f_mid));
    let s2_fine = smoothstep(0.18, 0.90, mix(0.5, s2_a, keep_f_fine));
    let s3_sheet = smoothstep(0.16, 0.84, mix(0.5, s3_a, keep_f_mid));
    let s3_brush = smoothstep(0.20, 0.86, mix(0.5, s3_b, keep_f_mid));

    let head = smoothstep(0.32, 0.84, head_noise);
    let tail = smoothstep(0.26, 0.82, tail_noise);
    let head_body = (0.55 * s1_broad + 0.45 * s3_brush) * (0.35 + 0.65 * s1_broad)
                  * (0.30 + 0.70 * head) * (0.55 + 0.45 * s3_sheet);
    // Gate the single-octave 12-cell Worley scales (`s1_fine`, `s2_fine`) by incommensurate
    // differently-fanned broad scales and drop their squaring so they add irregular fine wisps
    // rather than an evenly spaced bright comb [design].
    let fine_s2 = s2_fine * (0.25 + 0.75 * s1_broad) * (0.30 + 0.70 * s3_brush);
    let fine_s1 = s1_fine * (0.25 + 0.75 * s2_broad) * (0.30 + 0.70 * s3_sheet);
    let tail_strands = (0.62 * s2_broad * (0.35 + 0.65 * s3_brush)
                      + 0.30 * fine_s2
                      + 0.22 * fine_s1
                      + 0.08 * s1_broad * s3_sheet)
                     * (0.28 + 0.72 * max(tail, 0.55 * head));

    let fib_contrast = mix(0.32, 0.94, smoothstep(0.18, 0.82, contrast_noise)) * (0.25 + 0.75 * keep_f_mid);
    let veil_f = env * env * (0.08 + 0.28 * (1.0 - fib_contrast) + 0.14 * s3_sheet);
    let strand_d = (0.58 * head_body + 0.68 * tail_strands) * mix(0.55, 1.15, fib_contrast);
    return clamp(veil_f + env * strand_d * (0.65 + 0.50 * var_noise), 0.0, 1.0);
}

// The high layer at its hit `t` along `dir`: premultiplied colour and alpha.
fn arch_eval_high(origin: vec3<f32>, dir: vec3<f32>, t: f32, cos_t: f32, noise_sampler: sampler, drift: vec2<f32>) -> vec4<f32> {
    let amount = clamp(vc_arch.lab19.y, 0.0, 1.0);
    let scale = clamp(vc_arch.lab19.z, 0.25, 4.0);
    let wisp = clamp(vc_arch.lab19.w, 0.0, 1.0);
    let cover = min(0.75 * amount, 0.42);
    if cover <= 0.002 {
        return vec4<f32>(0.0);
    }
    let hit = origin + dir * t;
    let p = hit.xz + drift;
    // 1. Macro sheet & patch field [design]: blend the curl map's A (broad sheet) and B (clumps)
    // around 0.5 (combined spread ~0.121), cut so ~`g_share` of the sky lies above `g_cut`,
    // shifted per day by `lab15` and blended over the evening turn.
    let patch_uv = p / (150000.0 * scale);
    var pc = textureSampleLevel(vc_curl_map, vc_repeat_sampler, patch_uv + arch_high_day(vc_arch.lab15.x), 0.5);
    if vc_arch.lab15.z > 0.0 {
        let next = textureSampleLevel(vc_curl_map, vc_repeat_sampler, patch_uv + arch_high_day(vc_arch.lab15.y), 0.5);
        pc = mix(pc, next, vc_arch.lab15.z);
    }
    let macro_field = 0.55 * pc.a + 0.45 * pc.b;
    let g_share = clamp(2.1 * cover, 0.02, 0.88);
    let g_cut = 0.5 + 0.073 * log((1.0 - g_share) / g_share);
    // Lossless early-out before the mid-scale read (edge perturbation is bounded to +-0.045).
    if macro_field <= g_cut - 0.16 {
        return vec4<f32>(0.0);
    }
    // Projected horizontal footprint on the shell so fine octaves melt cleanly toward the horizon.
    let foot = max(t * ARCH_FOOT_PER_UNIT, 1.0);
    let foot_h = foot * mix(1.0, 1.0 / max(dir.y, 0.14), 0.65);
    // 2. Mid-scale modulation (no day-deal offset so midnight stays continuous).
    let mip_w = clamp(log2(foot_h * 256.0 / (38000.0 * scale)), 0.5, 4.5);
    let warp_uv = p / (38000.0 * scale) + vec2<f32>(0.31, 0.67);
    let wm = textureSampleLevel(vc_curl_map, vc_repeat_sampler, warp_uv, mip_w);
    // Wide soft envelope (~2.65 sigma) feathered by mid-scale noise: no hard patch outline.
    let edge_n = (wm.b - 0.5) * 0.09;
    let env_lin = clamp((macro_field + edge_n - (g_cut - 0.11)) / 0.32, 0.0, 1.0);
    if env_lin <= 0.0 {
        return vec4<f32>(0.0);
    }
    let env = env_lin * env_lin * (3.0 - 2.0 * env_lin);
    let haze = env_lin * env_lin * 0.45;
    // Upper wind frame aligned with the high layer's sky motion (+70, -45).
    let wind_dir = vec2<f32>(0.8412, -0.5408);
    let wind_perp = vec2<f32>(0.5408, 0.8412);
    // On mixed settings, read macro patch density upwind so cells dissolve into fibres downwind.
    var downwind = 0.0;
    if wisp > 0.001 && wisp < 0.999 {
        let up_uv = patch_uv - wind_dir * (14000.0 / 150000.0);
        var pc_up = textureSampleLevel(vc_curl_map, vc_repeat_sampler, up_uv + arch_high_day(vc_arch.lab15.x), 0.5);
        if vc_arch.lab15.z > 0.0 {
            let next_up = textureSampleLevel(vc_curl_map, vc_repeat_sampler, up_uv + arch_high_day(vc_arch.lab15.y), 0.5);
            pc_up = mix(pc_up, next_up, vc_arch.lab15.z);
        }
        let macro_up = 0.55 * pc_up.a + 0.45 * pc_up.b;
        downwind = clamp((macro_up - macro_field) / 0.10, -1.0, 1.0);
    }
    // Form weights: 0 cirrocumulus cells .. 1 anisotropic cirrus fibres.
    let form = arch_high_form(vc_arch.lab21.x, wisp, pc.b - pc.a, downwind);
    let w_fib = smoothstep(0.08, 0.92, form);
    let w_cell = 1.0 - w_fib;
    // Broad wind-aligned shear field (`sh.a`, `sh.b`), using smooth Perlin fBm rather than a
    // rotational curl; the cell path keeps its own 600 by 150-unit warp and the fibre path applies
    // shear strictly along each fanned strand axis (zero across-strand warp) [design].
    let along_raw = dot(p, wind_dir);
    let across_raw = dot(p, wind_perp);
    let shear_uv = vec2<f32>(along_raw / (220000.0 * scale), across_raw / (100000.0 * scale)) + vec2<f32>(0.17, 0.43);
    let mip_sh = clamp(log2(foot_h * 256.0 / (100000.0 * scale)), 2.0, 5.0);
    let sh = textureSampleLevel(vc_curl_map, vc_repeat_sampler, shear_uv, mip_sh);
    let contrast_noise = 0.55 * wm.a + 0.45 * pc.b;
    var shape = 0.0;
    // 3. Cirrocumulus cells: two slightly fanned, offset, non-harmonic 3D Worley reads (B & A).
    // Held at constant cell shear and stretch (`ARCH_HIGH_CELL_SHEAR_*`, `ARCH_HIGH_CELL_ROUND_*`)
    // at every form: bit-identical at form 0, and on mixed days avoids dividing ~10^6-unit drifted
    // coordinates by a spatially varying stretch (which compressed cells into concentric curved
    // ribs along `w_fib` contours) [design].
    if w_cell > 0.001 {
        let along_s = along_raw + (sh.a * 2.0 - 1.0) * (ARCH_HIGH_CELL_SHEAR_ALONG * scale);
        let across_c = across_raw + (sh.b * 2.0 - 1.0) * (ARCH_HIGH_CELL_SHEAR_ACROSS * scale);
        let along_c = along_s + dot(wm.rg * 2.0 - 1.0, wind_dir) * (ARCH_HIGH_CELL_NUDGE_ALONG * scale);
        let s_c1 = ARCH_HIGH_CELL_COARSE * scale;
        let mip_c1 = clamp(log2(foot_h * 64.0 / s_c1), 0.0, 4.5);
        // Coarse clumps stretched 1.10x along the wind, fanned +4 deg.
        let u_c1 = (along_c * 0.9976 + across_c * 0.0698) / (ARCH_HIGH_CELL_ROUND_COARSE * s_c1);
        let v_c1 = (-along_c * 0.0698 + across_c * 0.9976) / s_c1;
        let q_c1 = vec3<f32>(u_c1 + 0.13, 0.19 + 0.12 * pc.b, v_c1 + 0.37);
        let e_c1 = textureSampleLevel(vc_detail_volume, noise_sampler, q_c1, mip_c1);
        // Non-harmonic finer octave stretched 1.05x along the wind, counter-fanned -6 deg.
        let s_c2 = ARCH_HIGH_CELL_FINE * scale;
        let mip_c2 = clamp(log2(foot_h * 64.0 / s_c2), 0.0, 4.5);
        let u_c2 = (along_c * 0.9945 - across_c * 0.1045) / (ARCH_HIGH_CELL_ROUND_FINE * s_c2);
        let v_c2 = (along_c * 0.1045 + across_c * 0.9945) / s_c2;
        let q_c2 = vec3<f32>(u_c2 + 0.59, 0.64 - 0.10 * pc.a, v_c2 + 0.83);
        let e_c2 = textureSampleLevel(vc_detail_volume, noise_sampler, q_c2, mip_c2);
        let high_break: f32 = clamp(vc_arch.pad13.w, 0.0, 1.0);
        var cell_out: f32 = 0.0;
        if high_break >= 1.0 {
            cell_out = arch_high_cell_density_soft(
                env,
                1.0 - e_c1.b,
                1.0 - e_c1.a,
                1.0 - e_c2.b,
                1.0 - e_c2.a,
                wm.a,
                wm.b,
                contrast_noise,
                foot_h,
                scale,
            );
        } else {
            let cell_d = arch_high_cell_density(
                env,
                1.0 - e_c1.b,
                1.0 - e_c1.a,
                1.0 - e_c2.b,
                1.0 - e_c2.a,
                wm.a,
                wm.b,
                contrast_noise,
                foot_h,
                scale,
            );
            cell_out = cell_d;
            if high_break > 0.0 {
                let soft_d: f32 = arch_high_cell_density_soft(
                    env,
                    1.0 - e_c1.b,
                    1.0 - e_c1.a,
                    1.0 - e_c2.b,
                    1.0 - e_c2.a,
                    wm.a,
                    wm.b,
                    contrast_noise,
                    foot_h,
                    scale,
                );
                cell_out = mix(cell_d, soft_d, high_break);
            }
        }
        shape += w_cell * cell_out;
    }
    // 4. Anisotropic cirrus fibres: three fanned, non-harmonic wind-stretched noise scales plus
    // an upwind mid-scale head read for denser generating heads tapering downwind. Rotate into each
    // scale's fanned frame before adding along-strand shear and per-strand stagger so across-strand
    // displacement is identically zero on every scale (no curved comb bending, no isotropic warp)
    // [design].
    if w_fib > 0.001 {
        let warp_up_uv = warp_uv - wind_dir * (6500.0 / 38000.0);
        let wm_up = textureSampleLevel(vc_curl_map, vc_repeat_sampler, warp_up_uv, mip_w);
        let shear_a = (sh.a * 2.0 - 1.0) * (ARCH_HIGH_SHEAR_ALONG * scale);
        let shear_b = (sh.b * 2.0 - 1.0) * (ARCH_HIGH_SHEAR_ALONG * 0.6 * scale);
        let stagger = (wm.a * 2.0 - 1.0) * (ARCH_HIGH_FIBRE_STAGGER * scale);
        // The fibres' aspect along the wind: half of the first 7.5, 11 and 8.5 (3.75, 5.5 and 4.25;
        // 5.0, 7.3 and 5.7 still read a little stretched) [design: tuned by eye from stills, 13 Dec 2026].
        // Primary 3.75x stretched Worley spindles (0 deg).
        let s_f1 = ARCH_HIGH_FIBRE_MAIN * scale;
        let mip_f1 = clamp(log2(foot_h * 64.0 / s_f1), 0.0, 4.5);
        let along_f1 = along_raw + shear_a + stagger;
        let q_f1 = vec3<f32>(along_f1 / (ARCH_HIGH_FIBRE_ASPECT_MAIN * s_f1) + 0.17, 0.29 + 0.05 * sh.a, across_raw / s_f1 + 0.41);
        let e_f1 = textureSampleLevel(vc_detail_volume, noise_sampler, q_f1, mip_f1);
        // Longer 5.5x stretched Worley spindles fanned +6.5 deg at a non-harmonic scale.
        let s_f2 = ARCH_HIGH_FIBRE_LONG * scale;
        let mip_f2 = clamp(log2(foot_h * 64.0 / s_f2), 0.0, 4.5);
        let along_f2 = (along_raw * 0.9936 + across_raw * 0.1132) + shear_a * 0.6 + shear_b - stagger;
        let across_f2 = -along_raw * 0.1132 + across_raw * 0.9936;
        let q_f2 = vec3<f32>(along_f2 / (ARCH_HIGH_FIBRE_ASPECT_LONG * s_f2) + 0.53, 0.71 - 0.05 * pc.a, across_f2 / s_f2 + 0.19);
        let e_f2 = textureSampleLevel(vc_detail_volume, noise_sampler, q_f2, mip_f2);
        // Smooth 4.25x wind-brushed Perlin fBm sheets fanned -5.5 deg from `vc_curl_map` A/B.
        let s_f3 = ARCH_HIGH_FIBRE_SHEET * scale;
        let mip_f3 = clamp(log2(foot_h * 256.0 / s_f3), 0.0, 5.0);
        let along_f3 = (along_raw * 0.9954 - across_raw * 0.0958) + shear_a;
        let across_f3 = along_raw * 0.0958 + across_raw * 0.9954;
        let uv_f3 = vec2<f32>(along_f3 / (ARCH_HIGH_FIBRE_ASPECT_SHEET * s_f3) + 0.37, across_f3 / s_f3 + 0.61);
        let e_f3 = textureSampleLevel(vc_curl_map, vc_repeat_sampler, uv_f3, mip_f3);
        let fib_d = arch_high_fibre_density(
            env,
            1.0 - e_f1.b,
            1.0 - e_f1.a,
            1.0 - e_f2.b,
            1.0 - e_f2.a,
            e_f3.a,
            e_f3.b,
            wm.b,
            wm_up.b,
            wm.a,
            contrast_noise,
            foot_h,
            scale,
        );
        shape += w_fib * fib_d;
    }
    let fade_in = smoothstep(0.0, 0.05, amount);
    let horizon_fade = smoothstep(420000.0, 160000.0, t) * smoothstep(0.012, 0.08, dir.y);
    let alpha = min((0.34 * shape + 0.03 * haze) * fade_in * horizon_fade, ARCH_HIGH_ALPHA_MAX);
    if alpha <= 1e-5 {
        return vec4<f32>(0.0);
    }
    // Lit front-on by the sun with a strong forward lobe, warm colour when the sun is low,
    // no dark base, and floored above the sky behind the ray.
    let c_pos = max(cos_t, 0.0);
    let c2 = c_pos * c_pos;
    let c3 = c2 * c_pos;
    let c6 = c3 * c3;
    let broad_fwd = c2 * sqrt(c_pos);
    let fwd_lobe = min(arch_hg(cos_t, 0.72), 4.2);
    let night_c = 1.0 - smoothstep(0.02, 0.25, vc_arch.light_dir.w);
    let low_sun = (1.0 - smoothstep(0.04, 0.38, vc_arch.light_dir.y)) * (1.0 - night_c);
    let ph_day = min(0.28 + 0.52 * fwd_lobe + (0.40 + 0.45 * low_sun) * broad_fwd, 3.4);
    let moon_ph = 0.20 + 4.0 * c3 + 7.5 * c6 * c6;
    let sun_tint = mix(vec3<f32>(1.0), vec3<f32>(1.14, 0.96, 0.78), low_sun * 0.65);
    let sky_behind = mix(arch_sky_horizon, arch_sky_upper, smoothstep(0.0, 0.55, dir.y));
    var col = vc_arch.sun_color.rgb * sun_tint * (0.50 * mix(ph_day, moon_ph, night_c))
            + sky_behind * 0.48;
    col = max(col, sky_behind * 1.04);
    let flash_peak = max(vc_arch.flash.r, max(vc_arch.flash.g, vc_arch.flash.b));
    if flash_peak > 1e-4 {
        col += vc_arch.flash.rgb * 0.12;
    }
    return vec4<f32>(col * alpha, alpha);
}

fn nvf_trace_archetype_clouds(
    origin: vec3<f32>,
    dir: vec3<f32>,
    dither: f32,
    noise_sampler: sampler,
    sky_preset: vec2<f32>,
    air: ArchAir,
) -> ArchCloudSample {
    arch_sky_upper = arch_sky_grade(vc_arch.sky_upper.rgb, sky_preset);
    arch_sky_horizon = arch_sky_grade(vc_arch.sky_horizon.rgb, sky_preset);
    let domain_h = max(vc_arch.domain.y, 1.0);
    let max_dist = min(vc_arch.domain.w, 650000.0);
    let cos_t = clamp(dot(dir, vc_arch.light_dir.xyz), -1.0, 1.0);

    // Find ray entry/exit through the bent cloud shell [0, domain_h].
    let r_bot = arch_shell_roots(origin, dir, 0.0);
    let r_top = arch_shell_roots(origin, dir, domain_h);
    let start_above = origin.y - vc_arch.domain.x;

    var t_start = 0.0;
    var t_end = 0.0;
    if start_above < 0.0 {
        if r_bot.x < 0.5 || r_bot.z <= 0.0 {
            return ArchCloudSample(vec3<f32>(0.0), 1.0, -1.0);
        }
        t_start = max(select(r_bot.y, r_bot.z, r_bot.y <= 0.0), 0.0);
        if r_top.x > 0.5 && r_top.z > t_start {
            t_end = select(r_top.y, r_top.z, r_top.y <= t_start);
        } else {
            t_end = max_dist;
        }
    } else if start_above <= domain_h {
        t_start = 0.0;
        let t_out_top = select(max_dist, r_top.z, r_top.x > 0.5 && r_top.z > 0.0);
        let t_out_bot = select(max_dist, r_bot.z, r_bot.x > 0.5 && r_bot.z > 0.0);
        t_end = min(t_out_top, t_out_bot);
    } else {
        if r_top.x < 0.5 || r_top.z <= 0.0 {
            return ArchCloudSample(vec3<f32>(0.0), 1.0, -1.0);
        }
        t_start = max(r_top.y, 0.0);
        t_end = select(r_top.z, r_bot.y, r_bot.x > 0.5 && r_bot.y > t_start);
    }

    t_end = min(t_end, max_dist);
    var accum = vec3<f32>(0.0);
    var trans = 1.0;
    var hit_w_sum = 0.0;
    var hit_d_sum = 0.0;

    if t_end > t_start + 10.0 {
        // Adaptive step count: coarse empty-sky skip with exact full-stride back-step on entry
        // so close overhead cloud undersides never show concentric step-entry rings!
        let span = t_end - t_start;
        let steps = clamp(u32(mix(56.0, 96.0, clamp(span / 160000.0, 0.0, 1.0))), 44u, 96u);
        let base_dt = span / f32(steps);
        // In cloud: 0.6 of the base step for the cells (a quarter to a half of their mean free
        // path; 0.34 showed no difference in stills, lab c2), 0.34 for the deck path as before.
        let fine_dt = base_dt * mix(vc_arch.lab5.x, 0.34, arch_deck_share());
        let skip_dt = base_dt * 1.15;
        let near_skip = select(2200.0, 1800.0, vc_arch.lab17.x > 0.0 || vc_arch.lab17.y > 0.0 || vc_arch.lab17.w > 0.0 || vc_arch.lab18.z > 0.0);
        let rl = arch_prepare_ray_light(cos_t);
        var t = t_start + fine_dt * dither;
        var empty_streak: u32 = 0u;
        var in_cloud = false;
        var last_step = fine_dt;

        for (var i: u32 = 0u; i < 160u; i++) {
            if t >= t_end || trans < 0.018 {
                break;
            }
            let skipping = empty_streak >= 2u;
            // Steps lengthen with distance so grazing rays reach the horizon inside the step budget.
            let far_stretch = 1.0 + max(t - 120000.0, 0.0) / 260000.0;
            // LAB varsize, tufts, fragments (lab17.xyw) and the storm's scud (lab18.z): small pieces near;
            // the near skip shortens to 1800.
            let skip_len = min(skip_dt * far_stretch, mix(near_skip, 9000.0, smoothstep(300000.0, 420000.0, t)));
            let dt = min(select(select(base_dt, fine_dt, in_cloud) * far_stretch, skip_len, skipping), t_end - t);
            let pos = origin + dir * t;
            let samp = arch_sample_density(pos, origin.xz, t, true, noise_sampler);
            let sigma = samp.x;

            if sigma > 1e-6 {
                // Only drop from coarse skip to fine in-cloud stride when optical depth per base
                // step is non-trivial (`sigma * base_dt > 0.08`): optically thin transition veils
                // (e.g. w_deck = 0.01..0.15) have a mean free path >12x base_dt and integrate
                // smoothly without burning 160 fine steps across the whole sky. Always reset
                // `empty_streak` on any non-empty hit so `skipping` only back-steps across
                // genuinely empty air (never rewinding across an already-integrated thin fringe).
                let dense_hit = sigma * base_dt > 0.08;
                if skipping && dense_hit {
                    empty_streak = 0u;
                    in_cloud = true;
                    t = max(t - last_step + fine_dt, t_start);
                    last_step = fine_dt;
                    continue;
                }
                empty_streak = 0u;
                in_cloud = dense_hit;
                let h_fade = smoothstep(max_dist, max_dist * 0.76, t);
                let eff_sigma = sigma * h_fade;
                if eff_sigma > 1e-6 {
                    let step_t = exp(-eff_sigma * dt);
                    let taken = trans * (1.0 - step_t);
                    // Faint veil steps contributing <0.3% opacity use the blurred macro shadow
                    // field directly instead of paying 2 extra 3D density taps per step.
                    let lit = arch_eval_light(
                        pos, dir, origin.xz, t, eff_sigma, samp.y, samp.z, cos_t, dither,
                        rl, taken >= 0.003, noise_sampler,
                    );
                    accum += taken * lit;
                    hit_w_sum += taken;
                    hit_d_sum += taken * t;
                    trans *= step_t;
                }
            } else {
                empty_streak += 1u;
                if empty_streak >= 2u {
                    in_cloud = false;
                }
            }
            last_step = dt;
            t += dt;
        }
    }

    // LAB high (lab19.y; 0 off, nothing read): the thin high layer behind the slab's clouds.
    if vc_arch.lab19.y > 0.0 && trans > 0.02 {
        let t_high = arch_high_hit(origin, dir);
        if t_high > 0.0 {
            // The drift's second phase (lab21.z its fade, lab21.w its side; #8209): read too only
            // within a few minutes of the cloud clock around a wrap, and alone at the wrap.
            let phase_fade = clamp(vc_arch.lab21.z, 0.0, 1.0);
            var high = vec4<f32>(0.0);
            if phase_fade < 1.0 {
                high = arch_eval_high(origin, dir, t_high, cos_t, noise_sampler, vc_arch.lab20.xy);
            }
            if phase_fade > 0.0 {
                let second = vc_arch.lab20.xy + vc_arch.lab21.w * ARCH_HIGH_PHASE_STEP;
                high = mix(high, arch_eval_high(origin, dir, t_high, cos_t, noise_sampler, second), phase_fade);
            }
            if high.a > 1e-5 {
                accum += trans * high.rgb;
                let h_w = trans * high.a;
                hit_w_sum += h_w;
                hit_d_sum += h_w * min(t_high, max_dist);
                trans *= (1.0 - high.a);
            }
        }
    }

    // Layer the analytical 8 km high-altitude cirrus veil behind the lower cumulus deck. With the
    // LAB high layer's fade whole (lab20.z at 1) the veil is multiplied by 0: not evaluated.
    if trans > 0.02 && vc_arch.lab20.z < 1.0 {
        var cirrus = arch_eval_cirrus(origin, dir, cos_t);
        // LAB high (lab20.z; 0: the veil as shipped): the high layer takes the veil's place.
        if vc_arch.lab20.z > 0.0 {
            cirrus = cirrus * (1.0 - clamp(vc_arch.lab20.z, 0.0, 1.0));
        }
        if cirrus.a > 1e-5 {
            accum += trans * cirrus.rgb;
            let c_w = trans * cirrus.a;
            hit_w_sum += c_w;
            hit_d_sum += c_w * min(t_end + 40000.0, max_dist);
            trans *= (1.0 - cirrus.a);
        }
    }

    let hit_dist = select(-1.0, hit_d_sum / max(hit_w_sum, 1e-5), hit_w_sum > 1e-4);
    var out_col = max(accum, vec3<f32>(0.0));
    var out_trans = clamp(trans, 0.0, 1.0);
    var out_hit = hit_dist;
    if vc_arch.lab8.w > 0.001 && out_hit > 0.0 && out_trans < 0.999 {
        // Optional distant horizon haze lift (farhaze) toward the air's haze colour on far clouds.
        let far_t = smoothstep(160000.0, 460000.0, out_hit) * clamp(vc_arch.lab8.w, 0.0, 0.85);
        let haze_col = nvf_archetype_air_haze(air, sky_preset) * (1.0 - out_trans);
        out_col = mix(out_col, haze_col, far_t);
    }

    // Distant cloud-occluded god rays / crepuscular sunbeams in the hazy air beneath broken and
    // overcast cloud gaps (Bauer 2019 slides 62-63): 8 cheap 2D shadow-field taps along the view
    // ray below the cloud deck, strictly gated on cloud cover and sunward Mie forward scatter so
    // clear skies and anti-solar vistas stay completely untouched. The air's extinction, scale
    // height, caps, phase g and light come from the air's description (`air`).
    let cover_gate = smoothstep(0.26, 0.58, vc_arch.map_xform.w)
        * smoothstep(0.12, 0.52, 1.0 - vc_arch.weights.x * 0.80);
    let elev_env = smoothstep(-0.02, 0.04, dir.y) * smoothstep(0.74, 0.14, dir.y);
    let sun_above = smoothstep(0.015, 0.14, vc_arch.light_dir.y);
    if cover_gate > 0.01 && elev_env > 0.01 && sun_above > 0.01 && cos_t > 0.10 {
        let t_air_start = 8000.0;
        let t_air_cap = select(min(max(t_start, 130000.0), 190000.0), min(out_hit, 190000.0), out_hit > 0.0);
        if t_air_cap > t_air_start + 4000.0 {
            let air_span = t_air_cap - t_air_start;
            let air_dt = air_span / 8.0;
            let ldir = vc_arch.light_dir.xyz;
            let inv_ly = 1.0 / max(ldir.y, 0.10);
            var vis_sum = 0.0;
            var rho_sum = 0.0;
            for (var k: u32 = 0u; k < 8u; k++) {
                let tk = t_air_start + (f32(k) + dither) * air_dt;
                let pk = origin + dir * tk;
                let dy_cloud = max(vc_arch.domain.x - pk.y, 0.0);
                if dy_cloud > 10.0 {
                    let h_cam = max(pk.y - origin.y, 0.0);
                    let rho = exp(-h_cam / air.beam.y);
                    let hit_xz = pk.xz + ldir.xz * min(dy_cloud * inv_ly, 260000.0);
                    let sh_uv = hit_xz * vc_arch.map_xform.z + vc_arch.map_xform.xy;
                    let tau_c = textureSampleLevel(vc_shadow_field, vc_repeat_sampler, sh_uv, 0.0).r;
                    let vis = exp(-tau_c * 1.05);
                    vis_sum += vis * rho;
                    rho_sum += rho;
                }
            }
            if rho_sum > 1e-4 {
                let lit_frac = vis_sum / rho_sum;
                let ray_tau = clamp((rho_sum / 8.0) * air_span * air.beam.x * cover_gate * elev_env, 0.0, air.beam.z);
                let t_air = exp(-ray_tau);
                let phase_ray = min(arch_hg(cos_t, air.haze.w), air.beam.w) * smoothstep(0.10, 0.55, cos_t);
                let beam_scale = mix(0.28, 1.0, smoothstep(0.02, 0.25, vc_arch.light_dir.w)) * sun_above;
                let beam_sun = select(vc_arch.sun_color.rgb, air.sun.rgb, air.sun.w > 0.5);
                let l_air = beam_sun * (phase_ray * lit_frac * (1.0 - t_air) * 1.15 * beam_scale);
                out_col = l_air + t_air * out_col;
                out_trans = t_air * out_trans;
                if out_hit < 0.0 && (1.0 - out_trans) > 1e-4 {
                    out_hit = 0.5 * (t_air_start + t_air_cap);
                }
            }
        }
    }

    return ArchCloudSample(out_col, out_trans, out_hit);
}
