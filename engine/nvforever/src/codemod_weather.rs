//! Code Mods 0.2 Phase 2A `weather-sky` engine adapter (`engine/nvforever`).
//!
//! Folds active mod weather layers deterministically in ascending
//! `(priority, load_ordinal, mod_id, layer_name)` order with an empty-layer
//! fast path (`SkyState::codemod_override == None`) that leaves vanilla sky,
//! fog, clouds, wind, precipitation, and weather RNG 100% untouched.

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod;
use fnv_codemod::modifiers::{BlendMode, LayerName, OwnerScope};
use fnv_codemod::phase2a::{
    LayerMeta, Phase2aAction, Phase2aCommand, PrecipitationKind, PrecipitationSpec, Rgb,
    WeatherLayerPatch, WeatherStateSnapshot,
};
use fnv_codemod::ScopeEvent;
use nvf_play::codemod_p2a::Phase2aBridge;
use std::collections::{BTreeMap, VecDeque};

use crate::sky::SkyState;
use crate::FlyCam;

/// Hard cap on queued mod lightning flashes.
pub const MAX_CODEMOD_LIGHTNING_QUEUE: usize = 16;
/// Duration of one mod-triggered lightning flash in seconds.
pub const CODEMOD_FLASH_SECS: f32 = 0.45;
/// Bounded count of camera-relative precipitation particles for mod weather.
pub const MAX_PRECIP_PARTICLES: usize = 96;

/// Generate a procedural 64×64 RGBA8 soft Gaussian radial-gradient dust/puff
/// sprite texture whose alpha smoothly reaches exact `0` at every border pixel
/// so billboard quads never show hard square edges.
pub(crate) fn soft_radial_puff_image() -> Image {
    const SIDE: u32 = 64;
    let mut data = vec![0_u8; (SIDE * SIDE * 4) as usize];
    let center = (SIDE as f32 - 1.0) * 0.5;
    let inv = 1.0 / center;
    for y in 0..SIDE {
        for x in 0..SIDE {
            let dx = (x as f32 - center) * inv;
            let dy = (y as f32 - center) * inv;
            let r2 = dx * dx + dy * dy;
            let alpha = if r2 >= 1.0 {
                0.0
            } else {
                let r = r2.sqrt();
                let edge = 1.0 - r * r;
                let edge_smooth = edge * edge;
                ((-r2 * 3.8).exp() * edge_smooth).clamp(0.0, 1.0)
            };
            let idx = ((y * SIDE + x) * 4) as usize;
            data[idx] = 255;
            data[idx + 1] = 255;
            data[idx + 2] = 255;
            data[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    Image::new(
        bevy::render::render_resource::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
    )
}

/// Generate a procedural 32×64 RGBA8 soft tapered streak sprite for rain /
/// rad-storm precipitation, with exact `0` alpha around the entire perimeter.
pub(crate) fn soft_streak_image() -> Image {
    const W: u32 = 32;
    const H: u32 = 64;
    let mut data = vec![0_u8; (W * H * 4) as usize];
    let cx = (W as f32 - 1.0) * 0.5;
    let cy = (H as f32 - 1.0) * 0.5;
    for y in 0..H {
        for x in 0..W {
            let dx = (x as f32 - cx) / cx;
            let dy = (y as f32 - cy) / cy;
            let r2 = dx * dx + dy * dy;
            let alpha = if r2 >= 1.0 {
                0.0
            } else {
                let edge = (1.0 - dx * dx).max(0.0) * (1.0 - dy * dy).max(0.0);
                let gaussian = (-(dx * dx * 8.5 + dy * dy * 2.2)).exp();
                (gaussian * edge).clamp(0.0, 1.0)
            };
            let idx = ((y * W + x) * 4) as usize;
            data[idx] = 255;
            data[idx + 1] = 255;
            data[idx + 2] = 255;
            data[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    Image::new(
        bevy::render::render_resource::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
    )
}

/// Resolved per-frame override installed on [`SkyState::codemod_override`] when
/// at least one `weather-sky` layer is active. `None` on [`SkyState`] is the
/// empty-layer fast path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodemodSkyOverride {
    pub sky_zenith: Option<[f32; 3]>,
    pub sky_horizon: Option<[f32; 3]>,
    pub sky_lower: Option<[f32; 3]>,
    pub sun_color: Option<[f32; 3]>,
    /// Normalized game-space direction towards the sun.
    pub sun_direction_game: Option<[f32; 3]>,
    pub ambient_color: Option<[f32; 3]>,
    pub ambient_intensity: Option<f32>,
    pub directional_color: Option<[f32; 3]>,
    pub directional_intensity: Option<f32>,
    pub rtgi_tint: Option<[f32; 3]>,
    pub rtgi_bounce_multiplier: Option<f32>,
    pub fog_start: Option<f32>,
    pub fog_end: Option<f32>,
    pub fog_density: Option<f32>,
    pub fog_color: Option<[f32; 3]>,
    pub cloud_speed: Option<f32>,
    /// Continuously integrated UV scroll phase (0..1) when `cloud_speed` is overridden.
    pub cloud_phase: f32,
    pub cloud_coverage: Option<f32>,
    pub cloud_opacity: Option<f32>,
    pub cloud_tint: Option<[f32; 3]>,
    /// Unified effective wind vector in game space (units/s).
    pub wind_vector_game: Option<[f32; 3]>,
    pub wind_turbulence: Option<f32>,
    /// `None` = absent (vanilla WTHR precipitation), `Some(None)` = suppress,
    /// `Some(kind)` = active bounded camera-relative precipitation particles.
    pub precipitation: Option<PrecipitationSpec>,
    /// Additive linear flash light from mod `trigger-lightning` calls this frame.
    pub lightning_flash: [f32; 3],
}

#[derive(Clone, Debug)]
pub(crate) struct WeatherLayerEntry {
    load_ordinal: u32,
    spec: LayerMeta,
    patch: WeatherLayerPatch,
}

#[derive(Clone, Debug)]
struct CodemodFlash {
    intensity: f32,
    color: Rgb,
    age: f32,
    light_entity: Option<Entity>,
}

#[derive(Component)]
pub(crate) struct CodemodPrecipTag {
    offset_bevy: Vec3,
    scale: f32,
    threshold: f32,
}

#[derive(Resource, Default)]
pub struct CodemodWeather {
    layers: BTreeMap<(OwnerScope, LayerName), WeatherLayerEntry>,
    cloud_phase: f64,
    flashes: VecDeque<CodemodFlash>,
    precip_entities: Vec<Entity>,
    precip_mesh: Option<Handle<Mesh>>,
    precip_material: Option<Handle<StandardMaterial>>,
    puff_tex: Option<Handle<Image>>,
    streak_tex: Option<Handle<Image>>,
    active_precip_kind: Option<PrecipitationKind>,
    pub lightning_triggered: u32,
}

fn fold_scalar(acc: &mut Option<f32>, base: f32, val: Option<f32>, weight: f32, mode: BlendMode) {
    let Some(v) = val else { return };
    let current = acc.unwrap_or(base);
    let next = mode.apply(f64::from(current), f64::from(weight), f64::from(v)) as f32;
    if next.is_finite() {
        *acc = Some(next);
    }
}

fn fold_rgb(
    acc: &mut Option<[f32; 3]>,
    base: [f32; 3],
    val: Option<Rgb>,
    weight: f32,
    mode: BlendMode,
) {
    let Some(v) = val else { return };
    let current = acc.unwrap_or(base);
    let next = [
        mode.apply(f64::from(current[0]), f64::from(weight), f64::from(v.r)) as f32,
        mode.apply(f64::from(current[1]), f64::from(weight), f64::from(v.g)) as f32,
        mode.apply(f64::from(current[2]), f64::from(weight), f64::from(v.b)) as f32,
    ];
    if next.iter().all(|c| c.is_finite()) {
        *acc = Some([next[0].max(0.0), next[1].max(0.0), next[2].max(0.0)]);
    }
}

fn fold_vec3(
    acc: &mut Option<[f32; 3]>,
    base: [f32; 3],
    val: Option<[f32; 3]>,
    weight: f32,
    mode: BlendMode,
) {
    let Some(v) = val else { return };
    let current = acc.unwrap_or(base);
    let next = [
        mode.apply(f64::from(current[0]), f64::from(weight), f64::from(v[0])) as f32,
        mode.apply(f64::from(current[1]), f64::from(weight), f64::from(v[1])) as f32,
        mode.apply(f64::from(current[2]), f64::from(weight), f64::from(v[2])) as f32,
    ];
    if next.iter().all(|c| c.is_finite()) {
        *acc = Some(next);
    }
}

/// Deterministic base values supplied from the freshly sampled vanilla `SkyState`
/// before folding mod layers.
#[derive(Clone, Copy, Debug)]
pub struct VanillaWeatherBase {
    pub sky_zenith: [f32; 3],
    pub sky_horizon: [f32; 3],
    pub sky_lower: [f32; 3],
    pub sun_color: [f32; 3],
    pub sun_dir_game: [f32; 3],
    pub ambient_color: [f32; 3],
    pub directional_color: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
    pub fog_color: [f32; 3],
    pub cloud_color: [f32; 3],
    pub wind_game: [f32; 3],
}

impl Default for VanillaWeatherBase {
    fn default() -> Self {
        Self {
            sky_zenith: [0.3, 0.5, 0.8],
            sky_horizon: [0.6, 0.7, 0.8],
            sky_lower: [0.4, 0.45, 0.5],
            sun_color: [1.0, 0.95, 0.85],
            sun_dir_game: [0.0, 0.5, 0.866],
            ambient_color: [0.3, 0.3, 0.35],
            directional_color: [1.0, 0.95, 0.85],
            fog_start: 500.0,
            fog_end: 10_000.0,
            fog_color: [0.6, 0.65, 0.7],
            cloud_color: [1.0, 1.0, 1.0],
            wind_game: [0.0, 0.0, 0.0],
        }
    }
}

/// Pure deterministic fold of all active weather layers over `base`.
/// Returns `None` when `layers` is empty AND `lightning_flash == [0.0; 3]`.
pub(crate) fn fold_weather_layers(
    layers: &BTreeMap<(OwnerScope, LayerName), WeatherLayerEntry>,
    base: VanillaWeatherBase,
    cloud_phase: f32,
    lightning_flash: [f32; 3],
) -> Option<CodemodSkyOverride> {
    if layers.is_empty() && lightning_flash == [0.0; 3] {
        return None;
    }
    let mut ordered: Vec<(&(OwnerScope, LayerName), &WeatherLayerEntry)> = layers.iter().collect();
    ordered.sort_by(|((a_owner, a_name), a), ((b_owner, b_name), b)| {
        (a.spec.priority, a.load_ordinal, &a_owner.mod_id, a_name, a_owner).cmp(&(
            b.spec.priority,
            b.load_ordinal,
            &b_owner.mod_id,
            b_name,
            b_owner,
        ))
    });

    let mut out = CodemodSkyOverride {
        cloud_phase,
        lightning_flash,
        ..default()
    };
    for (_, entry) in ordered {
        let w = entry.spec.weight;
        let m = entry.spec.mode;
        let p = &entry.patch;
        fold_rgb(&mut out.sky_zenith, base.sky_zenith, p.sky_zenith, w, m);
        fold_rgb(&mut out.sky_horizon, base.sky_horizon, p.sky_horizon, w, m);
        fold_rgb(&mut out.sky_lower, base.sky_lower, p.sky_lower, w, m);
        fold_rgb(&mut out.sun_color, base.sun_color, p.sun_color, w, m);
        fold_vec3(
            &mut out.sun_direction_game,
            base.sun_dir_game,
            p.sun_direction,
            w,
            m,
        );
        fold_rgb(&mut out.ambient_color, base.ambient_color, p.ambient_color, w, m);
        fold_scalar(&mut out.ambient_intensity, 1.0, p.ambient_intensity, w, m);
        fold_rgb(
            &mut out.directional_color,
            base.directional_color,
            p.directional_color,
            w,
            m,
        );
        fold_scalar(
            &mut out.directional_intensity,
            1.0,
            p.directional_intensity,
            w,
            m,
        );
        fold_rgb(&mut out.rtgi_tint, [1.0, 1.0, 1.0], p.rtgi_tint, w, m);
        fold_scalar(
            &mut out.rtgi_bounce_multiplier,
            1.0,
            p.rtgi_bounce_multiplier,
            w,
            m,
        );
        fold_scalar(&mut out.fog_start, base.fog_start, p.fog_start, w, m);
        fold_scalar(&mut out.fog_end, base.fog_end, p.fog_end, w, m);
        fold_scalar(&mut out.fog_density, 1.0, p.fog_density, w, m);
        fold_rgb(&mut out.fog_color, base.fog_color, p.fog_color, w, m);
        fold_scalar(&mut out.cloud_speed, 1.0, p.cloud_speed, w, m);
        fold_scalar(&mut out.cloud_coverage, 0.5, p.cloud_coverage, w, m);
        fold_scalar(&mut out.cloud_opacity, 1.0, p.cloud_opacity, w, m);
        fold_rgb(&mut out.cloud_tint, base.cloud_color, p.cloud_tint, w, m);
        fold_vec3(&mut out.wind_vector_game, base.wind_game, p.wind_vector, w, m);
        fold_scalar(&mut out.wind_turbulence, 0.0, p.wind_turbulence, w, m);
        if let Some(precip) = p.precipitation {
            if w > 0.0 {
                out.precipitation = Some(precip);
            }
        }
    }

    if let Some(dir) = out.sun_direction_game {
        let v = Vec3::from_array(dir).normalize_or_zero();
        out.sun_direction_game = (v.length_squared() > 1e-6).then_some(v.to_array());
    }
    if let Some(ref mut v) = out.ambient_intensity {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.directional_intensity {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.rtgi_bounce_multiplier {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.fog_start {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.fog_end {
        *v = v.max(out.fog_start.unwrap_or(0.0));
    }
    if let Some(ref mut v) = out.fog_density {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.cloud_speed {
        *v = v.max(0.0);
    }
    if let Some(ref mut v) = out.cloud_coverage {
        *v = v.clamp(0.0, 1.0);
    }
    if let Some(ref mut v) = out.cloud_opacity {
        *v = v.clamp(0.0, 1.0);
    }
    if let Some(ref mut v) = out.wind_turbulence {
        *v = v.max(0.0);
    }
    Some(out)
}

fn flash_envelope(t: f32) -> f32 {
    if !(0.0..CODEMOD_FLASH_SECS).contains(&t) {
        return 0.0;
    }
    let primary = (1.0 - t / 0.14).max(0.0);
    let secondary = 0.55 * (1.0 - (t - 0.24).abs() / 0.08).max(0.0);
    primary.max(secondary)
}

fn precip_style(kind: PrecipitationKind) -> (f32, f32, bool, f32, f32) {
    match kind {
        PrecipitationKind::Rain => (2.0, 24.0, true, 0.40, 0.85),
        PrecipitationKind::Snow => (8.0, 8.0, false, 0.45, 0.90),
        PrecipitationKind::Ash => (10.0, 10.0, false, 0.35, 0.65),
        PrecipitationKind::Sandstorm => (110.0, 68.0, false, 0.22, 0.72),
        PrecipitationKind::RadStorm => (3.0, 28.0, true, 0.42, 0.90),
        PrecipitationKind::None => (1.0, 1.0, false, 0.0, 1.0),
    }
}

fn precip_base_color(spec: PrecipitationSpec) -> Color {
    let (_, _, _, base_alpha, tint_scale) = precip_style(spec.kind);
    Color::LinearRgba(LinearRgba::new(
        (spec.tint.r * tint_scale).clamp(0.0, 1.0),
        (spec.tint.g * tint_scale * 0.88).clamp(0.0, 1.0),
        (spec.tint.b * tint_scale * 0.72).clamp(0.0, 1.0),
        base_alpha,
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn sync_and_fold(
    mut commands: Commands,
    bridge: Option<Res<Phase2aBridge>>,
    mut state: ResMut<CodemodWeather>,
    mut sky: ResMut<SkyState>,
    time: Res<Time>,
    cam: Query<&GlobalTransform, With<FlyCam>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut precip_q: Query<(&mut Transform, &mut CodemodPrecipTag)>,
    mut point_lights: Query<&mut PointLight>,
    underwater: Option<Res<crate::underwater::CameraSubmerged>>,
    surface: Option<Res<crate::surface_weather::WeatherField>>,
) {
    let _timed = crate::codemod_probe::Timed::new(crate::codemod_probe::K::WxNs);
    crate::codemod_probe::add(crate::codemod_probe::K::WxPasses, 1);
    let dt = time.delta_secs().clamp(0.0, 0.25);

    if let Some(bridge) = bridge.as_deref() {
        for action in bridge.drain_weather() {
            match action {
                Phase2aAction::Command(cmd) => match cmd {
                    Phase2aCommand::SetWeatherLayer {
                        owner,
                        load_ordinal,
                        spec,
                        patch,
                    } => {
                        let name = spec.name.clone();
                        state.layers.insert(
                            (owner, name),
                            WeatherLayerEntry {
                                load_ordinal,
                                spec,
                                patch: *patch,
                            },
                        );
                    }
                    Phase2aCommand::ClearWeatherLayer { owner, name } => {
                        state.layers.remove(&(owner, name));
                    }
                    Phase2aCommand::TriggerLightning {
                        pos,
                        intensity,
                        color,
                        ..
                    } => {
                        if state.flashes.len() >= MAX_CODEMOD_LIGHTNING_QUEUE {
                            if let Some(evicted) = state.flashes.pop_front() {
                                if let Some(e) = evicted.light_entity {
                                    commands.entity(e).try_despawn();
                                }
                            }
                        }
                        let bevy_pos = nvf_play::space::to_bevy(pos);
                        let light_entity = if intensity > 0.0 && bevy_pos.is_finite() {
                            Some(
                                commands
                                    .spawn((
                                        PointLight {
                                            color: Color::LinearRgba(LinearRgba::rgb(
                                                color.r, color.g, color.b,
                                            )),
                                            intensity: (intensity * 180_000.0).min(2_000_000.0),
                                            range: 4000.0,
                                            shadow_maps_enabled: false,
                                            ..default()
                                        },
                                        Transform::from_translation(bevy_pos),
                                    ))
                                    .id(),
                            )
                        } else {
                            None
                        };
                        state.flashes.push_back(CodemodFlash {
                            intensity,
                            color,
                            age: 0.0,
                            light_entity,
                        });
                        state.lightning_triggered += 1;
                    }
                    _ => {}
                },
                Phase2aAction::Scope(event) => match event {
                    ScopeEvent::LayersCleared { owner, name, .. } => {
                        state.layers.remove(&(owner, name));
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        state.layers.retain(|(o, _), _| o != &owner);
                    }
                    ScopeEvent::HandlesReleased { .. } => {}
                },
            }
        }
    }

    // Advance mod lightning flash queue without touching vanilla WeatherFx RNG.
    let mut flash_rgb = [0.0_f32; 3];
    let mut expired_lights = Vec::new();
    state.flashes.retain_mut(|f| {
        let env = flash_envelope(f.age) * f.intensity;
        flash_rgb[0] += f.color.r * env * 0.65;
        flash_rgb[1] += f.color.g * env * 0.65;
        flash_rgb[2] += f.color.b * env * 0.65;
        if let Some(e) = f.light_entity {
            if let Ok(mut pl) = point_lights.get_mut(e) {
                pl.intensity = (env * 180_000.0).min(2_000_000.0);
            }
        }
        f.age += dt;
        let alive = f.age < CODEMOD_FLASH_SECS;
        if !alive {
            if let Some(e) = f.light_entity.take() {
                expired_lights.push(e);
            }
        }
        alive
    });
    for e in expired_lights {
        commands.entity(e).try_despawn();
    }

    // Clear previous override before sampling vanilla base so folding is always from fresh vanilla!
    let previous = sky.codemod_override.take();

    let next_override = if state.layers.is_empty() && flash_rgb == [0.0; 3] {
        None
    } else {
        // The fold starts from the weather by the game's fade, as a mod reads it (the snapshot
        // below): its folded fog and wind are what the snapshot gives back, the same with the
        // graphics rows on or off. A layer that patches a colour with a weight under 1 or a blend
        // over the base so blends with the game's fade, which in a stretched fade runs up to 90 s
        // ahead of the drawn one; the fields no layer patches follow the drawn fade [design, #5492:
        // the pull request author's decision, 15 Dec 2026].
        let fog_base = sky.game_fog().unwrap_or((500.0, 10_000.0, 1.0));
        let wind_bevy = crate::wind_dust::game_wind_velocity(&sky).unwrap_or(Vec2::ZERO);
        let base = VanillaWeatherBase {
            sky_zenith: sky.game_color(fnv_world::sky::ColorType::SkyUpper),
            sky_horizon: sky.game_color(fnv_world::sky::ColorType::Horizon),
            sky_lower: sky.game_color(fnv_world::sky::ColorType::SkyLower),
            sun_color: sky.game_color(fnv_world::sky::ColorType::Sun),
            sun_dir_game: sky.sun_dir_game(),
            ambient_color: sky.game_color(fnv_world::sky::ColorType::Ambient),
            directional_color: sky.game_color(fnv_world::sky::ColorType::Sunlight),
            fog_start: fog_base.0,
            fog_end: fog_base.1,
            fog_color: sky.game_color(fnv_world::sky::ColorType::Fog),
            cloud_color: sky.cloud_color_for(&sky.weather, 0),
            wind_game: [wind_bevy.x, -wind_bevy.y, 0.0],
        };
        fold_weather_layers(&state.layers, base, state.cloud_phase as f32, flash_rgb).map(|mut folded| {
            // Integrate cloud phase continuously using the folded cloud_speed.
            let eff_speed = folded.cloud_speed.unwrap_or(1.0);
            if eff_speed.is_finite() {
                state.cloud_phase =
                    (state.cloud_phase + f64::from(dt) * f64::from(eff_speed) * 0.015)
                        .rem_euclid(1.0);
            }
            folded.cloud_phase = state.cloud_phase as f32;
            Box::new(folded)
        })
    };

    if crate::codemod_probe::on() {
        crate::codemod_probe::add(crate::codemod_probe::K::WxLayers, state.layers.len() as u64);
        if next_override.is_some() {
            crate::codemod_probe::add(crate::codemod_probe::K::WxOverride, 1);
        }
        if previous != next_override {
            crate::codemod_probe::add(crate::codemod_probe::K::WxRefresh, 1);
            // Only the cloud phase differs: the same override with last frame's phase.
            if let (Some(p), Some(n)) = (&previous, &next_override) {
                let mut p = (**p).clone();
                p.cloud_phase = n.cloud_phase;
                if p == **n {
                    crate::codemod_probe::add(crate::codemod_probe::K::WxPhaseOnly, 1);
                }
            }
        }
    }
    if previous != next_override {
        sky.refresh();
    }
    sky.codemod_override = next_override;

    // Drive bounded camera-relative precipitation particles when a mod specifies one.
    let field = surface.as_deref().filter(|f| f.enabled());
    // [design] A passing front keeps a fixed pool of streaks. Sample each
    // streak at its ground position instead of reallocating the pool as
    // density changes. Explicit precipitation overrides retain priority.
    let front_rain = field.and_then(|f| f.nearby_rain()).filter(|_| {
        sky.codemod_override.as_deref().and_then(|o| o.precipitation).is_none()
            && !sky.raining()
    });
    let active_precip = if sky.interior.is_none() {
        sky.codemod_override
            .as_deref()
            .and_then(|o| o.precipitation)
            .filter(|p| p.kind != PrecipitationKind::None && p.density > 0.0)
            .or_else(|| front_rain.map(|density| PrecipitationSpec {
                kind: PrecipitationKind::Rain,
                density,
                speed: 1.0,
                tint: Rgb::new(0.77, 0.83, 0.93),
            }))
    } else {
        None
    };

    if let Some(spec) = active_precip {
        let want_count = if front_rain.is_some() {
            48
        } else {
            ((spec.density.clamp(0.0, 2.0) * 48.0).round() as usize).clamp(8, MAX_PRECIP_PARTICLES)
        };
        if state.active_precip_kind != Some(spec.kind) || state.precip_entities.len() != want_count {
            for e in state.precip_entities.drain(..) {
                commands.entity(e).try_despawn();
            }
            let (w, h, use_streak, _, _) = precip_style(spec.kind);
            let tex = if use_streak {
                state
                    .streak_tex
                    .get_or_insert_with(|| images.add(soft_streak_image()))
                    .clone()
            } else {
                state
                    .puff_tex
                    .get_or_insert_with(|| images.add(soft_radial_puff_image()))
                    .clone()
            };
            let mesh = meshes.add(Rectangle::new(w, h));
            let mat = materials.add(StandardMaterial {
                base_color: precip_base_color(spec),
                base_color_texture: Some(tex),
                emissive: LinearRgba::BLACK,
                alpha_mode: AlphaMode::Blend,
                unlit: true,
                double_sided: true,
                cull_mode: None,
                ..default()
            });
            state.precip_mesh = Some(mesh.clone());
            state.precip_material = Some(mat.clone());
            state.active_precip_kind = Some(spec.kind);
            for i in 0..want_count {
                let s = (i as u32).wrapping_mul(2_654_435_761) ^ 0x9E37_79B9;
                let mut bx = ((s & 0xFF) as f32 / 255.0 - 0.5) * 900.0;
                let by = (((s >> 8) & 0xFF) as f32 / 255.0 - 0.30) * 320.0;
                let mut bz = (((s >> 16) & 0xFF) as f32 / 255.0 - 0.5) * 900.0;
                // Keep soft dust/rain puffs outside the immediate lens radius.
                let horiz2 = bx * bx + bz * bz;
                if horiz2 < 110.0 * 110.0 {
                    let sign_x = if bx >= 0.0 { 1.0 } else { -1.0 };
                    bx += sign_x * 130.0;
                    bz -= 110.0;
                }
                let scale = 0.70 + (((s >> 24) & 0xFF) as f32 / 255.0) * 0.95;
                let entity = commands
                    .spawn((
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_xyz(bx, by, bz).with_scale(Vec3::splat(scale)),
                        NotShadowCaster,
                        CodemodPrecipTag {
                            offset_bevy: Vec3::new(bx, by, bz),
                            threshold: (i as f32 + 0.5) / want_count as f32,
                            scale,
                        },
                    ))
                    .id();
                state.precip_entities.push(entity);
            }
        } else if let Some(handle) = state.precip_material.as_ref() {
            let next_color = precip_base_color(spec);
            if materials.get(handle).is_some_and(|m| m.base_color != next_color) {
                if let Some(mut mat) = materials.get_mut(handle) {
                    mat.base_color = next_color;
                }
            }
        }
        if let Ok(cam_gt) = cam.single() {
            let (_, cam_rot, cam_pos) = cam_gt.to_scale_rotation_translation();
            let wind_game = field.map(|f| [f.wind[0], f.wind[1], 0.0]).or_else(|| sky
                .codemod_override
                .as_deref()
                .and_then(|o| o.wind_vector_game))
                .unwrap_or([40.0, 0.0, 0.0]);
            let fall = match spec.kind {
                PrecipitationKind::Rain => -420.0 * spec.speed,
                PrecipitationKind::Snow | PrecipitationKind::Ash => -65.0 * spec.speed,
                PrecipitationKind::Sandstorm => -18.0 * spec.speed,
                PrecipitationKind::RadStorm => -240.0 * spec.speed,
                PrecipitationKind::None => 0.0,
            };
            let vel_bevy = nvf_play::space::to_bevy([
                wind_game[0] * spec.speed,
                wind_game[1] * spec.speed,
                fall,
            ]);
            let is_streak = matches!(
                spec.kind,
                PrecipitationKind::Rain | PrecipitationKind::RadStorm
            );
            for (mut tf, mut tag) in &mut precip_q {
                let step = vel_bevy * dt;
                if step.is_finite() {
                    tag.offset_bevy += step;
                }
                if !tag.offset_bevy.is_finite() {
                    tag.offset_bevy = Vec3::ZERO;
                }
                if tag.offset_bevy.x > 450.0 {
                    tag.offset_bevy.x -= 900.0;
                } else if tag.offset_bevy.x < -450.0 {
                    tag.offset_bevy.x += 900.0;
                }
                if tag.offset_bevy.z > 450.0 {
                    tag.offset_bevy.z -= 900.0;
                } else if tag.offset_bevy.z < -450.0 {
                    tag.offset_bevy.z += 900.0;
                }
                if tag.offset_bevy.y < -95.0 {
                    tag.offset_bevy.y += 320.0;
                } else if tag.offset_bevy.y > 225.0 {
                    tag.offset_bevy.y -= 320.0;
                }
                let world_pos = cam_pos + tag.offset_bevy;
                if !world_pos.is_finite() || !tag.scale.is_finite() || !cam_rot.is_finite() {
                    continue;
                }
                tf.translation = world_pos;
                let visible = field.and_then(|f| f.local(world_pos)).is_none_or(|c| {
                    world_pos.y > c.ground_height && c.exposure > 0.0
                        && (spec.kind != PrecipitationKind::Rain || c.rain > 0.0)
                        && (front_rain.is_none() || c.rain >= tag.threshold)
                });
                tf.scale = Vec3::splat(if visible { tag.scale.clamp(0.1, 10.0) } else { 0.0 });
                if is_streak {
                    let to_cam = Vec3::new(cam_pos.x - world_pos.x, 0.0, cam_pos.z - world_pos.z);
                    let yaw = to_cam.x.atan2(to_cam.z);
                    if yaw.is_finite() {
                        tf.rotation = Quat::from_rotation_y(yaw);
                    }
                } else {
                    tf.rotation = cam_rot;
                }
            }
        }
    } else if !state.precip_entities.is_empty() {
        for e in state.precip_entities.drain(..) {
            commands.entity(e).try_despawn();
        }
        state.active_precip_kind = None;
    }

    // Publish live effective weather state snapshot back to Phase2aBridge.
    if let Some(bridge) = bridge.as_deref() {
        // The game's weather fade throughout: a mod sees the same with the graphics rows on or off
        // [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
        let fog_range = sky.game_fog().unwrap_or((0.0, 0.0, 0.0));
        let wind_bevy = crate::wind_dust::game_wind_velocity(&sky).unwrap_or(Vec2::ZERO);
        let eff_wind = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.wind_vector_game)
            .unwrap_or([wind_bevy.x, -wind_bevy.y, 0.0]);
        let eff_precip = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.precipitation.map(|p| p.kind))
            .unwrap_or_else(|| {
                if sky.weather.rainy || sky.weather.classification & 0x08 != 0 {
                    PrecipitationKind::Rain
                } else if sky.weather.classification & 0x10 != 0 {
                    PrecipitationKind::Snow
                } else {
                    PrecipitationKind::None
                }
            });
        let eff_fog_density = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.fog_density)
            .unwrap_or(fog_range.2);
        let eff_cloud_cov = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.cloud_coverage)
            .unwrap_or(0.5);
        bridge.publish_weather_state(WeatherStateSnapshot {
            current_weather_id: (sky.weather.form_id != 0).then_some(sky.weather.form_id),
            outgoing_weather_id: sky
                .prev
                .as_ref()
                .and_then(|w| (w.form_id != 0).then_some(w.form_id)),
            transition: sky.fade,
            effective_wind: eff_wind,
            effective_fog_start: fog_range.0,
            effective_fog_end: fog_range.1,
            effective_fog_density: eff_fog_density,
            effective_cloud_coverage: eff_cloud_cov,
            effective_precipitation: eff_precip,
            is_interior: sky.interior.is_some(),
            is_underwater: underwater.as_deref().is_some_and(|u| u.0),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};

    fn owner(id: &str, gen: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(gen),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn empty_weather_layers_take_fast_path() {
        let layers = BTreeMap::new();
        assert!(fold_weather_layers(&layers, VanillaWeatherBase::default(), 0.0, [0.0; 3]).is_none());
    }

    #[test]
    fn weather_layers_fold_deterministically_by_priority_and_blend_mode() {
        let mut layers = BTreeMap::new();
        let a = owner("mod-a", 1);
        let b = owner("mod-b", 1);
        let base_name = LayerName::new("dust").unwrap();
        let boost_name = LayerName::new("boost").unwrap();
        layers.insert(
            (a.clone(), base_name.clone()),
            WeatherLayerEntry {
                load_ordinal: 0,
                spec: LayerMeta {
                    name: base_name,
                    priority: 5,
                    weight: 1.0,
                    mode: BlendMode::Override,
                },
                patch: WeatherLayerPatch {
                    fog_start: Some(200.0),
                    fog_end: Some(2000.0),
                    fog_color: Some(Rgb::new(0.8, 0.5, 0.2)),
                    wind_vector: Some([100.0, 0.0, 0.0]),
                    precipitation: Some(PrecipitationSpec {
                        kind: PrecipitationKind::Sandstorm,
                        density: 0.75,
                        speed: 1.2,
                        tint: Rgb::new(0.85, 0.65, 0.35),
                    }),
                    ..default()
                },
            },
        );
        layers.insert(
            (b, boost_name.clone()),
            WeatherLayerEntry {
                load_ordinal: 1,
                spec: LayerMeta {
                    name: boost_name,
                    priority: 10,
                    weight: 0.5,
                    mode: BlendMode::Multiply,
                },
                patch: WeatherLayerPatch {
                    fog_end: Some(0.5), // 2000 * (1 + 0.5*(0.5 - 1)) = 1500
                    ..default()
                },
            },
        );

        let folded =
            fold_weather_layers(&layers, VanillaWeatherBase::default(), 0.25, [0.0; 3]).unwrap();
        assert_eq!(folded.fog_start, Some(200.0));
        assert!((folded.fog_end.unwrap() - 1500.0).abs() < 1e-3);
        assert_eq!(folded.wind_vector_game, Some([100.0, 0.0, 0.0]));
        assert_eq!(
            folded.precipitation.unwrap().kind,
            PrecipitationKind::Sandstorm
        );
        assert_eq!(folded.cloud_phase, 0.25);

        // Removing all layers restores the empty fast path immediately.
        layers.clear();
        assert!(fold_weather_layers(&layers, VanillaWeatherBase::default(), 0.0, [0.0; 3]).is_none());
    }

    #[test]
    fn procedural_sprite_textures_have_soft_center_and_zero_border_alpha() {
        for (img, w, h) in [
            (soft_radial_puff_image(), 64_usize, 64_usize),
            (soft_streak_image(), 32_usize, 64_usize),
        ] {
            let bytes = img.data.as_deref().expect("RGBA8 data");
            assert_eq!(bytes.len(), w * h * 4);
            let center_alpha = bytes[((h / 2) * w + (w / 2)) * 4 + 3];
            assert!(center_alpha > 200, "center alpha should be bright: {center_alpha}");
            for x in 0..w {
                assert_eq!(bytes[x * 4 + 3], 0, "top edge alpha must be 0");
                assert_eq!(bytes[((h - 1) * w + x) * 4 + 3], 0, "bottom edge alpha must be 0");
            }
            for y in 0..h {
                assert_eq!(bytes[(y * w) * 4 + 3], 0, "left edge alpha must be 0");
                assert_eq!(bytes[(y * w + (w - 1)) * 4 + 3], 0, "right edge alpha must be 0");
            }
        }
    }

    #[test]
    fn weather_bridge_preserves_clear_then_set_action_order() {
        use nvf_play::codemod_p2a::fnv_codemod::phase2a::Phase2aHost;

        let bridge = Phase2aBridge::default();
        let o = owner("storm-mod", 1);
        let name = LayerName::new("storm").unwrap();
        let meta = LayerMeta {
            name: name.clone(),
            priority: 5,
            weight: 1.0,
            mode: BlendMode::Override,
        };
        bridge.apply_action(Phase2aAction::Command(Phase2aCommand::SetWeatherLayer {
            owner: o.clone(),
            load_ordinal: 0,
            spec: meta.clone(),
            patch: Box::new(WeatherLayerPatch {
                fog_end: Some(1200.0),
                ..default()
            }),
        }));
        bridge.apply_action(Phase2aAction::Scope(ScopeEvent::LayersCleared {
            owner: o.clone(),
            name: name.clone(),
            targets: Vec::new(),
        }));
        bridge.apply_action(Phase2aAction::Command(Phase2aCommand::SetWeatherLayer {
            owner: o.clone(),
            load_ordinal: 0,
            spec: meta,
            patch: Box::new(WeatherLayerPatch {
                fog_end: Some(2400.0),
                ..default()
            }),
        }));

        let mut layers: BTreeMap<(OwnerScope, LayerName), WeatherLayerEntry> = BTreeMap::new();
        for action in bridge.drain_weather() {
            match action {
                Phase2aAction::Command(Phase2aCommand::SetWeatherLayer {
                    owner,
                    load_ordinal,
                    spec,
                    patch,
                }) => {
                    let key = (owner, spec.name.clone());
                    layers.insert(
                        key,
                        WeatherLayerEntry {
                            load_ordinal,
                            spec,
                            patch: *patch,
                        },
                    );
                }
                Phase2aAction::Scope(ScopeEvent::LayersCleared { owner, name, .. }) => {
                    layers.remove(&(owner, name));
                }
                _ => {}
            }
        }
        let folded =
            fold_weather_layers(&layers, VanillaWeatherBase::default(), 0.0, [0.0; 3]).unwrap();
        assert_eq!(folded.fog_end, Some(2400.0));
    }

    #[test]
    fn replacing_precip_tint_at_same_kind_and_count_updates_active_material() {
        use nvf_play::codemod_p2a::fnv_codemod::phase2a::Phase2aHost;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<CodemodWeather>()
            .init_resource::<SkyState>()
            .insert_resource(Phase2aBridge::default())
            .add_systems(Update, sync_and_fold);

        let o = owner("tint-mod", 1);
        let name = LayerName::new("precip").unwrap();
        let meta = LayerMeta {
            name: name.clone(),
            priority: 5,
            weight: 1.0,
            mode: BlendMode::Override,
        };
        let push = |app: &mut App, density: f32, tint: Rgb| {
            let bridge = app.world().resource::<Phase2aBridge>();
            bridge.apply_action(Phase2aAction::Command(Phase2aCommand::SetWeatherLayer {
                owner: o.clone(),
                load_ordinal: 0,
                spec: meta.clone(),
                patch: Box::new(WeatherLayerPatch {
                    precipitation: Some(PrecipitationSpec {
                        kind: PrecipitationKind::Rain,
                        density,
                        speed: 1.0,
                        tint,
                    }),
                    ..default()
                }),
            }));
            app.update();
        };
        let mat_color = |app: &App| {
            let handle = app.world().resource::<CodemodWeather>().precip_material.clone().unwrap();
            app.world().resource::<Assets<StandardMaterial>>().get(&handle).unwrap().base_color
        };

        // Initial red precipitation at density 0.5.
        push(&mut app, 0.5, Rgb::new(1.0, 0.0, 0.0));
        let initial_entities = app.world().resource::<CodemodWeather>().precip_entities.clone();
        assert!(!initial_entities.is_empty());
        let red_color = mat_color(&app).to_linear();
        assert!(red_color.red > 0.5 && red_color.blue == 0.0);

        // Replace with blue tint at identical kind and density (particle count unchanged).
        push(&mut app, 0.5, Rgb::new(0.0, 0.0, 1.0));
        assert_eq!(app.world().resource::<CodemodWeather>().precip_entities, initial_entities, "particles are reused");
        let updated_blue = mat_color(&app);

        // Force a count-changing rebuild with the same blue tint and compare exact RGB.
        push(&mut app, 1.0, Rgb::new(0.0, 0.0, 1.0));
        assert_ne!(app.world().resource::<CodemodWeather>().precip_entities.len(), initial_entities.len());
        let rebuilt_blue = mat_color(&app);
        assert_eq!(updated_blue, rebuilt_blue, "in-place tint update must match a full rebuild");
    }
}
