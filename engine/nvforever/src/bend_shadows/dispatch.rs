//! Wave-parallel screen-space shadow dispatch planner (Bend Studio algorithm).
//!
//! Copyright 2023 Sony Interactive Entertainment (original algorithm: Bend Studio Screen Space
//! Shadows, `bend_sss_cpu.h`, Apache-2.0). Ported cleanly to Rust for NVForever.

/// Compute workgroup lane count (must match `WAVE_SIZE` in `bend_shadows_compute.wesl`).
pub const WAVE_SIZE: u32 = 64;

/// Maximum dispatches produced by [`build_dispatch_list`] (4 quadrants, each split at most once).
pub const MAX_DISPATCHES: usize = 8;

/// Maximum samples supported by the workgroup shared-memory buffer (`SampleCount = 4` at 4K).
pub const MAX_SAMPLES: u32 = 512;

/// One compute dispatch covering a non-overlapping screen tile range along rays from/to the light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchData {
    /// Compute workgroup dispatch counts `(X, Y, Z)`.
    pub wave_count: [u32; 3],
    /// Per-dispatch tile offset in pixels passed to the compute shader.
    pub wave_offset: [i32; 2],
}

/// Complete list of independent compute dispatches for one frame's light direction.
/// No GPU barrier is needed between dispatches in the list because their output pixel sets
/// are disjoint.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DispatchList {
    /// Light coordinates in screen-pixel / depth space, shared across every dispatch in this list.
    pub light_coordinate: [f32; 4],
    /// Active dispatches (`dispatches[..count]`).
    pub dispatches: [DispatchData; MAX_DISPATCHES],
    /// Number of active dispatches (`0..=8`).
    pub count: usize,
}

impl DispatchList {
    pub fn slice(&self) -> &[DispatchData] {
        &self.dispatches[..self.count]
    }
}

/// Resolution-scaled sample count along each ray: `multiplier * 60` at 1920x1080, scaled by
/// `sqrt(area / 1080p_area)`, rounded up to a multiple of 8, clamped to `8..=MAX_SAMPLES`.
pub fn scaled_sample_count(width: u32, height: u32, multiplier: u32) -> u32 {
    let mult = multiplier.clamp(1, 4) as f32;
    let area = (width.max(1) as f32) * (height.max(1) as f32);
    let area_scale = (area / (1920.0 * 1080.0)).sqrt();
    let raw = (mult * 60.0 * area_scale).round().max(8.0) as u32;
    let aligned = raw.div_ceil(8) * 8;
    aligned.clamp(8, MAX_SAMPLES)
}

/// Number of `WAVE_SIZE` depth reads per thread required to cover `sample_count` lookahead steps.
pub const fn read_count_for(sample_count: u32) -> u32 {
    sample_count / WAVE_SIZE + 2
}

/// Build the disjoint wave-parallel compute dispatch list for a projected light.
///
/// `light_projection`: homogeneous clip-space coordinates `clip_from_world * vec4(dir_to_light, 0.0)`
/// (not divided by `w`).
/// `viewport_size`: `[width, height]` in pixels of the active render rect.
/// `min_bounds`, `max_bounds`: inclusive/exclusive pixel rect `[min_x, min_y]` .. `[max_x, max_y]`.
/// `expanded_z_range`: `false` for Vulkan/WebGPU/Metal `[0, 1]` NDC depth (Bevy's convention).
pub fn build_dispatch_list(
    light_projection: [f32; 4],
    viewport_size: [i32; 2],
    min_bounds: [i32; 2],
    max_bounds: [i32; 2],
    expanded_z_range: bool,
) -> DispatchList {
    let mut result = DispatchList::default();
    let wave_size = WAVE_SIZE as i32;

    let mut xy_light_w = light_projection[3];
    // Keep projected pixel coordinates within exact f32 integer precision and safe i32 bounds
    // even under extreme narrow ADS/sniper FOVs at 4K when the light is perpendicular (`w == 0`).
    let max_proj_xy = light_projection[0].abs().max(light_projection[1].abs());
    let max_viewport = viewport_size[0].max(viewport_size[1]).max(1) as f32;
    let fp_limit = (0.000002 * (wave_size as f32)).max(max_proj_xy * max_viewport * 1.0e-7);
    if xy_light_w >= 0.0 && xy_light_w < fp_limit {
        xy_light_w = fp_limit;
    } else if xy_light_w < 0.0 && xy_light_w > -fp_limit {
        xy_light_w = -fp_limit;
    }

    result.light_coordinate[0] = ((light_projection[0] / xy_light_w) * 0.5 + 0.5) * (viewport_size[0] as f32);
    result.light_coordinate[1] = ((light_projection[1] / xy_light_w) * -0.5 + 0.5) * (viewport_size[1] as f32);
    result.light_coordinate[2] = if light_projection[3] == 0.0 { 0.0 } else { light_projection[2] / light_projection[3] };
    result.light_coordinate[3] = if light_projection[3] > 0.0 { 1.0 } else { -1.0 };
    if expanded_z_range {
        result.light_coordinate[2] = result.light_coordinate[2] * 0.5 + 0.5;
    }

    let light_xy = [
        (result.light_coordinate[0] + 0.5).floor() as i32,
        (result.light_coordinate[1] + 0.5).floor() as i32,
    ];

    let biased_bounds = [
        min_bounds[0] - light_xy[0],
        -(max_bounds[1] - light_xy[1]),
        max_bounds[0] - light_xy[0],
        -(min_bounds[1] - light_xy[1]),
    ];

    for q in 0..4usize {
        let vertical = q == 0 || q == 3;
        let bounds = [
            0.max(if (q & 1) != 0 { biased_bounds[0] } else { -biased_bounds[2] }) / wave_size,
            0.max(if (q & 2) != 0 { biased_bounds[1] } else { -biased_bounds[3] }) / wave_size,
            0.max(if (q & 1) != 0 { biased_bounds[2] } else { -biased_bounds[0] } + wave_size * if vertical { 1 } else { 2 } - 1) / wave_size,
            0.max(if (q & 2) != 0 { biased_bounds[3] } else { -biased_bounds[1] } + wave_size * if vertical { 2 } else { 1 } - 1) / wave_size,
        ];

        if (bounds[2] - bounds[0]) > 0 && (bounds[3] - bounds[1]) > 0 {
            let bias_x = if q == 2 || q == 3 { 1 } else { 0 };
            let bias_y = if q == 1 || q == 3 { 1 } else { 0 };

            let mut disp = DispatchData {
                wave_count: [WAVE_SIZE, (bounds[2] - bounds[0]) as u32, (bounds[3] - bounds[1]) as u32],
                wave_offset: [
                    (if (q & 1) != 0 { bounds[0] } else { -bounds[2] }) + bias_x,
                    (if (q & 2) != 0 { -bounds[3] } else { bounds[1] }) + bias_y,
                ],
            };

            // Split the quadrant at the diagonal so wavefronts extend along only one axis.
            let mut axis_delta = match q {
                0 => biased_bounds[0] - biased_bounds[1],
                1 => biased_bounds[2] + biased_bounds[1],
                2 => -biased_bounds[0] - biased_bounds[3],
                _ => -biased_bounds[2] + biased_bounds[3],
            };
            axis_delta = (axis_delta + wave_size - 1) / wave_size;

            if axis_delta > 0 {
                let mut disp2 = disp;
                let delta = axis_delta as u32;
                match q {
                    0 => {
                        disp2.wave_count[2] = disp.wave_count[2].min(delta);
                        disp.wave_count[2] -= disp2.wave_count[2];
                        disp2.wave_offset[1] = disp.wave_offset[1] + disp.wave_count[2] as i32;
                        disp2.wave_offset[0] -= 1;
                        disp2.wave_count[1] += 1;
                    }
                    1 => {
                        disp2.wave_count[1] = disp.wave_count[1].min(delta);
                        disp.wave_count[1] -= disp2.wave_count[1];
                        disp2.wave_offset[0] = disp.wave_offset[0] + disp.wave_count[1] as i32;
                        disp2.wave_count[2] += 1;
                    }
                    2 => {
                        disp2.wave_count[1] = disp.wave_count[1].min(delta);
                        disp.wave_count[1] -= disp2.wave_count[1];
                        disp.wave_offset[0] += disp2.wave_count[1] as i32;
                        disp2.wave_count[2] += 1;
                        disp2.wave_offset[1] -= 1;
                    }
                    _ => {
                        disp2.wave_count[2] = disp.wave_count[2].min(delta);
                        disp.wave_count[2] -= disp2.wave_count[2];
                        disp.wave_offset[1] += disp2.wave_count[2] as i32;
                        disp2.wave_count[1] += 1;
                    }
                }
                if disp.wave_count[1] > 0 && disp.wave_count[2] > 0 {
                    result.dispatches[result.count] = disp;
                    result.count += 1;
                }
                if disp2.wave_count[1] > 0 && disp2.wave_count[2] > 0 {
                    result.dispatches[result.count] = disp2;
                    result.count += 1;
                }
            } else {
                result.dispatches[result.count] = disp;
                result.count += 1;
            }
        }
    }

    for disp in &mut result.dispatches[..result.count] {
        disp.wave_offset[0] *= wave_size;
        disp.wave_offset[1] *= wave_size;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_count_scales_and_aligns_to_8() {
        assert_eq!(scaled_sample_count(1920, 1080, 1), 64);
        assert_eq!(scaled_sample_count(1920, 1080, 2), 120);
        assert_eq!(scaled_sample_count(2560, 1440, 1), 80);
        assert_eq!(scaled_sample_count(3840, 2160, 1), 120);
        assert_eq!(scaled_sample_count(3840, 2160, 4), 480);
        assert!(scaled_sample_count(7680, 4320, 4) <= MAX_SAMPLES);
        assert_eq!(scaled_sample_count(16, 16, 1), 8);
    }

    #[test]
    fn dispatch_list_valid_for_front_back_and_side_sun() {
        let size = [1920, 1080];
        let cases = [
            // Sun in front & above center
            [0.0, 0.7, 0.0, 0.7],
            // Sun behind camera
            [0.3, 0.6, 0.0, -0.75],
            // Sun directly on screen center
            [0.0, 0.0, 0.0, 1.0],
            // Sun exactly perpendicular (w == 0)
            [1.0, 0.3, 0.0, 0.0],
            // Sun far off-screen top-left
            [-1.5, 1.2, 0.0, 0.2],
        ];
        for proj in cases {
            let list = build_dispatch_list(proj, size, [0, 0], size, false);
            assert!(list.count > 0 && list.count <= MAX_DISPATCHES, "proj={proj:?} count={}", list.count);
            for d in list.slice() {
                assert_eq!(d.wave_count[0], WAVE_SIZE);
                assert!(d.wave_count[1] > 0 && d.wave_count[2] > 0);
            }
            assert!(list.light_coordinate.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn negative_offscreen_light_uses_floor_rounding_and_covers_screen() {
        // Overhead/left off-screen sun projects to negative screen X and Y; `floor(x + 0.5)`
        // avoids Rust's toward-zero truncation skew on negative coordinates.
        let size = [1920, 1080];
        let list = build_dispatch_list([-1.25, 2.15, 0.0, 1.0], size, [0, 0], size, false);
        assert!(list.light_coordinate[0] < 0.0);
        assert!(list.light_coordinate[1] < 0.0);
        assert!(list.count > 0 && list.count <= MAX_DISPATCHES);
        for d in list.slice() {
            assert_eq!(d.wave_count[0], WAVE_SIZE);
            assert!(d.wave_count[1] > 0 && d.wave_count[2] > 0);
        }
    }

    #[test]
    fn extreme_narrow_fov_perpendicular_light_stays_in_safe_precision_bounds() {
        let size = [3840, 2160];
        let list = build_dispatch_list([25.0, 12.0, 0.0, 0.0], size, [0, 0], size, false);
        assert!(list.count > 0 && list.count <= MAX_DISPATCHES);
        assert!(list.light_coordinate[0].abs() < 1.0e7);
        assert!(list.light_coordinate[1].abs() < 1.0e7);
    }
}
