// The ground dust's shared density and light terms (#7083 slice 1), imported by
// medium_air_local.wesl as `nvforever::ground_dust`: the haze noise and its patches
// (`haze_wisps`), the dust's height fall-off (`ground_dust_density`), its phase (`haze_phase`)
// and colour (`ground_dust_colour`), and the near fade's weight (`ground_dust_grid_weight`).
// Moved here word for word from medium_air_local.wesl so a later near pass can evaluate the
// very same dust; the froxel grid's local pass is its only user today. The valley and water
// mist shares the near fade's weight, the patches and the phase (its own density and colour
// stay in medium_air_local.wesl). `ground_dust_near_weight` is the fade's complement, for the
// near pass: the two weights sum to 1 at every distance (docs/design/volumetric-medium.md
// "Ground dust: the shared density"). Unused for now.
// No bindings, no imports and no conditions of its own. ground_dust.rs mirrors the weights and
// pins these constants; medium_air_local.rs the lattice period and the layers' cells.

// The haze noise's lattice repeats every this many cells; the drift phases wrap at the same
// count, so a wrap is invisible (#7925). Must match HAZE_LATTICE_PERIOD in medium_air_local.rs.
const HAZE_LATTICE_PERIOD: f32 = 1024.0;

// The dust is full this many times the near fade's start from the camera (the start is the
// uniform's haze_ambient.w, medium_air_local.rs HAZE_NEAR_FADE). Must match
// GROUND_DUST_NEAR_FADE_RATIO in ground_dust.rs.
const GROUND_DUST_NEAR_FADE_RATIO: f32 = 3.4;

// Dual-lobe Mie phase for Mojave dust and valley mist (forward golden rim + gentle isotropic body).
fn haze_phase(cos_a: f32) -> f32 {
    let g1 = 0.62;
    let d1 = max(1.0 + g1 * g1 - 2.0 * g1 * cos_a, 0.05);
    let fwd = min((1.0 - g1 * g1) / (d1 * sqrt(d1)), 5.5);
    let g2 = -0.15;
    let d2 = max(1.0 + g2 * g2 - 2.0 * g2 * cos_a, 0.05);
    let back = (1.0 - g2 * g2) / (d2 * sqrt(d2));
    return 0.55 * fwd + 0.45 * back;
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

// A lattice index reduced into [0, HAZE_LATTICE_PERIOD).
fn haze_lattice(i: vec2<f32>) -> vec2<f32> {
    return i - HAZE_LATTICE_PERIOD * floor(i / HAZE_LATTICE_PERIOD);
}

// Value noise whose lattice repeats every HAZE_LATTICE_PERIOD cells on each axis.
fn value_noise_2d_periodic(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(haze_lattice(i));
    let b = hash21(haze_lattice(i + vec2<f32>(1.0, 0.0)));
    let c = hash21(haze_lattice(i + vec2<f32>(0.0, 1.0)));
    let d = hash21(haze_lattice(i + vec2<f32>(1.0, 1.0)));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// 2-octave wind-drifted patchiness in [0.28, 1.38] so dust and valley mist read as organic
// drifting veils rather than a uniform horizontal sheet. `drift_cells`: the uniform's
// haze_drift (each layer's drift already in its own cells).
fn haze_wisps(world_xz: vec2<f32>, drift_cells: vec4<f32>) -> f32 {
    let p1 = world_xz * (1.0 / 1850.0) - drift_cells.xy;
    let p2 = world_xz * (1.0 / 680.0) - drift_cells.zw + vec2<f32>(13.7, -9.2);
    let n = 0.65 * value_noise_2d_periodic(p1) + 0.35 * value_noise_2d_periodic(p2);
    return 0.28 + 1.10 * smoothstep(0.18, 0.85, n);
}

// The dust's extinction `h_pos` units above the ground (the caller's band check passed):
// `dust_sigma` falling off with the scale height `dust_h_scale`, ending between 260 and 540.
fn ground_dust_density(dust_sigma: f32, h_pos: f32, dust_h_scale: f32) -> f32 {
    return dust_sigma * exp(-h_pos / dust_h_scale) * (1.0 - smoothstep(260.0, 540.0, h_pos));
}

// The dust's scatter colour from the sunlit and ambient light at a sample.
fn ground_dust_colour(sun_lit: vec3<f32>, amb_lit: vec3<f32>) -> vec3<f32> {
    return sun_lit * 1.15 + amb_lit * 0.55;
}

// The near fade: the froxel grid's share of the dust (and of the mist) `dist` units from the
// camera, 0 up to `near_start`, 1 from `near_start` x GROUND_DUST_NEAR_FADE_RATIO. The caller
// floors the start: the grid's pass passes max(haze_ambient.w, 50.0) (medium_air_local.wesl:236).
fn ground_dust_grid_weight(dist: f32, near_start: f32) -> f32 {
    return smoothstep(near_start, near_start * GROUND_DUST_NEAR_FADE_RATIO, dist);
}

// The near pass's share, the grid's complement (#7083). Written as 1 minus the grid's weight so
// the two sum to exactly 1: for a weight in [0, 1] the correctly rounded `1 - w`, added back to
// `w`, rounds to 1. No pass reads it yet.
fn ground_dust_near_weight(dist: f32, near_start: f32) -> f32 {
    return 1.0 - ground_dust_grid_weight(dist, near_start);
}
