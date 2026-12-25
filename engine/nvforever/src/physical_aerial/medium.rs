//! The air's one description under Physical lighting (#6469 slice 1a) [design]: every input of
//! the physical aerial perspective table (physical_aerial_lut.wesl) and the terms the archetype
//! clouds add to the air on their own (the far clouds' haze, the sunbeams below the deck and the
//! mirror's far haze; cloud_archetype_march.wesl, medium_trace.wesl), filled once a frame in one
//! place ([`PhysicalAir::from_sky`]) and handed to the GPU in [`super::PhysicalAerialUniform`].
//!
//! This slice moves the inputs only: every value is the one each reader took before, so the
//! picture does not change. A later slice makes the land's and the clouds' values one. One
//! term changes the table's picture: [`PhysicalAir::low_air_along_ray`], the far air floor
//! gathered along a rising ray (docs/design/graphics-enhanced.md, Physical lighting's fog). Nothing
//! here exists under Display lighting: the plugin installs the writer only under Physical
//! lighting (physical_aerial.rs `PhysicalAerialPlugin::build`).

use super::{effective_km_per_unit, mist_params, PhysicalAerialUniform, AERIAL_MAX_DISTANCE};
use crate::atmo_luts::{ATMO_H0, MIE_CLEAR, MIE_HAZY};
use crate::sky::SkyState;
use bevy::prelude::*;
use fnv_world::sky::smoothstep;

/// Mie extinction over Mie scattering in the aerial table (a single-scattering albedo of about
/// 0.9), as physical_aerial_lut.wesl held it [design].
pub(crate) const MIE_EXTINCTION_PER_SCATTERING: f32 = 1.11;
/// The sunbeams below the cloud deck (cloud_archetype_march.wesl, the end of
/// `nvf_trace_archetype_clouds`): the air's extinction per game unit at the eye's height, look
/// choices fitted by picture [design].
pub(crate) const BEAM_SIGMA_PER_UNIT: f32 = 1.15e-6;
/// The beams' air thins with height above the eye over this many game units [design].
pub(crate) const BEAM_SCALE_HEIGHT: f32 = 28_000.0;
/// The beams' Henyey-Greenstein asymmetry toward the sun [design].
pub(crate) const BEAM_G: f32 = 0.72;
/// The beams' phase is held at most at this value (isotropic 1) [design].
pub(crate) const BEAM_PHASE_CAP: f32 = 9.0;
/// The beams' optical depth is held at most at this value [design].
pub(crate) const BEAM_TAU_CAP: f32 = 0.14;

/// How much the air hides along a ray: the weather's fog curve as the camera's `DistanceFog`
/// holds it (near, far and power in game units, `strength` the fog colour's alpha), each held as
/// the aerial table reads it (far at least near + 1, power at least 0.01, strength 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FogLaw {
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) power: f32,
    pub(crate) strength: f32,
}

/// The terms the archetype clouds add to the air on their own [design, #6469]. In slice 1a they
/// hold the values the march held as literals and the colour the cloud uniform already carried.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloudAir {
    /// The colour far clouds fade toward (LAB farhaze) and the mirror's far clouds blend into:
    /// cloud_archetypes.rs [`crate::cloud_archetypes::archetype_sky_horizon`], before a preset's
    /// grade (the march grades it).
    pub(crate) haze_rgb: Vec3,
    pub(crate) beam_sigma_per_unit: f32,
    pub(crate) beam_scale_height: f32,
    pub(crate) beam_g: f32,
    pub(crate) beam_phase_cap: f32,
    pub(crate) beam_tau_cap: f32,
    /// The beams' light; `None`: the clouds' own sun colour (`vc_arch.sun_color`), as before.
    pub(crate) beam_sun: Option<Vec3>,
}

impl CloudAir {
    /// The clouds' air as the march held it before slice 1a, with `haze_rgb` the clouds'
    /// horizon colour.
    pub(crate) fn today(haze_rgb: Vec3) -> Self {
        Self {
            haze_rgb,
            beam_sigma_per_unit: BEAM_SIGMA_PER_UNIT,
            beam_scale_height: BEAM_SCALE_HEIGHT,
            beam_g: BEAM_G,
            beam_phase_cap: BEAM_PHASE_CAP,
            beam_tau_cap: BEAM_TAU_CAP,
            beam_sun: None,
        }
    }
}

/// The air under Physical lighting for one frame of the main view [design, #6469].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PhysicalAir {
    /// Unit direction toward the sun (Bevy axes).
    pub(crate) sun_dir: Vec3,
    pub(crate) law: FogLaw,
    /// The physical sky's clearness (sky.rs `physical_sky_clearness`, 0.05..1).
    pub(crate) clearness: f32,
    /// How much of the physical table is kept over the weather's curve (0..1).
    pub(crate) phys_weight: f32,
    /// Kilometres of air per game unit ([`effective_km_per_unit`]).
    pub(crate) km_per_unit: f32,
    /// Mie scattering and extinction at the ground, per km.
    pub(crate) mie_scattering_km: f32,
    pub(crate) mie_extinction_km: f32,
    /// The table's Cornette-Shanks asymmetry.
    pub(crate) g: f32,
    /// The share of the direct sun the table's single scattering takes (overcast and rain
    /// diffuse it).
    pub(crate) direct_sun: f32,
    /// x overcast, y rain (0..1), z the mist's extinction per km, w its scale height in km
    /// ([`mist_params`], faded across a drawn weather fade).
    pub(crate) mist: Vec4,
    /// The land's haze colour: the weather's fog colour blended toward the physical horizon by
    /// `phys_weight` (sky.rs `physical_horizon_color`), linear light.
    pub(crate) haze_rgb: Vec3,
    /// A visual preset's sky brightness and saturation (1, 1 unchanged).
    pub(crate) preset: Vec2,
    /// The twilight gate's lower edge for the half of the day (sky.rs
    /// `SkyState::twilight_gate_low`, #8403): the sun height below which the table's lean
    /// toward the horizon colour is 0. Not a preset term; the uniform carries it in `preset.z`.
    pub(crate) twilight_gate_low: f32,
    pub(crate) clouds: CloudAir,
    /// The table's far air floor gathers the low air along a rising ray (true, the look) or
    /// takes the end's height alone (false, the floor before it: [`low_air_along_ray`], a
    /// developer aid's comparison) [design].
    pub(crate) low_air_along_ray: bool,
}

/// The aid's value (`NVF_PLAY_DEBUG_LOW_AIR`, spaces trimmed, read as a number): exactly 0 (`0`,
/// `0.0`) `Some(false)`, the old far air floor by the end's height alone; 1 (and unset)
/// `Some(true)`, the low air gathered along the ray; anything else `None`, not understood (the
/// look stays on and the caller warns).
pub(crate) fn parse_low_air(text: Option<&str>) -> Option<bool> {
    let Some(text) = text else { return Some(true) };
    match text.trim().parse::<f32>() {
        Ok(0.0) => Some(false),
        Ok(1.0) => Some(true),
        _ => None,
    }
}

/// Whether the far air floor gathers the low air along a rising ray this run: always in a build
/// without developer aids; `NVF_PLAY_DEBUG_LOW_AIR=0` turns it off in one that has them, for
/// before/after stills on one executable (read once; logged when off, warned when the value is
/// not 0 or 1).
pub(crate) fn low_air_along_ray() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let text = crate::dev_aids::var("NVF_PLAY_DEBUG_LOW_AIR");
        let on = parse_low_air(text.as_deref()).unwrap_or_else(|| {
            warn!(
                "NVF_PLAY_DEBUG_LOW_AIR={:?}: only 0 (the old far air floor) and 1 (the default) are understood; the low air along the ray stays on",
                text.as_deref().unwrap_or_default()
            );
            true
        });
        if !on {
            info!("air medium: the far air floor by the end's height alone, as before the low air along the ray (NVF_PLAY_DEBUG_LOW_AIR=0)");
        }
        on
    })
}

/// The fewest wall-clock seconds between two of the air's log lines.
pub(crate) const AIR_LINE_MIN_SECS: f64 = 2.0;

/// The air's log lines ([`PhysicalAir::log_line`]) over the frames: what was written last, and
/// since when the line the air would print has stayed the same.
#[derive(Default)]
pub(crate) struct AirLog {
    /// The last line written: the air, when (wall-clock seconds) and its text.
    last: Option<(PhysicalAir, f64, String)>,
    /// The line the air printed on the previous frame, and since when it has printed it.
    still: Option<(String, f64)>,
}

impl AirLog {
    /// The line to write for this frame's `air` at `secs` (wall-clock seconds), if one is due:
    /// the first description; a real change ([`PhysicalAir::line_due`]); or the settled air,
    /// once its line has stayed the same for [`AIR_LINE_MIN_SECS`] and [`AIR_LINE_MIN_SECS`]
    /// after the last line, when it differs from the last line written (so a tail under the
    /// thresholds still ends the log on the values shown, and an air that stays put logs
    /// nothing more).
    pub(crate) fn note(&mut self, air: &PhysicalAir, secs: f64) -> Option<String> {
        let line = air.log_line();
        let still_since = match &self.still {
            Some((prev, since)) if *prev == line => *since,
            _ => secs,
        };
        self.still = Some((line.clone(), still_since));
        let due = match &self.last {
            None => true,
            Some((last, at, text)) => {
                air.line_due(Some(&(*last, *at)), secs)
                    || (secs - at >= AIR_LINE_MIN_SECS && secs - still_since >= AIR_LINE_MIN_SECS && *text != line)
            }
        };
        if !due {
            return None;
        }
        self.last = Some((*air, secs, line.clone()));
        Some(line)
    }
}

/// WGSL's `mix` as its specification writes it, `a * (1 - t) + b * t`.
fn wgsl_mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// Mie scattering per km at the ground by clearness: atmo_luts.rs [`MIE_HAZY`] at 0,
/// [`MIE_CLEAR`] at 1, in the arithmetic physical_aerial_lut.wesl used (a WGSL `mix`).
pub(crate) fn mie_scattering_km(clearness: f32) -> f32 {
    wgsl_mix(MIE_HAZY, MIE_CLEAR, clearness.clamp(0.0, 1.0))
}

/// A visual preset's sky brightness and saturation for the time of day outdoors, as sky.rs
/// `update_sky` takes them for the fog colour; `(1, 1)` without presets.
pub(crate) fn sky_preset(presets: Option<&crate::tone_presets::TonePresets>, in_studio: bool, sky: &SkyState) -> Vec2 {
    presets.map_or(Vec2::ONE, |t| {
        let v = t.effective_values(in_studio);
        let sun_elev = sky.sun_elevation();
        Vec2::new(v.lighting.resolve(false, sun_elev).sky, v.atmosphere.resolve(false, sun_elev).sky_saturation)
    })
}

impl PhysicalAir {
    /// The air from the sky, the camera's fog (`extinction`: Bevy's atmospheric falloff, x near,
    /// y far, z power; `fog_alpha` its colour's alpha), the clouds' mean cover (0..1) and the
    /// preset's sky terms ([`sky_preset`]).
    pub(crate) fn from_sky(sky: &SkyState, extinction: Vec3, fog_alpha: f32, mean_cover: f32, preset: Vec2) -> Self {
        let clearness = sky.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
        let near = extinction.x;
        let far = extinction.y.max(near + 1.0);
        let law = FogLaw { near, far, power: extinction.z.max(0.01), strength: fog_alpha.clamp(0.0, 1.0) };
        let mist_cur = mist_params(clearness, mean_cover, sky.weather.classification, sky.weather.rainy, sky.weather.precipitation_model.is_some());
        let mist = if let Some(prev) = sky.look.prev.as_ref().filter(|_| sky.look.fade < 1.0) {
            let mist_prev = mist_params(clearness, mean_cover, prev.classification, prev.rainy, prev.precipitation_model.is_some());
            mist_prev.lerp(mist_cur, sky.look.fade.clamp(0.0, 1.0))
        } else {
            mist_cur
        };
        // The table's Mie terms, as physical_aerial_lut.wesl computed them from the clearness
        // and the mist's overcast and rain (each held to 0..1 there as here).
        let c = clearness.clamp(0.0, 1.0);
        let overcast = mist.x.clamp(0.0, 1.0);
        let rain = mist.y.clamp(0.0, 1.0);
        let mie_scattering_km = mie_scattering_km(clearness);
        // The twilight gate's lower edge, which the LUT shader takes as a value (#8403).
        let gate_low = sky.twilight_gate_low();
        Self {
            sun_dir,
            law,
            clearness,
            phys_weight,
            km_per_unit: effective_km_per_unit(far),
            mie_scattering_km,
            mie_extinction_km: mie_scattering_km * MIE_EXTINCTION_PER_SCATTERING,
            g: wgsl_mix(crate::atmo_luts::mie_g(c), 0.35, overcast),
            direct_sun: 1.0 - 0.70 * (overcast + 0.5 * rain).clamp(0.0, 1.0),
            mist,
            haze_rgb: Vec3::from_array(sky.physical_horizon_color()),
            preset,
            twilight_gate_low: gate_low,
            clouds: CloudAir::today(crate::cloud_archetypes::archetype_sky_horizon(sky)),
            low_air_along_ray: low_air_along_ray(),
        }
    }

    /// The log's line: `air medium: haze land (r, g, b) clouds (r, g, b), Mie <s>/<e> per km g
    /// <g>, km per unit <k>, mist <overcast>/<rain>/<extinction per km>/<scale height km>`. Both
    /// haze colours on purpose: the slice that makes them one is judged from them.
    pub(crate) fn log_line(&self) -> String {
        let (l, c, m) = (self.haze_rgb, self.clouds.haze_rgb, self.mist);
        format!(
            "air medium: haze land ({:.4}, {:.4}, {:.4}) clouds ({:.4}, {:.4}, {:.4}), Mie {:.5}/{:.5} per km g {:.3}, km per unit {:.4e}, mist {:.2}/{:.2}/{:.4}/{:.2}",
            l.x, l.y, l.z, c.x, c.y, c.z, self.mie_scattering_km, self.mie_extinction_km, self.g, self.km_per_unit, m.x, m.y, m.z, m.w
        )
    }

    /// Whether a term of the log's line has really changed since `last`: the 0..1 terms (the
    /// overcast, the rain, the table's g) by more than 0.05, as the cloud amount's line steps
    /// (cloud_archetypes.rs `LoggedTerms::due`); the others by more than 10 % of the larger
    /// value, held at least at a floor (0.05 for a haze channel, 0.005 per km for the Mie
    /// scattering, 0.01 per km for the mist, the clear-air scale for km per unit), so a
    /// colour near black or a mist near none does not log.
    pub(crate) fn moved_from(&self, last: &Self) -> bool {
        let (a, b) = (self, last);
        let absolute = [(a.mist.x, b.mist.x), (a.mist.y, b.mist.y), (a.g, b.g)];
        let relative = [
            (a.haze_rgb.x, b.haze_rgb.x, 0.05),
            (a.haze_rgb.y, b.haze_rgb.y, 0.05),
            (a.haze_rgb.z, b.haze_rgb.z, 0.05),
            (a.clouds.haze_rgb.x, b.clouds.haze_rgb.x, 0.05),
            (a.clouds.haze_rgb.y, b.clouds.haze_rgb.y, 0.05),
            (a.clouds.haze_rgb.z, b.clouds.haze_rgb.z, 0.05),
            (a.mie_scattering_km, b.mie_scattering_km, 0.005),
            (a.km_per_unit, b.km_per_unit, super::AERIAL_KM_PER_UNIT),
            (a.mist.z, b.mist.z, 0.01),
        ];
        absolute.iter().any(|&(x, y)| (x - y).abs() > 0.05)
            || relative.iter().any(|&(x, y, floor)| (x - y).abs() > 0.10 * x.abs().max(y.abs()).max(floor))
    }

    /// Whether the log's line is due at `secs` (wall-clock seconds): always for the first
    /// description; after that only on a real change ([`Self::moved_from`] the last line's) and
    /// no sooner than [`AIR_LINE_MIN_SECS`] after the last line.
    pub(crate) fn line_due(&self, last: Option<&(Self, f64)>, secs: f64) -> bool {
        last.is_none_or(|(air, at)| secs - at >= AIR_LINE_MIN_SECS && self.moved_from(air))
    }

    /// The aerial uniform for the main view's matrices.
    pub(crate) fn uniform(&self, world_from_clip: Mat4, unjittered_clip_from_world: Mat4) -> PhysicalAerialUniform {
        PhysicalAerialUniform {
            world_from_clip,
            unjittered_clip_from_world,
            sun_dir: self.sun_dir.extend(self.clearness),
            params: Vec4::new(AERIAL_MAX_DISTANCE, self.km_per_unit, self.phys_weight, self.law.strength),
            weather_fog: self.haze_rgb.extend(self.law.near),
            weather_range: Vec4::new(self.law.far, self.law.power, ATMO_H0, 1.0),
            mist: self.mist,
            preset: Vec4::new(self.preset.x, self.preset.y, self.twilight_gate_low, 0.0),
            air_haze: self.clouds.haze_rgb.extend(self.clouds.beam_g),
            air_mie: Vec4::new(self.mie_scattering_km, self.mie_extinction_km, self.g, self.direct_sun),
            air_beam: Vec4::new(
                self.clouds.beam_sigma_per_unit,
                self.clouds.beam_scale_height,
                self.clouds.beam_tau_cap,
                self.clouds.beam_phase_cap,
            ),
            air_sun: self.clouds.beam_sun.map_or(Vec4::ZERO, |s| s.extend(1.0)),
            air_floor: if self.low_air_along_ray { Vec4::X } else { Vec4::ZERO },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_world::sky::{Climate, Weather, COLOR_TYPES};

    /// update_physical_aerial's body before slice 1a (physical_aerial.rs, lines 251-299 at
    /// the slice's base, with main's #8403 change: the twilight gate's lower edge in
    /// `preset.z`), kept to prove the description packs the same uniform. The matrices are left
    /// out (the caller computes them as before) and the preset's sky terms are given.
    fn old_uniform(sky: &SkyState, extinction: Vec3, alpha: f32, mean_cover: f32, preset_terms: Vec2) -> PhysicalAerialUniform {
        let clearness = sky.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
        let fog_near = extinction.x;
        let fog_far = extinction.y.max(fog_near + 1.0);
        let fog_power = extinction.z.max(0.01);
        let fog_alpha = alpha.clamp(0.0, 1.0);
        let weather_fog_rgb = Vec3::from_array(sky.physical_horizon_color());
        let mist_cur = mist_params(clearness, mean_cover, sky.weather.classification, sky.weather.rainy, sky.weather.precipitation_model.is_some());
        let mist = if let Some(prev) = sky.look.prev.as_ref().filter(|_| sky.look.fade < 1.0) {
            let mist_prev = mist_params(clearness, mean_cover, prev.classification, prev.rainy, prev.precipitation_model.is_some());
            mist_prev.lerp(mist_cur, sky.look.fade.clamp(0.0, 1.0))
        } else {
            mist_cur
        };
        // z: the twilight gate's lower edge, which the LUT shader takes as a value (#8403).
        let gate_low = sky.twilight_gate_low();
        let preset = Vec4::new(preset_terms.x, preset_terms.y, gate_low, 0.0);
        PhysicalAerialUniform {
            world_from_clip: Mat4::IDENTITY,
            unjittered_clip_from_world: Mat4::IDENTITY,
            sun_dir: sun_dir.extend(clearness),
            params: Vec4::new(AERIAL_MAX_DISTANCE, effective_km_per_unit(fog_far), phys_weight, fog_alpha),
            weather_fog: weather_fog_rgb.extend(fog_near),
            weather_range: Vec4::new(fog_far, fog_power, ATMO_H0, 1.0),
            mist,
            preset,
            ..Default::default()
        }
    }

    /// The clouds' horizon colour as update_cloud_archetype_uniform computed it inline before
    /// slice 1a (cloud_archetypes.rs).
    fn old_archetype_horizon(sky: &SkyState) -> Vec3 {
        let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
        let daylight = sky.physical_cloud_light();
        let sky_scale = sky.sky_scale();
        let moon_phase_w = if sky.climate.has_moon() {
            let lit = crate::night_sky::lit_share(sky.moon_phase());
            ((0.18 + 0.82 * lit) * sky.moon_brightness_multiplier()).clamp(0.0, 2.0)
        } else {
            0.12
        };
        let across_horizon = Vec3::from_array(daylight.horizon) * sky_scale;
        let low_glow = smoothstep(0.28, -0.01, sun_dir.y) * smoothstep(-0.10, -0.04, sun_dir.y);
        let sun_horiz_dir = (Vec3::new(sun_dir.x, 0.0, sun_dir.z).normalize_or(Vec3::X) * 0.995 + Vec3::Y * 0.095).normalize();
        let sunward_horizon = Vec3::from_array(sky.physical_dome(sky.color(fnv_world::sky::ColorType::Horizon), sun_horiz_dir)) * sky_scale;
        let sky_horizon_raw = across_horizon.lerp(sunward_horizon, 0.70 * low_glow);
        let night_moon_w = smoothstep(-0.085, -0.14, sun_dir.y);
        let lunar_sky = Vec3::from_array(daylight.sun) * (0.15 * moon_phase_w * night_moon_w);
        sky_horizon_raw + lunar_sky * 1.15
    }

    /// The fields the uniform had before slice 1a, as bits.
    fn old_fields(u: &PhysicalAerialUniform) -> Vec<u32> {
        [u.sun_dir, u.params, u.weather_fog, u.weather_range, u.mist, u.preset].iter().flat_map(|v| v.to_array()).map(f32::to_bits).collect()
    }

    fn bits(v: Vec3) -> [u32; 3] {
        v.to_array().map(f32::to_bits)
    }

    /// A weather with the day colours of a Mojave sky (blue overhead) or a grey one.
    fn weather(form_id: u32, classification: u8, rainy: bool, grey: bool, fog: [f32; 6]) -> Weather {
        let upper = if grey { [120, 121, 126] } else { [60, 110, 200] };
        let by_type: [[u8; 3]; COLOR_TYPES] = [
            upper,
            [175, 163, 184],
            [0, 0, 0],
            [90, 85, 80],
            [255, 240, 210],
            [255, 230, 180],
            [255, 255, 255],
            [94, 112, 174],
            [219, 192, 174],
            [128, 128, 128],
        ];
        Weather {
            form_id,
            classification,
            rainy,
            precipitation_model: rainy.then(|| "rain.nif".to_string()),
            fog,
            colors: by_type.iter().map(|c| vec![*c; 6]).collect(),
            ..Default::default()
        }
    }

    fn sky(hour: f32, weather: Weather) -> SkyState {
        let mut sky = SkyState::default();
        sky.climate = Climate { sunrise: (5.5, 7.0), sunset: (18.5, 20.5), moons: 1, ..Default::default() };
        sky.hour = hour;
        sky.weather = weather;
        sky
    }

    /// The table of slice 1a: the uniform packed from the description is the old body's, bit
    /// for bit, in clear, overcast, rainy and night skies, at twilight, in a drawn weather fade,
    /// under a graded preset and with the fog's strength cleared; the clouds' haze colour is the
    /// one the cloud uniform carried; the clouds' constants are the march's old literals.
    #[test]
    fn the_air_packs_the_uniform_the_old_body_wrote() {
        let clear = weather(1, 1, false, false, [-10.0, 200_000.0, -10.0, 150_000.0, 0.6, 0.6]);
        let overcast = weather(2, 2, false, true, [1_000.0, 55_000.0, 800.0, 40_000.0, 0.55, 0.55]);
        let rain = weather(3, 4, true, true, [500.0, 20_000.0, 500.0, 18_000.0, 1.0, 1.0]);
        let mut fade = sky(15.0, overcast.clone());
        fade.look.prev = Some(clear.clone());
        fade.look.fade = 0.5;
        let cases: Vec<(&str, SkyState, Vec3, f32, f32, Vec2)> = vec![
            ("clear noon", sky(12.0, clear.clone()), Vec3::new(-10.0, 200_000.0, 0.6), 1.0, 0.29, Vec2::ONE),
            ("overcast deck", sky(14.0, overcast.clone()), Vec3::new(1_000.0, 55_000.0, 0.55), 1.0, 0.88, Vec2::ONE),
            ("rain", sky(10.0, rain), Vec3::new(500.0, 20_000.0, 1.0), 1.0, 0.92, Vec2::ONE),
            ("twilight 19:57", sky(19.95, clear.clone()), Vec3::new(-10.0, 180_000.0, 0.6), 1.0, 0.29, Vec2::ONE),
            ("night", sky(1.0, clear.clone()), Vec3::new(-10.0, 150_000.0, 0.6), 1.0, 0.29, Vec2::ONE),
            ("look fade 0.5", fade, Vec3::new(500.0, 120_000.0, 0.58), 1.0, 0.6, Vec2::ONE),
            ("graded preset", sky(17.5, clear.clone()), Vec3::new(-10.0, 200_000.0, 0.6), 1.0, 0.29, Vec2::new(1.7, 1.32)),
            ("fog strength cleared", sky(12.0, overcast), Vec3::new(1_000.0, 900.0, 0.0), 0.0, 0.88, Vec2::ONE),
        ];
        let mut gate_edges = Vec::new();
        for (name, sky, ext, alpha, cover, preset) in cases {
            let air = PhysicalAir::from_sky(&sky, ext, alpha, cover, preset);
            let new = air.uniform(Mat4::IDENTITY, Mat4::IDENTITY);
            let old = old_uniform(&sky, ext, alpha, cover, preset);
            gate_edges.push(new.preset.z);
            assert_eq!(old_fields(&new), old_fields(&old), "{name}: {new:?} against {old:?}");
            assert_eq!(bits(air.clouds.haze_rgb), bits(old_archetype_horizon(&sky)), "{name}: the clouds' haze");
            assert_eq!(air.clouds, CloudAir::today(air.clouds.haze_rgb), "{name}");
            // The appended fields carry the description as the shaders read them.
            assert_eq!(new.air_haze, air.clouds.haze_rgb.extend(BEAM_G), "{name}");
            assert_eq!(new.air_mie, Vec4::new(air.mie_scattering_km, air.mie_extinction_km, air.g, air.direct_sun), "{name}");
            assert_eq!(new.air_beam, Vec4::new(BEAM_SIGMA_PER_UNIT, BEAM_SCALE_HEIGHT, BEAM_TAU_CAP, BEAM_PHASE_CAP), "{name}");
            assert_eq!(new.air_sun, Vec4::ZERO, "{name}: the clouds' own sun colour");
            // The far air floor's switch (`air_floor`, #6469): the description takes this run's
            // (`low_air_along_ray`, on unless a developer aid turns it off). In either position
            // every field before it is bitwise the same, so with it off the uniform is the old
            // body's and slice 1a's, bit for bit; only `air_floor.x` tells them apart.
            assert_eq!(air.low_air_along_ray, low_air_along_ray(), "{name}: the run's switch");
            let fields_1a = |u: &PhysicalAerialUniform| -> Vec<u32> {
                [u.sun_dir, u.params, u.weather_fog, u.weather_range, u.mist, u.preset, u.air_haze, u.air_mie, u.air_beam, u.air_sun]
                    .iter()
                    .flat_map(|v| v.to_array())
                    .map(f32::to_bits)
                    .collect()
            };
            for on in [true, false] {
                let switched = PhysicalAir { low_air_along_ray: on, ..air };
                let u = switched.uniform(Mat4::IDENTITY, Mat4::IDENTITY);
                assert_eq!(old_fields(&u), old_fields(&old), "{name}, low air {on}: the old body's fields");
                assert_eq!(fields_1a(&u), fields_1a(&new), "{name}, low air {on}: slice 1a's fields");
                assert_eq!(u.air_floor, if on { Vec4::new(1.0, 0.0, 0.0, 0.0) } else { Vec4::ZERO }, "{name}, low air {on}");
                assert_eq!(u.air_floor.x.to_bits(), if on { 1.0f32.to_bits() } else { 0 }, "{name}, low air {on}: off is +0.0");
            }
        }
        // The twilight gate's edge (#8403) is carried, not zeroed: the cases hold both halves of
        // the day's.
        for edge in [crate::atmo_luts::TWILIGHT_GATE[0], crate::atmo_luts::TWILIGHT_GATE_LOW_DAWN] {
            assert!(gate_edges.contains(&edge), "the gate's edge {edge} in {gate_edges:?}");
        }
        let today = CloudAir::today(Vec3::ONE);
        assert_eq!(
            (today.beam_sigma_per_unit, today.beam_scale_height, today.beam_g, today.beam_phase_cap, today.beam_tau_cap, today.beam_sun),
            (1.15e-6, 28_000.0, 0.72, 9.0, 0.14, None),
            "the march's old literals"
        );
    }

    /// The comparison switch (`NVF_PLAY_DEBUG_LOW_AIR`): only a value of exactly 0 turns the low
    /// air along the ray off; 1 and unset (and every build without developer aids, where the aid
    /// reads as unset) keep the look on; any other value is not understood (on, with a warning).
    /// It is read through the developer aids alone.
    #[test]
    fn the_low_air_switch_is_on_unless_the_aid_says_0() {
        assert_eq!(parse_low_air(None), Some(true), "unset: on");
        for off in ["0", " 0 ", "0\n", "0.0", "00", "-0"] {
            assert_eq!(parse_low_air(Some(off)), Some(false), "{off:?}: exactly zero, off");
        }
        for on in ["1", " 1 ", "1.0"] {
            assert_eq!(parse_low_air(Some(on)), Some(true), "{on:?}: on");
        }
        // A depth (as a trial's variable of this name took), a word or nothing is not understood:
        // the look stays on with a warning.
        for unknown in ["", "off", "yes", "2.5", "0.5", "1.75", "3", "NaN"] {
            assert_eq!(parse_low_air(Some(unknown)), None, "{unknown:?}: not understood");
        }
        let src = include_str!("medium.rs").replace('\r', "");
        let read = ["crate::dev_aids::var(\"NVF_PLAY_DEBUG_", "LOW_AIR\")"].concat();
        assert_eq!(src.matches(&read).count(), 1, "read once, through the developer aids");
    }

    /// The log's line names both haze colours and the Mie terms. It is written when the air is
    /// first described, then only on a real change (0.05 on a 0..1 term, 10 % above a floor on
    /// the others) and no sooner than 2 s after the last line: rain rising over a weather fade
    /// gives a line a 0.05 step at most, not one a frame.
    #[test]
    fn the_air_is_logged_on_a_real_change_at_most_every_two_seconds() {
        let s = sky(17.5, weather(1, 1, false, false, [-10.0, 200_000.0, -10.0, 150_000.0, 0.6, 0.6]));
        let air = PhysicalAir::from_sky(&s, Vec3::new(-10.0, 200_000.0, 0.6), 1.0, 0.29, Vec2::ONE);
        let line = air.log_line();
        assert!(line.starts_with("air medium: haze land ("), "{line}");
        for part in [") clouds (", "), Mie ", " per km g ", ", km per unit ", ", mist "] {
            assert!(line.contains(part), "{line}: {part}");
        }
        assert!(air.line_due(None, 0.0), "the first description");
        assert!(!air.moved_from(&air));
        // The 0..1 terms by an absolute 0.05.
        let mut rain = air;
        rain.mist.y += 0.04;
        assert!(!rain.moved_from(&air), "rain up 0.04: no line");
        rain.mist.y += 0.02;
        assert!(rain.moved_from(&air), "rain up 0.06: a line");
        // The colours by 10 % of the larger value, at least 0.05.
        let mut bright = air;
        bright.clouds.haze_rgb = Vec3::splat(0.8);
        let mut brighter = bright;
        brighter.clouds.haze_rgb *= 1.08;
        assert!(!brighter.moved_from(&bright), "8 %: no line");
        brighter.clouds.haze_rgb *= 1.05;
        assert!(brighter.moved_from(&bright), "13 %: a line");
        let mut dark = air;
        dark.haze_rgb = Vec3::splat(0.002);
        let mut darker = dark;
        darker.haze_rgb = Vec3::splat(0.004);
        assert!(!darker.moved_from(&dark), "a doubling near black is under the floor");
        let mut mie = air;
        mie.mie_scattering_km *= 1.5;
        assert!(mie.moved_from(&air), "Mie up half");
        // At most one line every 2 s of wall time, however fast the air moves.
        let last = (air, 10.0);
        assert!(!rain.line_due(Some(&last), 11.9), "a real change 1.9 s after the last line waits");
        assert!(rain.line_due(Some(&last), 12.0));
        assert!(!air.line_due(Some(&last), 60.0), "no change: no line");
        // A rain fade from 0 to 1 over 30 s of frames at 60 fps logs a line every 0.05 step at
        // most: about 20, not 1,800.
        let (mut logged, mut lines) = ((air, 0.0), 0);
        for frame in 0..=1800u32 {
            let secs = f64::from(frame) / 60.0;
            let mut now = air;
            now.mist.y = frame as f32 / 1800.0;
            if now.line_due(Some(&logged), secs) {
                logged = (now, secs);
                lines += 1;
            }
        }
        assert!((10..=20).contains(&lines), "{lines} lines over the fade");
    }

    /// A change under the thresholds still ends the log on the values shown: a fade whose end
    /// falls off the 2 s grid is followed by one settled line with the final values, and a long
    /// idle stretch after it logs nothing; the settled rule adds no line while the air moves.
    #[test]
    fn the_log_ends_on_the_settled_air() {
        let s = sky(17.5, weather(1, 1, false, false, [-10.0, 200_000.0, -10.0, 150_000.0, 0.6, 0.6]));
        let air = PhysicalAir::from_sky(&s, Vec3::new(-10.0, 200_000.0, 0.6), 1.0, 0.29, Vec2::ONE);
        let mut log = AirLog::default();
        let (mut lines, mut last_line, mut last_at) = (Vec::new(), String::new(), 0.0);
        // Rain 0 to 1 over 31.3 s at 60 fps, then 60 s still.
        let fade_frames = 1878u32;
        for frame in 0..fade_frames + 3600 {
            let secs = f64::from(frame) / 60.0;
            let mut now = air;
            now.mist.y = (frame as f32 / fade_frames as f32).min(1.0);
            if let Some(line) = log.note(&now, secs) {
                lines.push(line.clone());
                (last_line, last_at) = (line, secs);
            }
        }
        let mut settled = air;
        settled.mist.y = 1.0;
        assert_eq!(last_line, settled.log_line(), "the last line shows the final values");
        let end = f64::from(fade_frames) / 60.0;
        assert!(last_at <= end + 2.0 * AIR_LINE_MIN_SECS + 0.1, "settled soon after the end: {last_at} s");
        assert!((10..=22).contains(&lines.len()), "{} lines", lines.len());
        // A small change under every threshold, after a still stretch: one settled line, then
        // nothing however long it stays.
        let mut log = AirLog::default();
        let mut moved = air;
        moved.mist.y = 0.02;
        let mut count = 0;
        for frame in 0..6000u32 {
            let now = if frame < 300 { air } else { moved };
            if log.note(&now, f64::from(frame) / 60.0).is_some() {
                count += 1;
            }
        }
        assert_eq!(count, 2, "the first description and one settled line");
    }

    /// The table's Mie terms are atmo_luts.rs's own (`mie_scattering`, `mie_extinction`,
    /// `mie_g`) over the clearness: g calls `mie_g` (the same bits); the scattering keeps the
    /// shader's `mix` arithmetic, which may differ from atmo_luts.rs's `H + (C - H) c` in the
    /// last bits, so it and the extinction are held to within 2 and 3 units in the last place
    /// (the most a sweep of 100,001 clearness values found between the two forms in f32).
    #[test]
    fn the_mie_terms_follow_atmo_luts() {
        let ulps = |a: f32, b: f32| (a.to_bits() as i64 - b.to_bits() as i64).unsigned_abs();
        for i in 0..=20 {
            let c = i as f32 / 20.0;
            let s = mie_scattering_km(c);
            assert!(ulps(s, crate::atmo_luts::mie_scattering(c)) <= 2, "clearness {c}: {s} against {}", crate::atmo_luts::mie_scattering(c));
            let e = s * MIE_EXTINCTION_PER_SCATTERING;
            assert!(ulps(e, crate::atmo_luts::mie_extinction(c)) <= 3, "clearness {c}: extinction");
            assert_eq!(wgsl_mix(crate::atmo_luts::mie_g(c), 0.35, 0.0), 0.68 + 0.10 * c, "clearness {c}: g with no overcast");
        }
        let mut overcast_seen = false;
        for (hour, class, rainy, cover) in [(12.0, 1, false, 0.29), (14.0, 2, false, 0.88), (10.0, 4, true, 0.92)] {
            let s = sky(hour, weather(1, class, rainy, class != 1, [500.0, 60_000.0, 500.0, 50_000.0, 0.7, 0.7]));
            let air = PhysicalAir::from_sky(&s, Vec3::new(500.0, 60_000.0, 0.7), 1.0, cover, Vec2::ONE);
            let o = air.mist.x.clamp(0.0, 1.0);
            assert_eq!(air.g, wgsl_mix(crate::atmo_luts::mie_g(air.clearness), 0.35, o), "class {class}");
            if o > 0.0 {
                // The old shader arithmetic written out, as the CPU evaluates it.
                let c = air.clearness.clamp(0.0, 1.0);
                assert_eq!(air.g, (0.68 + 0.10 * c) * (1.0 - o) + 0.35 * o, "class {class}: g under overcast {o}");
                overcast_seen = true;
            }
            assert!(ulps(air.mie_scattering_km, crate::atmo_luts::mie_scattering(air.clearness)) <= 2, "class {class}");
        }
        assert!(overcast_seen, "a sky with overcast");
    }

    /// The table's Mie terms, against the shader's old arithmetic written out: the ends of the
    /// clearness, the overcast and rain holds.
    #[test]
    fn the_mie_terms_are_the_tables_old_arithmetic() {
        assert_eq!(mie_scattering_km(0.0), MIE_HAZY);
        assert_eq!(mie_scattering_km(1.0), MIE_CLEAR);
        assert_eq!(mie_scattering_km(-3.0), MIE_HAZY);
        let s = sky(12.0, weather(1, 1, false, false, [-10.0, 200_000.0, -10.0, 150_000.0, 0.6, 0.6]));
        let air = PhysicalAir::from_sky(&s, Vec3::new(-10.0, 200_000.0, 0.6), 1.0, 0.29, Vec2::ONE);
        let c = air.clearness.clamp(0.0, 1.0);
        let (o, r) = (air.mist.x.clamp(0.0, 1.0), air.mist.y.clamp(0.0, 1.0));
        assert_eq!(air.mie_scattering_km, 18.0e-3 * (1.0 - c) + 2.7e-3 * c);
        assert_eq!(air.mie_extinction_km, air.mie_scattering_km * 1.11);
        assert_eq!(air.g, (0.68 + 0.10 * c) * (1.0 - o) + 0.35 * o);
        assert_eq!(air.direct_sun, 1.0 - 0.70 * (o + 0.5 * r).clamp(0.0, 1.0));
        let storm = sky(12.0, weather(3, 4, true, true, [500.0, 20_000.0, 500.0, 18_000.0, 1.0, 1.0]));
        let wet = PhysicalAir::from_sky(&storm, Vec3::new(500.0, 20_000.0, 1.0), 1.0, 0.92, Vec2::ONE);
        assert!(wet.direct_sun < air.direct_sun && wet.g < air.g && wet.mie_scattering_km > air.mie_scattering_km, "{wet:?}");
    }
}
