//! Clean-room Physical Sun & Moon optics (Option 1):
//!
//! - Configurable physical east→south→west solar arc (`sun_noon_elevation_deg`,
//!   `sun_azimuth_offset_deg`, optional Mojave seasonal declination across `days_passed`).
//! - Below-horizon physical twilight continuity paired with shadow-caster elevation clamping
//!   (`MIN_SUN_SHADOW_SIN_EL` / `MIN_MOON_SHADOW_SIN_EL`) so horizon shadows never stretch
//!   across the valley while the visual sun disc and twilight arch sink smoothly.
//! - Live spherical Rayleigh/Mie/Ozone atmospheric extinction tint, irradiance boost, weather
//!   clearness coupling, and ambient contrast balance — active in both Display and Physical PBR
//!   modes without requiring a restart.
//! - Continuous lunar phase opposition-surge irradiance (`illum^1.85`), harvest-moon horizon
//!   reddening → cool silver zenith tinting (both moon disc and moonlight), Rayleigh + Mie
//!   lunar sky aureole, night shadow fade to starlight floor, and depth-free angular star
//!   occlusion behind the lunar disc.
//!
//! All new behaviour defaults to `false` / `1.0` so shipped vanilla and existing smoke-test
//! visuals stay bit-identical until enabled in `ShaderSettings.toml` or the `O` overlay.

use bevy::prelude::*;
use fnv_world::sky::{smoothstep, Climate};
use std::f32::consts::{PI, TAU};

/// Minimum shadow-caster elevation sine by day under physical twilight (`~4.6°`), preventing
/// grazing shadow cascade stretch while illuminance fades smoothly across the horizon.
pub const MIN_SUN_SHADOW_SIN_EL: f32 = 0.08;

/// Minimum shadow-caster elevation sine by night under physical moonlight (`~12.7°`).
pub const MIN_MOON_SHADOW_SIN_EL: f32 = 0.22;

/// Mojave launch day-of-year (October 19 ≈ day 292 of a 365.25-day tropical year).
const MOJAVE_START_DAY_OF_YEAR: f32 = 292.0;

/// Earth axial obliquity in degrees (`±23.44°` seasonal solar declination).
const EARTH_OBLIQUITY_DEG: f32 = 23.44;

/// Opposition-surge exponent for lunar phase irradiance (`illum^1.85`): a quarter moon (`illum = 0.5`)
/// delivers ~28% of full-moon irradiance rather than 50%, matching lunar regolith backscatter.
const MOON_OPPOSITION_EXPONENT: f32 = 1.85;

/// Cool silver-blue overhead moonlight chromaticity (mild scotopic Purkinje shift, luma ≈ 1.0).
const COOL_SILVER_MOON: Vec3 = Vec3::new(0.94, 0.99, 1.08);

/// Fraction of the `MoonDisc` billboard width occupied by the solid opaque lunar disc
/// (`sky.rs`: `MOON_SIZE = 2.4 * 0.07 * SUN_DISTANCE`, disc ~30–32% of texture width).
/// Used to compute the depth-free angular star-occlusion cosine threshold so stars never bleed
/// through the dark side of a crescent moon without carving a halo outside the lit limb.
const MOON_OCCLUSION_FILL: f32 = 0.32;

/// Cosine of the opaque lunar disc's angular half-radius (`~1.54°` → `cos ≈ 0.999639`).
pub fn moon_occlusion_cos() -> f32 {
    let half_tan = 0.5 * MOON_OCCLUSION_FILL * 2.4 * 0.07;
    (1.0 / (1.0 + half_tan * half_tan)).sqrt()
}

/// Live tuning for Physical Sun, Physical Moon, and night star controls (`ShaderSettings.toml`
/// `[physical_celestial]`, edited live under `O -> Atmosphere -> Sky`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PhysicalCelestialTuning {
    /// Master toggle for live physical sun optics (works in both Display and Physical PBR).
    pub physical_sun: bool,
    /// Use the physical tilted east→south→west solar arc instead of vanilla's fixed 9°-south arc.
    pub physical_sun_arc: bool,
    /// Peak solar elevation at noon in degrees (`20..=75`, Mojave equinox `54°`).
    pub sun_noon_elevation_deg: f32,
    /// Azimuth rotation offset of the solar/lunar arc around vertical (`-180..=180°`).
    pub sun_azimuth_offset_deg: f32,
    /// Modulate solar noon elevation across the in-game year (`±23.44°` starting Oct 19).
    pub seasonal_declination: bool,
    /// Physical solar irradiance boost & extinction strength (`0..=2.5`).
    pub physical_sun_strength: f32,
    /// Direct-sun ambient contrast balance (`0.25..=1.0`, lower = deeper shadow valleys).
    pub physical_sun_ambient_balance: f32,
    /// Soften physical sun & moon contrast/boost during cloudy, rainy, or stormy weather.
    pub weather_coupling: bool,
    /// Keep visual sun disc & twilight continuity below the horizon while clamping shadow caster
    /// elevation above `MIN_SUN_SHADOW_SIN_EL`.
    pub physical_twilight: bool,

    /// Master toggle for live physical moonlight optics (opposition-surge phase irradiance,
    /// harvest-moon horizon reddening → cool silver zenith, lunar sky aureole, star occlusion).
    pub physical_moon: bool,
    /// Physical moonlight directional irradiance strength (`0..=2.5`).
    pub physical_moon_strength: f32,
    /// Moonlit night ambient contrast balance (`0.25..=1.0`).
    pub physical_moon_ambient_balance: f32,
    /// Lunar Rayleigh + Mie atmospheric sky aureole intensity (`0..=2.0`).
    pub physical_moon_sky_glow: f32,
    /// Visual brightness multiplier on the moon disc billboard (`0..=4.0`).
    pub moon_brightness: f32,
    /// Night starfield brightness multiplier (`0..=5.0`).
    pub star_strength: f32,
    /// Star scintillation / twinkle intensity multiplier (`0..=5.0`).
    pub star_twinkle_scale: f32,
    /// Hide stars behind the opaque lunar disc (depth-free angular mask, active with `physical_moon`).
    pub star_moon_occlusion: bool,
}

impl Default for PhysicalCelestialTuning {
    fn default() -> Self {
        Self {
            physical_sun: false,
            physical_sun_arc: true,
            sun_noon_elevation_deg: 54.0,
            sun_azimuth_offset_deg: 0.0,
            seasonal_declination: false,
            physical_sun_strength: 1.0,
            physical_sun_ambient_balance: 0.60,
            weather_coupling: true,
            physical_twilight: true,

            physical_moon: false,
            physical_moon_strength: 1.0,
            physical_moon_ambient_balance: 0.75,
            physical_moon_sky_glow: 0.65,
            moon_brightness: 1.0,
            star_strength: 1.0,
            star_twinkle_scale: 1.0,
            star_moon_occlusion: true,
        }
    }
}

impl PhysicalCelestialTuning {
    /// Active physical solar arc parameters, or `None` when vanilla's 9°-south path should be used.
    pub fn active_arc(&self) -> Option<PhysicalSunArc> {
        if self.physical_sun && self.physical_sun_arc {
            Some(PhysicalSunArc {
                noon_elevation_deg: sanitize(self.sun_noon_elevation_deg, 54.0, 20.0, 75.0),
                azimuth_offset_deg: sanitize(self.sun_azimuth_offset_deg, 0.0, -180.0, 180.0),
                seasonal_declination: self.seasonal_declination,
            })
        } else {
            None
        }
    }
}

/// Active physical solar arc configuration stored on [`crate::sky::SkyState`] so every engine
/// subsystem (`sky`, `volumetric_clouds`, `physical_aerial`, `physical_ibl`, `shafts`,
/// `sun_visibility`, `night_sky`) shares the exact same sun & moon direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalSunArc {
    pub noon_elevation_deg: f32,
    pub azimuth_offset_deg: f32,
    pub seasonal_declination: bool,
}

impl PhysicalSunArc {
    /// Effective noon elevation in degrees after optional Mojave seasonal declination.
    pub fn effective_noon_elevation_deg(&self, days_passed: f32) -> f32 {
        let base = sanitize(self.noon_elevation_deg, 54.0, 20.0, 75.0);
        if !self.seasonal_declination {
            return base;
        }
        let d = if days_passed.is_finite() { days_passed } else { 0.0 };
        let day_of_year = (MOJAVE_START_DAY_OF_YEAR + d).rem_euclid(365.25);
        let decl_deg = -EARTH_OBLIQUITY_DEG * (TAU * (day_of_year + 10.0) / 365.25).cos();
        (base + decl_deg).clamp(18.0, 82.0)
    }

    /// Unit vector toward the sun in game space (`+X` east, `+Y` north, `+Z` up).
    ///
    /// Sweeps east → south (at `effective_noon_elevation_deg`) → west across
    /// `[climate.sunrise.0, climate.sunset.1]`, then continues smoothly below the horizon through
    /// midnight so twilight and the opposite moon follow a closed great circle.
    pub fn sun_direction_game(&self, climate: &Climate, hour: f32, days_passed: f32) -> [f32; 3] {
        let (rise, set) = (climate.sunrise.0, climate.sunset.1);
        let day = (set - rise).clamp(1e-3, 24.0 - 1e-3);
        let h = if hour.is_finite() { hour } else { 12.0 };
        let t = (h - rise).rem_euclid(24.0);
        let theta = if t <= day { PI * t / day } else { PI + PI * (t - day) / (24.0 - day) };
        let (sin_t, cos_t) = theta.sin_cos();
        let elev = self.effective_noon_elevation_deg(days_passed).to_radians();
        let (sin_e, cos_e) = elev.sin_cos();

        let east = cos_t;
        let north = -sin_t * cos_e;
        let up = sin_t * sin_e;

        let az = sanitize(self.azimuth_offset_deg, 0.0, -180.0, 180.0).to_radians();
        let (sin_a, cos_a) = az.sin_cos();
        let x = east * cos_a - north * sin_a;
        let y = east * sin_a + north * cos_a;
        let len = (x * x + y * y + up * up).sqrt().max(1e-6);
        [x / len, y / len, up / len]
    }

    /// Unit pole axis in game space orthogonal to the entire solar/lunar great circle.
    /// Passed as the directional light's `up` axis so shadow cascades rotate rigidly without roll.
    pub fn rotation_axis_game(&self, days_passed: f32) -> [f32; 3] {
        let elev = self.effective_noon_elevation_deg(days_passed).to_radians();
        let (sin_e, cos_e) = elev.sin_cos();
        let az = sanitize(self.azimuth_offset_deg, 0.0, -180.0, 180.0).to_radians();
        let (sin_a, cos_a) = az.sin_cos();
        // Pole before azimuth rotation is (0, sin_e, cos_e), orthogonal to (cos_t, -sin_t*cos_e, sin_t*sin_e).
        let x = -sin_e * sin_a;
        let y = sin_e * cos_a;
        let z = cos_e;
        let len = (x * x + y * y + z * z).sqrt().max(1e-6);
        [x / len, y / len, z / len]
    }
}

/// Weather clearness weight (`0..=1`) used to soften physical sun/moon contrast under overcast,
/// rain, or storm weather when `weather_coupling` is enabled.
pub fn weather_clear_weight(clearness: f32, weather_coupling: bool) -> f32 {
    if !weather_coupling {
        return 1.0;
    }
    let c = sanitize(clearness, 1.0, 0.0, 1.0);
    smoothstep(0.18, 0.85, c)
}

/// Continuous lunar illuminated fraction (`0.0` at new moon midpoint, `1.0` at full moon midpoint),
/// aligned with `fnv_world::sky::moon_phase` (`0 = full`, `4 = new` over an `8 * phase_length` cycle).
pub fn continuous_moon_illumination(days_and_hour: f32, phase_length: u8) -> f32 {
    if phase_length == 0 {
        return 1.0;
    }
    let d = if days_and_hour.is_finite() { days_and_hour } else { 0.0 };
    let cycle_phases = d / phase_length as f32 - 0.5;
    let angle = TAU * (cycle_phases / 8.0);
    (0.5 + 0.5 * angle.cos()).clamp(0.0, 1.0)
}

/// Opposition-surge lunar phase irradiance (`illum^1.85`).
pub fn opposition_surge_irradiance(illum: f32) -> f32 {
    sanitize(illum, 1.0, 0.0, 1.0).powf(MOON_OPPOSITION_EXPONENT)
}

#[inline]
fn luma_rec709(v: Vec3) -> f32 {
    0.2126 * v.x + 0.7152 * v.y + 0.0722 * v.z
}

#[inline]
fn sanitize(v: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback }
}

/// Luminance-neutral atmospheric lunar chromaticity: warm harvest-moon amber-red near the horizon
/// transitioning smoothly to cool silver-blue (`COOL_SILVER_MOON`) overhead.
pub fn eval_moon_atmo_tint(moon_y: f32, clearness: f32) -> Vec3 {
    let r0 = crate::atmo_luts::ATMO_RE + crate::atmo_luts::ATMO_H0;
    let beta_m_ext = crate::atmo_luts::mie_extinction(sanitize(clearness, 1.0, 0.0, 1.0));
    let mu_sample = sanitize(moon_y, 0.5, 0.0, 1.0);
    let t_m = crate::sky::physical_sun_transmittance(r0, mu_sample, beta_m_ext);
    let t_chroma = (t_m / luma_rec709(t_m).max(1e-4)).clamp(Vec3::splat(0.30), Vec3::splat(1.75));
    let horizon_warmth = 1.0 - smoothstep(0.02, 0.28, sanitize(moon_y, 0.5, -1.0, 1.0));
    let raw = COOL_SILVER_MOON.lerp(t_chroma, horizon_warmth * 0.85 + 0.15);
    let luma = luma_rec709(raw).max(1e-4);
    (raw / luma).clamp(Vec3::splat(0.25), Vec3::splat(2.0))
}

/// Result of evaluating live physical sun optics for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalSunEval {
    /// Multiplier on daytime directional sunlight illuminance (`1.0` when disabled).
    pub illuminance_mul: f32,
    /// Multiplier on outdoor ambient brightness (`1.0` when disabled).
    pub ambient_mul: f32,
    /// Luminance-neutral chromaticity tint for Display-mode sunlight (`Vec3::ONE` under Physical
    /// PBR where `SkyState::physical_sun_color` already applies spherical transmittance).
    pub display_tint: Vec3,
    /// Daytime participation share (`0` at night, `1` above horizon).
    pub day_share: f32,
}

impl Default for PhysicalSunEval {
    fn default() -> Self {
        Self {
            illuminance_mul: 1.0,
            ambient_mul: 1.0,
            display_tint: Vec3::ONE,
            day_share: 0.0,
        }
    }
}

/// Evaluate live physical sun extinction, irradiance boost, and ambient contrast balance.
pub fn eval_physical_sun(
    tuning: &PhysicalCelestialTuning,
    sun_y: f32,
    clearness: f32,
    physical_pbr: bool,
) -> PhysicalSunEval {
    if !tuning.physical_sun {
        return PhysicalSunEval::default();
    }
    let sy = sanitize(sun_y, 0.0, -1.0, 1.0);
    let c = sanitize(clearness, 1.0, 0.0, 1.0);
    let clear_w = weather_clear_weight(c, tuning.weather_coupling);
    let day_share = if tuning.physical_twilight {
        smoothstep(-0.105, 0.08, sy)
    } else {
        smoothstep(-0.04, 0.12, sy)
    };
    if day_share <= 0.0 {
        return PhysicalSunEval::default();
    }

    let r0 = crate::atmo_luts::ATMO_RE + crate::atmo_luts::ATMO_H0;
    let beta_m_ext = crate::atmo_luts::mie_extinction(c);
    let t_sun = crate::sky::physical_sun_transmittance(r0, sy.clamp(0.0, 1.0), beta_m_ext);
    let t_ref = crate::sky::physical_sun_transmittance(r0, 0.866, beta_m_ext);
    let luma_sun = luma_rec709(t_sun);
    let luma_ref = luma_rec709(t_ref).max(1e-4);
    let t_ratio = (luma_sun / luma_ref).clamp(0.0, 1.5).powf(0.35);

    let strength = sanitize(tuning.physical_sun_strength, 1.0, 0.0, 2.5);
    let amb_bal = sanitize(tuning.physical_sun_ambient_balance, 0.60, 0.25, 1.0);

    let illuminance_mul = 1.0 + 0.55 * strength * clear_w * t_ratio * day_share;
    let ambient_mul = 1.0 + (amb_bal - 1.0) * day_share * clear_w;

    let display_tint = if physical_pbr {
        Vec3::ONE
    } else {
        let chroma = (t_sun / luma_sun.max(1e-4)).clamp(Vec3::splat(0.30), Vec3::splat(1.75));
        let tint_weight = 0.55 * clear_w * day_share * strength.clamp(0.0, 1.0);
        let blended = Vec3::ONE.lerp(chroma, tint_weight);
        (blended / luma_rec709(blended).max(1e-4)).clamp(Vec3::splat(0.30), Vec3::splat(1.80))
    };

    PhysicalSunEval {
        illuminance_mul,
        ambient_mul,
        display_tint,
        day_share,
    }
}

/// Result of evaluating live physical moonlight optics for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalMoonEval {
    /// Multiplier on nighttime directional moonlight illuminance (`1.0` when disabled).
    pub illuminance_mul: f32,
    /// Multiplier on nighttime ambient brightness (`1.0` when disabled).
    pub ambient_mul: f32,
    /// Atmospheric harvest-moon → cool-silver chromaticity tint applied to both `MoonDisc` and
    /// nighttime directional light (`Vec3::ONE` when disabled).
    pub disc_tint: Vec3,
    /// Lunar sky aureole RGB radiance + `w` effective haze factor (`Vec4::ZERO` when disabled).
    pub sky_atmo: Vec4,
    /// Angular cosine threshold for depth-free star occlusion (`0.0` when disabled).
    pub star_occlusion_cos: f32,
    /// Night participation share (`0` by day, `1` at night).
    pub night_share: f32,
    /// Continuous opposition-surge phase irradiance (`0..=1`).
    pub phase_irradiance: f32,
}

impl Default for PhysicalMoonEval {
    fn default() -> Self {
        Self {
            illuminance_mul: 1.0,
            ambient_mul: 1.0,
            disc_tint: Vec3::ONE,
            sky_atmo: Vec4::ZERO,
            star_occlusion_cos: 0.0,
            night_share: 0.0,
            phase_irradiance: 1.0,
        }
    }
}

/// Evaluate live physical moon irradiance, harvest-moon tinting, sky aureole, ambient balance,
/// and depth-free angular star occlusion.
#[allow(clippy::too_many_arguments)]
pub fn eval_physical_moon(
    tuning: &PhysicalCelestialTuning,
    sun_y: f32,
    moon_vis: f32,
    days_and_hour: f32,
    phase_length: u8,
    has_moon: bool,
    clearness: f32,
) -> PhysicalMoonEval {
    if !tuning.physical_moon || !has_moon {
        return PhysicalMoonEval::default();
    }
    let sy = sanitize(sun_y, 0.0, -1.0, 1.0);
    let moon_y = -sy;
    let c = sanitize(clearness, 1.0, 0.0, 1.0);
    let clear_w = weather_clear_weight(c, tuning.weather_coupling);
    let night_share = smoothstep(0.04, -0.06, sy);
    let m_vis = sanitize(moon_vis, 0.0, 0.0, 1.0);

    let illum = continuous_moon_illumination(days_and_hour, phase_length);
    let phase_irrad = opposition_surge_irradiance(illum);
    let horizon_fade = smoothstep(-0.02, 0.14, moon_y);

    let strength = sanitize(tuning.physical_moon_strength, 1.0, 0.0, 2.5);
    let amb_bal = sanitize(tuning.physical_moon_ambient_balance, 0.75, 0.25, 1.0);
    let glow_scale = sanitize(tuning.physical_moon_sky_glow, 0.65, 0.0, 2.0);

    let illuminance_mul = (phase_irrad * horizon_fade * clear_w * strength).max(0.0);

    // Full-moon nights pull ambient toward `amb_bal` for crisp moonlight shadow contrast;
    // new-moon nights settle onto a slightly dimmer, readable starlight ambient floor.
    let starlight_floor = (0.55 + 0.45 * amb_bal).clamp(0.45, 1.0);
    let lit_factor = (phase_irrad * horizon_fade * clear_w).clamp(0.0, 1.0);
    let night_amb = starlight_floor + (amb_bal - starlight_floor) * lit_factor;
    let ambient_mul = 1.0 + (night_amb - 1.0) * night_share;

    let disc_tint = eval_moon_atmo_tint(moon_y, c);

    // Lunar Rayleigh + Mie aureole radiance (non-zero only while moon is visible & above horizon).
    let glow_strength = (phase_irrad * m_vis * horizon_fade * clear_w * glow_scale).clamp(0.0, 4.0);
    let sky_atmo = if glow_strength > 1e-4 {
        let eff_haze = 1.35 - 0.70 * c;
        (disc_tint * glow_strength).extend(eff_haze)
    } else {
        Vec4::ZERO
    };

    let star_occlusion_cos = if tuning.star_moon_occlusion && m_vis > 0.0 && moon_y >= crate::sky::MOON_HIDDEN_Y {
        moon_occlusion_cos()
    } else {
        0.0
    };

    PhysicalMoonEval {
        illuminance_mul,
        ambient_mul,
        disc_tint,
        sky_atmo,
        star_occlusion_cos,
        night_share,
        phase_irradiance: phase_irrad,
    }
}

/// Lift a directional shadow caster vector (`from`, pointing toward the light in Bevy axes where
/// `+Y` is up) to at least `min_y` while preserving its horizontal azimuth.
pub fn clamp_shadow_elevation(from: Vec3, min_y: f32) -> Vec3 {
    let min_y = min_y.clamp(0.0, 0.99);
    let f = from.normalize_or(Vec3::Y);
    if f.y >= min_y {
        return f;
    }
    let horiz = Vec2::new(f.x, f.z);
    let h_len = horiz.length();
    let target_h = (1.0 - min_y * min_y).max(0.0).sqrt();
    if h_len > 1e-5 {
        let h = horiz * (target_h / h_len);
        Vec3::new(h.x, min_y, h.y)
    } else {
        Vec3::Y
    }
}

/// Choose a safe `up` vector for `Transform::looking_to(-from, up)` that never becomes collinear
/// with `from`.
pub fn safe_light_up(from: Vec3, preferred_axis: Vec3) -> Vec3 {
    let f = from.normalize_or(Vec3::Y);
    let a = preferred_axis.normalize_or(Vec3::Y);
    if f.dot(a).abs() < 0.985 {
        return a;
    }
    if f.dot(Vec3::Z).abs() < 0.985 { Vec3::Z } else { Vec3::X }
}

/// Apply a luminance-neutral RGB tint to a linear `[f32; 3]` colour.
pub fn apply_tint(rgb: [f32; 3], tint: Vec3) -> [f32; 3] {
    [
        (rgb[0] * tint.x).max(0.0),
        (rgb[1] * tint.y).max(0.0),
        (rgb[2] * tint.z).max(0.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_climate() -> Climate {
        Climate {
            sunrise: (5.5, 7.0),
            sunset: (18.5, 20.0),
            moons: 0xC0 | 3, // has moon, 3 days per phase
            ..Climate::default()
        }
    }

    #[test]
    fn defaults_preserve_vanilla_behaviour() {
        let t = PhysicalCelestialTuning::default();
        assert!(!t.physical_sun);
        assert!(!t.physical_moon);
        assert!(t.active_arc().is_none());
        assert_eq!(t.moon_brightness, 1.0);
        assert_eq!(t.star_strength, 1.0);
        assert_eq!(t.star_twinkle_scale, 1.0);

        let sun = eval_physical_sun(&t, 0.5, 1.0, false);
        assert_eq!(sun.illuminance_mul, 1.0);
        assert_eq!(sun.ambient_mul, 1.0);
        assert_eq!(sun.display_tint, Vec3::ONE);

        let moon = eval_physical_moon(&t, -0.5, 1.0, 1.5, 3, true, 1.0);
        assert_eq!(moon.illuminance_mul, 1.0);
        assert_eq!(moon.ambient_mul, 1.0);
        assert_eq!(moon.disc_tint, Vec3::ONE);
        assert_eq!(moon.sky_atmo, Vec4::ZERO);
        assert_eq!(moon.star_occlusion_cos, 0.0);
    }

    #[test]
    fn physical_sun_arc_is_unit_length_orthogonal_to_axis_and_hits_noon_elevation() {
        let c = test_climate();
        for az in [-90.0_f32, 0.0, 45.0, 180.0] {
            let arc = PhysicalSunArc {
                noon_elevation_deg: 54.0,
                azimuth_offset_deg: az,
                seasonal_declination: false,
            };
            let axis = Vec3::from_array(arc.rotation_axis_game(0.0));
            assert!((axis.length() - 1.0).abs() < 1e-5);
            for step in 0..48 {
                let h = step as f32 * 0.5;
                let dir = Vec3::from_array(arc.sun_direction_game(&c, h, 0.0));
                assert!((dir.length() - 1.0).abs() < 1e-5, "unit length at hour {h}");
                assert!(dir.dot(axis).abs() < 1e-5, "orthogonal to pole axis at hour {h}, az {az}");
            }
        }
        // At exact midpoint between sunrise.0 (5.5) and sunset.1 (20.0) -> 12.75h, elevation == 54°, south (-Y).
        let arc = PhysicalSunArc { noon_elevation_deg: 54.0, azimuth_offset_deg: 0.0, seasonal_declination: false };
        let noon = arc.sun_direction_game(&c, 12.75, 0.0);
        let elev_deg = noon[2].asin().to_degrees();
        assert!((elev_deg - 54.0).abs() < 1e-3, "noon elevation {elev_deg}");
        assert!(noon[0].abs() < 1e-4, "noon east component ~0: {}", noon[0]);
        assert!(noon[1] < -0.5, "noon is south (-Y): {}", noon[1]);

        // At sunrise.0 (5.5h) sun is due east (+X, z == 0); at sunset.1 (20.0h) due west (-X, z == 0).
        let rise = arc.sun_direction_game(&c, 5.5, 0.0);
        assert!((rise[0] - 1.0).abs() < 1e-4 && rise[2].abs() < 1e-4);
        let set = arc.sun_direction_game(&c, 20.0, 0.0);
        assert!((set[0] + 1.0).abs() < 1e-4 && set[2].abs() < 1e-4);
    }

    #[test]
    fn seasonal_declination_varies_between_winter_and_summer() {
        let arc = PhysicalSunArc { noon_elevation_deg: 54.0, azimuth_offset_deg: 0.0, seasonal_declination: true };
        // FNV starts Oct 19 (day 292): ~63 days later is winter solstice (~Dec 21), ~245 days later is summer solstice (~Jun 21).
        let oct = arc.effective_noon_elevation_deg(0.0);
        let dec = arc.effective_noon_elevation_deg(63.0);
        let jun = arc.effective_noon_elevation_deg(245.0);
        assert!(dec < oct, "winter ({dec}) should be lower than Oct ({oct})");
        assert!(jun > oct + 25.0, "summer ({jun}) should be much higher than Oct ({oct})");
        assert!(dec >= 18.0 && jun <= 82.0);
    }

    #[test]
    fn continuous_moon_phase_matches_full_quarter_new_and_opposition_surge() {
        // Phase length 3 -> phase 0 (full) midpoint at day 1.5, phase 2 (half) at 7.5, phase 4 (new) at 13.5.
        let full = continuous_moon_illumination(1.5, 3);
        let quarter = continuous_moon_illumination(7.5, 3);
        let new = continuous_moon_illumination(13.5, 3);
        assert!((full - 1.0).abs() < 1e-5, "full={full}");
        assert!((quarter - 0.5).abs() < 1e-5, "quarter={quarter}");
        assert!(new < 1e-5, "new={new}");

        // Opposition surge: quarter moon irradiance < 0.30 (realistically dimmer than linear 0.5).
        let q_irrad = opposition_surge_irradiance(quarter);
        assert!(q_irrad > 0.25 && q_irrad < 0.30, "quarter opposition surge={q_irrad}");
        assert_eq!(opposition_surge_irradiance(0.0), 0.0);
        assert_eq!(opposition_surge_irradiance(1.0), 1.0);
    }

    #[test]
    fn harvest_moon_reddens_near_horizon_and_turns_cool_silver_overhead() {
        let low = eval_moon_atmo_tint(0.02, 0.8);
        let high = eval_moon_atmo_tint(0.75, 0.8);
        assert!(low.x > low.z * 1.15, "horizon moon should be warm amber-red: {low}");
        assert!(high.z > high.x, "overhead moon should be cool silver-blue: {high}");
        assert!((luma_rec709(low) - 1.0).abs() < 0.05);
        assert!((luma_rec709(high) - 1.0).abs() < 0.05);
    }

    #[test]
    fn physical_sun_boosts_clear_day_and_softens_under_overcast_and_pbr_no_double_tint() {
        let t = PhysicalCelestialTuning { physical_sun: true, ..Default::default() };
        let clear_display = eval_physical_sun(&t, 0.08, 1.0, false);
        let clear_pbr = eval_physical_sun(&t, 0.08, 1.0, true);
        let rainy = eval_physical_sun(&t, 0.08, 0.20, false);

        assert!(clear_display.illuminance_mul > 1.2, "boost on clear day");
        assert!(clear_display.ambient_mul < 0.75, "deeper valley ambient contrast on clear day");
        assert!(clear_display.display_tint.x > clear_display.display_tint.z, "golden-hour warmth in Display mode");
        assert_eq!(clear_pbr.display_tint, Vec3::ONE, "no double reddening in Physical PBR");
        assert!(rainy.illuminance_mul < clear_display.illuminance_mul, "weather coupling softens overcast boost");
        assert!(rainy.ambient_mul > clear_display.ambient_mul, "weather coupling lifts overcast ambient");
    }

    #[test]
    fn physical_moon_fades_new_moon_and_activates_aureole_and_star_occlusion_on_full_moon() {
        let t = PhysicalCelestialTuning { physical_moon: true, ..Default::default() };
        let full = eval_physical_moon(&t, -0.5, 1.0, 1.5, 3, true, 1.0);
        let new = eval_physical_moon(&t, -0.5, 1.0, 13.5, 3, true, 1.0);
        let day = eval_physical_moon(&t, 0.5, 0.0, 1.5, 3, true, 1.0);

        assert!(full.illuminance_mul > 0.9, "full moon strong: {}", full.illuminance_mul);
        assert!(new.illuminance_mul < 1e-4, "new moon fades directional light & shadows: {}", new.illuminance_mul);
        assert!(full.sky_atmo.w > 0.0 && full.sky_atmo.truncate().length() > 0.1, "full moon sky aureole");
        assert_eq!(new.sky_atmo, Vec4::ZERO, "no sky aureole on new moon");
        assert!(full.star_occlusion_cos > 0.999 && full.star_occlusion_cos < 1.0, "angular star occlusion cos={}", full.star_occlusion_cos);
        assert_eq!(day.star_occlusion_cos, 0.0, "no star occlusion by day");
    }

    #[test]
    fn shadow_elevation_clamp_preserves_azimuth_and_lifts_grazing_rays() {
        let grazing = Vec3::new(0.999, 0.01, -0.04).normalize();
        let lifted = clamp_shadow_elevation(grazing, MIN_SUN_SHADOW_SIN_EL);
        assert!((lifted.length() - 1.0).abs() < 1e-5);
        assert!((lifted.y - MIN_SUN_SHADOW_SIN_EL).abs() < 1e-5);
        assert!(lifted.x > 0.0 && lifted.z < 0.0, "azimuth preserved");

        let high = Vec3::new(0.3, 0.8, 0.5).normalize();
        assert!((clamp_shadow_elevation(high, MIN_SUN_SHADOW_SIN_EL) - high).length() < 1e-5);
    }
}
