//! Developer aid `NVF_PLAY_DEBUG_ENV_LIGHT_LOG=1` (#6467 slice S0; docs/spec-notes/pbr-materials.md
//! "Measuring the environment light") [design]: one log line each time an environment source of the
//! world camera changes, giving each source's light toward up, the horizon and down in one unit, so
//! the sources can be compared before any of them changes. Nothing is drawn differently. It exists
//! only in a build with the developer aids (dev_aids.rs); there, with the variable unset or any value
//! but `1`, no system is added.
//!
//! - **The unit** is the diffuse map's: irradiance / π, the cosine-weighted mean of a source's
//!   radiance over the hemisphere about the direction, so a constant radiance c gives c (the
//!   irradiance is π c). On screen Bevy multiplies it by the light's intensity and the view's
//!   exposure (light_probe/environment_map.wesl), with no 1/π.
//! - **The sources**, each in the units its code states, read on the CPU only (no texture is read
//!   back from the GPU):
//!   - the sky's diffuse cube (physical_ibl.rs, under Physical lighting):
//!     `PhysicalIblState::diffuse_toward`, the rebuild's own `convolve_diffuse` toward the direction,
//!     before the f16 rounding and before the GPU cloud pass, which may rewrite the cube outdoors;
//!     physical units (linear light, at the world camera's intensity: `light_unit()` times the visual
//!     preset's scale as environment_light.rs `view_ibl_intensity` bounds it; the line also gives the
//!     preset's raw scale, before that bound);
//!   - the sky's specular cube, level 0 (the sharpest), through [`cosine_mean`]: what the same sky
//!     gives as radiance, with the sun's aureole and disc and without the diffuse cube's 0.85;
//!   - the synthetic reflection cube's level 0 (reflection_sky.rs, nvf_assets reflection_cube.rs),
//!     decoded from the bytes the cube holds and taken through [`cosine_mean`]; display units
//!     (reflection_sky.rs "Units": the value the reflected thing writes into the HDR target before
//!     tone mapping), at the intensity `light_unit()`;
//!   - the scene capture (scene_cube.rs): captured, filtered and blended on the GPU only, so it has
//!     no value without a read-back, which this aid does not make; the line says so.
//! - **When**: the place (outdoors, the interior cell), a rebuild of the sky's cubes, a fill of the
//!   synthetic cube, the world camera's maps or its intensity changed since the last line; never
//!   while the synthetic cube fades (its content moves each frame then), so a fade logs once, at
//!   its end.

use bevy::light::EnvironmentMapLight;
use bevy::prelude::*;
use nvf_assets::reflection_cube::{self, ReflectionCube, SPECULAR_SIDE};
use std::sync::OnceLock;

use crate::fly::FlyCam;
use crate::physical_ibl::PhysicalIblState;
use crate::sky::SkyState;

const SWITCH: &str = "NVF_PLAY_DEBUG_ENV_LIGHT_LOG";

/// The directions logged, Bevy world space: up, toward the horizon (+X, as the reflection sky's
/// first-fill line takes it) and down.
const DIRECTIONS: [Vec3; 3] = [Vec3::Y, Vec3::X, Vec3::NEG_Y];
const DIRECTION_NAMES: [&str; 3] = ["up", "horizon", "down"];

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::dev_aids::var(SWITCH).as_deref() == Some("1"))
}

/// Add the aid when its variable is `1` (main.rs); `scene`: the scene cube is installed this run.
pub(crate) fn install(app: &mut App, scene: bool) {
    if enabled() {
        app.insert_resource(EnvLightLog { scene, last: None })
            .add_systems(Startup, || info!("env light log: on ({SWITCH}=1): one line per change of the world camera's environment sources"))
            .add_systems(PostUpdate, log.after(crate::environment_light::EnvironmentLightSystems::Write));
    }
}

#[derive(Resource)]
struct EnvLightLog {
    scene: bool,
    last: Option<Key>,
}

/// What a new line is logged for (module notes, "When").
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    indoors: bool,
    cell: Option<u32>,
    sky_rebuilds: Option<u64>,
    synthetic_generation: Option<u64>,
    diffuse: Option<AssetId<Image>>,
    specular: Option<AssetId<Image>>,
    /// The camera's intensity in thousandths of `light_unit()`.
    intensity: Option<i64>,
}

/// Whether to log: never while the synthetic cube fades, else when the key moved.
fn due(last: Option<&Key>, key: &Key, fading: bool) -> bool {
    !fading && last != Some(key)
}

/// The cosine-weighted mean of a cube's texels over the hemisphere about `n` (unit, Bevy world):
/// each texel weighted by its solid angle, `(1 + s² + t²)^-3/2` on a cube face, and by
/// `max(direction · n, 0)`, the arithmetic of physical_ibl.rs `lut_cosine_average` for a cube of
/// any side. `texels`: `side`² a face, faces in layer order, rows top down, the layout of
/// `reflection_cube::specular_levels`, each texel standing for `reflection_cube::world_direction`
/// at its centre. It is irradiance / π (module notes, "The unit"); `None` for a wrong length.
pub(crate) fn cosine_mean(texels: &[Vec3], side: usize, n: Vec3) -> Option<Vec3> {
    if side == 0 || texels.len() != 6 * side * side {
        return None;
    }
    let mut sum = Vec3::ZERO;
    let mut weight = 0.0f32;
    for face in 0..6 {
        for row in 0..side {
            let t = 2.0 * (row as f32 + 0.5) / side as f32 - 1.0;
            for col in 0..side {
                let s = 2.0 * (col as f32 + 0.5) / side as f32 - 1.0;
                let cos = reflection_cube::world_direction(face, s, t).dot(n);
                if cos <= 0.0 {
                    continue;
                }
                let w = cos * (1.0 + s * s + t * t).powf(-1.5);
                sum += texels[(face * side + row) * side + col] * w;
                weight += w;
            }
        }
    }
    Some(if weight > 0.0 { sum / weight } else { Vec3::ZERO })
}

/// RGBA16F bytes as linear RGB texels (alpha dropped).
fn decode_rgba16f(bytes: &[u8]) -> Vec<Vec3> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            let channel = |i: usize| half::f16::from_le_bytes([b[i], b[i + 1]]).to_f32();
            Vec3::new(channel(0), channel(2), channel(4))
        })
        .collect()
}

/// [`cosine_mean`] toward each of [`DIRECTIONS`].
fn toward_each(texels: &[Vec3], side: usize) -> Option<[Vec3; 3]> {
    let [a, b, c] = DIRECTIONS.map(|n| cosine_mean(texels, side, n));
    Some([a?, b?, c?])
}

/// Rec. 709 luminance of a linear colour.
fn luma(v: Vec3) -> f32 {
    v.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// One source in the line: its name and units, its three values or why it has none.
struct Source {
    name: &'static str,
    units: String,
    values: Result<[Vec3; 3], &'static str>,
}

/// Everything one line says (module notes).
struct Line {
    place: String,
    hour: f32,
    diffuse_map: &'static str,
    specular_map: &'static str,
    intensity: Option<f32>,
    light_unit: f32,
    /// The visual preset's raw scale on the sky's light (`sky × ambient` outdoors, `ambient`
    /// indoors; physical_ibl.rs `preset_scale`, up to 4), before the view's own bound: what is
    /// applied is `intensity` (a scale above 1 is held at 1, environment_light.rs
    /// `view_ibl_intensity`), so the line names it raw.
    preset_scale: Option<f32>,
    sky_diffuse: Source,
    sky_specular: Source,
    synthetic: Source,
    scene: bool,
}

/// The ratio of two luminances, or `n/a` where the second is about 0.
fn ratio(a: Vec3, b: Vec3) -> String {
    if luma(b).abs() > 1e-6 { format!("{:.3}", luma(a) / luma(b)) } else { "n/a".to_string() }
}

impl Line {
    fn text(&self) -> String {
        let mut out = format!(
            "env light: {}, hour {:.2}; world camera: diffuse map {}, specular map {}, intensity {} (light_unit {:.4}, raw sky preset scale {}); irradiance / pi (the diffuse map's unit, times intensity and exposure on screen) up / horizon (+X) / down:",
            self.place,
            self.hour,
            self.diffuse_map,
            self.specular_map,
            self.intensity.map_or("none".to_string(), |i| format!("{i:.4}")),
            self.light_unit,
            self.preset_scale.map_or("n/a".to_string(), |s| format!("{s:.3}")),
        );
        for source in [&self.sky_diffuse, &self.sky_specular, &self.synthetic] {
            match &source.values {
                Ok(values) => {
                    out += &format!(" {} ({})", source.name, source.units);
                    for (name, v) in DIRECTION_NAMES.iter().zip(values) {
                        out += &format!(" {name} {:.4?} L {:.4}", v.to_array(), luma(*v));
                    }
                    out += ";";
                }
                Err(why) => out += &format!(" {}: none ({why});", source.name),
            }
        }
        for (name, sky) in [("sky diffuse", &self.sky_diffuse), ("sky specular level 0", &self.sky_specular)] {
            if let (Ok(synthetic), Ok(sky)) = (&self.synthetic.values, &sky.values) {
                out += &format!(" synthetic / {name} by L: up {}, horizon {}, down {};", ratio(synthetic[0], sky[0]), ratio(synthetic[1], sky[1]), ratio(synthetic[2], sky[2]));
            }
        }
        out += if self.scene {
            " scene capture: not available without a read-back (captured, filtered and blended on the GPU only)"
        } else {
            " scene capture: none in this run"
        };
        out
    }
}

fn log(
    mut state: ResMut<EnvLightLog>,
    sky: Option<Res<SkyState>>,
    streamer: Option<Res<crate::world::Streamer>>,
    physical: Option<Res<PhysicalIblState>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    cams: Query<(Option<&ReflectionCube>, Option<&EnvironmentMapLight>), With<FlyCam>>,
) {
    let (Some(sky), Ok((cube, light))) = (sky, cams.single()) else { return };
    let unit = crate::sky::light_unit();
    let (sky_diffuse_id, sky_specular_id) = physical.as_deref().map_or((None, None), PhysicalIblState::map_ids);
    let key = Key {
        indoors: sky.interior.is_some(),
        cell: streamer.as_deref().and_then(|s| s.interior),
        sky_rebuilds: physical.as_deref().map(PhysicalIblState::rebuilds),
        synthetic_generation: cube.map(ReflectionCube::generation),
        diffuse: light.map(|l| l.diffuse_map.id()),
        specular: light.map(|l| l.specular_map.id()),
        intensity: light.map(|l| (l.intensity * 1000.0 / unit).round() as i64),
    };
    if !due(state.last.as_ref(), &key, cube.is_some_and(ReflectionCube::fading)) {
        return;
    }
    state.last = Some(key);
    let name_map = |id: Option<AssetId<Image>>, sky_id: Option<AssetId<Image>>, synthetic: Option<AssetId<Image>>, synthetic_name: &'static str| match id {
        None => "none",
        Some(id) if Some(id) == sky_id => "sky",
        Some(id) if Some(id) == synthetic => synthetic_name,
        Some(_) if state.scene => "other (the scene capture's)",
        Some(_) => "other",
    };
    let sky_diffuse = Source {
        name: "sky diffuse",
        units: format!("physical, the rebuild's convolution before the GPU cloud pass, rebuild {}", key.sky_rebuilds.unwrap_or(0)),
        values: match physical.as_deref() {
            None => Err("Physical lighting off"),
            Some(p) => p.diffuse_toward(&DIRECTIONS).map(|v| [v[0], v[1], v[2]]).ok_or("not built yet"),
        },
    };
    let sky_specular = Source {
        name: "sky specular level 0",
        units: "physical, cosine mean of the texels".to_string(),
        values: match physical.as_deref() {
            None => Err("Physical lighting off"),
            Some(p) => p.specular_level0().and_then(|t| toward_each(&t, PhysicalIblState::SPECULAR_SIDE)).ok_or("not built yet"),
        },
    };
    let synthetic = Source {
        name: "synthetic level 0",
        units: format!("display units, cosine mean of the texels, generation {}", key.synthetic_generation.unwrap_or(0)),
        values: match cube {
            None => Err("no reflection cube on the world camera"),
            Some(c) => c.levels().first().and_then(|bytes| toward_each(&decode_rgba16f(bytes), SPECULAR_SIDE as usize)).ok_or("not filled yet"),
        },
    };
    let line = Line {
        place: match (key.indoors, key.cell) {
            (false, _) => "outdoors".to_string(),
            (true, Some(cell)) => format!("interior {cell:08X}"),
            (true, None) => "interior (cell unknown)".to_string(),
        },
        hour: sky.hour,
        diffuse_map: name_map(key.diffuse, sky_diffuse_id, cube.map(|c| c.diffuse.id()), "synthetic (black)"),
        specular_map: name_map(key.specular, sky_specular_id, cube.map(|c| c.specular.id()), "synthetic"),
        intensity: light.map(|l| l.intensity),
        light_unit: unit,
        // The preset's raw scale, not the one applied (that is `intensity` over `light_unit`).
        preset_scale: physical.is_some().then(|| crate::physical_ibl::preset_scale(&sky, presets.as_deref(), creator.as_deref())),
        sky_diffuse,
        sky_specular,
        synthetic,
        scene: state.scene,
    };
    info!("{}", line.text());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every texel of a cube of side `side` from `radiance(world direction)`.
    fn cube_of(side: usize, radiance: impl Fn(Vec3) -> Vec3) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(6 * side * side);
        for face in 0..6 {
            for row in 0..side {
                for col in 0..side {
                    let s = 2.0 * (col as f32 + 0.5) / side as f32 - 1.0;
                    let t = 2.0 * (row as f32 + 0.5) / side as f32 - 1.0;
                    out.push(radiance(reflection_cube::world_direction(face, s, t)));
                }
            }
        }
        out
    }

    /// A constant radiance c gives c toward every direction (irradiance π c): the code's
    /// convention, the diffuse map's (module notes, "The unit").
    #[test]
    fn a_constant_cube_gives_its_constant_toward_every_direction() {
        let c = Vec3::new(0.2, 0.5, 1.0);
        let texels = cube_of(32, |_| c);
        for n in [Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::new(0.3, -0.8, 0.52).normalize()] {
            let e = cosine_mean(&texels, 32, n).unwrap();
            assert!((e - c).abs().max_element() < 1e-5, "{n}: {e}");
        }
    }

    /// Lit only from above (1 where the direction's y > 0, 0 below): up sees only lit texels (1),
    /// the horizon (+X) half of its weight lit (the cube's texels lie symmetric about y = 0, so
    /// exactly 0.5), down none (0).
    #[test]
    fn a_cube_lit_from_above_gives_up_over_horizon_over_down() {
        for side in [32, 16, 2] {
            let texels = cube_of(side, |d| if d.y > 0.0 { Vec3::ONE } else { Vec3::ZERO });
            let [up, horizon, down] = toward_each(&texels, side).unwrap();
            assert!((up - Vec3::ONE).abs().max_element() < 1e-5, "{side}: up {up}");
            assert!((horizon - Vec3::splat(0.5)).abs().max_element() < 1e-5, "{side}: horizon {horizon}");
            assert!(down.abs().max_element() < 1e-6, "{side}: down {down}");
            assert!(up.x > horizon.x && horizon.x > down.x);
        }
    }

    /// The synthetic cube's level-0 bytes decode back to the texels `specular_levels` wrote, so
    /// the aid reads the cube as filled.
    #[test]
    fn the_synthetic_levels_decode_to_their_texels() {
        let levels = reflection_cube::specular_levels(|d, _| if d.y > 0.0 { Vec3::new(0.5, 1.0, 2.0) } else { Vec3::ZERO });
        let texels = decode_rgba16f(&levels[0]);
        assert_eq!(texels.len(), 6 * (SPECULAR_SIDE * SPECULAR_SIDE) as usize);
        let [up, horizon, down] = toward_each(&texels, SPECULAR_SIDE as usize).unwrap();
        assert!((up - Vec3::new(0.5, 1.0, 2.0)).abs().max_element() < 1e-4, "{up}");
        assert!((horizon - Vec3::new(0.25, 0.5, 1.0)).abs().max_element() < 1e-4, "{horizon}");
        assert_eq!(down, Vec3::ZERO);
        assert!(cosine_mean(&texels[1..], SPECULAR_SIDE as usize, Vec3::Y).is_none(), "a wrong length is refused");
    }

    /// One line per change: the same key logs once; a new key logs again; never during a fade.
    #[test]
    fn a_line_is_due_once_per_change_and_never_while_fading() {
        let key = Key { indoors: false, cell: None, sky_rebuilds: Some(1), synthetic_generation: Some(1), diffuse: None, specular: None, intensity: Some(1000) };
        assert!(due(None, &key, false));
        assert!(!due(None, &key, true));
        assert!(!due(Some(&key), &key, false));
        let refilled = Key { synthetic_generation: Some(2), ..key };
        assert!(due(Some(&key), &refilled, false));
        assert!(!due(Some(&key), &refilled, true));
        assert!(due(Some(&key), &Key { indoors: true, cell: Some(0x0001_0BC5), ..key }, false));
        assert!(due(Some(&key), &Key { intensity: Some(800), ..key }, false));
    }

    /// The line names each source, its absence and the ratio, and the capture's read-back.
    #[test]
    fn the_line_quotes_each_source_and_the_ratio() {
        let source = |name, values| Source { name, units: "u".to_string(), values };
        let line = Line {
            place: "outdoors".to_string(),
            hour: 12.0,
            diffuse_map: "sky",
            specular_map: "synthetic",
            intensity: Some(1000.0),
            light_unit: 1000.0,
            preset_scale: Some(1.0),
            sky_diffuse: source("sky diffuse", Ok([Vec3::ONE, Vec3::splat(0.5), Vec3::splat(0.25)])),
            sky_specular: source("sky specular level 0", Err("not built yet")),
            synthetic: source("synthetic level 0", Ok([Vec3::splat(2.0), Vec3::splat(0.5), Vec3::ZERO])),
            scene: true,
        };
        let text = line.text();
        assert!(text.starts_with("env light: outdoors, hour 12.00; world camera: diffuse map sky, specular map synthetic, intensity 1000.0000 (light_unit 1000.0000, raw sky preset scale 1.000);"), "{text}");
        assert!(text.contains(" sky diffuse (u) up [1.0000, 1.0000, 1.0000] L 1.0000 horizon [0.5000, 0.5000, 0.5000] L 0.5000 down"), "{text}");
        assert!(text.contains(" sky specular level 0: none (not built yet);"), "{text}");
        assert!(text.contains(" synthetic / sky diffuse by L: up 2.000, horizon 1.000, down 0.000;"), "{text}");
        assert!(!text.contains("synthetic / sky specular"), "{text}");
        assert!(text.ends_with(" scene capture: not available without a read-back (captured, filtered and blended on the GPU only)"), "{text}");
        let none = Line { scene: false, synthetic: source("synthetic level 0", Err("no reflection cube on the world camera")), ..line };
        let text = none.text();
        assert!(text.contains(" synthetic level 0: none (no reflection cube on the world camera);") && text.ends_with(" scene capture: none in this run"), "{text}");
        assert!(!text.contains("synthetic / "), "{text}");
    }

    /// The aid reads its variable through dev_aids.rs alone.
    #[test]
    fn the_aid_reads_the_environment_through_dev_aids() {
        assert!(!include_str!("env_light_log.rs").contains(&["env", "::var("].concat()));
    }
}
