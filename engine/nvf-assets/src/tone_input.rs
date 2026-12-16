//! The tonemapper's input (tone_input.wesl): the shared tables of Tony McMapface's, AgX's,
//! and Blender Filmic's response to grey and their piecewise-linear inverses, for the CPU
//! mirrors of the shaders that turn display values into the main view's tonemapper input
//! (nvforever reflection_sky.rs). The view's curve itself is nvforever lights.rs `ToneCurve`.

/// Tony McMapface's response to grey (input linear, output linear), the same numbers as
/// tone_input.wesl's `TONY_IN` / `TONY_OUT` [observed there: Bevy 0.19.1 renders of a flat
/// grey sky].
pub const TONY_IN: [f32; 24] = [0.0, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8, 1.0, 1.3, 1.7, 2.2, 3.0, 5.0, 8.0, 16.0, 40.0, 100.0];
pub const TONY_OUT: [f32; 24] = [0.0, 0.0056, 0.0113, 0.0222, 0.0437, 0.0723, 0.0999, 0.1470, 0.1812, 0.2542, 0.3140, 0.3663, 0.4125, 0.4910, 0.5457, 0.6172, 0.6867, 0.7454, 0.8070, 0.8796, 0.9216, 0.9473, 0.9771, 0.9875];

/// AgX's response to grey (input linear, output linear), matching tone_input.wesl's
/// `AGX_IN` / `AGX_OUT` [observed: Bevy 0.20.1 `AgX-default_contrast.ktx2` + `tonemapping.wesl`].
pub const AGX_IN: [f32; 24] = [0.0, 0.002, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.22, 0.32, 0.45, 0.65, 0.9, 1.25, 1.75, 2.4, 3.3, 4.5, 6.2, 8.5, 11.2, 14.0, 16.3];
pub const AGX_OUT: [f32; 24] = [0.0, 0.0004, 0.00185, 0.00563, 0.01776, 0.04642, 0.09349, 0.13278, 0.18833, 0.25072, 0.32444, 0.40249, 0.48652, 0.56321, 0.63993, 0.72276, 0.78432, 0.83756, 0.88172, 0.92166, 0.95506, 0.9766, 0.99057, 1.0];

/// Blender Filmic's response to grey (input linear, output linear), matching tone_input.wesl's
/// `FILMIC_IN` / `FILMIC_OUT` [observed: Bevy 0.20.1 `Blender_-11_12.ktx2` + `tonemapping.wesl`].
pub const FILMIC_IN: [f32; 24] = [0.0, 0.002, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.22, 0.32, 0.46, 0.66, 0.95, 1.35, 1.9, 2.7, 3.8, 5.4, 7.6, 10.5, 14.2, 18.5, 21.34];
pub const FILMIC_OUT: [f32; 24] = [0.0, 0.00226, 0.00481, 0.0095, 0.02002, 0.04288, 0.07839, 0.11231, 0.16513, 0.22878, 0.30452, 0.38713, 0.4758, 0.56681, 0.65232, 0.7284, 0.79852, 0.85638, 0.90456, 0.94227, 0.96854, 0.98623, 0.99643, 1.0];

fn table_inverse(xs: &[f32; 24], ys: &[f32; 24], y: f32) -> f32 {
    for i in 1..xs.len() {
        if y <= ys[i] {
            let t = (y - ys[i - 1]) / (ys[i] - ys[i - 1]).max(1e-6);
            return xs[i - 1] + (xs[i] - xs[i - 1]) * t;
        }
    }
    xs[xs.len() - 1]
}

fn table_forward(xs: &[f32; 24], ys: &[f32; 24], x: f32) -> f32 {
    for i in 1..xs.len() {
        if x <= xs[i] {
            let t = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
            return ys[i - 1] + (ys[i] - ys[i - 1]) * t;
        }
    }
    ys[ys.len() - 1]
}

/// tone_input.wesl's `tony_inverse`: the linear input the table maps to `y`, piecewise
/// linear; the last input above the table.
pub fn tony_inverse(y: f32) -> f32 {
    table_inverse(&TONY_IN, &TONY_OUT, y)
}

/// tone_input.wesl's `tony_inverse_rgb`: chromaticity-preserving inverse of Tony McMapface.
pub fn tony_inverse_rgb(rgb: [f32; 3]) -> [f32; 3] {
    let r = if rgb[0].is_finite() { rgb[0].max(0.0) } else { 0.0 };
    let g = if rgb[1].is_finite() { rgb[1].max(0.0) } else { 0.0 };
    let b = if rgb[2].is_finite() { rgb[2].max(0.0) } else { 0.0 };
    let m = r.max(g).max(b);
    if m <= 1e-6 {
        return [0.0; 3];
    }
    let s = tony_inverse(m) / m;
    [r * s, g * s, b * s]
}

/// The Tony McMapface table forward (the tone map `tony_inverse` undoes), piecewise linear.
pub fn tony_forward(x: f32) -> f32 {
    table_forward(&TONY_IN, &TONY_OUT, x)
}

/// tone_input.wesl's `agx_inverse`: linear input AgX maps to linear output `y`.
pub fn agx_inverse(y: f32) -> f32 {
    table_inverse(&AGX_IN, &AGX_OUT, y)
}

/// The AgX grey-ramp table forward, piecewise linear.
pub fn agx_forward(x: f32) -> f32 {
    table_forward(&AGX_IN, &AGX_OUT, x)
}

/// tone_input.wesl's `filmic_inverse`: linear input Blender Filmic maps to linear output `y`.
pub fn filmic_inverse(y: f32) -> f32 {
    table_inverse(&FILMIC_IN, &FILMIC_OUT, y)
}

/// The Blender Filmic grey-ramp table forward, piecewise linear.
pub fn filmic_forward(x: f32) -> f32 {
    table_forward(&FILMIC_IN, &FILMIC_OUT, x)
}

/// Mirrors tone_input.wesl's `curve_inverse(y, curve)`: dispatches Tony (`0`), Clipped (`1`),
/// AgX (`2`), and Blender Filmic (`3`).
pub fn curve_inverse(y: f32, curve_code: f32) -> f32 {
    if curve_code < 0.5 {
        tony_inverse(y)
    } else if curve_code < 1.5 {
        y
    } else if curve_code < 2.5 {
        agx_inverse(y)
    } else {
        filmic_inverse(y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wesl_array(source: &str, name: &str) -> Vec<f32> {
        let start = source.find(&format!("var<private> {name}: array<f32, 24> = array<f32, 24>(")).expect(name);
        let body = &source[start..];
        let open = body.find(">(").unwrap() + 2;
        let close = body.find(");").unwrap();
        body[open..close].split(',').map(|v| v.trim().parse().unwrap()).collect()
    }

    #[test]
    fn the_shader_and_the_cpu_hold_the_same_table() {
        let source = include_str!("tone_input.wesl");
        assert_eq!(wesl_array(source, "TONY_IN"), TONY_IN.to_vec());
        assert_eq!(wesl_array(source, "TONY_OUT"), TONY_OUT.to_vec());
        assert_eq!(wesl_array(source, "AGX_IN"), AGX_IN.to_vec());
        assert_eq!(wesl_array(source, "AGX_OUT"), AGX_OUT.to_vec());
        assert_eq!(wesl_array(source, "FILMIC_IN"), FILMIC_IN.to_vec());
        assert_eq!(wesl_array(source, "FILMIC_OUT"), FILMIC_OUT.to_vec());
    }

    #[test]
    fn the_inverse_undoes_the_table() {
        for (name, xs, ys, inv, fwd) in [
            ("tony", &TONY_IN, &TONY_OUT, tony_inverse as fn(f32) -> f32, tony_forward as fn(f32) -> f32),
            ("agx", &AGX_IN, &AGX_OUT, agx_inverse, agx_forward),
            ("filmic", &FILMIC_IN, &FILMIC_OUT, filmic_inverse, filmic_forward),
        ] {
            for i in 1..xs.len() {
                assert!(xs[i] > xs[i - 1], "{name} IN must be strictly increasing at {i}");
                assert!(ys[i] > ys[i - 1], "{name} OUT must be strictly increasing at {i}");
            }
            for (x, y) in xs.iter().zip(ys.iter()) {
                assert!((inv(*y) - x).abs() < 1e-4 && (fwd(*x) - y).abs() < 1e-6, "{name}: {x} {y}");
            }
        }
        assert_eq!(tony_inverse_rgb([0.0; 3]), [0.0; 3]);
        let inv = tony_inverse_rgb([0.2, 0.4, 0.5]);
        assert!((inv[2] - tony_inverse(0.5)).abs() < 1e-5);
        assert!((inv[0] / inv[2] - 0.4).abs() < 1e-5 && (inv[1] / inv[2] - 0.8).abs() < 1e-5);
        assert_eq!(curve_inverse(0.5, 0.0), tony_inverse(0.5));
        assert_eq!(curve_inverse(0.5, 1.0), 0.5);
        assert_eq!(curve_inverse(0.5, 2.0), agx_inverse(0.5));
        assert_eq!(curve_inverse(0.5, 3.0), filmic_inverse(0.5));
    }
}
