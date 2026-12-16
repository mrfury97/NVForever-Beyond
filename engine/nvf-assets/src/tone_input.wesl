// The tonemapper's input (tone_input.rs; nvforever lights.rs `ToneCurve`): the one place the
// sky, the volumetric clouds and the hot light sources turn a display value (a colour the
// game grades directly, as the weather's sky colours are) into what the main view's
// tonemapper must be given to show it. A choice of NVForever's own, not the original game's.
//
// The curve's code, as the uniforms carry it (lights.rs `ToneCurve::code`):
// - 0 (`TONE_TONY`): Tony McMapface (Physical lighting default and `NVF_TONEMAP=tony`).
// - 1 (`TONE_CLIPPED`): display values clipped (`lights.rs` `GAME_CLIP` / `GAME_HDR`: the
//   value is the input).
// - 2 (`TONE_AGX`): Bevy's vendored AgX 3D LUT (visual preset `curve = "agx"` under linear
//   tonemapping) [design, #7524].
// - 3 (`TONE_BLENDER_FILMIC`): Bevy's vendored Blender Filmic 3D LUT (visual preset
//   `curve = "blender_filmic"` under linear tonemapping) [design, #7524].
// Light that is already linear (the physical sky dome, Physical lighting's surfaces) is not
// passed through here.
//
// TONY_IN / TONY_OUT sample Tony McMapface's response to grey [observed: Bevy 0.19.1 renders
// of a flat grey sky]. AGX_IN / AGX_OUT and FILMIC_IN / FILMIC_OUT sample Bevy 0.20.1's
// vendored `AgX-default_contrast.ktx2` and `Blender_-11_12.ktx2` 3D LUTs on neutral grey
// through `tonemapping.wesl` [observed: engine/vendor/bevy_core_pipeline/src/tonemapping/].
// The inverse is piecewise linear between the 24 samples. tone_input.rs holds the same numbers.

const TONE_TONY: f32 = 0.0;
const TONE_CLIPPED: f32 = 1.0;
const TONE_AGX: f32 = 2.0;
const TONE_BLENDER_FILMIC: f32 = 3.0;

const TONY_N: u32 = 24u;
var<private> TONY_IN: array<f32, 24> = array<f32, 24>(0.0, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8, 1.0, 1.3, 1.7, 2.2, 3.0, 5.0, 8.0, 16.0, 40.0, 100.0);
var<private> TONY_OUT: array<f32, 24> = array<f32, 24>(0.0, 0.0056, 0.0113, 0.0222, 0.0437, 0.0723, 0.0999, 0.1470, 0.1812, 0.2542, 0.3140, 0.3663, 0.4125, 0.4910, 0.5457, 0.6172, 0.6867, 0.7454, 0.8070, 0.8796, 0.9216, 0.9473, 0.9771, 0.9875);

var<private> AGX_IN: array<f32, 24> = array<f32, 24>(0.0, 0.002, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.22, 0.32, 0.45, 0.65, 0.9, 1.25, 1.75, 2.4, 3.3, 4.5, 6.2, 8.5, 11.2, 14.0, 16.3);
var<private> AGX_OUT: array<f32, 24> = array<f32, 24>(0.0, 0.0004, 0.00185, 0.00563, 0.01776, 0.04642, 0.09349, 0.13278, 0.18833, 0.25072, 0.32444, 0.40249, 0.48652, 0.56321, 0.63993, 0.72276, 0.78432, 0.83756, 0.88172, 0.92166, 0.95506, 0.9766, 0.99057, 1.0);

var<private> FILMIC_IN: array<f32, 24> = array<f32, 24>(0.0, 0.002, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.22, 0.32, 0.46, 0.66, 0.95, 1.35, 1.9, 2.7, 3.8, 5.4, 7.6, 10.5, 14.2, 18.5, 21.34);
var<private> FILMIC_OUT: array<f32, 24> = array<f32, 24>(0.0, 0.00226, 0.00481, 0.0095, 0.02002, 0.04288, 0.07839, 0.11231, 0.16513, 0.22878, 0.30452, 0.38713, 0.4758, 0.56681, 0.65232, 0.7284, 0.79852, 0.85638, 0.90456, 0.94227, 0.96854, 0.98623, 0.99643, 1.0);

fn is_tone_clipped(curve: f32) -> bool {
    return abs(curve - TONE_CLIPPED) < 0.5;
}

// The linear input Tony McMapface maps to the linear output `y`; the last input above the
// table.
fn tony_inverse(y: f32) -> f32 {
    for (var i = 1u; i < TONY_N; i++) {
        if y <= TONY_OUT[i] {
            let t = (y - TONY_OUT[i - 1u]) / max(TONY_OUT[i] - TONY_OUT[i - 1u], 1e-6);
            return mix(TONY_IN[i - 1u], TONY_IN[i], t);
        }
    }
    return TONY_IN[TONY_N - 1u];
}

// The linear input AgX maps to the linear output `y`; the last input above the table.
fn agx_inverse(y: f32) -> f32 {
    for (var i = 1u; i < TONY_N; i++) {
        if y <= AGX_OUT[i] {
            let t = (y - AGX_OUT[i - 1u]) / max(AGX_OUT[i] - AGX_OUT[i - 1u], 1e-6);
            return mix(AGX_IN[i - 1u], AGX_IN[i], t);
        }
    }
    return AGX_IN[TONY_N - 1u];
}

// The linear input Blender Filmic maps to the linear output `y`; the last input above the table.
fn filmic_inverse(y: f32) -> f32 {
    for (var i = 1u; i < TONY_N; i++) {
        if y <= FILMIC_OUT[i] {
            let t = (y - FILMIC_OUT[i - 1u]) / max(FILMIC_OUT[i] - FILMIC_OUT[i - 1u], 1e-6);
            return mix(FILMIC_IN[i - 1u], FILMIC_IN[i], t);
        }
    }
    return FILMIC_IN[TONY_N - 1u];
}

fn curve_inverse(y: f32, curve: f32) -> f32 {
    if curve < 0.5 {
        return tony_inverse(y);
    }
    if curve < 1.5 {
        return y;
    }
    if curve < 2.5 {
        return agx_inverse(y);
    }
    return filmic_inverse(y);
}

// Per channel (Tony McMapface).
fn tony_inverse_each(rgb: vec3<f32>) -> vec3<f32> {
    return vec3(tony_inverse(rgb.r), tony_inverse(rgb.g), tony_inverse(rgb.b));
}

// Chromaticity-preserving: all channels scaled by the brightest one's inverse ratio, so a
// saturated bright colour (sun glare, sunset clouds) never has one channel reach the
// table's top alone and shift towards red.
fn curve_inverse_rgb(rgb: vec3<f32>, curve: f32) -> vec3<f32> {
    let m = max(max(rgb.r, rgb.g), rgb.b);
    if m <= 1e-6 {
        return vec3(0.0);
    }
    return rgb * (curve_inverse(m, curve) / m);
}

// A display value as the input of the view's tonemapper `curve` (the code above),
// chromaticity-preserving.
fn to_tonemap_input(rgb: vec3<f32>, curve: f32) -> vec3<f32> {
    if is_tone_clipped(curve) {
        return rgb;
    }
    return curve_inverse_rgb(rgb, curve);
}

// The same, per channel (the volumetric clouds' composite, as it was written).
fn to_tonemap_input_each(rgb: vec3<f32>, curve: f32) -> vec3<f32> {
    if is_tone_clipped(curve) {
        return rgb;
    }
    return vec3(
        curve_inverse(rgb.r, curve),
        curve_inverse(rgb.g, curve),
        curve_inverse(rgb.b, curve),
    );
}
