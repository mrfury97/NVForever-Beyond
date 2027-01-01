//! Near-field volumetric local lights in the Physical froxel grid (`medium_air_local.wesl`).
//!
//! Runs strictly under Physical lighting (`physical_pbr() && !display_clip()`) when
//! `Volumetric light` is enabled; display-value mode allocates no textures, dispatches no
//! compute pass, and binds no extra group.
//!
//! Each frame in `PostUpdate`, [`collect_air_local_lights`] gathers visible world-layer
//! `PointLight` and `SpotLight` entities within [`LOCAL_LIGHT_MAX_DIST`], decodes their
//! Physical linear HDR radiance using the exact inverse of `lights.rs::lumens` and the
//! IEC 61966-2-1 `srgb_to_linear_hdr * 1.10` transform from `lights/display_shader.rs`,
//! ranks them by visual weight, and packs the top [`MAX_AIR_LOCAL_LIGHTS`] into a uniform
//! buffer. In `Core3d`, [`air_local_pass`] integrates them into a companion `Rgba16Float`
//! 3D froxel volume that `medium_air_compose.wesl` adds in linear HDR before bloom and
//! tonemapping.

use crate::fly::FlyCam;
use crate::medium_air::AirGrid;
use crate::medium_air_demand::{AirStrengthSetting, AirWanted};
use crate::medium_air_grid::{AirCamera, AirGpuUniform, AirState, AirViewGpu, AIR_FORMAT, AIR_USAGES};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_3d, texture_storage_3d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId, CachedPipelineState, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    PipelineCache, SamplerBindingType, ShaderStages, ShaderType, StorageTextureAccess, Texture, TextureDescriptor, TextureDimension, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewId, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::Extract;
use bevy::shader::ShaderCacheError;
use fnv_world::sky::{smoothstep, ColorType};
use std::f32::consts::PI;

/// Maximum local lights packed into the froxel compute uniform each frame (matches the
/// 32-bit per-column culling bitmask in `medium_air_local.wesl`).
pub const MAX_AIR_LOCAL_LIGHTS: usize = 32;

/// Maximum radial distance from the camera (game units) at which local lights inject into
/// the volumetric froxel grid.
pub const LOCAL_LIGHT_MAX_DIST: f32 = 4500.0;

/// Base dimensionless scattering strength at 100% volumetric strength (the shader divides
/// step length `ds` by each light's volumetric radius `r_vol`, so halo brightness is
/// physically bounded and independent of FNV's oversized ambient-fill light radii).
pub const BASE_LOCAL_SIGMA: f32 = 0.032;

/// Maximum volumetric halo radius (game units): caps oversized FNV ambient-fill point
/// lights so they do not wash out the night sky while real lamps keep tight localized halos.
const MAX_VOLUMETRIC_RADIUS: f32 = 650.0;

/// Volumetric halo radius cap indoors (game units), used in place of
/// `MAX_VOLUMETRIC_RADIUS` when the camera is in an interior, so lamp halos do not bleed
/// through thin walls [design: #6079].
const INDOOR_VOLUMETRIC_RADIUS: f32 = 320.0;

/// Gain on a light's volumetric radiance and selection score indoors, to curb thin-wall
/// bleed (1.0 outdoors) [design: #6079].
const INDOOR_VOLUMETRIC_GAIN: f32 = 0.55;

/// Physical lighting clustered-light gain matching `lights/display_shader.rs:83`.
const PHYSICAL_LOCAL_GAIN: f32 = 1.10;

/// Ground-hugging Mojave dust & valley/water mist physical bounds (game units).
const HAZE_MAX_DIST: f32 = 22_000.0;
const HAZE_DUST_SCALE_H: f32 = 140.0;
const HAZE_MIST_SCALE_H: f32 = 170.0;
pub(crate) const HAZE_NEAR_FADE: f32 = 320.0;
const HAZE_NO_WATER: f32 = -1.0e20;
const HAZE_BASE_DUST_SIGMA: f32 = 1.6e-5;
const HAZE_BASE_MIST_SIGMA: f32 = 2.4e-5;
/// The haze patches' two noise layers: (cell size in world units, how much faster than the
/// wind the layer drifts) [design]. Must match `haze_wisps` in `ground_dust.wesl`.
pub(crate) const HAZE_LAYERS: [(f64, f64); 2] = [(1850.0, 1.0), (680.0, 1.45)];
/// The haze noise's lattice repeats every this many cells on each axis (the shader hashes
/// the cell index modulo it), and each layer's drift phase wraps at the same count, so a
/// wrap moves the noise's input by a whole period and changes nothing on screen (#7925).
/// 1,024 cells is 1.9 million units for the coarse layer and 696,000 for the fine one,
/// longer than a worldspace, so the repeat itself is never seen [design]. Must match
/// `HAZE_LATTICE_PERIOD` in `ground_dust.wesl`.
pub(crate) const HAZE_LATTICE_PERIOD: f64 = 1024.0;

/// The haze's drift velocity (Bevy XZ, units a second) from the wind the trees sway in
/// ([`crate::tree::wind_vector`]: xyz the direction it blows to, w the strength 0..1, the
/// weather's wind byte over 255, faded with the weather), so trees, haze and dust share one
/// wind (#7925). The speed is the haze's own [design]: 22 units a second plus 1.15 per wind
/// byte. A direction that is not a finite number gives no drift.
pub(crate) fn haze_drift_velocity(wind: Vec4) -> Vec2 {
    let Some(dir) = Vec2::new(wind.x, wind.z).try_normalize() else {
        return Vec2::ZERO;
    };
    let byte = if wind.w.is_finite() { wind.w.clamp(0.0, 1.0) * 255.0 } else { 0.0 };
    dir * (22.0 + 1.15 * byte)
}

/// How far the wind has carried the haze, per noise layer, in that layer's cells: kept in
/// `f64` within `0..`[`HAZE_LATTICE_PERIOD`] on each axis, so it neither loses precision
/// over a long session nor jumps where it wraps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HazeDrift {
    cells: [bevy::math::DVec2; 2],
}

impl HazeDrift {
    /// Carry the haze `dt` seconds along `velocity` (Bevy XZ, units a second).
    pub(crate) fn advance(&mut self, velocity: Vec2, dt: f32) {
        if !velocity.is_finite() || !dt.is_finite() {
            return;
        }
        let moved = velocity.as_dvec2() * f64::from(dt);
        for (phase, (cell, rate)) in self.cells.iter_mut().zip(HAZE_LAYERS) {
            *phase = (*phase + moved * (rate / cell)).rem_euclid(bevy::math::DVec2::splat(HAZE_LATTICE_PERIOD));
        }
    }

    /// The shader's `haze_drift`: xy the coarse layer's phase, zw the fine layer's, in cells.
    pub(crate) fn uniform(&self) -> Vec4 {
        let [a, b] = self.cells.map(|c| c.as_vec2());
        Vec4::new(a.x, a.y, b.x, b.y)
    }
}

/// One local point or spot light in `medium_air_local.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct AirLocalLight {
    /// xyz: world position; w: 1 / range^2.
    pub pos_inv_r2: Vec4,
    /// rgb: Physical linear HDR radiance; w: range (world units).
    pub color_range: Vec4,
    /// xyz: unit forward direction for spot lights; w: cos(outer_angle), or -2.0 for point lights.
    pub dir_outer: Vec4,
    /// x: cos(inner_angle) for spot lights; yzw: unused.
    pub spot: Vec4,
}

/// Uniform buffer payload matching `AirLocalLights` in `medium_air_local.wesl`.
#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct AirLocalLightsUniform {
    /// x: active light count (0..=32); y: scattering sigma_s; z: max radial distance; w: unused.
    pub header: Vec4,
    /// x: Mojave dust sigma_t; y: dawn/dusk valley & water mist sigma_t; z: water height; w: max haze distance.
    pub haze_params: Vec4,
    /// xy: unused; z: dust scale height; w: mist scale height.
    pub haze_wind: Vec4,
    /// Wind drift of the haze noise in cells ([`HazeDrift::uniform`]): xy the coarse
    /// layer's, zw the fine layer's, each within `0..`[`HAZE_LATTICE_PERIOD`].
    pub haze_drift: Vec4,
    /// rgb: Physical linear HDR sun/moon scatter light; w: local lamp dust boost.
    pub haze_sun: Vec4,
    /// rgb: Physical linear HDR horizon/ambient fill; w: near clear-air fade start.
    pub haze_ambient: Vec4,
    pub lights: [AirLocalLight; MAX_AIR_LOCAL_LIGHTS],
}

impl Default for AirLocalLightsUniform {
    fn default() -> Self {
        Self {
            header: Vec4::new(0.0, 0.0, LOCAL_LIGHT_MAX_DIST, 0.0),
            haze_params: Vec4::new(0.0, 0.0, HAZE_NO_WATER, 0.0),
            haze_wind: Vec4::new(0.0, 0.0, HAZE_DUST_SCALE_H, HAZE_MIST_SCALE_H),
            haze_drift: Vec4::ZERO,
            haze_sun: Vec4::new(0.0, 0.0, 0.0, 1.0),
            haze_ambient: Vec4::new(0.0, 0.0, 0.0, HAZE_NEAR_FADE),
            lights: [AirLocalLight::default(); MAX_AIR_LOCAL_LIGHTS],
        }
    }
}

impl AirLocalLightsUniform {
    pub(crate) fn haze_active(&self) -> bool {
        (self.haze_params.x > 1e-8 || self.haze_params.y > 1e-8) && self.haze_params.w > 1.0
    }
}

/// Weather/time-of-day driven Mojave ground dust & valley/water mist densities `(dust, mist)`
/// and local-lamp dust boost, strictly derived from `WTHR` wind, rain/cloudy classification,
/// and sun elevation (zero hardcoded overrides).
pub(crate) fn compute_ground_haze_densities(
    outdoors: bool,
    strength: f32,
    wind_speed: u8,
    rainy: bool,
    classification: u8,
    sun_elev: f32,
) -> (f32, f32, f32) {
    if !outdoors || strength <= 0.0 {
        return (0.0, 0.0, 1.0);
    }
    let wind_norm = (f32::from(wind_speed) / 128.0).clamp(0.0, 1.6);
    let wind_factor = 0.55 + 0.90 * wind_norm;
    let is_rain = rainy || (classification & 4) != 0;
    let is_cloudy = (classification & 2) != 0;
    let dry_factor = if is_rain { 0.15 } else if is_cloudy { 0.72 } else { 1.0 };
    let golden = smoothstep(-1.0, 12.0, sun_elev) * (1.0 - smoothstep(14.0, 42.0, sun_elev));
    let day_dust = 0.22 + 0.78 * smoothstep(-4.0, 18.0, sun_elev) * (1.0 + 0.35 * golden);
    let dust_sigma = HAZE_BASE_DUST_SIGMA * strength * wind_factor * dry_factor * day_dust;

    // Dawn/dusk & cool-air valley/water mist: peaks around sunrise/sunset and in humid/overcast air,
    // dissipates under high dry desert midday sun.
    let low_sun = 1.0 - smoothstep(6.0, 26.0, sun_elev);
    let night_keep = smoothstep(-28.0, -4.0, sun_elev) * 0.45 + smoothstep(-6.0, 4.0, sun_elev) * 0.55;
    let humid_boost = if is_rain { 1.45 } else if is_cloudy { 1.15 } else { 0.85 };
    let mist_sigma = HAZE_BASE_MIST_SIGMA * strength * (0.18 + 0.82 * low_sun * night_keep) * humid_boost;

    let local_boost = 1.0 + (0.55 * wind_norm * dry_factor).min(0.85);
    (dust_sigma, mist_sigma, local_boost)
}

/// [`compute_ground_haze_densities`] of the sky's weathers, blended across a stretched weather
/// drawn fade (sky.rs `sky::Look`, `SkyState::look_lengthened`) by its fraction as the sky's colours are, and the wind
/// speed (WTHR byte) blended the same way: the dust and the mist come and go with the fade instead
/// of switching at its start, which under the archetype clouds' 91 to 120 s fade would have
/// dropped the dust a minute and a half before the rain sky had gathered [design, #5492]. Outside
/// a fade, and in a fade not stretched (the original's 30 s, where the switch at the start was
/// always there), exactly the shown weather's values, as before.
fn blended_ground_haze(sky: &crate::sky::SkyState, strength: f32, sun_elev: f32) -> ((f32, f32, f32), f32) {
    let haze = |w: &fnv_world::sky::Weather| compute_ground_haze_densities(true, strength, w.wind_speed, w.rainy, w.classification, sun_elev);
    let now = haze(&sky.weather);
    let wind_now = f32::from(sky.weather.wind_speed);
    let fade = if sky.look.fade.is_finite() { sky.look.fade.clamp(0.0, 1.0) } else { 1.0 };
    match sky.look.prev.as_ref().filter(|_| fade < 1.0 && sky.look_lengthened()) {
        Some(p) => {
            let old = haze(p);
            let mix = |a: f32, b: f32| a + (b - a) * fade;
            ((mix(old.0, now.0), mix(old.1, now.1), mix(old.2, now.2)), mix(f32::from(p.wind_speed), wind_now))
        }
        None => (now, wind_now),
    }
}

/// Main-world collected local lights for the current frame.
#[derive(Resource, Clone, Debug, Default)]
pub struct AirLocalLights {
    pub uniform: AirLocalLightsUniform,
    pub count: usize,
}

/// IEC 61966-2-1 sRGB to linear for one normalized channel in `0..=1`.
fn srgb_to_linear_channel(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact HDR-preserving IEC 61966-2-1 sRGB decode matching `nvf_srgb_to_linear_hdr` in
/// `lights/display_shader.rs`.
pub fn srgb_to_linear_hdr(c: Vec3) -> Vec3 {
    let x = c.max(Vec3::ZERO);
    let m = x.max_element().max(1.0);
    let n = x / m;
    Vec3::new(srgb_to_linear_channel(n.x), srgb_to_linear_channel(n.y), srgb_to_linear_channel(n.z)) * m
}

/// Decode a `lights.rs`-packed `PointLight` or `SpotLight` `(color, intensity)` into
/// Physical linear HDR screen-radiance units (matching `lights.rs::lumens` and
/// `lights/display_shader.rs::PHYSICAL_SPECULAR_EDITS`).
pub fn decode_local_light_radiance(color: Color, intensity: f32, light_unit: f32) -> Vec3 {
    if !intensity.is_finite() || intensity <= 0.0 || !light_unit.is_finite() || light_unit <= 0.0 {
        return Vec3::ZERO;
    }
    let lin = color.to_linear();
    let display_rgb = Vec3::new(lin.red, lin.green, lin.blue).max(Vec3::ZERO);
    let brightness = intensity / (4.0 * PI * PI * light_unit);
    srgb_to_linear_hdr(display_rgb * brightness) * PHYSICAL_LOCAL_GAIN
}

/// Fog-driven local scattering modifier in `[0.75, 1.45]` so hazier air gets slightly
/// fuller lamp halos while crisp desert nights stay restrained.
fn local_density_modifier(cam: Option<&AirCamera>) -> f32 {
    let Some(cam) = cam else { return 1.0 };
    if cam.fog.strength <= 0.0 || cam.fog.far <= cam.fog.near {
        return 0.85;
    }
    let span = (cam.fog.far - cam.fog.near).max(1.0);
    let near_fog = ((2000.0 - cam.fog.near) / span).clamp(0.0, 1.0).powf(cam.fog.power.max(0.25)) * cam.fog.strength;
    0.75 + 0.70 * near_fog.clamp(0.0, 1.0)
}

/// Candidate light before top-32 selection.
#[derive(Clone, Copy)]
struct Candidate {
    score: f32,
    packed: AirLocalLight,
}

/// True when an optional `RenderLayers` component includes world layer 0 (omitted defaults
/// to layer 0 in Bevy). Excludes 3D UI/minigame lights on dedicated render layers.
fn light_on_world_layer(layers: Option<&bevy::camera::visibility::RenderLayers>) -> bool {
    layers.is_none_or(|l| l.intersects(&bevy::camera::visibility::RenderLayers::layer(0)))
}

/// Pack a candidate light if it lies within range of the camera's forward hemisphere and
/// has non-trivial Physical radiance.
#[allow(clippy::too_many_arguments)]
fn consider_light(
    (cam_pos, cam_fwd): (Vec3, Vec3),
    pos: Vec3,
    color: Color,
    intensity: f32,
    range: f32,
    spot: Option<(Vec3, f32, f32)>,
    light_unit: f32,
    indoors: bool,
) -> Option<Candidate> {
    if !range.is_finite() || range <= 1.0 || !pos.is_finite() {
        return None;
    }
    // Cap volumetric halo radius before culling so oversized FNV fill lights outside the
    // effective volumetric sphere cannot claim top-32 slots; tighten radius
    // (`INDOOR_VOLUMETRIC_RADIUS`) and gain (`INDOOR_VOLUMETRIC_GAIN`) indoors to curb
    // thin-wall bleed [design: #6079]. Still damp using raw `range`.
    let max_radius = if indoors { INDOOR_VOLUMETRIC_RADIUS } else { MAX_VOLUMETRIC_RADIUS };
    let indoor_gain = if indoors { INDOOR_VOLUMETRIC_GAIN } else { 1.0 };
    let vol_range = range.min(max_radius);
    let to = pos - cam_pos;
    let dist = to.length();
    if dist > LOCAL_LIGHT_MAX_DIST + vol_range {
        return None;
    }
    // Skip lights completely behind the camera.
    let along = to.dot(cam_fwd);
    if along + vol_range <= 0.0 {
        return None;
    }
    // Wide cone check (~80 deg half-angle + light sphere radius) to drop off-screen lights
    // without risking clipping wide-FOV corners.
    if dist > vol_range {
        let perp_sq = (to - cam_fwd * along.max(0.0)).length_squared();
        let cone_r = along.max(0.0) * 1.85 + vol_range;
        if perp_sq > cone_r * cone_r {
            return None;
        }
    }
    let rad = decode_local_light_radiance(color, intensity, light_unit);
    let luma = rad.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    if !luma.is_finite() || luma < 0.015 {
        return None;
    }
    // Gently damp oversized FNV invisible fill lights (range > 750) so they never wash the
    // night sky in flat haze.
    let fill_damp = 1.0 / (1.0 + (range - 750.0).max(0.0) / 450.0);
    let vol_rad = rad * (fill_damp * indoor_gain);
    let inv_r2 = 1.0 / (vol_range * vol_range);
    let (dir_outer, spot_vec) = match spot {
        Some((dir, outer_angle, inner_angle)) => {
            let outer_cos = outer_angle.clamp(0.01, PI * 0.49).cos();
            let inner_cos = inner_angle.clamp(0.0, outer_angle).cos().max(outer_cos + 0.005);
            (dir.normalize_or(Vec3::NEG_Y).extend(outer_cos), Vec4::new(inner_cos, 0.0, 0.0, 0.0))
        }
        None => (Vec4::new(0.0, -1.0, 0.0, -2.0), Vec4::ZERO),
    };
    let score = (luma * fill_damp * indoor_gain) * vol_range / (dist + vol_range * 0.5);
    Some(Candidate {
        score,
        packed: AirLocalLight { pos_inv_r2: pos.extend(inv_r2), color_range: vol_rad.extend(vol_range), dir_outer, spot: spot_vec },
    })
}

/// Main-world `PostUpdate` system: collects the top 32 visible near-field point and spot
/// lights plus weather/terrain-driven Mojave ground dust and valley/water mist parameters
/// under Physical lighting when Volumetric light is enabled.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
/// Live overlay tuning for Physical near-field volumetric local lights & ground haze (`medium_air_local.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct AirLocalTuning {
    /// Enable the Physical companion froxel pass for point/spot local lights & valley/dust mist.
    pub enabled: bool,
    /// Multiplier on local-light & ground-haze volumetric scattering (`1.0` = shipped default).
    pub strength_scale: f32,
}

impl Default for AirLocalTuning {
    fn default() -> Self {
        Self {
            enabled: true,
            strength_scale: 1.0,
        }
    }
}

#[expect(clippy::too_many_arguments, clippy::type_complexity, reason = "Bevy injects each resource and filtered query as a system parameter")]
pub(crate) fn collect_air_local_lights(
    wanted: Option<Res<AirWanted>>,
    strength: Option<Res<AirStrengthSetting>>,
    tuning: Option<Res<AirLocalTuning>>,
    sky: Option<Res<crate::sky::SkyState>>,
    world: Option<Res<crate::world::WorldData>>,
    time: Option<Res<Time>>,
    cams: Query<(&GlobalTransform, Option<&AirCamera>), With<FlyCam>>,
    points: Query<
        (&GlobalTransform, &PointLight, Option<&ViewVisibility>, Option<&bevy::camera::visibility::RenderLayers>),
        Without<crate::flashlight::PlayerFlashlight>,
    >,
    spots: Query<
        (&GlobalTransform, &SpotLight, Option<&ViewVisibility>, Option<&bevy::camera::visibility::RenderLayers>),
        Without<crate::flashlight::PlayerFlashlight>,
    >,
    mut wind_drift: Local<HazeDrift>,
    mut out: ResMut<AirLocalLights>,
) {
    let tune = tuning.as_deref().copied().unwrap_or_default();
    let active = nvf_assets::authored::physical_pbr()
        && !crate::lights::display_clip()
        && wanted.is_some_and(|w| w.0)
        && tune.enabled;
    let k = strength.map_or(crate::medium_air_demand::STRENGTH_DEFAULT, |s| s.0).max(0.0)
        * tune.strength_scale.clamp(0.0, 4.0);
    if !active || k <= 0.0 {
        if out.count != 0 || out.uniform.haze_active() {
            out.count = 0;
            out.uniform = AirLocalLightsUniform::default();
        }
        return;
    }
    let Some((cam_tf, air_cam)) = cams.iter().next() else {
        out.count = 0;
        out.uniform = AirLocalLightsUniform::default();
        return;
    };
    let cam_pos = cam_tf.translation();
    let cam_fwd = cam_tf.forward().as_vec3();
    let light_unit = crate::sky::light_unit();
    let indoors = air_cam.is_some_and(|c| !c.outdoors) || sky.as_deref().is_some_and(|s| s.interior.is_some());

    let mut candidates: Vec<Candidate> = Vec::with_capacity(64);
    for (tf, light, vis, layers) in &points {
        if vis.is_some_and(|v| !v.get()) || !light_on_world_layer(layers) {
            continue;
        }
        if let Some(c) = consider_light((cam_pos, cam_fwd), tf.translation(), light.color, light.intensity, light.range, None, light_unit, indoors) {
            candidates.push(c);
        }
    }
    for (tf, light, vis, layers) in &spots {
        if vis.is_some_and(|v| !v.get()) || !light_on_world_layer(layers) {
            continue;
        }
        let dir = tf.forward().as_vec3();
        if let Some(c) = consider_light(
            (cam_pos, cam_fwd),
            tf.translation(),
            light.color,
            light.intensity,
            light.range,
            Some((dir, light.outer_angle, light.inner_angle)),
            light_unit,
            indoors,
        ) {
            candidates.push(c);
        }
    }

    if candidates.len() > MAX_AIR_LOCAL_LIGHTS {
        candidates.select_nth_unstable_by(MAX_AIR_LOCAL_LIGHTS, |a, b| b.score.total_cmp(&a.score));
        candidates.truncate(MAX_AIR_LOCAL_LIGHTS);
    }

    let count = candidates.len();
    let sigma_s = BASE_LOCAL_SIGMA * k * local_density_modifier(air_cam);

    // Ground-hugging Mojave dust & valley/water mist parameters derived from WTHR + sky + worldspace.
    let outdoors = air_cam.is_some_and(|c| c.outdoors);
    let (haze_params, haze_wind, haze_drift, haze_sun, haze_ambient) = if let Some(sky) = sky.as_deref().filter(|_| outdoors) {
        let sun_elev = sky.sun_elevation();
        // The densities follow a lengthened weather fade (#5492); the drift takes the trees' wind
        // (#7925), so the blended wind speed is not read here.
        let ((dust_sigma, mist_sigma, local_boost), _blended_wind) = blended_ground_haze(sky, k, sun_elev);
        let dt = time.as_deref().map_or(0.0, Time::delta_secs).clamp(0.0, 0.25);
        // The trees' wind (one source for trees, haze and dust, #7925).
        wind_drift.advance(haze_drift_velocity(crate::tree::wind_vector(sky)), dt);
        let water_y = world
            .as_deref()
            .and_then(|wd| {
                let ws = wd.index.worldspaces.get(&wd.world)?;
                let cam_game = crate::world::bevy_to_game(cam_pos);
                let cell_h = wd
                    .grid_cell(fnv_world::cell_of(cam_game.x, cam_game.y))
                    .and_then(|c| crate::water::near_water_surface(c, ws))
                    .map(|(h, _)| h);
                cell_h.or(ws.default_water_height)
            })
            .unwrap_or(HAZE_NO_WATER);
        let sun_y = sky.sun_dir().y;
        let sun_vis = (sun_y.abs() / (3.0_f32).to_radians().sin()).min(1.0);
        let sun_gain = if sun_y >= 0.0 { 1.45 } else { 0.22 };
        let sun_col = Vec3::from_array(sky.physical_sun_color()).max(Vec3::ZERO);
        let fog_col = Vec3::from_array(sky.color(ColorType::Fog)).max(Vec3::ZERO);
        let hor_col = Vec3::from_array(sky.physical_horizon_color()).max(Vec3::ZERO);
        // Dust/mist scatter tints come purely from engine physical sun, horizon, and WTHR fog.
        let dust_albedo = fog_col.lerp(Vec3::splat(fog_col.max_element().max(0.18)), 0.45).clamp(Vec3::splat(0.10), Vec3::splat(1.2));
        let sun_scatter = sun_col * dust_albedo * (sun_vis * sun_gain);
        let amb_scatter = hor_col.lerp(fog_col, 0.40) * if sun_y >= 0.0 { 0.48 } else { 0.24 };
        let active_haze = dust_sigma > 1e-8 || mist_sigma > 1e-8;
        (
            Vec4::new(dust_sigma, mist_sigma, water_y, if active_haze { HAZE_MAX_DIST } else { 0.0 }),
            Vec4::new(0.0, 0.0, HAZE_DUST_SCALE_H, HAZE_MIST_SCALE_H),
            wind_drift.uniform(),
            sun_scatter.extend(local_boost),
            amb_scatter.extend(HAZE_NEAR_FADE),
        )
    } else {
        let d = AirLocalLightsUniform::default();
        (d.haze_params, d.haze_wind, d.haze_drift, d.haze_sun, d.haze_ambient)
    };

    let mut uniform = AirLocalLightsUniform {
        header: Vec4::new(count as f32, sigma_s, LOCAL_LIGHT_MAX_DIST, 0.0),
        haze_params,
        haze_wind,
        haze_drift,
        haze_sun,
        haze_ambient,
        lights: [AirLocalLight::default(); MAX_AIR_LOCAL_LIGHTS],
    };
    for (dst, src) in uniform.lights.iter_mut().zip(candidates.iter()) {
        *dst = src.packed;
    }
    out.count = count;
    out.uniform = uniform;
}

/// Render-world state for the companion local-light froxel volume and compute pipeline.
#[derive(Resource, Default)]
pub(crate) struct AirLocalGpuState {
    pub(crate) count: usize,
    pub(crate) haze_active: bool,
    pub(crate) uniform_data: AirLocalLightsUniform,
    uniform_buf: Option<UniformBuffer<AirLocalLightsUniform>>,
    pipeline: Option<CachedComputePipelineId>,
    layout: Option<BindGroupLayoutDescriptor>,
    volume: Option<(AirGrid, Texture, TextureView)>,
    fallback: Option<(Texture, TextureView)>,
    compose_group: Option<(TextureViewId, BindGroup)>,
    pub(crate) drawn: bool,
    told_failed: bool,
}

impl AirLocalGpuState {
    /// Release GPU textures and buffers when volumetric light is turned off.
    pub(crate) fn release(&mut self) {
        self.count = 0;
        self.haze_active = false;
        self.uniform_buf = None;
        self.volume = None;
        self.fallback = None;
        self.compose_group = None;
        self.drawn = false;
        self.told_failed = false;
    }

    /// 1x1x1 clear-air RGBA16F stand-in `(0, 0, 0, 1)` bound when neither local lights nor
    /// ground haze are active this frame (zero inscatter, unit transmittance).
    fn fallback_view(&mut self, device: &RenderDevice, queue: &RenderQueue) -> &TextureView {
        let (_, view) = self.fallback.get_or_insert_with(|| {
            let texture = device.create_texture(&TextureDescriptor {
                label: Some("medium_air_local_fallback"),
                size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D3,
                format: AIR_FORMAT,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            });
            // IEEE 754 binary16: 0.0 = 0x0000, 1.0 = 0x3C00 (little-endian: [0x00, 0x3C]).
            let clear_air: [u8; 8] = [0, 0, 0, 0, 0, 0, 0x00, 0x3C];
            queue.write_texture(
                texture.as_image_copy(),
                &clear_air,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(1) },
                Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            let view = texture.create_view(&TextureViewDescriptor::default());
            (texture, view)
        });
        view
    }

    /// Cached `@group(1)` bind group for `medium_air_compose.wesl` (`AIR_PHYSICAL_HDR`).
    pub(crate) fn compose_bind_group(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        layout: &bevy::render::render_resource::BindGroupLayout,
    ) -> BindGroup {
        let view_id = if self.drawn {
            self.volume.as_ref().map(|(_, _, v)| v.id())
        } else {
            None
        };
        let active_id = match view_id {
            Some(id) => id,
            None => self.fallback_view(device, queue).id(),
        };
        if let Some((cached_id, group)) = &self.compose_group {
            if *cached_id == active_id {
                return group.clone();
            }
        }
        let view: &TextureView = if self.drawn {
            if let Some((_, _, v)) = &self.volume {
                v
            } else {
                self.fallback_view(device, queue)
            }
        } else {
            self.fallback_view(device, queue)
        };
        let group = device.create_bind_group("medium_air_compose_local_group", layout, &BindGroupEntries::sequential((view,)));
        self.compose_group = Some((active_id, group.clone()));
        group
    }
}

/// `@group(1)` bind group layout for `medium_air_compose.wesl` under `AIR_PHYSICAL_HDR`.
pub(crate) fn compose_local_layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "medium_air_compose_local_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_3d(TextureSampleType::Float { filterable: true }),)),
    )
}

fn local_compute_layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "medium_air_local_compute_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<AirGpuUniform>(false),
                uniform_buffer::<AirLocalLightsUniform>(false),
                texture_storage_3d(AIR_FORMAT, StorageTextureAccess::WriteOnly),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    )
}

/// Extract collected local lights and ground haze from the main world into the render world.
pub(crate) fn extract_air_local(src: Extract<Option<Res<AirLocalLights>>>, mut dst: ResMut<AirLocalGpuState>) {
    match src.as_deref() {
        Some(l) if l.count > 0 || l.uniform.haze_active() => {
            dst.count = l.count;
            dst.haze_active = l.uniform.haze_active();
            dst.uniform_data = l.uniform;
        }
        _ => {
            dst.count = 0;
            dst.haze_active = false;
            dst.uniform_data = AirLocalLightsUniform::default();
        }
    }
    dst.drawn = false;
}

/// Prepare the local-light + ground-haze compute pipeline, uniform buffer, and companion 3D volume.
pub(crate) fn prepare_air_local(
    mut state: ResMut<AirLocalGpuState>,
    cache: Res<PipelineCache>,
    assets: Res<AssetServer>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    views: Query<&AirViewGpu>,
) {
    state.drawn = false;
    let physical_hdr = nvf_assets::authored::physical_pbr() && !crate::lights::display_clip();
    if !physical_hdr || (state.count == 0 && !state.haze_active) {
        return;
    }
    let Some(gpu) = views.iter().next() else { return };
    if state.pipeline.is_none() {
        let layout = local_compute_layout();
        state.pipeline = Some(cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("medium_air_local_pipeline".into()),
            layout: vec![layout.clone()],
            shader: assets.load("embedded://nvforever/medium_air_local.wesl"),
            entry_point: Some("air_local".into()),
            zero_initialize_workgroup_memory: false,
            ..default()
        }));
        state.layout = Some(layout);
    }
    let need_alloc = state.volume.as_ref().is_none_or(|(g, _, _)| *g != gpu.grid);
    if need_alloc {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("medium_air_local_volume"),
            size: Extent3d { width: gpu.grid.nx, height: gpu.grid.ny, depth_or_array_layers: gpu.grid.nz },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D3,
            format: AIR_FORMAT,
            usage: AIR_USAGES,
            view_formats: &[],
        });
        let view = texture.create_view(&TextureViewDescriptor::default());
        state.volume = Some((gpu.grid, texture, view));
        state.compose_group = None;
    }
    let data = state.uniform_data;
    let buf = state.uniform_buf.get_or_insert_with(|| {
        let mut b = UniformBuffer::from(data);
        b.set_label(Some("medium_air_local_uniform"));
        b
    });
    buf.set(data);
    buf.write_buffer(&device, &queue);
}

/// Core3d compute pass: integrates up to 32 local lights plus ground-hugging Mojave dust &
/// dawn/dusk valley/water mist into the companion froxel volume.
pub(crate) fn air_local_pass(
    view: ViewQuery<&AirViewGpu>,
    mut state: ResMut<AirLocalGpuState>,
    air_state: Res<AirState>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    state.drawn = false;
    if state.count == 0 && !state.haze_active {
        return;
    }
    let gpu = view.into_inner();
    let Some(id) = state.pipeline else { return };
    let pipeline = match cache.get_compute_pipeline_state(id) {
        CachedPipelineState::Ok(_) => cache.get_compute_pipeline(id),
        CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_) | ShaderCacheError::ShaderImportNotYetAvailable) => return,
        CachedPipelineState::Err(e) => {
            if !state.told_failed {
                state.told_failed = true;
                warn!("volumetric medium: local lights compute pipeline failed: {e}");
            }
            return;
        }
        _ => return,
    };
    let (
        Some(pipeline),
        Some(layout_desc),
        Some(air_uniform),
        Some(local_uniform),
        Some((_, _, vol_view)),
        Some(terrain_view),
        Some(cloud_view),
        Some(cloud_sampler),
    ) = (
        pipeline,
        state.layout.as_ref(),
        gpu.uniform.binding(),
        state.uniform_buf.as_ref().and_then(UniformBuffer::binding),
        state.volume.as_ref(),
        air_state.terrain_view(gpu),
        air_state.cloud_view(gpu),
        air_state.cloud_sampler(),
    ) else {
        return;
    };
    let layout = cache.get_bind_group_layout(layout_desc);
    let group = device.create_bind_group(
        "medium_air_local_bind_group",
        &layout,
        &BindGroupEntries::sequential((air_uniform, local_uniform, vol_view, terrain_view, cloud_view, cloud_sampler)),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_medium_air_local");
    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("medium_air_local_pass"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(gpu.grid.nx.div_ceil(8), gpu.grid.ny.div_ceil(8), 1);
    }
    span.end(ctx.command_encoder());
    state.drawn = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medium_air_grid::tests::{plain_wgsl, validate};

    const LOCAL_WGSL: &str = include_str!("medium_air_local.wesl");
    /// The ground dust's module (ground_dust.wesl), which the local pass imports.
    const GROUND_DUST_IMPORT: &str = "import nvforever::ground_dust::{haze_phase, haze_wisps, ground_dust_density, ground_dust_colour, ground_dust_grid_weight};";

    /// The local pass as plain WGSL: the ground dust's module (no imports of its own) in its
    /// import's place, as medium_air_grid.rs `grid_variant` links the shared lookups.
    fn local_linked() -> String {
        let source = LOCAL_WGSL.replace("\r\n", "\n");
        assert_eq!(source.lines().filter(|l| *l == GROUND_DUST_IMPORT).count(), 1, "the ground dust's import");
        let module = crate::ground_dust::tests::MODULE.replace("\r\n", "\n");
        let linked = source.lines().map(|l| if l == GROUND_DUST_IMPORT { module.clone() } else { l.to_string() }).collect::<Vec<_>>().join("\n");
        plain_wgsl(&linked, &[], "")
    }

    #[test]
    fn local_froxel_shader_is_valid_wgsl() {
        validate(&local_linked(), "air_local", wgpu::naga::ShaderStage::Compute, "medium_air_local.wesl with ground_dust.wesl");
    }

    #[test]
    fn decode_local_light_matches_physical_pbr_lumens() {
        let unit = crate::sky::light_unit();
        let display_rgb = Vec3::new(1.0, 0.72, 0.42);
        let brightness = 1.5;
        let intensity = crate::lights::lumens(brightness, unit);
        let rad = decode_local_light_radiance(Color::LinearRgba(LinearRgba::rgb(display_rgb.x, display_rgb.y, display_rgb.z)), intensity, unit);
        let want = srgb_to_linear_hdr(display_rgb * brightness) * PHYSICAL_LOCAL_GAIN;
        assert!((rad - want).length() < 1e-4, "rad={rad:?} want={want:?}");
        assert!(rad.x > rad.y && rad.y > rad.z, "warm lamp preserves chromatic order");
        assert_eq!(decode_local_light_radiance(Color::WHITE, 0.0, unit), Vec3::ZERO);
    }

    #[test]
    fn culling_drops_behind_camera_and_packs_spot_cone() {
        let unit = crate::sky::light_unit();
        let intensity = crate::lights::lumens(1.5, unit);
        let cam_pos = Vec3::ZERO;
        let cam_fwd = Vec3::NEG_Z;
        // Behind camera beyond range: culled.
        assert!(consider_light((cam_pos, cam_fwd), Vec3::new(0.0, 0.0, 800.0), Color::WHITE, intensity, 400.0, None, unit, false).is_none());
        // In front of camera: kept as point light (dir_outer.w <= -1.5).
        let pt = consider_light((cam_pos, cam_fwd), Vec3::new(0.0, 50.0, -300.0), Color::WHITE, intensity, 500.0, None, unit, false).expect("point light kept");
        assert!(pt.packed.dir_outer.w <= -1.5);
        assert!((pt.packed.pos_inv_r2.w - 1.0 / (500.0 * 500.0)).abs() < 1e-9);
        // Indoors tightens radius and gain to curb thin-wall bleed.
        let pt_in = consider_light((cam_pos, cam_fwd), Vec3::new(0.0, 50.0, -300.0), Color::WHITE, intensity, 500.0, None, unit, true).expect("indoor point light kept");
        assert_eq!(pt_in.packed.color_range.w, INDOOR_VOLUMETRIC_RADIUS);
        assert!(pt_in.packed.color_range.x < pt.packed.color_range.x);
        // Spot light encodes outer and inner cosines cleanly with inner_cos > outer_cos.
        let sp = consider_light((cam_pos, cam_fwd), Vec3::new(0.0, 100.0, -300.0), Color::WHITE, intensity, 500.0, Some((Vec3::NEG_Y, 0.6, 0.3)), unit, false).expect("spot light kept");
        assert!(sp.packed.dir_outer.w > 0.5 && sp.packed.spot.x > sp.packed.dir_outer.w);
    }

    #[test]
    fn world_layer_filter_excludes_ui_render_layers() {
        use bevy::camera::visibility::RenderLayers;
        assert!(light_on_world_layer(None));
        assert!(light_on_world_layer(Some(&RenderLayers::layer(0))));
        assert!(light_on_world_layer(Some(&RenderLayers::from_layers(&[0, 3]))));
        assert!(!light_on_world_layer(Some(&RenderLayers::layer(5))));
    }

    /// WGSL's `fract`: `x - floor(x)` (Rust's `fract` truncates toward zero instead).
    fn wfract(v: Vec2) -> Vec2 {
        v - v.floor()
    }
    /// The shader's `haze_lattice`, `hash21` and `value_noise_2d_periodic`, in f32 as there.
    fn lattice(i: Vec2) -> Vec2 {
        let p = HAZE_LATTICE_PERIOD as f32;
        i - p * (i / p).floor()
    }
    fn hash21(p: Vec2) -> f32 {
        let mut q = wfract(p * Vec2::new(0.1031, 0.1030));
        q += q.dot(Vec2::new(q.y, q.x) + 33.33);
        let r = (q.x + q.y) * q.x;
        r - r.floor()
    }
    fn noise(p: Vec2) -> f32 {
        let (i, f) = (p.floor(), wfract(p));
        let u = f * f * (3.0 - 2.0 * f);
        let h = |o: Vec2| hash21(lattice(i + o));
        let (a, b, c, d) = (h(Vec2::ZERO), h(Vec2::X), h(Vec2::Y), h(Vec2::ONE));
        let lerp = |x: f32, y: f32, t: f32| x + (y - x) * t;
        lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y)
    }
    /// One layer's noise input as `haze_wisps` forms it: (lattice cell, place in the cell).
    fn layer_input(world_xz: Vec2, layer: usize, drift: Vec4) -> (Vec2, Vec2, f32) {
        let (cell, _) = HAZE_LAYERS[layer];
        let phase = if layer == 0 { Vec2::new(drift.x, drift.y) } else { Vec2::new(drift.z, drift.w) };
        let p = world_xz * (1.0 / cell as f32) - phase;
        (lattice(p.floor()), wfract(p), noise(p))
    }

    #[test]
    fn haze_shader_and_rust_agree_on_the_lattice_period() {
        // The noise lives in the ground dust's module (ground_dust.wesl).
        let module = crate::ground_dust::tests::MODULE;
        assert!(module.contains(&format!("const HAZE_LATTICE_PERIOD: f32 = {HAZE_LATTICE_PERIOD:.1};")));
        for (cell, _) in HAZE_LAYERS {
            assert!(module.contains(&format!("world_xz * (1.0 / {cell:.1})")), "{cell}");
        }
        // Linked, the pass calls the module's patches with the uniform's drift, and the noise is
        // defined once (no copy left behind in the pass).
        let linked = local_linked();
        assert!(linked.lines().any(|l| l.trim() == "wisp = haze_wisps(p.xz, local_lights.haze_drift);"));
        assert_eq!(linked.matches("fn value_noise_2d_periodic(").count(), 1);
    }

    #[test]
    fn haze_noise_input_is_the_same_just_before_and_after_a_drift_wrap() {
        let period = HAZE_LATTICE_PERIOD;
        let speed = haze_drift_velocity(Vec4::new(1.0, 0.0, 0.0, 130.0 / 255.0)).x;
        for (layer, &(cell, rate)) in HAZE_LAYERS.iter().enumerate() {
            // Within a hundredth of a second of the wrap on both axes, both directions.
            for sign in [1.0_f32, -1.0] {
                let edge = if sign > 0.0 { period - 1e-3 } else { 1e-3 };
                let mut before = HazeDrift::default();
                before.cells[layer] = bevy::math::DVec2::splat(edge);
                let mut after = before;
                let dt = 0.02;
                after.advance(Vec2::splat(sign * speed), dt);
                // It did wrap.
                let a = after.cells[layer];
                assert!(if sign > 0.0 { a.x < 1.0 } else { a.x > period - 1.0 }, "layer {layer}: {a}");
                // The continuous phase, unwrapped: where the noise must be.
                let moved = f64::from(sign * speed) * f64::from(dt) * rate / cell;
                let want = (edge + moved) as f32;
                for world in [Vec2::ZERO, Vec2::new(12_345.0, -67_890.0), Vec2::new(-150_000.0, 90_000.0)] {
                    let (ci, cf, cn) = {
                        let p = world * (1.0 / cell as f32) - Vec2::splat(want);
                        (lattice(p.floor()), wfract(p), noise(p))
                    };
                    let (wi, wf, wn) = layer_input(world, layer, after.uniform());
                    assert_eq!(ci, wi, "layer {layer} at {world}");
                    assert!((cf - wf).abs().max_element() < 1e-3, "layer {layer} at {world}: {cf} {wf}");
                    assert!((cn - wn).abs() < 1e-3, "layer {layer} at {world}: {cn} {wn}");
                    // And just before, the noise was within a step of it: no jump.
                    let (_, _, bn) = layer_input(world, layer, before.uniform());
                    assert!((bn - wn).abs() < 1e-2, "layer {layer} at {world}: {bn} {wn}");
                }
            }
        }
    }

    #[test]
    fn haze_drift_keeps_its_precision_over_a_long_session() {
        // Eight hours at the windiest weather, frame by frame at 60 fps, in one-hour steps of
        // the same length: the phase stays in range and the wrap loses nothing.
        let v = haze_drift_velocity(Vec4::new(0.6, 0.0, -0.8, 130.0 / 255.0));
        let mut d = HazeDrift::default();
        for _ in 0..8 * 3600 {
            d.advance(v, 1.0);
        }
        let u = d.uniform();
        assert!(u.cmpge(Vec4::ZERO).all() && u.cmplt(Vec4::splat(HAZE_LATTICE_PERIOD as f32)).all(), "{u}");
        for (layer, (cell, rate)) in HAZE_LAYERS.into_iter().enumerate() {
            let want = (v.as_dvec2() * (8.0 * 3600.0) * (rate / cell)).rem_euclid(bevy::math::DVec2::splat(HAZE_LATTICE_PERIOD));
            assert!((d.cells[layer] - want).abs().max_element() < 1e-6, "layer {layer}");
        }
    }

    #[test]
    fn haze_drifts_with_the_trees_wind() {
        let mut sky = crate::sky::SkyState::default();
        sky.weather.wind_speed = 50;
        sky.look.fade = 1.0;
        for script in [None, Some(0.0), Some(90.0), Some(235.0)] {
            sky.script_wind = script;
            let tree = crate::tree::wind_vector(&sky);
            let v = haze_drift_velocity(tree);
            assert!(v.normalize().dot(Vec2::new(tree.x, tree.z)) > 0.9999, "{script:?}: {v} {tree}");
            assert!((v.length() - (22.0 + 1.15 * 50.0)).abs() < 0.5, "{script:?}: {v}");
            // The drift moves the pattern with the wind: the noise input at a point a little
            // downwind later equals the input here now.
            let mut d = HazeDrift::default();
            let before = d.uniform();
            d.advance(v, 1.0);
            for (layer, &(_, rate)) in HAZE_LAYERS.iter().enumerate() {
                let here = layer_input(Vec2::new(500.0, -300.0), layer, before);
                let downwind = layer_input(Vec2::new(500.0, -300.0) + v * rate as f32, layer, d.uniform());
                assert_eq!(here.0, downwind.0, "{script:?} layer {layer}");
                assert!((here.1 - downwind.1).abs().max_element() < 1e-4, "{script:?} layer {layer}");
            }
        }
        // No direction, no drift.
        assert_eq!(haze_drift_velocity(Vec4::new(f32::NAN, 0.0, 0.0, 0.5)), Vec2::ZERO);
        assert_eq!(haze_drift_velocity(Vec4::ZERO), Vec2::ZERO);
    }

    #[test]
    fn ground_haze_responds_to_wind_rain_and_sun_elevation() {
        // Indoors: zero dust and zero mist.
        assert_eq!(compute_ground_haze_densities(false, 1.0, 127, false, 1, 10.0), (0.0, 0.0, 1.0));
        // Dry windy dust storm lifts dust significantly over calm clear weather.
        let (calm_dust, _, calm_boost) = compute_ground_haze_densities(true, 1.0, 40, false, 1, 12.0);
        let (storm_dust, _, storm_boost) = compute_ground_haze_densities(true, 1.0, 130, false, 1, 12.0);
        assert!(storm_dust > calm_dust * 1.4, "storm={storm_dust} calm={calm_dust}");
        assert!(storm_boost > calm_boost);
        // Rain suppresses dry dust and lifts cool mist.
        let (rain_dust, rain_mist, _) = compute_ground_haze_densities(true, 1.0, 50, true, 4, 12.0);
        let (dry_dust, dry_mist, _) = compute_ground_haze_densities(true, 1.0, 50, false, 1, 12.0);
        assert!(rain_dust < dry_dust * 0.25 && rain_mist > dry_mist);
        // Dawn/dusk has stronger valley/water mist than hot dry midday.
        let (_, dawn_mist, _) = compute_ground_haze_densities(true, 1.0, 50, false, 1, 4.0);
        let (_, noon_mist, _) = compute_ground_haze_densities(true, 1.0, 50, false, 1, 55.0);
        assert!(dawn_mist > noon_mist * 2.5, "dawn={dawn_mist} noon={noon_mist}");
    }

    /// #5492: the ground dust and mist follow a stretched weather fade by its fraction, the wind
    /// with them; outside a fade, and in a fade not stretched, they are the shown weather's exactly.
    #[test]
    fn ground_haze_follows_the_weather_fade() {
        use fnv_world::sky::Weather;
        let dry = Weather { form_id: 1, wind_speed: 120, classification: 1, ..Default::default() };
        let rain = Weather { form_id: 2, wind_speed: 40, rainy: true, classification: 4, ..Default::default() };
        let haze = |w: &Weather| compute_ground_haze_densities(true, 1.0, w.wind_speed, w.rainy, w.classification, 20.0);
        let mut sky = crate::sky::SkyState::default();
        sky.weather = rain.clone();
        assert_eq!(blended_ground_haze(&sky, 1.0, 20.0), (haze(&rain), 40.0), "no fade: the weather's own");
        sky.look.prev = Some(dry.clone());
        sky.look.fade = 0.25;
        assert_eq!(blended_ground_haze(&sky, 1.0, 20.0), (haze(&rain), 40.0), "not stretched: the weather shown, as before");
        sky.look.stretched = true;
        sky.look.fade = 0.0;
        assert_eq!(blended_ground_haze(&sky, 1.0, 20.0), (haze(&dry), 120.0), "the fade's start: the weather fading out");
        sky.look.fade = 0.25;
        let ((dust, mist, boost), wind) = blended_ground_haze(&sky, 1.0, 20.0);
        let (d, r) = (haze(&dry), haze(&rain));
        assert!((dust - (d.0 + (r.0 - d.0) * 0.25)).abs() < 1e-9 && (mist - (d.1 + (r.1 - d.1) * 0.25)).abs() < 1e-9 && (boost - (d.2 + (r.2 - d.2) * 0.25)).abs() < 1e-6);
        assert_eq!(wind, 100.0);
        assert!(dust < d.0 && dust > r.0, "the dust settles with the fade");
        sky.look.fade = 1.0;
        assert_eq!(blended_ground_haze(&sky, 1.0, 20.0), (haze(&rain), 40.0), "done: the weather's own");
    }
}
