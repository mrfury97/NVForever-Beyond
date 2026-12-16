//! Procedural HDR sky/horizon/ground/interior cubemap IBL (the Physical lighting row).
//!
//! With Physical lighting on, Bevy's flat `ambient::ambient_light` is bypassed in
//! world views in favour of [`EnvironmentMapLight`] cubemaps (`Rgba16Float`, `LayerMajor`)
//! synthesized from [`SkyState`](crate::sky::SkyState):
//! - Outdoors: normalized sky-dome zenith/lower/horizon irradiance + sunlit Mojave ground
//!   bounce (for diffuse IBL) plus an HDR solar aureole and disc (for GGX specular IBL).
//! - Indoors: cell ambient ceiling/floor bounce + directional room highlight lobe.
//!
//! Cubemap `Handle<Image>` assets are allocated once and kept bound on every world camera;
//! subsequent updates stream all 6 faces and all mip levels directly into the existing GPU
//! textures via [`RenderQueue::write_texture`] in `RenderSystems::PrepareResources` so
//! `RenderAssets<GpuImage>` never drops the handles or skips mips on rebuild frames.

use crate::fly::FlyCam;
use crate::reflection::ReflectionCamera;
use crate::scope_view::LensCamera;
use crate::sky::{AMBIENT_SHARE, INTERIOR_AMBIENT_SHARE, SkyState, interior_light_from, light_unit};
use crate::world::game_to_bevy;
use bevy::asset::{RenderAssetUsages, load_internal_asset, uuid_handle};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::EnvironmentMapLight;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_cube, texture_storage_2d_array, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    FilterMode, Origin3d, PipelineCache, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, ShaderType, StorageTextureAccess, TexelCopyBufferLayout, TexelCopyTextureInfo,
    TextureAspect, TextureDataOrder, TextureDescriptor, TextureDimension, TextureFormat,
    TextureId, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
    TextureViewDimension, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use fnv_world::sky::{ColorType, smoothstep};
use std::f32::consts::TAU;

const CLOUD_IBL_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("5d1a9e3c-74b8-4c1f-9a2e-8b3d6f40c1e7");
/// Frames between periodic GPU cloud-IBL refreshes while outdoors (~5 Hz at 60 fps).
const CLOUD_IBL_REFRESH_INTERVAL: u32 = 12;

const DIFFUSE_SIZE: u32 = 16;
const SPECULAR_SIZE: u32 = 32;
const SPECULAR_MIPS: u32 = 5;
const SKY_LUT_SIZE: usize = 16;
const BYTES_PER_TEXEL: u32 = 8;

fn cubemap_total_bytes(size: u32, mips: u32) -> usize {
    (0..mips).map(|m| (size >> m).max(1).pow(2)).sum::<u32>() as usize * 6 * BYTES_PER_TEXEL as usize
}

/// Live overlay tuning multiplier for Physical Sky IBL (`physical_ibl.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PhysicalIblTuning {
    pub intensity_scale: f32,
}

impl Default for PhysicalIblTuning {
    fn default() -> Self {
        Self { intensity_scale: 1.0 }
    }
}

pub struct PhysicalIblPlugin;

impl Plugin for PhysicalIblPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PhysicalIblTuning>();
        load_internal_asset!(app, CLOUD_IBL_SHADER_HANDLE, "cloud_ibl.wesl", |s, _| {
            Shader::from_wgsl(s, "embedded://nvforever/cloud_ibl.wesl")
        });
        if !nvf_assets::authored::physical_pbr() {
            return;
        }
        app.init_resource::<PhysicalIblState>().add_systems(
            Update,
            update_physical_ibl
                .after(crate::sky::update_sky)
                .after(crate::emittance::update_emittance)
                .after(crate::reflection_sky::produce),
        );
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .init_resource::<PhysicalIblUpload>()
                .add_systems(RenderStartup, init_cloud_ibl_gpu)
                .add_systems(ExtractSchedule, extract_physical_ibl)
                .add_systems(
                    Render,
                    write_physical_ibl
                        .in_set(RenderSystems::PrepareResources)
                        .after(crate::cloud_archetypes::prepare_cloud_archetype),
                )
                .add_systems(
                    Core3d,
                    compute_cloud_ibl
                        .after(Core3dSystems::Prepass)
                        .after(crate::cloud_archetypes::compute_cloud_shadow_field)
                        .before(Core3dSystems::MainPass),
                );
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct PhysicalIblState {
    last: Option<IblParams>,
    diffuse: Option<Handle<Image>>,
    specular: Option<Handle<Image>>,
    diff_bytes: Vec<u8>,
    spec_bytes: Vec<u8>,
    /// Unfiltered clear-sky + ground cubemap (`32×32×6`, no sun disc) used by the GPU
    /// cloud-aware sky IBL pass (`cloud_ibl.wesl`, Bauer 2019 slides 66-68).
    base_sky_bytes: Vec<u8>,
    sun_color: Vec4,
    sun_dir: Vec4,
    cam_pos: Vec3,
    outdoors: bool,
    /// Incremented on every in-place rebuild after initial `Image` asset creation.
    sent: u64,
    /// Incremented on every rebuild including initial creation (drives `base_sky_tex` upload).
    base_sent: u64,
    /// The first camera given the sky's light was logged (once a run).
    attached_logged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum IblParams {
    Outdoors {
        zenith: Vec3,
        mid: Vec3,
        horizon: Vec3,
        ambient: Vec3,
        sun_color: Vec3,
        sun_dir: Vec3,
        flash: Vec3,
        clearness: f32,
        /// The physical sky's twilight glow colours (sky.rs `SkyState::twilight_colours`, the
        /// weather's own), added to the physical sky table as the dome adds them
        /// (`atmo_luts::twilight_glow`).
        twilight: crate::atmo_luts::TwilightColours,
    },
    Indoors {
        ambient: Vec3,
        dir_color: Vec3,
        dir_to_light: Vec3,
    },
}

impl IblParams {
    #[cfg(test)]
    fn from_sky(sky: &SkyState) -> Self {
        Self::from_sky_with_daylight(sky, 0.0)
    }

    pub(crate) fn from_sky_with_daylight(sky: &SkyState, daylight_luma: f32) -> Self {
        if let Some(l) = sky.interior {
            let day_lift = 1.0 + 0.45 * daylight_luma.clamp(0.0, 1.0);
            let ambient = Vec3::from_array(l.ambient.map(fnv_world::sky::srgb_to_linear)) * (INTERIOR_AMBIENT_SHARE * day_lift);
            let dir_color = Vec3::from_array(l.directional.map(fnv_world::sky::srgb_to_linear)) * (l.directional_fade.clamp(0.0, 1.0) * day_lift);
            let dir_to_light = (game_to_bevy().rotation * interior_light_from(l.directional_rotation_xy, l.directional_rotation_z))
                .normalize_or(Vec3::Y);
            Self::Indoors { ambient, dir_color, dir_to_light }
        } else {
            let zenith = Vec3::from_array(sky.color(ColorType::SkyUpper));
            let mid = Vec3::from_array(sky.color(ColorType::SkyLower));
            let horizon = Vec3::from_array(sky.color(ColorType::Horizon));
            let ambient = Vec3::from_array(sky.color(ColorType::Ambient));
            let clearness = sky.physical_sky_clearness();
            let sun_color = Vec3::from_array(sky.physical_sun_color()) * sky.sun_scale();
            let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
            let flash = Vec3::from_array(sky.flash);
            let twilight = sky.twilight_colours();
            Self::Outdoors { zenith, mid, horizon, ambient, sun_color, sun_dir, flash, clearness, twilight }
        }
    }

    fn needs_rebuild(self, prev: Option<Self>) -> bool {
        let Some(prev) = prev else { return true };
        match (self, prev) {
            (
                Self::Outdoors { zenith: z1, mid: m1, horizon: h1, ambient: a1, sun_color: sc1, sun_dir: sd1, flash: f1, clearness: c1, twilight: t1 },
                Self::Outdoors { zenith: z2, mid: m2, horizon: h2, ambient: a2, sun_color: sc2, sun_dir: sd2, flash: f2, clearness: c2, twilight: t2 },
            ) => {
                let d = |x: Vec3, y: Vec3| (x - y).abs().max_element() > 0.008;
                d(z1, z2) || d(m1, m2) || d(h1, h2) || d(a1, a2) || d(sc1, sc2) || d(f1, f2) || d(t1.horizon, t2.horizon) || d(t1.upper, t2.upper) || (c1 - c2).abs() > 0.02 || sd1.dot(sd2) < 0.9985
            }
            (
                Self::Indoors { ambient: a1, dir_color: d1, dir_to_light: l1 },
                Self::Indoors { ambient: a2, dir_color: d2, dir_to_light: l2 },
            ) => (a1 - a2).abs().max_element() > 0.008 || (d1 - d2).abs().max_element() > 0.008 || l1.dot(l2) < 0.9985,
            _ => true,
        }
    }
}

struct CompiledEnvironment {
    outdoors: bool,
    horizon: Vec3,
    mid: Vec3,
    zenith: Vec3,
    sky_scale: Vec3,
    target_sky: Vec3,
    ground: Vec3,
    sun_color: Vec3,
    sun_dir: Vec3,
    dir_color: Vec3,
    dir_to_light: Vec3,
    sky_lut: Option<Box<[[Vec3; 256]; 6]>>,
}

const OUTDOOR_IBL_SCALE: f32 = 0.62;
const INDOOR_IBL_SCALE: f32 = 0.45;

/// Heights of the sun (the Bevy y of the direction toward it) bounding the outdoor cube's
/// twilight: below `NIGHT_SUN_Y` the cube holds the night fill in full, from `DAY_FULL_SUN_Y`
/// up the day sky alone (`day_vis` in [`CompiledEnvironment::new`]) [design].
const NIGHT_SUN_Y: f32 = -0.14;
const DAY_FULL_SUN_Y: f32 = 0.06;
/// Share of the weather's sky fill (`target_sky`, its Ambient colour at the outdoor scale)
/// the outdoor cube adds at night: the stand-in for the moon- and starlit night sky, which
/// the physical sky (`eval_physical_sky`) leaves almost black [design].
const NIGHT_FILL_SHARE: f32 = 0.75;
/// Where the twilight fill hands over between the weather's flat Ambient colour and the
/// physical sky's own light ([`twilight_fill`]): the physical sky's upward average over the
/// night fill, by luminance, at which the fill starts to take the physical sky's direction
/// and colour, and at which it has taken them fully [design: a look choice, to be fitted by
/// picture; raise both to keep the flat Ambient colour later into dusk, lower them to let
/// the sky's colour reach deeper into the night].
const SKY_FILL_PRESENCE: (f32, f32) = (0.05, 0.35);

/// Rec. 709 luminance of a linear colour.
fn luma(v: Vec3) -> f32 {
    v.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// The weather's sky fill in the outdoor cube under the physical sky, as `(gain, flat)`: the
/// fill toward a direction is `phys(dir) * gain + flat`, where `phys` is the physical sky
/// there and `phys_up_avg` its cosine-weighted upward average ([`lut_cosine_average`]).
///
/// How bright the fill is stays the weather's: its average luminance is always that of the
/// night fill (`target_sky * NIGHT_FILL_SHARE`) times `1 - day_vis`, as when it was a flat
/// wash. Its direction and colour come from the physical sky while that sky still holds
/// light against the night fill (`SKY_FILL_PRESENCE`), so at dusk it is bright toward the
/// sunset horizon and takes the upper sky's colour from above; only as the physical sky runs
/// out toward night does it become the weather's flat Ambient colour from every direction,
/// as before. Zero by day (`day_vis` 1) [design].
fn twilight_fill(target_sky: Vec3, phys_up_avg: Vec3, day_vis: f32) -> (f32, Vec3) {
    let amount = (1.0 - day_vis).clamp(0.0, 1.0);
    if amount <= 0.0 {
        return (0.0, Vec3::ZERO);
    }
    let night_fill = target_sky * NIGHT_FILL_SHARE;
    let night_luma = luma(night_fill);
    let sky_luma = luma(phys_up_avg);
    let presence = if night_luma > 1e-6 && sky_luma > 1e-6 {
        smoothstep(SKY_FILL_PRESENCE.0, SKY_FILL_PRESENCE.1, sky_luma / night_luma)
    } else {
        0.0
    };
    let gain = if presence > 0.0 { night_luma * amount * presence / sky_luma } else { 0.0 };
    (gain, night_fill * (amount * (1.0 - presence)))
}

/// The world direction of sky-table texel `(x, y)` on cube face `face`.
fn lut_texel_dir(face: u32, x: usize, y: usize) -> Vec3 {
    let u = (x as f32 + 0.5) / SKY_LUT_SIZE as f32;
    let v = (y as f32 + 0.5) / SKY_LUT_SIZE as f32;
    cube_to_world(sample_cube_dir(u, v, face))
}

/// Cosine-weighted average of a sky table over the hemisphere about `n`, each texel weighted
/// by its solid angle (`(1 + s² + t²)^-3/2` on a cube face) and by `max(dir·n, 0)`: the
/// radiance which, times π, is the irradiance a surface facing `n` receives from the table.
fn lut_cosine_average(lut: &[[Vec3; 256]; 6], n: Vec3) -> Vec3 {
    let mut sum = Vec3::ZERO;
    let mut weight = 0.0f32;
    for face in 0..6u32 {
        for y in 0..SKY_LUT_SIZE {
            let tc = 2.0 * (y as f32 + 0.5) / SKY_LUT_SIZE as f32 - 1.0;
            for x in 0..SKY_LUT_SIZE {
                let cos = lut_texel_dir(face, x, y).dot(n);
                if cos <= 0.0 {
                    continue;
                }
                let sc = 2.0 * (x as f32 + 0.5) / SKY_LUT_SIZE as f32 - 1.0;
                let w = cos * (1.0 + sc * sc + tc * tc).powf(-1.5);
                sum += lut[face as usize][y * SKY_LUT_SIZE + x] * w;
                weight += w;
            }
        }
    }
    if weight > 0.0 { sum / weight } else { Vec3::ZERO }
}

fn sample_cube_lut(lut: &[[Vec3; 256]; 6], dir: Vec3) -> Vec3 {
    let c = Vec3::new(dir.x, dir.y, -dir.z);
    let (ax, ay, az) = (c.x.abs(), c.y.abs(), c.z.abs());
    let (face, sc, tc) = if ax >= ay && ax >= az {
        let ma = ax.max(1e-6);
        if c.x >= 0.0 {
            (0usize, -c.z / ma, -c.y / ma)
        } else {
            (1usize, c.z / ma, -c.y / ma)
        }
    } else if ay >= az {
        let ma = ay.max(1e-6);
        if c.y >= 0.0 {
            (2usize, c.x / ma, c.z / ma)
        } else {
            (3usize, c.x / ma, -c.z / ma)
        }
    } else {
        let ma = az.max(1e-6);
        if c.z >= 0.0 {
            (4usize, c.x / ma, -c.y / ma)
        } else {
            (5usize, -c.x / ma, -c.y / ma)
        }
    };
    let u = (0.5 * sc + 0.5).clamp(0.0, 1.0);
    let v = (0.5 * tc + 0.5).clamp(0.0, 1.0);
    let fx = u * SKY_LUT_SIZE as f32 - 0.5;
    let fy = v * SKY_LUT_SIZE as f32 - 0.5;
    let max_idx = (SKY_LUT_SIZE - 1) as i32;
    let x0 = (fx.floor() as i32).clamp(0, max_idx) as usize;
    let y0 = (fy.floor() as i32).clamp(0, max_idx) as usize;
    let x1 = (x0 + 1).min(SKY_LUT_SIZE - 1);
    let y1 = (y0 + 1).min(SKY_LUT_SIZE - 1);
    let tx = (fx - x0 as f32).clamp(0.0, 1.0);
    let ty = (fy - y0 as f32).clamp(0.0, 1.0);
    let face_lut = &lut[face];
    let c00 = face_lut[y0 * SKY_LUT_SIZE + x0];
    let c10 = face_lut[y0 * SKY_LUT_SIZE + x1];
    let c01 = face_lut[y1 * SKY_LUT_SIZE + x0];
    let c11 = face_lut[y1 * SKY_LUT_SIZE + x1];
    c00.lerp(c10, tx).lerp(c01.lerp(c11, tx), ty)
}

impl CompiledEnvironment {
    fn new(params: IblParams) -> Self {
        match params {
            IblParams::Outdoors { zenith, mid, horizon, ambient, sun_color, sun_dir, flash, clearness, twilight } => {
                let target_sky = (ambient * (AMBIENT_SHARE * OUTDOOR_IBL_SCALE) + flash).max(Vec3::ZERO);
                // Integrate raw sky gradient cosine-weighted over upper hemisphere y in [0, 1].
                let raw_dome = |y: f32| -> Vec3 {
                    let lo = horizon.lerp(mid, smoothstep(0.0, 0.35, y));
                    lo.lerp(zenith, smoothstep(0.35, 1.0, y)) + Vec3::splat(0.02)
                };
                let steps = 32;
                let mut avg = Vec3::ZERO;
                for i in 0..steps {
                    let y = (i as f32 + 0.5) / steps as f32;
                    avg += raw_dome(y) * (2.0 * y / steps as f32);
                }
                let lum_scale = if luma(avg) > 1e-5 { luma(target_sky) / luma(avg) } else { 0.0 };
                let per_ch = Vec3::new(
                    if avg.x > 1e-5 { target_sky.x / avg.x } else { 0.0 },
                    if avg.y > 1e-5 { target_sky.y / avg.y } else { 0.0 },
                    if avg.z > 1e-5 { target_sky.z / avg.z } else { 0.0 },
                );
                let sky_scale = Vec3::splat(lum_scale) * 0.65 + per_ch * 0.35;
                let h_lit = horizon + Vec3::splat(0.02);
                let m_lit = mid + Vec3::splat(0.02);
                let z_lit = zenith + Vec3::splat(0.02);
                let base_ground = (target_sky + sun_color * (sun_dir.y.clamp(0.0, 1.0) * 1.1)) * Vec3::new(0.34, 0.25, 0.16);
                let (sky_lut, ground) = if clearness > 0.0 {
                    let phys_weight = smoothstep(0.10, 0.85, clearness);
                    let day_vis = smoothstep(NIGHT_SUN_Y, DAY_FULL_SUN_Y, sun_dir.y);
                    let weather_sky_at = |y: f32| -> Vec3 {
                        let lo = h_lit.lerp(m_lit, smoothstep(0.0, 0.35, y));
                        lo.lerp(z_lit, smoothstep(0.35, 1.0, y)) * sky_scale
                    };
                    // 1. The physical sky alone, with the dome's twilight glow in the weather's
                    // colour (zero by day and at night).
                    let mut lut = Box::new([[Vec3::ZERO; 256]; 6]);
                    for face in 0..6u32 {
                        for y in 0..SKY_LUT_SIZE {
                            for x in 0..SKY_LUT_SIZE {
                                let dir = lut_texel_dir(face, x, y);
                                lut[face as usize][y * SKY_LUT_SIZE + x] = crate::sky::eval_physical_sky(dir, sun_dir, clearness) + crate::sky::twilight_glow(dir, sun_dir, clearness, twilight);
                            }
                        }
                    }
                    // 2. The weather's fill, shaped and coloured by that sky at twilight and
                    // flat at night (twilight_fill), and the lightning flash.
                    let (fill_gain, fill_flat) = twilight_fill(target_sky, lut_cosine_average(&lut, Vec3::Y), day_vis);
                    for texel in lut.iter_mut().flatten() {
                        *texel = *texel * (1.0 + fill_gain) + fill_flat + flash;
                    }
                    // The ground below reflects the sky light it receives: the physical
                    // cube's own upper hemisphere (above) times the ground's albedo, the one
                    // the atmosphere's ground bounce uses too. By day, with the sun up, it
                    // keeps the fitted day sky instead (half the weather's fill and a fixed
                    // blue) [design: the tuned day look], plus the sun's light on it.
                    let phys_up = lut_cosine_average(&lut, Vec3::Y);
                    let sun_elev = sun_dir.y.clamp(0.0, 1.0);
                    let sun_up = smoothstep(0.0, DAY_FULL_SUN_Y, sun_dir.y);
                    let day_sky = target_sky * 0.5 + Vec3::new(0.04, 0.09, 0.18);
                    let phys_ground =
                        (phys_up.lerp(day_sky, sun_up) + sun_color * (sun_elev * 1.45)) * crate::atmo_luts::MOJAVE_GROUND_ALBEDO;
                    // 3. Blend toward the weather's own dome by the clearness.
                    for face in 0..6u32 {
                        for y in 0..SKY_LUT_SIZE {
                            for x in 0..SKY_LUT_SIZE {
                                let weather = weather_sky_at(lut_texel_dir(face, x, y).y.max(0.0));
                                let texel = &mut lut[face as usize][y * SKY_LUT_SIZE + x];
                                *texel = weather.lerp(*texel, phys_weight);
                            }
                        }
                    }
                    (Some(lut), base_ground.lerp(phys_ground, phys_weight))
                } else {
                    (None, base_ground)
                };
                Self {
                    outdoors: true,
                    horizon: h_lit,
                    mid: m_lit,
                    zenith: z_lit,
                    sky_scale,
                    target_sky,
                    ground,
                    sun_color,
                    sun_dir,
                    dir_color: Vec3::ZERO,
                    dir_to_light: Vec3::Y,
                    sky_lut,
                }
            }
            IblParams::Indoors { ambient, dir_color, dir_to_light } => Self {
                outdoors: false,
                horizon: Vec3::ZERO,
                mid: Vec3::ZERO,
                zenith: Vec3::ZERO,
                sky_scale: Vec3::ONE,
                target_sky: (ambient * INDOOR_IBL_SCALE).max(Vec3::ZERO),
                ground: Vec3::ZERO,
                sun_color: Vec3::ZERO,
                sun_dir: Vec3::Y,
                dir_color: (dir_color * INDOOR_IBL_SCALE).max(Vec3::ZERO),
                dir_to_light,
                sky_lut: None,
            },
        }
    }

    fn eval_sky_with_boost(&self, dir: Vec3, lut_boost: f32) -> Vec3 {
        if !self.outdoors {
            let t = smoothstep(-1.0, 1.0, dir.y);
            let grad = 0.68 + 0.38 * t;
            let bounce = self.dir_color * (0.08 * dir.dot(self.dir_to_light).max(0.0).powi(2));
            return self.target_sky * grad + bounce;
        }
        if let Some(lut) = &self.sky_lut {
            if dir.y >= 0.0 {
                return sample_cube_lut(lut, dir) * lut_boost;
            }
            let horiz_dir = Vec3::new(dir.x, 0.0, dir.z)
                .try_normalize()
                .map_or(Vec3::new(1.0, 0.01, 0.0), |xz| (xz + Vec3::new(0.0, 0.01, 0.0)).normalize());
            let h = sample_cube_lut(lut, horiz_dir) * lut_boost;
            let t = smoothstep(0.0, 1.0, (-dir.y).powf(0.55));
            return h.lerp(self.ground, t);
        }
        let sky_at = |y: f32| -> Vec3 {
            let lo = self.horizon.lerp(self.mid, smoothstep(0.0, 0.35, y));
            lo.lerp(self.zenith, smoothstep(0.35, 1.0, y)) * self.sky_scale
        };
        if dir.y >= 0.0 {
            sky_at(dir.y)
        } else {
            let h = sky_at(0.0);
            let t = smoothstep(0.0, 1.0, (-dir.y).powf(0.55));
            h.lerp(self.ground, t)
        }
    }

    fn eval_diffuse_sky(&self, dir: Vec3) -> Vec3 {
        self.eval_sky_with_boost(dir, 0.85)
    }

    fn eval_specular_sky(&self, dir: Vec3) -> Vec3 {
        let base = self.eval_sky_with_boost(dir, 1.0);
        if !self.outdoors {
            let highlight = self.dir_color * (0.28 * dir.dot(self.dir_to_light).max(0.0).powi(4));
            return base + highlight;
        }
        let horizon_vis = smoothstep(-0.08, 0.15, self.sun_dir.y);
        let ground_mask = smoothstep(-0.05, 0.02, dir.y);
        let cos_s = dir.dot(self.sun_dir).clamp(0.0, 1.0);
        let aureole = 0.22 * cos_s.powi(12) + 1.2 * cos_s.powi(64);
        let disc = smoothstep(0.9985, 0.9996, cos_s) * 8.0;
        base + self.sun_color * (horizon_vis * ground_mask * (aureole + disc))
    }
}

/// Exact inverse of `bevy_pbr::render::utils::sample_cube_dir`.
fn sample_cube_dir(u: f32, v: f32, face: u32) -> Vec3 {
    let sc = 2.0 * u - 1.0;
    let tc = 2.0 * v - 1.0;
    let dir = match face {
        0 => Vec3::new(1.0, -tc, -sc),
        1 => Vec3::new(-1.0, -tc, sc),
        2 => Vec3::new(sc, 1.0, tc),
        3 => Vec3::new(sc, -1.0, -tc),
        4 => Vec3::new(sc, -tc, 1.0),
        _ => Vec3::new(-sc, -tc, -1.0),
    };
    dir.normalize()
}

/// World-space vector matching `environment_map.wesl`'s `sample_dir.z = -sample_dir.z`.
fn cube_to_world(cube_dir: Vec3) -> Vec3 {
    Vec3::new(cube_dir.x, cube_dir.y, -cube_dir.z)
}

/// Branchless orthonormal basis (Duff et al. 2017).
fn tangent_basis(n: Vec3) -> (Vec3, Vec3) {
    let sign = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    let t = Vec3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x);
    let bitangent = Vec3::new(b, sign + n.y * n.y * a, -n.y);
    (t, bitangent)
}

fn radical_inverse_vdc(mut bits: u32) -> f32 {
    bits = bits.rotate_right(16);
    bits = ((bits & 0x5555_5555) << 1) | ((bits & 0xAAAA_AAAA) >> 1);
    bits = ((bits & 0x3333_3333) << 2) | ((bits & 0xCCCC_CCCC) >> 2);
    bits = ((bits & 0x0F0F_0F0F) << 4) | ((bits & 0xF0F0_F0F0) >> 4);
    bits = ((bits & 0x00FF_00FF) << 8) | ((bits & 0xFF00_FF00) >> 8);
    bits as f32 * 2.328_306_4e-10
}

fn convolve_diffuse(env: &CompiledEnvironment, n: Vec3) -> Vec3 {
    const N: u32 = 32;
    const GOLDEN_ANGLE: f32 = 2.399_963_2;
    let (t, b) = tangent_basis(n);
    let mut sum = Vec3::ZERO;
    for i in 0..N {
        // Cosine-weighted Fibonacci hemisphere: p(w) = cos(theta)/pi, so average = irradiance.
        let r2 = (i as f32 + 0.5) / N as f32;
        let sin_theta = r2.sqrt();
        let cos_theta = (1.0 - r2).max(0.0).sqrt();
        let phi = i as f32 * GOLDEN_ANGLE;
        let l = (t * (sin_theta * phi.cos()) + b * (sin_theta * phi.sin()) + n * cos_theta).normalize();
        sum += env.eval_diffuse_sky(l);
    }
    sum / N as f32
}

fn prefilter_specular(env: &CompiledEnvironment, n: Vec3, mip: u32) -> Vec3 {
    if mip == 0 {
        return env.eval_specular_sky(n);
    }
    let sample_count: u32 = match mip {
        1 => 32,
        2 => 48,
        _ => 64,
    };
    let pr = mip as f32 / (SPECULAR_MIPS - 1) as f32;
    let alpha = (pr * pr).max(0.045 * 0.045);
    let a2 = alpha * alpha;
    let (t, b) = tangent_basis(n);
    let mut sum = Vec3::ZERO;
    let mut weight = 0.0f32;
    for i in 0..sample_count {
        let u = i as f32 / sample_count as f32;
        let v = radical_inverse_vdc(i);
        let phi = TAU * u;
        let cos_theta = ((1.0 - v) / (1.0 + (a2 - 1.0) * v)).max(0.0).sqrt();
        let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
        let h = t * (sin_theta * phi.cos()) + b * (sin_theta * phi.sin()) + n * cos_theta;
        let l = (2.0 * n.dot(h) * h - n).normalize();
        let ndl = n.dot(l).max(0.0);
        if ndl > 0.0 {
            sum += env.eval_specular_sky(l) * ndl;
            weight += ndl;
        }
    }
    if weight > 0.0 { sum / weight } else { env.eval_specular_sky(n) }
}

/// Converts a non-negative `f32` sky radiance sample into IEEE-754 `f16` bits (`[0, 65504]`).
pub(crate) fn f32_to_f16_bits(v: f32) -> u16 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    if !v.is_finite() || v >= 65504.0 {
        return 0x7bff;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x7f_ffff;
    if exp < -24 {
        return 0;
    }
    if exp < -14 {
        // Subnormal f16
        let shift = (-exp - 14) + 13;
        let full = 0x80_0000 | mant;
        let round = 1u32 << (shift - 1);
        return ((full + round) >> shift) as u16;
    }
    let exp_h = (exp + 15) as u16;
    let rounded_mant = mant + 0x1000;
    ((exp_h << 10) as u32 + (rounded_mant >> 13)).min(0x7bff) as u16
}

fn push_rgba16f(out: &mut Vec<u8>, c: Vec3) {
    for v in [c.x, c.y, c.z, 1.0] {
        out.extend_from_slice(&f32_to_f16_bits(v).to_le_bytes());
    }
}

fn cubemap_image(size: u32, mips: u32, data: Vec<u8>, label: &'static str) -> Image {
    debug_assert_eq!(data.len(), cubemap_total_bytes(size, mips));
    let mut img = Image::new_uninit(
        Extent3d { width: size, height: size, depth_or_array_layers: 6 },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = mips;
    img.data = Some(data);
    img.texture_descriptor.usage |=
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::STORAGE_BINDING;
    img.texture_descriptor.label = Some(label);
    img.data_order = TextureDataOrder::LayerMajor;
    img.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), ..default() });
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::linear()
    });
    img
}

fn write_cubemap_bytes_with_base(
    params: IblParams,
    diff_bytes: &mut Vec<u8>,
    spec_bytes: &mut Vec<u8>,
    base_sky_bytes: Option<&mut Vec<u8>>,
) -> (Vec4, Vec4, bool) {
    let env = CompiledEnvironment::new(params);
    let diff_boost = if env.sky_lut.is_some() { 0.85 } else { 1.0 };

    if let Some(base_bytes) = base_sky_bytes {
        base_bytes.clear();
        base_bytes.reserve(cubemap_total_bytes(SPECULAR_SIZE, 1));
        let inv = 1.0 / SPECULAR_SIZE as f32;
        for face in 0..6 {
            for y in 0..SPECULAR_SIZE {
                let v = (y as f32 + 0.5) * inv;
                for x in 0..SPECULAR_SIZE {
                    let u = (x as f32 + 0.5) * inv;
                    let dir = cube_to_world(sample_cube_dir(u, v, face));
                    push_rgba16f(base_bytes, env.eval_sky_with_boost(dir, 1.0));
                }
            }
        }
    }

    diff_bytes.clear();
    diff_bytes.reserve(cubemap_total_bytes(DIFFUSE_SIZE, 1));
    for face in 0..6 {
        let inv = 1.0 / DIFFUSE_SIZE as f32;
        for y in 0..DIFFUSE_SIZE {
            let v = (y as f32 + 0.5) * inv;
            for x in 0..DIFFUSE_SIZE {
                let u = (x as f32 + 0.5) * inv;
                let dir = cube_to_world(sample_cube_dir(u, v, face));
                push_rgba16f(diff_bytes, convolve_diffuse(&env, dir));
            }
        }
    }

    spec_bytes.clear();
    spec_bytes.reserve(cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS));
    for face in 0..6 {
        for mip in 0..SPECULAR_MIPS {
            let side = (SPECULAR_SIZE >> mip).max(1);
            let inv = 1.0 / side as f32;
            for y in 0..side {
                let v = (y as f32 + 0.5) * inv;
                for x in 0..side {
                    let u = (x as f32 + 0.5) * inv;
                    let dir = cube_to_world(sample_cube_dir(u, v, face));
                    push_rgba16f(spec_bytes, prefilter_specular(&env, dir, mip));
                }
            }
        }
    }

    (
        env.sun_color.extend(diff_boost),
        env.sun_dir.extend(if env.outdoors { 1.0 } else { 0.0 }),
        env.outdoors,
    )
}

#[cfg(test)]
fn write_cubemap_bytes(params: IblParams, diff_bytes: &mut Vec<u8>, spec_bytes: &mut Vec<u8>) {
    write_cubemap_bytes_with_base(params, diff_bytes, spec_bytes, None);
}

#[cfg(test)]
fn build_cubemaps(params: IblParams) -> (Image, Image) {
    let (mut diff_bytes, mut spec_bytes) = (Vec::new(), Vec::new());
    write_cubemap_bytes(params, &mut diff_bytes, &mut spec_bytes);
    (
        cubemap_image(DIFFUSE_SIZE, 1, diff_bytes, "nvf_physical_ibl_diffuse"),
        cubemap_image(SPECULAR_SIZE, SPECULAR_MIPS, spec_bytes, "nvf_physical_ibl_specular"),
    )
}

/// One row of [`clear_day_sun_sky_ratio`]: what the sun and the outdoor sky cube each give a
/// level surface, in the units the surface shader works in divided by [`light_unit`] (the
/// light level of a 1.0 colour; it cancels in the ratio).
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct SunSkyRatio {
    /// The sun's light on the surface: `L_o / albedo` from the directional light.
    sun: Vec3,
    /// The sky cube's diffuse light on the surface: `L_o / albedo` from the environment map.
    sky: Vec3,
    /// `luma(sun) / luma(sky)`: the direct-to-diffuse ratio on a horizontal surface, the same
    /// whether taken as irradiance or as the radiance a white Lambert surface sends back.
    ratio: f32,
}

/// Measures the sun-to-sky light ratio on a horizontal surface on a clear day (clearness 1.0)
/// with the sun at `elevation_deg`, as Physical lighting has it now; a measurement, changing
/// nothing. Assumed: the weather's sunlight a neutral grey of luminance 0.75, which makes
/// `SkyState::physical_sun_color` (sky.rs) the bare physical transmittance (its weather
/// attenuation `luma / 0.75` is 1, its physical weight at clearness 1 is 1); a neutral grey
/// Ambient of 0.14 (it does not reach the upward irradiance by day: the fill is zero once
/// `day_vis` is 1 and the ground lobe lies below the horizon); no image space (Sunlight Dimmer
/// scale 1), no screen modifier, the default lighting preset and no lightning.
///
/// The units, per unit albedo of a level surface:
/// - Sun: sky.rs `update_sky` gives the light `full = π · light_unit() · sun_scale · sun_mod`
///   (sky.rs:3071) and `sun_illuminance` (sky.rs:3231) makes the illuminance `full · min(y /
///   sin HORIZON_FADE, 1) · SUN_SHARE · PHYSICAL_SUN_GAIN`; its colour is the physical sun
///   colour (sky.rs:3166). Bevy premultiplies colour by illuminance (bevy_pbr render/light.rs
///   :2558) and the surface returns `albedo · Fd · N·L · colour · E`, with `Fd` about Lambert's
///   1/π (render/pbr_lighting.wesl `Fd_Burley`, :514; `directional_light`, :846). Per albedo
///   and per `light_unit`: `colour · E · y / (π · light_unit)`.
/// - Sky: the environment map's intensity is `light_unit()` (`update_physical_ibl`, at the
///   default preset), the diffuse cube sample is multiplied by it (light_probe/
///   environment_map.wesl :260-264) and the surface returns `kD · irradiance`
///   (environment_map.wesl :380-383), with no 1/π: the cube holds irradiance / π, which is
///   what `convolve_diffuse` computes (a cosine-weighted average, with the 0.85 diffuse
///   boost of `eval_diffuse_sky`). Per albedo and per `light_unit`: `convolve_diffuse(up)`.
///
/// Both are irradiance / π, so their ratio is the direct-horizontal to diffuse-horizontal
/// irradiance ratio a pyranometer pair would read.
#[cfg(test)]
fn clear_day_sun_sky_ratio(elevation_deg: f32) -> SunSkyRatio {
    use std::f32::consts::PI;
    let (sin_e, cos_e) = elevation_deg.to_radians().sin_cos();
    let sun_dir = Vec3::new(0.0, sin_e, -cos_e);
    let clearness = 1.0;
    // SkyState::physical_sun_color with a grey 0.75 sunlight: weather_atten 1, phys_weight 1.
    let sun_color = crate::sky::physical_sun_transmittance(
        crate::atmo_luts::ATMO_RE + crate::atmo_luts::ATMO_H0,
        sun_dir.y,
        crate::sky::physical_mie_coeff(clearness) * 1.11,
    );
    let full = PI * light_unit();
    let illuminance = crate::sky::sun_illuminance(sun_dir.y, full, 1.0, true);
    let sun = sun_color * (illuminance * sun_dir.y / (PI * light_unit()));
    let env = CompiledEnvironment::new(IblParams::Outdoors {
        zenith: Vec3::new(0.10, 0.25, 0.70),
        mid: Vec3::new(0.25, 0.40, 0.65),
        horizon: Vec3::new(0.60, 0.58, 0.52),
        ambient: Vec3::splat(0.14),
        sun_color,
        sun_dir,
        flash: Vec3::ZERO,
        clearness,
        twilight: crate::atmo_luts::TwilightColours::default(),
    });
    let sky = convolve_diffuse(&env, Vec3::Y);
    let ratio = luma(sun) / luma(sky).max(1e-9);
    SunSkyRatio { sun, sky, ratio }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CubemapSubresource {
    face: u32,
    mip: u32,
    side: u32,
    offset: usize,
    len: usize,
}

fn cubemap_subresources(size: u32, mips: u32) -> impl Iterator<Item = CubemapSubresource> {
    let mut face = 0u32;
    let mut mip = 0u32;
    let mut offset = 0usize;
    std::iter::from_fn(move || {
        if face >= 6 {
            return None;
        }
        let side = (size >> mip).max(1);
        let len = (side * side * BYTES_PER_TEXEL) as usize;
        let sub = CubemapSubresource { face, mip, side, offset, len };
        offset += len;
        mip += 1;
        if mip >= mips {
            mip = 0;
            face += 1;
        }
        Some(sub)
    })
}

fn write_raw_cubemap_texture(
    queue: &RenderQueue,
    texture: &bevy::render::render_resource::Texture,
    bytes: &[u8],
    size: u32,
    mips: u32,
) {
    for sub in cubemap_subresources(size, mips) {
        queue.write_texture(
            TexelCopyTextureInfo {
                texture,
                mip_level: sub.mip,
                origin: Origin3d { x: 0, y: 0, z: sub.face },
                aspect: TextureAspect::All,
            },
            &bytes[sub.offset..sub.offset + sub.len],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(sub.side * BYTES_PER_TEXEL),
                rows_per_image: Some(sub.side),
            },
            Extent3d { width: sub.side, height: sub.side, depth_or_array_layers: 1 },
        );
    }
}

fn write_cubemap_texture(queue: &RenderQueue, gpu: &GpuImage, bytes: &[u8], size: u32, mips: u32) {
    write_raw_cubemap_texture(queue, &gpu.texture, bytes, size, mips);
}

#[derive(ShaderType, Clone, Copy, Debug, Default)]
struct CloudIblUniform {
    sun_color: Vec4,
    sun_dir: Vec4,
    cam_mip: Vec4,
}

#[derive(Resource)]
struct CloudIblGpu {
    compose_uniform: UniformBuffer<CloudIblUniform>,
    spec_mip_uniforms: [UniformBuffer<CloudIblUniform>; 4],
    base_sky_tex: bevy::render::render_resource::Texture,
    base_sky_cube_view: TextureView,
    env_diff_array_view: TextureView,
    env_diff_cube_view: TextureView,
    env_spec_array_view: TextureView,
    env_spec_cube_view: TextureView,
    cube_sampler: Sampler,
    compose_layout: BindGroupLayoutDescriptor,
    conv_layout: BindGroupLayoutDescriptor,
    compose_pipeline: CachedComputePipelineId,
    diffuse_pipeline: CachedComputePipelineId,
    specular_pipeline: CachedComputePipelineId,
    /// Cached `D2Array` storage views for the persistent `EnvironmentMapLight` textures.
    cached_targets: Option<(TextureId, TextureId, TextureView, [TextureView; 5])>,
    base_ready: bool,
    dirty: bool,
    was_gpu_active: bool,
    was_flashing: bool,
    frames_since_refresh: u32,
    last_cam_xz: Vec2,
    last_amount: f32,
}

fn init_cloud_ibl_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    cache: Res<PipelineCache>,
) {
    let make_cube_tex = |label: &'static str, extra: TextureUsages| {
        device.create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: SPECULAR_SIZE, height: SPECULAR_SIZE, depth_or_array_layers: 6 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba16Float,
            usage: TextureUsages::TEXTURE_BINDING | extra,
            view_formats: &[],
        })
    };
    let cube_view_desc = TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        base_mip_level: 0,
        mip_level_count: Some(1),
        base_array_layer: 0,
        array_layer_count: Some(6),
        ..default()
    };
    let array_view_desc = TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        base_mip_level: 0,
        mip_level_count: Some(1),
        base_array_layer: 0,
        array_layer_count: Some(6),
        ..default()
    };
    let base_sky_tex = make_cube_tex("nvf_cloud_ibl_base_sky", TextureUsages::COPY_DST);
    let base_sky_cube_view = base_sky_tex.create_view(&cube_view_desc);
    let env_diff_tex = make_cube_tex("nvf_cloud_ibl_env_diff", TextureUsages::STORAGE_BINDING);
    let env_diff_array_view = env_diff_tex.create_view(&array_view_desc);
    let env_diff_cube_view = env_diff_tex.create_view(&cube_view_desc);
    let env_spec_tex = make_cube_tex("nvf_cloud_ibl_env_spec", TextureUsages::STORAGE_BINDING);
    let env_spec_array_view = env_spec_tex.create_view(&array_view_desc);
    let env_spec_cube_view = env_spec_tex.create_view(&cube_view_desc);

    let cube_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_cloud_ibl_cube_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: bevy::render::render_resource::MipmapFilterMode::Linear,
        ..default()
    });

    let compose_layout = BindGroupLayoutDescriptor::new(
        "nvf_cloud_ibl_compose_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<CloudIblUniform>(false),
                texture_cube(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let conv_layout = BindGroupLayoutDescriptor::new(
        "nvf_cloud_ibl_conv_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<CloudIblUniform>(false)),
                (2, sampler(SamplerBindingType::Filtering)),
                (6, texture_cube(TextureSampleType::Float { filterable: true })),
                (7, texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly)),
            ),
        ),
    );

    let compose_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_ibl_compose_pipeline".into()),
        layout: vec![compose_layout.clone(), crate::cloud_archetypes::cloud_archetype_layout()],
        shader: CLOUD_IBL_SHADER_HANDLE,
        entry_point: Some("cloud_ibl_compose".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });
    let diffuse_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_ibl_diffuse_pipeline".into()),
        layout: vec![conv_layout.clone()],
        shader: CLOUD_IBL_SHADER_HANDLE,
        entry_point: Some("cloud_ibl_diffuse".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });
    let specular_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_cloud_ibl_specular_pipeline".into()),
        layout: vec![conv_layout.clone()],
        shader: CLOUD_IBL_SHADER_HANDLE,
        entry_point: Some("cloud_ibl_specular".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });

    let mut compose_uniform = UniformBuffer::from(CloudIblUniform::default());
    compose_uniform.set_label(Some("nvf_cloud_ibl_compose_uniform"));
    let spec_mip_uniforms = std::array::from_fn(|i| {
        let mut b = UniformBuffer::from(CloudIblUniform::default());
        b.set_label(Some(match i {
            0 => "nvf_cloud_ibl_spec_mip1_uniform",
            1 => "nvf_cloud_ibl_spec_mip2_uniform",
            2 => "nvf_cloud_ibl_spec_mip3_uniform",
            _ => "nvf_cloud_ibl_spec_mip4_uniform",
        }));
        b
    });

    commands.insert_resource(CloudIblGpu {
        compose_uniform,
        spec_mip_uniforms,
        base_sky_tex,
        base_sky_cube_view,
        env_diff_array_view,
        env_diff_cube_view,
        env_spec_array_view,
        env_spec_cube_view,
        cube_sampler,
        compose_layout,
        conv_layout,
        compose_pipeline,
        diffuse_pipeline,
        specular_pipeline,
        cached_targets: None,
        base_ready: false,
        dirty: false,
        was_gpu_active: false,
        was_flashing: false,
        frames_since_refresh: CLOUD_IBL_REFRESH_INTERVAL,
        last_cam_xz: Vec2::ZERO,
        last_amount: -1.0,
    });
}

#[derive(Resource, Default)]
struct PhysicalIblUpload {
    diffuse: Option<AssetId<Image>>,
    specular: Option<AssetId<Image>>,
    seen: u64,
    base_seen: u64,
    diff_bytes: Vec<u8>,
    spec_bytes: Vec<u8>,
    base_sky_bytes: Vec<u8>,
    sun_color: Vec4,
    sun_dir: Vec4,
    cam_pos: Vec3,
    outdoors: bool,
    pending: bool,
    base_pending: bool,
}

impl PhysicalIblUpload {
    /// Copy rebuilt cubemap bytes from the main world when `sent` advances.
    fn receive(&mut self, state: &PhysicalIblState) {
        self.diffuse = state.diffuse.as_ref().map(Handle::id);
        self.specular = state.specular.as_ref().map(Handle::id);
        self.sun_color = state.sun_color;
        self.sun_dir = state.sun_dir;
        self.cam_pos = state.cam_pos;
        self.outdoors = state.outdoors;
        if state.sent != self.seen {
            self.seen = state.sent;
            self.diff_bytes.clone_from(&state.diff_bytes);
            self.spec_bytes.clone_from(&state.spec_bytes);
            self.pending = true;
        }
        if state.base_sent != self.base_seen {
            self.base_seen = state.base_sent;
            self.base_sky_bytes.clone_from(&state.base_sky_bytes);
            self.base_pending = true;
        }
    }

    /// Return the pending diffuse and specular bytes once both GPU textures exist;
    /// until then keep `pending` set so the update waits rather than dropping.
    fn take_write(&mut self, textures_ready: bool) -> Option<(&[u8], &[u8])> {
        if !self.pending || !textures_ready {
            return None;
        }
        self.pending = false;
        if self.diff_bytes.len() != cubemap_total_bytes(DIFFUSE_SIZE, 1)
            || self.spec_bytes.len() != cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS)
        {
            return None;
        }
        Some((&self.diff_bytes, &self.spec_bytes))
    }
}

fn extract_physical_ibl(state: Extract<Option<Res<PhysicalIblState>>>, mut upload: ResMut<PhysicalIblUpload>) {
    if let Some(state) = state.as_deref() {
        upload.receive(state);
    }
}

/// Write rebuilt cubemap faces and mips into the persistent GPU textures in-place, after
/// `prepare_assets::<GpuImage>` and before rendering. Keeping the `Handle<Image>` assets
/// constant prevents `LightProbePlugin` from dropping `view_cubemap_index` to `-1` while
/// rebuilt handles wait behind `RenderAssetBytesPerFrame`.
#[allow(clippy::too_many_arguments)]
fn write_physical_ibl(
    mut upload: ResMut<PhysicalIblUpload>,
    mut cloud_ibl: Option<ResMut<CloudIblGpu>>,
    arch_extracted: Option<Res<crate::cloud_archetypes::ExtractedCloudArchetype>>,
    arch_gpu: Option<Res<crate::cloud_archetypes::CloudArchetypeGpu>>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let diff_gpu = upload.diffuse.and_then(|id| images.get(id));
    let spec_gpu = upload.specular.and_then(|id| images.get(id));
    let textures_ready = diff_gpu.is_some() && spec_gpu.is_some();

    let mut cpu_wrote = false;
    if let Some((diff_bytes, spec_bytes)) = upload.take_write(textures_ready) {
        if let (Some(diff_gpu), Some(spec_gpu)) = (diff_gpu, spec_gpu) {
            write_cubemap_texture(&queue, diff_gpu, diff_bytes, DIFFUSE_SIZE, 1);
            write_cubemap_texture(&queue, spec_gpu, spec_bytes, SPECULAR_SIZE, SPECULAR_MIPS);
            cpu_wrote = true;
        }
    }

    let Some(gpu) = cloud_ibl.as_deref_mut() else { return };
    let mut base_wrote = false;
    if upload.base_pending && upload.base_sky_bytes.len() == cubemap_total_bytes(SPECULAR_SIZE, 1) {
        write_raw_cubemap_texture(&queue, &gpu.base_sky_tex, &upload.base_sky_bytes, SPECULAR_SIZE, 1);
        upload.base_pending = false;
        gpu.base_ready = true;
        base_wrote = true;
    }

    let arch_ready = arch_extracted
        .as_deref()
        .is_some_and(|a| a.active && a.cloud_ibl_enabled && a.uniform.map_xform.w > 0.002)
        && arch_gpu.as_deref().and_then(|g| g.trace_bind_group()).is_some();
    let want_gpu = textures_ready && upload.outdoors && gpu.base_ready && arch_ready;

    if !want_gpu {
        // Restore CPU clear-sky cubemaps if clouds were just disabled while outdoors.
        if gpu.was_gpu_active && !cpu_wrote && textures_ready && upload.outdoors {
            if let (Some(diff_gpu), Some(spec_gpu)) = (diff_gpu, spec_gpu) {
                if upload.diff_bytes.len() == cubemap_total_bytes(DIFFUSE_SIZE, 1)
                    && upload.spec_bytes.len() == cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS)
                {
                    write_cubemap_texture(&queue, diff_gpu, &upload.diff_bytes, DIFFUSE_SIZE, 1);
                    write_cubemap_texture(&queue, spec_gpu, &upload.spec_bytes, SPECULAR_SIZE, SPECULAR_MIPS);
                }
            }
        }
        gpu.was_gpu_active = false;
        gpu.dirty = false;
        return;
    }

    let amount = arch_extracted.as_deref().map_or(0.0, |a| a.uniform.map_xform.w);
    let flashing_now = arch_extracted
        .as_deref()
        .is_some_and(|a| a.uniform.flash.truncate().max_element() > 1e-4);
    let cam_xz = Vec2::new(upload.cam_pos.x, upload.cam_pos.z);
    gpu.frames_since_refresh = gpu.frames_since_refresh.saturating_add(1);
    let moved_far = (cam_xz - gpu.last_cam_xz).length_squared() > 2_500.0 * 2_500.0;
    let amount_moved = (amount - gpu.last_amount).abs() > 0.015;
    let should_refresh = cpu_wrote
        || base_wrote
        || !gpu.was_gpu_active
        || flashing_now
        || gpu.was_flashing
        || moved_far
        || amount_moved
        || gpu.frames_since_refresh >= CLOUD_IBL_REFRESH_INTERVAL;

    if should_refresh {
        gpu.compose_uniform.set(CloudIblUniform {
            sun_color: upload.sun_color,
            sun_dir: upload.sun_dir,
            cam_mip: upload.cam_pos.extend(0.0),
        });
        gpu.compose_uniform.write_buffer(&device, &queue);
        for (i, buf) in gpu.spec_mip_uniforms.iter_mut().enumerate() {
            buf.set(CloudIblUniform {
                sun_color: upload.sun_color,
                sun_dir: upload.sun_dir,
                cam_mip: upload.cam_pos.extend((i + 1) as f32),
            });
            buf.write_buffer(&device, &queue);
        }
        gpu.dirty = true;
        gpu.frames_since_refresh = 0;
        gpu.last_cam_xz = cam_xz;
        gpu.last_amount = amount;
    }
    gpu.was_gpu_active = true;
    gpu.was_flashing = flashing_now;
}

/// GPU compute pass updating the persistent `EnvironmentMapLight` cubemaps in-place with the
/// live overhead volumetric clouds + 8 km cirrus (Bauer 2019 slides 66-68). Runs at most once
/// per refresh (~5 Hz amortized, or immediately on weather/sun/lightning/teleport changes).
#[allow(clippy::too_many_arguments)]
fn compute_cloud_ibl(
    upload: Res<PhysicalIblUpload>,
    mut cloud_ibl: Option<ResMut<CloudIblGpu>>,
    arch_gpu: Option<Res<crate::cloud_archetypes::CloudArchetypeGpu>>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let Some(gpu) = cloud_ibl.as_deref_mut() else { return };
    if !gpu.dirty {
        return;
    }
    let Some(arch_bg) = arch_gpu.as_deref().and_then(|g| g.trace_bind_group()) else {
        return;
    };
    let (Some(diff_gpu), Some(spec_gpu)) = (
        upload.diffuse.and_then(|id| images.get(id)),
        upload.specular.and_then(|id| images.get(id)),
    ) else {
        return;
    };
    let (Some(p_compose), Some(p_diff), Some(p_spec)) = (
        cache.get_compute_pipeline(gpu.compose_pipeline),
        cache.get_compute_pipeline(gpu.diffuse_pipeline),
        cache.get_compute_pipeline(gpu.specular_pipeline),
    ) else {
        return;
    };
    let Some(compose_u) = gpu.compose_uniform.binding() else { return };

    let diff_id = diff_gpu.texture.id();
    let spec_id = spec_gpu.texture.id();
    if gpu.cached_targets.as_ref().is_none_or(|(d, s, _, _)| *d != diff_id || *s != spec_id) {
        let diff_view = diff_gpu.texture.create_view(&TextureViewDescriptor {
            label: Some("nvf_cloud_ibl_diff_storage"),
            dimension: Some(TextureViewDimension::D2Array),
            base_mip_level: 0,
            mip_level_count: Some(1),
            base_array_layer: 0,
            array_layer_count: Some(6),
            ..default()
        });
        let spec_views: [TextureView; 5] = std::array::from_fn(|mip| {
            spec_gpu.texture.create_view(&TextureViewDescriptor {
                label: Some("nvf_cloud_ibl_spec_mip_storage"),
                dimension: Some(TextureViewDimension::D2Array),
                base_mip_level: mip as u32,
                mip_level_count: Some(1),
                base_array_layer: 0,
                array_layer_count: Some(6),
                ..default()
            })
        });
        gpu.cached_targets = Some((diff_id, spec_id, diff_view, spec_views));
    }
    let Some((_, _, diff_view, spec_views)) = gpu.cached_targets.as_ref() else { return };

    let compose_layout = cache.get_bind_group_layout(&gpu.compose_layout);
    let compose_bg = device.create_bind_group(
        "nvf_cloud_ibl_compose_bg",
        &compose_layout,
        &BindGroupEntries::sequential((
            compose_u,
            &gpu.base_sky_cube_view,
            &gpu.cube_sampler,
            &gpu.env_diff_array_view,
            &gpu.env_spec_array_view,
            &spec_views[0],
        )),
    );
    let conv_layout = cache.get_bind_group_layout(&gpu.conv_layout);
    let diff_bg = device.create_bind_group(
        "nvf_cloud_ibl_diff_bg",
        &conv_layout,
        &BindGroupEntries::with_indices((
            (0, gpu.compose_uniform.binding().unwrap()),
            (2, &gpu.cube_sampler),
            (6, &gpu.env_diff_cube_view),
            (7, diff_view),
        )),
    );
    let mut spec_bgs = Vec::with_capacity(4);
    for m in 0..4usize {
        let Some(u) = gpu.spec_mip_uniforms[m].binding() else { return };
        spec_bgs.push(device.create_bind_group(
            "nvf_cloud_ibl_spec_bg",
            &conv_layout,
            &BindGroupEntries::with_indices((
                (0, u),
                (2, &gpu.cube_sampler),
                (6, &gpu.env_spec_cube_view),
                (7, &spec_views[m + 1]),
            )),
        ));
    }

    gpu.dirty = false;

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_cloud_ibl");
    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_cloud_ibl_compose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(p_compose);
        pass.set_bind_group(0, &compose_bg, &[]);
        pass.set_bind_group(1, arch_bg, &[]);
        pass.dispatch_workgroups(SPECULAR_SIZE.div_ceil(8), SPECULAR_SIZE.div_ceil(8), 6);
    }
    {
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_cloud_ibl_diffuse"),
            timestamp_writes: None,
        });
        pass.set_pipeline(p_diff);
        pass.set_bind_group(0, &diff_bg, &[]);
        pass.dispatch_workgroups(DIFFUSE_SIZE.div_ceil(8), DIFFUSE_SIZE.div_ceil(8), 6);
    }
    for (m, bg) in spec_bgs.iter().enumerate() {
        let side = (SPECULAR_SIZE >> (m + 1)).max(1);
        let wg = side.div_ceil(8);
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nvf_cloud_ibl_specular"),
            timestamp_writes: None,
        });
        pass.set_pipeline(p_spec);
        pass.set_bind_group(0, bg, &[]);
        pass.dispatch_workgroups(wg, wg, 6);
    }
    span.end(ctx.command_encoder());
}

/// Choose the specular cubemap handle for a world camera under Physical lighting: when the
/// camera carries a ready authored `ReflectionCube` (#5367) and the reflection pairing is in
/// the light loop (`gate_installed`, nvforever lights.rs, lights/reflection_gate.rs
/// `PHYSICAL_PAIR_EDITS`), pair its specular cube with the sky's physical diffuse irradiance
/// cube; otherwise keep the sky's own specular cube. Without the pairing every fragment would
/// read the cube's specular, so the cube stays off then.
fn select_specular_map<'a>(
    physical_specular: &'a Handle<Image>,
    cube: Option<&'a nvf_assets::reflection_cube::ReflectionCube>,
    gate_installed: bool,
) -> &'a Handle<Image> {
    paired_cube(cube, gate_installed).map_or(physical_specular, |c| &c.specular)
}

/// The view's reflection cube when its specular is paired onto the view's light
/// ([`select_specular_map`]): some fill on the GPU, with the reflection pairing installed.
/// Not the last fill's `ready`: the texture shows the previous fill until the next is
/// written, and dropping the pair for that frame flashed the sky's specular on authored
/// surfaces at every refill (#6954; nvf_assets reflection_cube.rs, "On the GPU").
fn paired_cube(
    cube: Option<&nvf_assets::reflection_cube::ReflectionCube>,
    gate_installed: bool,
) -> Option<&nvf_assets::reflection_cube::ReflectionCube> {
    cube.filter(|c| gate_installed && c.on_gpu())
}

/// The intensity of a view's environment map light, and whether it is exact (the
/// unscaled `light_unit()`, for [`ibl_intensity_needs_write`]). A view whose reflection cube is
/// paired keeps `light_unit()`, the cube's own unit (nvf_assets `ReflectionCube`, "Units", and
/// `attach_one`, which writes the same): the visual preset's `sky`/`ambient` scale is not
/// applied to it, so the cube's reflections keep their calibration (review of #6124). Bevy's
/// `EnvironmentMapLight` has one intensity for its diffuse and specular maps, so on that view
/// the sky's diffuse cube stays unscaled too. Every other view takes the preset's scale, but
/// no more than [`UNPAIRED_IBL_SCALE_MAX`]: a preset may dim the sky's light there, never
/// raise it past what a paired view holds [design].
fn view_ibl_intensity(scale: f32, paired: bool) -> (f32, bool) {
    let scale = if paired { 1.0 } else { scale.min(UNPAIRED_IBL_SCALE_MAX) };
    if scale == 1.0 {
        (light_unit(), true)
    } else {
        (light_unit() * scale, false)
    }
}

/// The most a visual preset's `sky × ambient` scale ([`ibl_preset_scale`], up to 4) raises
/// the sky's image-based light on a view without a paired reflection cube: 1, the unit a
/// paired view keeps under every preset ([`view_ibl_intensity`]). Without a material pack
/// (or without one with `_orm` sets) no cube pairs, and under Physical lighting this light
/// is the whole fill on every surface, with no pack occlusion map to hold it back: a scale
/// of 2 to 4 there flattens the sun's shading under a bright fill, the likely amplifier of
/// the blow-out in #7711's picture taken under a visual preset [hypothesis]. Holding it at
/// the paired unit means no view is lit brighter by the sky's light without a pack than with
/// one; a preset's darker fill still applies [design].
///
/// The bound holds on every unpaired view, not only in runs without a pack [design]. Only the
/// world camera (`FlyCam`) is ever given a cube (reflection_sky.rs `decide`), and it pairs
/// only with Reflections on authored materials and Authored materials both on, an authored
/// (`_orm`) set in the mount, the reflection pairing installed, and the cube's first fill on
/// the GPU ([`paired_cube`]). So the bound also applies to a player with a pack who turns
/// either row off, or whose pack has no `_orm` sets (the world camera then unpaired), and
/// always to the water reflection camera (reflection.rs `ReflectionCamera`) and a 3D scope's
/// lens camera (scope_view.rs `LensCamera`), which never carry a cube. Before the bound those
/// views took a brightening preset's scale up to 4; for the reflection and lens cameras beside
/// a paired world camera that lit them brighter than the main view they sit in, a mismatch
/// the bound removes.
const UNPAIRED_IBL_SCALE_MAX: f32 = 1.0;

fn ibl_preset_scale(slot: crate::tone_presets::LightingSlot, interior: bool) -> f32 {
    if slot.is_default() {
        return 1.0;
    }
    let scale = if interior { slot.ambient } else { slot.sky * slot.ambient };
    scale.clamp(0.0, 4.0)
}

/// The visual preset's scale on the sky's light now ([`ibl_preset_scale`] of the lighting slot
/// in effect): what [`update_physical_ibl`] gives [`view_ibl_intensity`], and what the developer
/// aid env_light_log.rs logs.
pub(crate) fn preset_scale(
    sky: &SkyState,
    presets: Option<&crate::tone_presets::TonePresets>,
    creator: Option<&nvf_play::creator::CreatorMenu>,
) -> f32 {
    let in_studio = creator.is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let slot = presets.map_or(crate::tone_presets::LightingSlot::default(), |t| {
        t.effective_lighting(in_studio, sky.interior.is_some(), sky.sun_elevation())
    });
    ibl_preset_scale(slot, sky.interior.is_some())
}

/// What the developer aid env_light_log.rs (#6467 slice S0) reads of the sky's cubes, from
/// the CPU side only: no texture is read back.
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
impl PhysicalIblState {
    /// Rebuilds of the sky's cubes so far, the first included (0 before the first).
    pub(crate) fn rebuilds(&self) -> u64 {
        self.base_sent
    }

    /// The sky's diffuse and specular images, once made.
    pub(crate) fn map_ids(&self) -> (Option<AssetId<Image>>, Option<AssetId<Image>>) {
        (self.diffuse.as_ref().map(Handle::id), self.specular.as_ref().map(Handle::id))
    }

    /// The diffuse cube's value toward each of `normals` (unit, Bevy world), as the last
    /// rebuild computed its texels ([`convolve_diffuse`] of the same table, the 0.85 of
    /// [`CompiledEnvironment::eval_diffuse_sky`] included): irradiance / π, before the f16
    /// rounding and before the GPU cloud pass (`compute_cloud_ibl`), which may rewrite the
    /// cube outdoors. `None` before the first rebuild.
    pub(crate) fn diffuse_toward(&self, normals: &[Vec3]) -> Option<Vec<Vec3>> {
        let env = CompiledEnvironment::new(self.last?);
        Some(normals.iter().map(|&n| convolve_diffuse(&env, n)).collect())
    }

    /// The specular cube's level 0 as linear texels (`SPECULAR_SIZE`² a face, faces in layer
    /// order, rows top down, the layout of nvf_assets `reflection_cube::specular_levels`'s
    /// level 0), decoded from the bytes the last rebuild wrote; `None` before it.
    pub(crate) fn specular_level0(&self) -> Option<Vec<Vec3>> {
        if self.spec_bytes.len() != cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS) {
            return None;
        }
        let texel = |b: &[u8]| {
            let channel = |i: usize| half::f16::from_le_bytes([b[i], b[i + 1]]).to_f32();
            Vec3::new(channel(0), channel(2), channel(4))
        };
        Some(
            cubemap_subresources(SPECULAR_SIZE, SPECULAR_MIPS)
                .filter(|sub| sub.mip == 0)
                .flat_map(|sub| self.spec_bytes[sub.offset..sub.offset + sub.len].as_chunks::<{ BYTES_PER_TEXEL as usize }>().0.iter().map(|b| texel(&b[..])))
                .collect(),
        )
    }

    /// The face side of [`specular_level0`](Self::specular_level0).
    pub(crate) const SPECULAR_SIDE: usize = SPECULAR_SIZE as usize;
}

/// Relative change of the environment map's intensity below which it is not written again
/// (a write marks the camera's `EnvironmentMapLight` changed): a thousandth, far below what
/// shows. The intensity is about `light_unit()` (~1,000), so the absolute 1e-3 it had was a
/// write on nearly every frame a visual preset's lighting blend moved [design].
const IBL_INTENSITY_STEP: f32 = 1e-3;

/// Whether the camera's environment map intensity `current` is to be set to `target`: when
/// `exact` (no visual preset scale: the target is `light_unit()` itself) whenever the two
/// differ, so Default always lands on the unscaled value bit for bit; otherwise when they
/// differ by more than [`IBL_INTENSITY_STEP`] of the larger.
fn ibl_intensity_needs_write(current: f32, target: f32, exact: bool) -> bool {
    if exact || !current.is_finite() || !target.is_finite() {
        return current != target;
    }
    (current - target).abs() > IBL_INTENSITY_STEP * current.abs().max(target.abs())
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_physical_ibl(
    mut commands: Commands,
    sky: Res<SkyState>,
    emittance: Option<Res<crate::emittance::EmittanceState>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    tuning: Option<Res<PhysicalIblTuning>>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<PhysicalIblState>,
    mut cameras: Query<
        (
            Entity,
            Option<&mut EnvironmentMapLight>,
            &GlobalTransform,
            Has<FlyCam>,
            Option<&nvf_assets::reflection_cube::ReflectionCube>,
        ),
        (With<Camera3d>, Or<(With<FlyCam>, With<ReflectionCamera>, With<LensCamera>)>),
    >,
) {
    let daylight = emittance.as_deref().map_or(0.0, |e| e.weather_daylight_luma);
    let params = IblParams::from_sky_with_daylight(&sky, daylight);
    if let Some((_, _, tf, _, _)) = cameras.iter().find(|(_, _, _, is_fly, _)| *is_fly) {
        state.cam_pos = tf.translation();
    }
    if params.needs_rebuild(state.last) {
        let state = &mut *state;
        let initial = state.diffuse.is_none() || state.specular.is_none();
        let (sun_color, sun_dir, outdoors) = write_cubemap_bytes_with_base(
            params,
            &mut state.diff_bytes,
            &mut state.spec_bytes,
            Some(&mut state.base_sky_bytes),
        );
        state.sun_color = sun_color;
        state.sun_dir = sun_dir;
        state.outdoors = outdoors;
        state.base_sent += 1;
        if initial {
            state.diffuse = Some(images.add(cubemap_image(
                DIFFUSE_SIZE,
                1,
                state.diff_bytes.clone(),
                "nvf_physical_ibl_diffuse",
            )));
            state.specular = Some(images.add(cubemap_image(
                SPECULAR_SIZE,
                SPECULAR_MIPS,
                state.spec_bytes.clone(),
                "nvf_physical_ibl_specular",
            )));
        } else {
            state.sent += 1;
        }
        state.last = Some(params);
    }

    let (Some(diffuse_map), Some(specular_map)) = (&state.diffuse, &state.specular) else {
        return;
    };
    let scale = preset_scale(&sky, presets.as_deref(), creator.as_deref())
        * tuning.as_deref().map_or(1.0, |t| t.intensity_scale);

    let gate_installed = nvf_assets::reflection_cube::gate_state() == nvf_assets::reflection_cube::GateState::Installed;
    let mut attached = false;
    for (entity, existing, _, _, cube) in &mut cameras {
        let want_spec = select_specular_map(specular_map, cube, gate_installed);
        let (intensity, exact) = view_ibl_intensity(scale, paired_cube(cube, gate_installed).is_some());
        if let Some(mut env) = existing {
            if env.diffuse_map != *diffuse_map {
                env.diffuse_map = diffuse_map.clone();
            }
            if env.specular_map != *want_spec {
                env.specular_map = want_spec.clone();
            }
            if ibl_intensity_needs_write(env.intensity, intensity, exact) {
                env.intensity = intensity;
            }
        } else {
            commands.entity(entity).insert(EnvironmentMapLight {
                diffuse_map: diffuse_map.clone(),
                specular_map: want_spec.clone(),
                intensity,
                rotation: Quat::IDENTITY,
                affects_lightmapped_mesh_diffuse: true,
            });
            attached = true;
        }
    }
    if attached && !state.attached_logged {
        state.attached_logged = true;
        info!("physical PBR: the sky's image-based light is attached to a world camera");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f16_to_f32(bits: u16) -> f32 {
        let exp = ((bits >> 10) & 0x1f) as i32;
        let mant = (bits & 0x3ff) as u32;
        if exp == 0 {
            return (mant as f32) * 2.0f32.powi(-24);
        }
        if exp == 31 {
            return f32::INFINITY;
        }
        (1.0 + mant as f32 / 1024.0) * 2.0f32.powi(exp - 15)
    }

    fn read_texel_rgb(data: &[u8], offset_bytes: usize) -> Vec3 {
        let r = f16_to_f32(u16::from_le_bytes([data[offset_bytes], data[offset_bytes + 1]]));
        let g = f16_to_f32(u16::from_le_bytes([data[offset_bytes + 2], data[offset_bytes + 3]]));
        let b = f16_to_f32(u16::from_le_bytes([data[offset_bytes + 4], data[offset_bytes + 5]]));
        Vec3::new(r, g, b)
    }

    #[test]
    fn f32_to_f16_conversion_handles_normal_subnormal_and_clamping() {
        assert_eq!(f32_to_f16_bits(0.0), 0);
        assert_eq!(f32_to_f16_bits(-1.0), 0);
        assert_eq!(f32_to_f16_bits(f32::NAN), 0);
        assert_eq!(f32_to_f16_bits(100_000.0), 0x7bff);
        assert_eq!(f32_to_f16_bits(f32::INFINITY), 0x7bff);
        for v in [0.0001f32, 0.05, 0.5, 1.0, 2.5, 12.25, 600.0] {
            let decoded = f16_to_f32(f32_to_f16_bits(v));
            assert!((decoded - v).abs() <= v * 0.002 + 1e-4, "v={v} decoded={decoded}");
        }
    }

    #[test]
    fn cubemap_byte_sizes_and_uniform_irradiance_match_spec() {
        let uniform = IblParams::Indoors {
            ambient: Vec3::new(0.4, 0.5, 0.6),
            dir_color: Vec3::ZERO,
            dir_to_light: Vec3::Y,
        };
        let (diff, spec) = build_cubemaps(uniform);
        let diff_len = diff.data.as_ref().unwrap().len();
        let spec_len = spec.data.as_ref().unwrap().len();
        assert_eq!(diff_len, (DIFFUSE_SIZE * DIFFUSE_SIZE * 6 * 8) as usize);
        let expected_spec_texels: u32 = (0..SPECULAR_MIPS).map(|m| (SPECULAR_SIZE >> m).pow(2)).sum::<u32>() * 6;
        assert_eq!(spec_len, expected_spec_texels as usize * 8);
        let indoor_env = CompiledEnvironment::new(uniform);
        let indoor_irr = convolve_diffuse(&indoor_env, Vec3::Y);
        assert!(indoor_irr.x < 0.4 && indoor_irr.y < 0.5 && indoor_irr.z < 0.6, "indoor IBL stays below raw ambient: {indoor_irr}");

        let pure_uniform = IblParams::Outdoors {
            zenith: Vec3::splat(0.5),
            mid: Vec3::splat(0.5),
            horizon: Vec3::splat(0.5),
            ambient: Vec3::splat(0.5 / AMBIENT_SHARE),
            sun_color: Vec3::ZERO,
            sun_dir: Vec3::Y,
            flash: Vec3::ZERO,
            clearness: 0.0,
            twilight: crate::atmo_luts::TwilightColours::default(),
        };
        let (diff_u, _) = build_cubemaps(pure_uniform);
        let env = CompiledEnvironment::new(pure_uniform);
        let irr_up = convolve_diffuse(&env, Vec3::Y);
        assert!((irr_up - Vec3::splat(0.5 * OUTDOOR_IBL_SCALE)).abs().max_element() < 0.01, "upper hemisphere avg matches target: {irr_up}");
        assert!(read_texel_rgb(diff_u.data.as_ref().unwrap(), 0).x > 0.0);

        let blue_sky = CompiledEnvironment::new(IblParams::Outdoors {
            zenith: Vec3::new(0.10, 0.25, 0.70),
            mid: Vec3::new(0.25, 0.40, 0.65),
            horizon: Vec3::new(0.60, 0.58, 0.52),
            ambient: Vec3::new(0.45, 0.36, 0.28),
            sun_color: Vec3::new(1.0, 0.9, 0.75),
            sun_dir: Vec3::new(0.0, 0.8, -0.6).normalize(),
            flash: Vec3::ZERO,
            clearness: 0.0,
            twilight: crate::atmo_luts::TwilightColours::default(),
        });
        let blue_irr = convolve_diffuse(&blue_sky, Vec3::Y);
        assert!(blue_irr.z > blue_irr.x, "chromatic sky zenith keeps cool sky fill above: {blue_irr}");
    }

    #[test]
    fn specular_sun_peak_aligns_with_bevy_z_flip_convention() {
        // Sun is at North in Bevy (-Z), 45 degrees above horizon.
        let sun_dir = Vec3::new(0.0, 1.0, -1.0).normalize();
        let params = IblParams::Outdoors {
            zenith: Vec3::new(0.1, 0.2, 0.4),
            mid: Vec3::new(0.2, 0.3, 0.5),
            horizon: Vec3::new(0.5, 0.4, 0.3),
            ambient: Vec3::splat(0.3),
            sun_color: Vec3::new(1.0, 0.9, 0.7),
            sun_dir,
            flash: Vec3::ZERO,
            clearness: 0.0,
            twilight: crate::atmo_luts::TwilightColours::default(),
        };
        let (_, spec) = build_cubemaps(params);
        let data = spec.data.as_ref().unwrap();
        let face_stride = (0..SPECULAR_MIPS).map(|m| (SPECULAR_SIZE >> m).pow(2)).sum::<u32>() as usize * 8;
        // Look up face 4 (+Z in cube space -> -Z in world space because cube_to_world flips Z), row y = 0.
        let center = (SPECULAR_SIZE / 2) as usize;
        let north_y0 = read_texel_rgb(data, 4 * face_stride + center * 8);
        // Compare against opposite face 5 (-Z in cube space -> +Z in world space, opposite sun).
        let south_mid = read_texel_rgb(data, 5 * face_stride + (center * SPECULAR_SIZE as usize + center) * 8);
        assert!(north_y0.x > south_mid.x * 2.0, "sun glow lies in -Z world (cube +Z face): north={north_y0} south={south_mid}");
    }

    #[test]
    fn cubemap_subresources_cover_layer_major_layout_without_gaps() {
        let diff_subs: Vec<_> = cubemap_subresources(DIFFUSE_SIZE, 1).collect();
        assert_eq!(diff_subs.len(), 6);
        let mut cursor = 0usize;
        for (face, sub) in diff_subs.iter().enumerate() {
            assert_eq!(sub.face, face as u32);
            assert_eq!(sub.mip, 0);
            assert_eq!(sub.side, DIFFUSE_SIZE);
            assert_eq!(sub.offset, cursor);
            cursor += sub.len;
        }
        assert_eq!(cursor, cubemap_total_bytes(DIFFUSE_SIZE, 1));

        let spec_subs: Vec<_> = cubemap_subresources(SPECULAR_SIZE, SPECULAR_MIPS).collect();
        assert_eq!(spec_subs.len(), 6 * SPECULAR_MIPS as usize);
        cursor = 0;
        let mut idx = 0;
        for face in 0..6u32 {
            for mip in 0..SPECULAR_MIPS {
                let sub = spec_subs[idx];
                let expected_side = SPECULAR_SIZE >> mip;
                assert_eq!(sub.face, face);
                assert_eq!(sub.mip, mip);
                assert_eq!(sub.side, expected_side);
                assert_eq!(sub.offset, cursor);
                cursor += sub.len;
                idx += 1;
            }
        }
        assert_eq!(cursor, cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS));
    }

    #[test]
    fn upload_waits_for_gpu_textures_and_coalesces_updates() {
        let mut images = Assets::<Image>::default();
        let diff_len = cubemap_total_bytes(DIFFUSE_SIZE, 1);
        let spec_len = cubemap_total_bytes(SPECULAR_SIZE, SPECULAR_MIPS);
        let mut state = PhysicalIblState {
            diffuse: Some(images.add(cubemap_image(DIFFUSE_SIZE, 1, vec![0; diff_len], "d"))),
            specular: Some(images.add(cubemap_image(SPECULAR_SIZE, SPECULAR_MIPS, vec![0; spec_len], "s"))),
            diff_bytes: vec![0; diff_len],
            spec_bytes: vec![0; spec_len],
            ..default()
        };
        let mut upload = PhysicalIblUpload::default();

        // Initial image handles already contain their frame-0 data; no queue write needed yet.
        upload.receive(&state);
        assert!(!upload.pending);
        assert!(upload.take_write(true).is_none());

        // Rebuild while GPU textures aren't ready yet stays pending, and newer updates overwrite it.
        state.sent = 1;
        state.diff_bytes.fill(0x11);
        state.spec_bytes.fill(0x12);
        upload.receive(&state);
        assert!(upload.pending);
        assert!(upload.take_write(false).is_none());
        assert!(upload.pending);

        state.sent = 2;
        state.diff_bytes.fill(0x21);
        state.spec_bytes.fill(0x22);
        upload.receive(&state);
        let (d, s) = upload.take_write(true).expect("ready textures consume pending bytes");
        assert!(d.iter().all(|&b| b == 0x21));
        assert!(s.iter().all(|&b| b == 0x22));
        assert!(!upload.pending);
        assert!(upload.take_write(true).is_none());

        // Re-extracting unchanged `sent` does not re-queue a write.
        upload.receive(&state);
        assert!(!upload.pending);
    }

    #[test]
    fn rebuilds_preserve_handles_and_advance_upload_counter() {
        let mut world = World::new();
        world.insert_resource(SkyState::default());
        world.insert_resource(Assets::<Image>::default());
        world.insert_resource(PhysicalIblState::default());
        let cam = world.spawn((Camera3d::default(), ReflectionCamera)).id();

        let mut schedule = Schedule::default();
        schedule.add_systems(update_physical_ibl);
        schedule.run(&mut world);

        let first_diff = world.resource::<PhysicalIblState>().diffuse.as_ref().unwrap().id();
        let first_spec = world.resource::<PhysicalIblState>().specular.as_ref().unwrap().id();
        assert_eq!(world.resource::<PhysicalIblState>().sent, 0);
        assert_eq!(world.resource::<Assets<Image>>().len(), 2);
        let env = world.entity(cam).get::<EnvironmentMapLight>().unwrap();
        assert_eq!(env.diffuse_map.id(), first_diff);
        assert_eq!(env.specular_map.id(), first_spec);

        let mut upload = PhysicalIblUpload::default();
        upload.receive(world.resource::<PhysicalIblState>());
        assert!(!upload.pending);

        // Trigger a sky change exceeding rebuild threshold; handles must stay identical.
        world.resource_mut::<SkyState>().flash = [0.5, 0.5, 0.5];
        schedule.run(&mut world);

        let state = world.resource::<PhysicalIblState>();
        assert_eq!(state.diffuse.as_ref().unwrap().id(), first_diff);
        assert_eq!(state.specular.as_ref().unwrap().id(), first_spec);
        assert_eq!(state.sent, 1);
        assert_eq!(world.resource::<Assets<Image>>().len(), 2);
        let env = world.entity(cam).get::<EnvironmentMapLight>().unwrap();
        assert_eq!(env.diffuse_map.id(), first_diff);
        assert_eq!(env.specular_map.id(), first_spec);

        upload.receive(state);
        assert!(upload.pending);
        assert!(upload.take_write(true).is_some());
    }

    #[test]
    fn cube_lut_round_trips_all_six_faces_and_builds_physical_desert_ibl() {
        let mut lut = [[Vec3::ZERO; 256]; 6];
        for face in 0..6u32 {
            for y in 0..SKY_LUT_SIZE {
                let v = (y as f32 + 0.5) / SKY_LUT_SIZE as f32;
                for x in 0..SKY_LUT_SIZE {
                    let u = (x as f32 + 0.5) / SKY_LUT_SIZE as f32;
                    let dir = cube_to_world(sample_cube_dir(u, v, face));
                    lut[face as usize][y * SKY_LUT_SIZE + x] = dir * 0.5 + Vec3::splat(0.5);
                }
            }
        }
        for face in 0..6u32 {
            for (u, v) in [(0.5, 0.5), (0.25, 0.75), (0.8125, 0.1875)] {
                let dir = cube_to_world(sample_cube_dir(u, v, face));
                let want = dir * 0.5 + Vec3::splat(0.5);
                let got = sample_cube_lut(&lut, dir);
                assert!((got - want).abs().max_element() < 0.004, "face {face} uv ({u},{v}): got={got} want={want}");
            }
        }

        let env = CompiledEnvironment::new(IblParams::Outdoors {
            zenith: Vec3::new(0.05, 0.15, 0.45),
            mid: Vec3::new(0.15, 0.25, 0.45),
            horizon: Vec3::new(0.45, 0.48, 0.50),
            ambient: Vec3::new(0.28, 0.25, 0.22),
            sun_color: Vec3::new(1.0, 0.92, 0.78),
            sun_dir: Vec3::new(0.0, 0.55, -0.835).normalize(),
            flash: Vec3::ZERO,
            clearness: 1.0,
            twilight: crate::atmo_luts::TwilightColours::default(),
        });
        assert!(env.sky_lut.is_some());
        let up_irr = convolve_diffuse(&env, Vec3::Y);
        let ground_irr = convolve_diffuse(&env, Vec3::NEG_Y);
        assert!(up_irr.z > up_irr.x, "clear desert upper hemisphere IBL has cool cobalt sky fill: {up_irr}");
        assert!(ground_irr.x > ground_irr.z, "lower hemisphere IBL has warm Mojave ground bounce: {ground_irr}");
    }

    #[test]
    fn windowed_daylight_lifts_indoor_ibl_while_night_and_windowless_stay_unchanged() {
        let mut sky = SkyState::default();
        let lighting = fnv_world::lighting::CellLighting {
            ambient: [80, 72, 64],
            directional: [120, 108, 92],
            directional_fade: 1.0,
            ..Default::default()
        };
        sky.interior = Some(lighting);

        let night = IblParams::from_sky_with_daylight(&sky, 0.0);
        let base = IblParams::from_sky(&sky);
        assert_eq!(night, base);

        let day = IblParams::from_sky_with_daylight(&sky, 1.0);
        let night_irr = convolve_diffuse(&CompiledEnvironment::new(night), Vec3::Y);
        let day_irr = convolve_diffuse(&CompiledEnvironment::new(day), Vec3::Y);
        assert!(day_irr.x > night_irr.x * 1.4, "day={day_irr} night={night_irr}");
    }
    /// A clear outdoor sky under the physical model at sun height `sun_y` (sun toward -Z).
    fn clear_sky(sun_y: f32, ambient: Vec3) -> IblParams {
        IblParams::Outdoors {
            zenith: Vec3::new(0.05, 0.15, 0.45),
            mid: Vec3::new(0.15, 0.25, 0.45),
            horizon: Vec3::new(0.45, 0.48, 0.50),
            ambient,
            sun_color: Vec3::new(1.0, 0.55, 0.25),
            sun_dir: Vec3::new(0.0, sun_y, -(1.0 - sun_y * sun_y).max(0.0).sqrt()),
            flash: Vec3::ZERO,
            clearness: 1.0,
            twilight: crate::atmo_luts::TwilightColours::default(),
        }
    }

    /// The physical sky alone, as a sky table.
    fn physical_lut(sun_dir: Vec3) -> Box<[[Vec3; 256]; 6]> {
        let mut lut = Box::new([[Vec3::ZERO; 256]; 6]);
        for face in 0..6u32 {
            for y in 0..SKY_LUT_SIZE {
                for x in 0..SKY_LUT_SIZE {
                    lut[face as usize][y * SKY_LUT_SIZE + x] = crate::sky::eval_physical_sky(lut_texel_dir(face, x, y), sun_dir, 1.0);
                }
            }
        }
        lut
    }

    /// A bluish dusk Ambient of the kind the weathers hold (docs/spec-notes/world.md §6 quotes
    /// one), in linear light; made up for the test, not a record's.
    const DUSK_AMBIENT: Vec3 = Vec3::new(0.45, 0.45, 0.85);

    #[test]
    fn lut_cosine_average_weights_by_solid_angle_and_cosine() {
        let flat = [[Vec3::new(0.2, 0.4, 0.8); 256]; 6];
        let avg = lut_cosine_average(&flat, Vec3::Y);
        assert!((avg - Vec3::new(0.2, 0.4, 0.8)).abs().max_element() < 1e-4, "{avg}");
        // L = max(y, 0): ∫ y · y dω / ∫ y dω over the upper hemisphere = (2π/3) / π = 2/3.
        let mut ramp = [[Vec3::ZERO; 256]; 6];
        for face in 0..6u32 {
            for y in 0..SKY_LUT_SIZE {
                for x in 0..SKY_LUT_SIZE {
                    ramp[face as usize][y * SKY_LUT_SIZE + x] = Vec3::splat(lut_texel_dir(face, x, y).y.max(0.0));
                }
            }
        }
        let avg = lut_cosine_average(&ramp, Vec3::Y);
        assert!((avg.x - 2.0 / 3.0).abs() < 0.02, "{avg}");
        // Facing down it sees only the zero half.
        assert!(lut_cosine_average(&ramp, Vec3::NEG_Y).max_element() < 0.02);
    }

    #[test]
    fn twilight_fill_keeps_the_weather_fill_luminance_and_goes_flat_at_night() {
        let target = DUSK_AMBIENT * (AMBIENT_SHARE * OUTDOOR_IBL_SCALE);
        let night_luma = luma(target * NIGHT_FILL_SHARE);
        // By day there is none.
        assert_eq!(twilight_fill(target, Vec3::new(0.1, 0.2, 0.4), 1.0), (0.0, Vec3::ZERO));
        // At night, with the physical sky nearly black, it is the old flat wash exactly.
        let (gain, flat) = twilight_fill(target, Vec3::new(0.0007, 0.0016, 0.004), 0.0);
        assert_eq!(gain, 0.0);
        assert!((flat - target * NIGHT_FILL_SHARE).abs().max_element() < 1e-6, "{flat}");
        // At dusk, with a bright physical sky, it is all shaped by that sky.
        let sky_avg = Vec3::new(0.14, 0.10, 0.18);
        let (gain, flat) = twilight_fill(target, sky_avg, 0.57);
        assert!(gain > 0.0 && flat == Vec3::ZERO, "gain={gain} flat={flat}");
        // Whatever the mix, the average luminance is the weather's.
        for (sky, day_vis) in [(sky_avg, 0.57), (sky_avg * 0.1, 0.2), (sky_avg * 0.3, 0.05), (sky_avg * 0.02, 0.0)] {
            let (gain, flat) = twilight_fill(target, sky, day_vis);
            let got = luma(sky * gain + flat);
            let want = night_luma * (1.0 - day_vis);
            assert!((got - want).abs() <= want * 1e-4 + 1e-7, "sky={sky} day_vis={day_vis}: {got} vs {want}");
        }
    }

    #[test]
    fn twilight_cube_takes_the_physical_sky_light_and_its_ground_reflects_it() {
        // Sun 1.7 degrees under the horizon, a dim Ambient so the physical sky holds light
        // against it whatever its exact level: the fill is that sky, scaled.
        let params = clear_sky(-0.03, DUSK_AMBIENT * 0.1);
        let IblParams::Outdoors { sun_dir, .. } = params else { unreachable!() };
        let env = CompiledEnvironment::new(params);
        let lut = env.sky_lut.as_ref().unwrap();
        let raw = physical_lut(sun_dir);
        let k = luma(lut_cosine_average(lut, Vec3::Y)) / luma(lut_cosine_average(&raw, Vec3::Y));
        assert!(k > 1.0, "the fill adds light: {k}");
        for (face, (raw_face, lut_face)) in raw.iter().zip(lut.iter()).enumerate() {
            for (i, (&p, &l)) in raw_face.iter().zip(lut_face.iter()).enumerate().step_by(7) {
                if luma(p) < 1e-3 {
                    continue;
                }
                let q = l / p;
                assert!((q - Vec3::splat(k)).abs().max_element() < 1e-3 * k, "face {face} texel {i}: {q} vs {k}");
            }
        }
        // The ground lobe is the cube's upper hemisphere times the ground albedo.
        let want = lut_cosine_average(lut, Vec3::Y) * crate::atmo_luts::MOJAVE_GROUND_ALBEDO;
        assert!((env.ground - want).abs().max_element() < 1e-4, "ground={} want={want}", env.ground);
    }

    #[test]
    fn night_cube_keeps_the_flat_weather_fill() {
        let ambient = DUSK_AMBIENT;
        let params = clear_sky(-0.5, ambient);
        let IblParams::Outdoors { sun_dir, .. } = params else { unreachable!() };
        let env = CompiledEnvironment::new(params);
        let lut = env.sky_lut.as_ref().unwrap();
        let raw = physical_lut(sun_dir);
        let fill = ambient * (AMBIENT_SHARE * OUTDOOR_IBL_SCALE * NIGHT_FILL_SHARE);
        // Every texel is the physical (night) sky plus the old flat 0.75 share of the fill.
        for (face, (raw_face, lut_face)) in raw.iter().zip(lut.iter()).enumerate() {
            for (i, (&p, &l)) in raw_face.iter().zip(lut_face.iter()).enumerate() {
                assert!((l - (p + fill)).abs().max_element() < 1e-5, "face {face} texel {i}");
            }
        }
    }

    #[test]
    fn clear_day_cube_is_unchanged_by_the_twilight_fill() {
        // From DAY_FULL_SUN_Y up the table is the physical sky alone (as before) and the
        // ground lobe the fitted day formula; only its blue albedo moved from 0.15 to
        // MOJAVE_GROUND_ALBEDO's 0.16 (+6.7 % blue, about +1 % luminance of the lobe).
        let ambient = Vec3::new(0.28, 0.25, 0.22);
        let params = clear_sky(0.55, ambient);
        let IblParams::Outdoors { sun_dir, sun_color, .. } = params else { unreachable!() };
        let env = CompiledEnvironment::new(params);
        let lut = env.sky_lut.as_ref().unwrap();
        let raw = physical_lut(sun_dir);
        for (face, (raw_face, lut_face)) in raw.iter().zip(lut.iter()).enumerate() {
            for (i, (&p, &l)) in raw_face.iter().zip(lut_face.iter()).enumerate() {
                assert!((l - p).abs().max_element() < 1e-5, "face {face} texel {i}");
            }
        }
        let target = ambient * (AMBIENT_SHARE * OUTDOOR_IBL_SCALE);
        let old_light = target * 0.5 + sun_color * (sun_dir.y * 1.45) + Vec3::new(0.04, 0.09, 0.18);
        let old_ground = old_light * Vec3::new(0.32, 0.24, 0.15);
        assert!((env.ground.x - old_ground.x).abs() < 1e-5 && (env.ground.y - old_ground.y).abs() < 1e-5, "{} vs {old_ground}", env.ground);
        assert!((env.ground.z / old_ground.z - 0.16 / 0.15).abs() < 1e-4);
        assert!((luma(env.ground) / luma(old_ground) - 1.0).abs() < 0.02);
    }

    /// Prints the outdoor cube across the twilight (`-- --nocapture`): the physical sky's
    /// upward average, the weather fill's gain and flat part, the upward diffuse irradiance and
    /// the ground lobe, for a bluish dusk Ambient (`DUSK_AMBIENT`). For tuning
    /// `SKY_FILL_PRESENCE` by picture; asserts only that the numbers are finite.
    #[test]
    fn twilight_cube_breakdown_table() {
        let target = DUSK_AMBIENT * (AMBIENT_SHARE * OUTDOOR_IBL_SCALE);
        println!("sun_y | phys up avg (lum) | fill gain, flat | up irradiance (lum) | ground lobe");
        for sun_y in [-0.20f32, -0.14, -0.10, -0.06, -0.03, 0.0, 0.03, 0.06, 0.15] {
            let params = clear_sky(sun_y, DUSK_AMBIENT);
            let IblParams::Outdoors { sun_dir, .. } = params else { unreachable!() };
            let phys = lut_cosine_average(&physical_lut(sun_dir), Vec3::Y);
            let day_vis = smoothstep(NIGHT_SUN_Y, DAY_FULL_SUN_Y, sun_y);
            let (gain, flat) = twilight_fill(target, phys, day_vis);
            let env = CompiledEnvironment::new(params);
            let up = convolve_diffuse(&env, Vec3::Y);
            println!(
                "{sun_y:+.2} | {:.4} {:.4} {:.4} ({:.4}) | {gain:.3}, {:.4} {:.4} {:.4} | {:.4} {:.4} {:.4} ({:.4}) | {:.4} {:.4} {:.4}",
                phys.x, phys.y, phys.z, luma(phys), flat.x, flat.y, flat.z, up.x, up.y, up.z, luma(up), env.ground.x, env.ground.y, env.ground.z
            );
            assert!(up.is_finite() && env.ground.is_finite() && gain.is_finite());
        }
    }
    /// The sun-to-sky light ratio on a level surface on a clear day, as Physical lighting has it
    /// (`clear_day_sun_sky_ratio`; run with `-- --nocapture` for the table). A measurement: it
    /// asserts only that the ratio is positive and finite, not a target.
    ///
    /// For comparison, a real clear sky's direct-beam irradiance on a horizontal surface over
    /// its diffuse irradiance [hypothesis: from the usual clear-sky diffuse fraction of global
    /// horizontal irradiance, about 10-20 % with the sun high and 50 % or more near the horizon,
    /// as clear-sky radiation models and pyranometer records give it; the numbers below are
    /// remembered ranges, not taken from a cited table; dry desert air sits at the high end]:
    /// 5° about 0.3-1, 10° about 1-2, 20° about 2-4, 40° about 4-7, 60° about 5-9, 80° about
    /// 6-10.
    #[test]
    fn clear_day_sun_to_sky_ratio_table() {
        println!("elevation | sun on level ground (lum) | sky on level ground (lum) | ratio");
        for elevation in [5.0f32, 10.0, 20.0, 40.0, 60.0, 80.0] {
            let r = clear_day_sun_sky_ratio(elevation);
            println!(
                "{elevation:>4.0} deg | {:.3} {:.3} {:.3} ({:.3}) | {:.4} {:.4} {:.4} ({:.4}) | {:.2}",
                r.sun.x,
                r.sun.y,
                r.sun.z,
                luma(r.sun),
                r.sky.x,
                r.sky.y,
                r.sky.z,
                luma(r.sky),
                r.ratio
            );
            assert!(r.ratio.is_finite() && r.ratio > 0.0, "{elevation} deg: {r:?}");
        }
    }

    #[test]
    fn cloud_ibl_shader_is_valid_wgsl_and_cubemaps_allow_storage() {
        use bevy::render::render_resource::ShaderSize;
        use wgpu::naga;
        assert_eq!(CloudIblUniform::SHADER_SIZE.get(), 3 * 16);
        let source = include_str!("cloud_ibl.wesl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("cloud_ibl.wesl: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("cloud_ibl.wesl: {e:?}"));

        let (diff, spec) = build_cubemaps(IblParams::from_sky(&SkyState::default()));
        assert!(diff.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING));
        assert!(spec.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING));

        let (mut d, mut s, mut base) = (Vec::new(), Vec::new(), Vec::new());
        let (_, sun_dir, outdoors) = write_cubemap_bytes_with_base(
            IblParams::from_sky(&SkyState::default()),
            &mut d,
            &mut s,
            Some(&mut base),
        );
        assert!(outdoors && sun_dir.w > 0.5);
        assert_eq!(base.len(), cubemap_total_bytes(SPECULAR_SIZE, 1));
    }

    #[test]
    fn select_specular_map_falls_back_until_reflection_cube_is_ready() {
        let mut images = Assets::<Image>::default();
        let phys_spec = images.add(Image::default());
        let mut cube = nvf_assets::reflection_cube::ReflectionCube::new(&mut images);
        for gate_installed in [false, true] {
            assert_eq!(select_specular_map(&phys_spec, None, gate_installed), &phys_spec);
            assert!(!cube.ready());
            assert_eq!(select_specular_map(&phys_spec, Some(&cube), gate_installed), &phys_spec);
        }
        // Filled but not yet written to the GPU: still the sky's specular.
        cube.fill(|_, _| Vec3::splat(0.5));
        assert!(!cube.ready());
        assert_eq!(select_specular_map(&phys_spec, Some(&cube), true), &phys_spec);
    }

    /// #6954: once a fill is on the GPU the view keeps the cube through a refill (the texture
    /// shows the previous fill until the next is written) and through a fade's every step, so
    /// authored surfaces never flash the sky's specular for a frame.
    #[test]
    fn a_refill_keeps_the_reflection_cube_paired() {
        let mut images = Assets::<Image>::default();
        let phys_spec = images.add(Image::default());
        let mut cube = nvf_assets::reflection_cube::ReflectionCube::new(&mut images);
        cube.fill(|_, _| Vec3::splat(0.5));
        nvf_assets::reflection_cube::test_support::mark_uploaded(&cube);
        assert_eq!(select_specular_map(&phys_spec, Some(&cube), true), &cube.specular);
        cube.fill(|_, _| Vec3::splat(0.2));
        assert!(!cube.ready(), "the refill is not written yet");
        assert_eq!(select_specular_map(&phys_spec, Some(&cube), true), &cube.specular, "still paired");
        cube.fade_to(nvf_assets::reflection_cube::specular_levels(|_, _| Vec3::splat(0.8)), 0.5);
        cube.advance_fade(0.1);
        assert_eq!(select_specular_map(&phys_spec, Some(&cube), true), &cube.specular, "paired while it fades");
        assert_eq!(select_specular_map(&phys_spec, Some(&cube), false), &phys_spec, "never without the pairing");
    }

    /// Review of #6124: a view whose reflection cube is paired keeps the cube's unit intensity
    /// under any visual preset; an unpaired view takes the preset's scale where it dims, and
    /// is held at the unit where it would brighten ([`UNPAIRED_IBL_SCALE_MAX`]: no view is lit
    /// brighter by the sky without a pack than with one). With the default preset (scale 1)
    /// both are the unit, exactly.
    #[test]
    fn a_paired_view_keeps_the_unit_intensity_and_an_unpaired_one_takes_a_dimming_preset_scale() {
        let unit = light_unit();
        assert_eq!(view_ibl_intensity(1.0, false), (unit, true));
        assert_eq!(view_ibl_intensity(1.0, true), (unit, true));
        assert_eq!(view_ibl_intensity(1.5, true), (unit, true));
        assert_eq!(view_ibl_intensity(0.0, true), (unit, true));
        assert_eq!(view_ibl_intensity(0.6, false), (unit * 0.6, false));
        assert_eq!(view_ibl_intensity(0.0, false), (0.0, false));
        // A brightening preset (sky × ambient up to 4, `ibl_preset_scale`) without a paired
        // cube: held at the paired view's unit, exactly.
        for scale in [1.0001, 1.5, 4.0] {
            assert_eq!(view_ibl_intensity(scale, false), (unit, true), "{scale}");
            assert!(view_ibl_intensity(scale, false).0 <= view_ibl_intensity(scale, true).0);
        }
    }

    /// Puts the reflection gate back to Pending when dropped, also when the test fails: the
    /// gate is the one process-wide state these tests touch.
    struct GateGuard;

    impl Drop for GateGuard {
        fn drop(&mut self) {
            nvf_assets::reflection_cube::set_gate_state(nvf_assets::reflection_cube::GateState::Pending);
        }
    }

    /// Review of #6124: `update_physical_ibl` and the cube's attach step together, in either
    /// order within the frame, under a visual preset that scales the IBL by 0.6 (a dimming
    /// one), then under one that would scale it by 2 (sky 2.0, a brightening one). Under the
    /// dimming preset the camera with a reflection cube takes the preset-scaled sky light
    /// until its cube is ready, then holds the unit intensity with the cube's specular map,
    /// frame after frame (the attach step's write is no longer overwritten); a camera without
    /// a cube keeps the scaled value throughout. Under the brightening preset both cameras
    /// hold `light_unit()` exactly from the first frame ([`UNPAIRED_IBL_SCALE_MAX`]), so the
    /// camera whose cube pairs takes no step in intensity when it pairs.
    #[test]
    fn physical_ibl_and_the_cube_attach_keep_a_paired_view_at_the_unit_intensity() {
        use crate::tone_presets::{LightingPreset, LightingSlot, TonePreset, TonePresets};
        use nvf_assets::reflection_cube::{GateState, ReflectionCube, set_gate_state, test_support};

        fn attach(
            mut commands: Commands,
            mut cubes: Query<(Entity, &ReflectionCube, Option<Mut<EnvironmentMapLight>>)>,
            mut told: Local<bool>,
        ) {
            for (entity, cube, existing) in &mut cubes {
                test_support::attach_one(entity, cube, existing, GateState::Installed, true, &mut commands, &mut told);
            }
        }

        let _gate = GateGuard;
        set_gate_state(GateState::Installed);
        let unit = light_unit();
        // (the preset's slot, what an unpaired view's intensity is under it): a dimming
        // preset applies; a brightening one is held at the paired unit, exactly.
        let dimming = LightingSlot { sky: 0.8, ambient: 0.75, ..LightingSlot::default() };
        let brightening = LightingSlot { sky: 2.0, ..LightingSlot::default() };
        assert_eq!(ibl_preset_scale(brightening, false), 2.0);
        for (slot, scaled) in [(dimming, unit * 0.6), (brightening, unit)] {
            let held = scaled == unit;
            let preset = TonePreset {
                name: "IBL Scale Test".into(),
                lighting: LightingPreset { day: slot, sunset: slot, night: slot, interior: slot },
                ..TonePreset::default_preset()
            };
            let presets = TonePresets { presets: vec![preset], active: "IBL Scale Test".into(), ..TonePresets::default() };
            // The unpaired view's intensity: within the write step of the dimming preset's
            // scale, the unit bit for bit under the brightening one.
            let near = |got: f32| if held { got == unit } else { (got - scaled).abs() <= 1e-3 * scaled };

            for attach_first in [false, true] {
                let mut app = App::new();
                app.init_resource::<Assets<Image>>()
                    .insert_resource(SkyState::default())
                    .insert_resource(presets.clone())
                    .init_resource::<PhysicalIblState>()
                    .add_systems(Update, update_physical_ibl);
                if attach_first {
                    app.add_systems(PreUpdate, attach);
                } else {
                    app.add_systems(PostUpdate, attach);
                }
                let mut cube = ReflectionCube::new(&mut app.world_mut().resource_mut::<Assets<Image>>());
                cube.fill(|_, _| Vec3::splat(0.5));
                let cube_spec = cube.specular.clone();
                // Any camera `update_physical_ibl` serves will do (the game's cube is on the world
                // camera, `FlyCam`).
                let paired = app.world_mut().spawn((Camera3d::default(), ReflectionCamera, cube)).id();
                let plain = app.world_mut().spawn((Camera3d::default(), ReflectionCamera)).id();
                let light = |app: &App, e: Entity| app.world().get::<EnvironmentMapLight>(e).expect("light attached").clone();

                // The cube's fill is not on the GPU yet: both cameras take the sky's scaled light
                // (held at the unit under the brightening preset).
                app.update();
                for e in [paired, plain] {
                    let env = light(&app, e);
                    assert_ne!(env.specular_map, cube_spec, "held={held} attach_first={attach_first}");
                    assert!(near(env.intensity), "held={held} attach_first={attach_first}: {} vs {scaled}", env.intensity);
                }
                let before_pairing = light(&app, paired).intensity;

                // The fill is written: the cube pairs and its view holds the unit, frame after frame.
                test_support::mark_uploaded(app.world().get::<ReflectionCube>(paired).unwrap());
                for frame in 0..3 {
                    app.update();
                    let env = light(&app, paired);
                    assert_eq!(env.specular_map, cube_spec, "held={held} attach_first={attach_first} frame {frame}");
                    assert_eq!(env.intensity, unit, "held={held} attach_first={attach_first} frame {frame}: the paired view's intensity");
                    if held {
                        // No step in intensity when the cube pairs: the same value before and after.
                        assert_eq!(env.intensity, before_pairing, "attach_first={attach_first} frame {frame}: a step when the cube paired");
                    }
                    let env = light(&app, plain);
                    assert_ne!(env.specular_map, cube_spec, "held={held} attach_first={attach_first} frame {frame}");
                    assert!(near(env.intensity), "held={held} attach_first={attach_first} frame {frame}: {} vs {scaled}", env.intensity);
                }
            }
        }
    }

    /// A visual preset's blend moves the intensity a little each step: written only past a
    /// thousandth of it, while Default (no scale) always lands on the unscaled value exactly.
    #[test]
    fn ibl_intensity_writes_on_a_relative_step_and_lands_exactly_on_default() {
        let unit = crate::sky::light_unit();
        assert!(unit > 100.0, "{unit}");
        // Default: any difference is written, none is not.
        assert!(!ibl_intensity_needs_write(unit, unit, true));
        assert!(ibl_intensity_needs_write(unit * 1.0001, unit, true));
        assert!(ibl_intensity_needs_write(unit * 0.5, unit, true));
        // Scaled: a creep of a ten-thousandth (≈0.1 at ~1,000, over the old absolute 1e-3) is not
        // written; a step past a thousandth is, up or down.
        let scaled = unit * 0.8;
        assert!(!ibl_intensity_needs_write(scaled, scaled * 1.0001, false));
        assert!(!ibl_intensity_needs_write(scaled, scaled * 0.9999, false));
        assert!(ibl_intensity_needs_write(scaled, scaled * 1.002, false));
        assert!(ibl_intensity_needs_write(scaled, scaled * 0.998, false));
        // To and from zero (a preset's 0) is a change; zero to zero is not.
        assert!(ibl_intensity_needs_write(scaled, 0.0, false));
        assert!(ibl_intensity_needs_write(0.0, scaled, false));
        assert!(!ibl_intensity_needs_write(0.0, 0.0, false));
        // A value that is not finite is always replaced.
        assert!(ibl_intensity_needs_write(f32::NAN, scaled, false));
        assert!(ibl_intensity_needs_write(f32::NAN, unit, true));
    }

    /// An outdoor environment without a sky table (clearness 0): `sky` toward every direction
    /// above the horizon, and below it the blend from `sky` to `ground` of
    /// `eval_sky_with_boost` (whose 0.85 only touches a table).
    fn flat_environment(sky: Vec3, ground: Vec3) -> CompiledEnvironment {
        CompiledEnvironment {
            outdoors: true,
            horizon: sky,
            mid: sky,
            zenith: sky,
            sky_scale: Vec3::ONE,
            target_sky: sky,
            ground,
            sun_color: Vec3::ZERO,
            sun_dir: Vec3::Y,
            dir_color: Vec3::ZERO,
            dir_to_light: Vec3::Y,
            sky_lut: None,
        }
    }

    /// The diffuse cube's unit, which the developer aid env_light_log.rs logs: a constant
    /// radiance c gives c toward every direction (irradiance / π: the irradiance is π c, and
    /// Bevy multiplies the texel by the light's intensity with no 1/π), and a sky lit from
    /// above gives up > horizon > down.
    #[test]
    fn convolve_diffuse_holds_irradiance_over_pi() {
        let c = Vec3::new(0.2, 0.5, 1.0);
        let env = flat_environment(c, c);
        for n in [Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z, Vec3::ONE.normalize()] {
            let e = convolve_diffuse(&env, n);
            assert!((e - c).abs().max_element() < 1e-5, "{n}: {e}");
        }
        // Sky 1 above, black ground below: every sample about +Y lies above the horizon, so up
        // is 1 exactly; toward the horizon about half the samples see the sky (the rest the
        // blend toward the ground); straight down only the blend near the horizon.
        let env = flat_environment(Vec3::ONE, Vec3::ZERO);
        let (up, side, down) = (convolve_diffuse(&env, Vec3::Y), convolve_diffuse(&env, Vec3::X), convolve_diffuse(&env, Vec3::NEG_Y));
        assert!((up - Vec3::ONE).abs().max_element() < 1e-5, "{up}");
        assert!(up.x > side.x && side.x > down.x && down.x >= 0.0, "up {up}, horizon {side}, down {down}");
        assert!(side.x > 0.45 && side.x < 0.75, "{side}");
    }

    /// The aid's accessors read the last rebuild: the diffuse value matches the rebuild's own
    /// arithmetic and level 0 of the specular cube decodes to the texels it wrote.
    #[test]
    fn the_aid_reads_the_last_rebuild_without_a_read_back() {
        let mut state = PhysicalIblState::default();
        assert_eq!(state.rebuilds(), 0);
        assert!(state.diffuse_toward(&[Vec3::Y]).is_none() && state.specular_level0().is_none());
        let params = IblParams::Indoors { ambient: Vec3::new(0.4, 0.5, 0.6), dir_color: Vec3::ZERO, dir_to_light: Vec3::Y };
        write_cubemap_bytes(params, &mut state.diff_bytes, &mut state.spec_bytes);
        state.last = Some(params);
        state.base_sent = 1;
        assert_eq!(state.rebuilds(), 1);
        let up = state.diffuse_toward(&[Vec3::Y]).unwrap()[0];
        assert_eq!(up, convolve_diffuse(&CompiledEnvironment::new(params), Vec3::Y));
        let level0 = state.specular_level0().unwrap();
        let side = PhysicalIblState::SPECULAR_SIDE;
        assert_eq!(level0.len(), 6 * side * side);
        // The +Y face's texel (row 0, column 0) toward its direction, through f16.
        let env = CompiledEnvironment::new(params);
        let inv = 1.0 / SPECULAR_SIZE as f32;
        let dir = cube_to_world(sample_cube_dir(0.5 * inv, 0.5 * inv, 2));
        let want = env.eval_specular_sky(dir);
        let got = level0[2 * side * side];
        assert!((got - want).abs().max_element() <= want.max_element() * 0.002 + 1e-4, "{got} against {want}");
    }
}
