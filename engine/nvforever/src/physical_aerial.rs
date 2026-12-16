//! Physical 32×16×32 camera-frustum Aerial Perspective LUT (Hillaire, EGSR 2020 §5.5) for
//! Physical lighting, shared by world geometry (`pbr_functions.wesl` `apply_fog`) and
//! volumetric clouds (`medium_trace.wesl` at transmittance-weighted `hit_distance`) [design].
//!
//! - Under display-value lighting (`!physical_pbr`), this plugin installs nothing and leaves
//!   `fog.rs`, `haze.rs`, `aerial.rs`, and `volumetric_clouds_air.rs` completely untouched.
//! - Under Physical lighting, outdoors (not underwater, not indoors), a lightweight compute
//!   pass (`physical_aerial_lut.wesl`, 32×16 columns × 32 quadratic depth slices up to 360,000
//!   game units) marches front-to-back through the same packed `256×96` Hillaire transmittance
//!   and multi-scattering LUT (`atmo_luts.rs`) with full Cornette-Shanks Mie forward scattering
//!   toward the sun.
//! - Both distant mountains/terrain (`NVF_AERIAL_LUT` bindings 53–55 on group 0) and
//!   volumetric clouds (`@group(1)` on `medium_trace.wesl`) sample the exact same 3D LUT so
//!   clouds, distant ridges, and the physical sky horizon converge seamlessly.

use crate::atmo_luts::{AtmoLutState, ATMO_H0};
use crate::fly::FlyCam;
use crate::sky::SkyState;
use bevy::asset::{embedded_asset, load_internal_asset, uuid_handle};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::pbr::{DistanceFog, FogFalloff, NvfAerialLutBindings};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_3d, texture_storage_3d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    FilterMode, PipelineCache, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, StorageTextureAccess, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use fnv_world::sky::smoothstep;
use std::sync::atomic::{AtomicU8, Ordering};

/// Frustum aerial LUT dimensions (`32 × 16 × 32` `Rgba16Float`, 128 KiB VRAM).
pub const AERIAL_LUT_X: u32 = 32;
pub const AERIAL_LUT_Y: u32 = 16;
pub const AERIAL_LUT_Z: u32 = 32;
/// Far distance covered by slice 32 (game units): spans both LOD mountains (~200k) and
/// horizon volumetric clouds (350k dome radius) [design].
pub const AERIAL_MAX_DISTANCE: f32 = 360_000.0;
/// Base visual atmosphere distance scale (km per game unit): 60,000 units ≈ 10 km visual
/// Mojave distance, 180,000 units ≈ 30 km horizon mountains, 360,000 units ≈ 60 km clouds [design].
pub const AERIAL_KM_PER_UNIT: f32 = 1.0 / 6_000.0;

const PBR_FUNCTIONS: &str = "embedded://bevy_pbr/render/pbr_functions.wesl";
const LIB_HANDLE: Handle<Shader> = uuid_handle!("9c41f7b2-6d30-4e8a-b1a5-8f2c90e41d73");

/// Patch `pbr_functions.wesl` (after `aerial.rs` has wrapped `nvf_haze`) so views carrying
/// `NVF_AERIAL_LUT` evaluate the shared 32×16×32 frustum aerial perspective LUT while every
/// other view compiles the existing `nvf_aerial`/`nvf_haze` path verbatim.
pub fn aerial_lut_patched(source: &str) -> Option<String> {
    crate::physical_aerial_hook::aerial_lut_patched(source)
}

static PATCH_STATE: AtomicU8 = AtomicU8::new(0);
const PATCH_IN_PLACE: u8 = 1;
const PATCH_FAILED: u8 = 2;

pub fn shader_in_place() -> bool {
    PATCH_STATE.load(Ordering::Relaxed) == PATCH_IN_PLACE
}

/// Uniform uploaded for both the compute pass (`physical_aerial_lut.wesl`) and fragment/cloud
/// readers (`physical_aerial.wesl`, `medium_trace.wesl`). Layout: 224 bytes (std140).
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct PhysicalAerialUniform {
    pub world_from_clip: Mat4,
    pub unjittered_clip_from_world: Mat4,
    pub sun_dir: Vec4,
    /// x: the march's farthest distance (game units); y: km per game unit
    /// ([`effective_km_per_unit`]); z: physical weight [0, 1]; w: weather fog alpha. The LUT
    /// shader uses y both for each step's optical length and for the sampled position along the
    /// ray (`mid_km`, hence the altitude and density profile), holding y at least `1e-7`.
    pub params: Vec4,
    pub weather_fog: Vec4,
    pub weather_range: Vec4,
    /// x: overcast [0, 1], y: rain/precip [0, 1], z: mist extinction (km^-1), w: mist scale height (km).
    pub mist: Vec4,
    /// A visual preset's sky terms (`tone_presets.rs`): x its lighting `sky` multiplier for the
    /// time of day outdoors, y its atmosphere `sky_saturation` (both 1 unchanged); z and w unused.
    /// The LUT shader grades the air's light by them as sky.rs grades the fog colour it replaces
    /// (`apply_sky_color_preset`); the transmittance is left as it is.
    pub preset: Vec4,
}

/// The main world's side of the LUT: `active` outdoors under Physical lighting with the
/// atmosphere LUT and the camera's atmospheric fog (cloud_archetypes.rs `CloudMarch` reads it:
/// without the LUT the trace has no `NVF_AERIAL_LUT` variant, so no archetype march).
#[derive(Resource, Default, Clone)]
pub(crate) struct MainPhysicalAerial {
    pub(crate) active: bool,
    uniform: PhysicalAerialUniform,
    atmo_lut: Option<Handle<Image>>,
}

#[derive(Resource)]
struct PhysicalAerialShader {
    handle: Handle<Shader>,
    patched: bool,
}

pub struct PhysicalAerialPlugin;

impl Plugin for PhysicalAerialPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, LIB_HANDLE, "physical_aerial.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/physical_aerial.wesl"));
        embedded_asset!(app, "physical_aerial_lut.wesl");
        let handle: Handle<Shader> = app.world().resource::<AssetServer>().load(PBR_FUNCTIONS);
        app.insert_resource(PhysicalAerialShader { handle, patched: false })
            .add_systems(PreUpdate, patch_pbr_functions.after(crate::aerial::patch_aerial_system));

        if !nvf_assets::authored::physical_pbr() {
            return;
        }
        app.init_resource::<MainPhysicalAerial>().add_systems(
            PostUpdate,
            update_physical_aerial.after(bevy::transform::TransformSystems::Propagate),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<ExtractedPhysicalAerial>()
            .add_systems(RenderStartup, init_physical_aerial_gpu)
            .add_systems(ExtractSchedule, extract_physical_aerial)
            .add_systems(Render, prepare_physical_aerial.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                compute_physical_aerial_lut
                    .after(Core3dSystems::Prepass)
                    .before(crate::medium::medium_trace_pass)
                    .before(Core3dSystems::MainPass),
            );
    }
}

fn patch_pbr_functions(
    mut state: ResMut<PhysicalAerialShader>,
    mut shaders: ResMut<Assets<Shader>>,
) {
    if state.patched {
        return;
    }
    if crate::aerial::edits_failed() {
        state.patched = true;
        PATCH_STATE.store(PATCH_FAILED, Ordering::Relaxed);
        return;
    }
    if !crate::aerial::edits_in_place() {
        return;
    }
    let Some(shader) = shaders.get(&state.handle) else { return };
    state.patched = true;
    let bevy::shader::Source::Wesl(source) = &shader.source else {
        warn!("{PBR_FUNCTIONS}: not WESL; physical aerial perspective LUT disabled");
        PATCH_STATE.store(PATCH_FAILED, Ordering::Relaxed);
        return;
    };
    let source = crate::lights::unix_lines(source);
    let Some(patched) = aerial_lut_patched(&source) else {
        warn!("{PBR_FUNCTIONS}: aerial anchor not found; physical aerial perspective LUT disabled");
        PATCH_STATE.store(PATCH_FAILED, Ordering::Relaxed);
        return;
    };
    let patched = crate::fog::with_source(shader, patched);
    let _ = shaders.insert(&state.handle, patched);
    PATCH_STATE.store(PATCH_IN_PLACE, Ordering::Relaxed);
}

/// Derive `km_per_unit` from the weather's authored fog far distance so hazy/short-fog
/// weathers thicken the air naturally while clear Mojave skies stay crisp at `AERIAL_KM_PER_UNIT`.
pub fn effective_km_per_unit(fog_far: f32) -> f32 {
    if !fog_far.is_finite() || fog_far <= 0.0 {
        return AERIAL_KM_PER_UNIT;
    }
    let scale = (120_000.0 / fog_far.max(8_000.0)).clamp(0.70, 2.20);
    AERIAL_KM_PER_UNIT * scale
}

/// Derive generic WTHR overcast/rain horizon mist parameters `(overcast, rain, density, scale_h)`.
/// Clear desert skies evaluate to `density = 0.0` so sunlit vistas stay crisp; overcast cloud
/// decks (detected via `mean_cover > 0.55` or cloudy WTHR classification) and rainy weathers add
/// low-altitude horizon mist that softens distant ridge cutouts into the cloud deck (Bauer 2019,
/// slide 19). Uses only generic WTHR/cloud-cover metrics, never weather EDIDs.
pub fn mist_params(clearness: f32, mean_cover: f32, classification: u8, rainy: bool, has_precip: bool) -> Vec4 {
    let cloudy = if (classification & 2) != 0 { 1.0 } else { 0.0 };
    let cover_overcast = smoothstep(0.55, 0.86, mean_cover.clamp(0.0, 1.0));
    let rain_amt = if rainy || (classification & 4) != 0 {
        1.0
    } else if has_precip {
        0.55
    } else {
        0.0
    };
    let overcast_amt = (((1.0 - clearness.clamp(0.0, 1.0)) * 0.65 + cloudy * 0.50 + rain_amt * 0.35).max(cover_overcast)).clamp(0.0, 1.0);
    let mist_on = smoothstep(0.32, 0.85, overcast_amt.max(rain_amt));
    let density = mist_on * (0.056 * overcast_amt + 0.036 * rain_amt);
    let scale_h = 0.48 + 0.14 * rain_amt;
    Vec4::new(overcast_amt, rain_amt, density, scale_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_physical_aerial(
    sky: Option<Res<SkyState>>,
    atmo_lut: Option<Res<AtmoLutState>>,
    cover: Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    graphics: Option<Res<crate::graphics::Graphics>>,
    aerial_tuning: Option<Res<crate::aerial::AerialTuning>>,
    cams: Query<(&GlobalTransform, &Projection, Option<&DistanceFog>), With<FlyCam>>,
    mut out: ResMut<MainPhysicalAerial>,
) {
    let Some(sky) = sky else {
        out.active = false;
        return;
    };
    if !shader_in_place()
        || sky.interior.is_some()
        || crate::lights::display_clip()
        || graphics.as_deref().is_some_and(|g| !g.aerial_perspective)
        || aerial_tuning.as_deref().is_some_and(|t| !t.physical_lut)
    {
        out.active = false;
        return;
    }
    let Some(lut_handle) = atmo_lut.and_then(|s| s.handle.clone()) else {
        out.active = false;
        return;
    };
    let Ok((transform, projection, fog)) = cams.single() else {
        out.active = false;
        return;
    };
    // Underwater fog uses FogFalloff::Linear; outdoors uses FogFalloff::Atmospheric.
    let Some(fog) = fog else {
        out.active = false;
        return;
    };
    let FogFalloff::Atmospheric { extinction, .. } = fog.falloff else {
        out.active = false;
        return;
    };

    let rot = Mat4::from_quat(transform.rotation());
    let clip_from_view = projection.get_clip_from_view();
    let world_from_clip = rot * clip_from_view.inverse();
    let unjittered_clip_from_world = clip_from_view * transform.to_matrix().inverse();

    let clearness = sky.physical_sky_clearness();
    let phys_weight = smoothstep(0.10, 0.85, clearness);
    let sun_dir = sky.sun_dir().normalize_or(Vec3::Y);
    let fog_near = extinction.x;
    let fog_far = extinction.y.max(fog_near + 1.0);
    let fog_power = extinction.z.max(0.01);
    let fog_alpha = fog.color.to_linear().alpha.clamp(0.0, 1.0);
    let weather_fog_rgb = Vec3::from_array(sky.physical_horizon_color());
    let mean_cover = cover.as_deref().and_then(|p| p.0.as_ref()).map_or(0.0, |c| c.mean_cover.clamp(0.0, 1.0));
    let mist_cur = mist_params(
        clearness,
        mean_cover,
        sky.weather.classification,
        sky.weather.rainy,
        sky.weather.precipitation_model.is_some(),
    );
    let mist = if let Some(prev) = sky.prev.as_ref().filter(|_| sky.fade < 1.0) {
        let mist_prev = mist_params(
            clearness,
            mean_cover,
            prev.classification,
            prev.rainy,
            prev.precipitation_model.is_some(),
        );
        mist_prev.lerp(mist_cur, sky.fade.clamp(0.0, 1.0))
    } else {
        mist_cur
    };
    // The visual preset's sky brightness and saturation, as sky.rs `update_sky` takes them
    // outdoors for the fog colour; `(1, 1)` without a preset and in the creator's studio.
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let preset = presets.as_deref().map_or(Vec4::new(1.0, 1.0, 0.0, 0.0), |t| {
        let v = t.effective_values(in_studio);
        let sun_elev = sky.sun_elevation();
        Vec4::new(v.lighting.resolve(false, sun_elev).sky, v.atmosphere.resolve(false, sun_elev).sky_saturation, 0.0, 0.0)
    });

    let aerial_strength = aerial_tuning.as_deref().map_or(1.0, |t| t.strength_scale.clamp(0.0, 4.0));
    out.active = true;
    out.atmo_lut = Some(lut_handle);
    out.uniform = PhysicalAerialUniform {
        world_from_clip,
        unjittered_clip_from_world,
        sun_dir: sun_dir.extend(clearness),
        params: Vec4::new(
            AERIAL_MAX_DISTANCE,
            effective_km_per_unit(fog_far) * aerial_strength,
            phys_weight,
            (fog_alpha * aerial_strength.min(1.0)).clamp(0.0, 1.0),
        ),
        weather_fog: weather_fog_rgb.extend(fog_near),
        weather_range: Vec4::new(fog_far, fog_power, ATMO_H0, 1.0),
        mist,
        preset,
    };
}

#[derive(Resource, Default)]
struct ExtractedPhysicalAerial {
    active: bool,
    uniform: PhysicalAerialUniform,
    atmo_lut: Option<Handle<Image>>,
}

/// Persistent GPU resources for the 32×16×32 frustum Aerial Perspective LUT, shared between
/// world surfaces (`NvfAerialLutBindings`) and `medium_trace_pass` (`@group(1)`).
#[derive(Resource)]
pub struct PhysicalAerialGpu {
    pub uniform: UniformBuffer<PhysicalAerialUniform>,
    pub lut_view: TextureView,
    pub sampler: Sampler,
    compute_layout: BindGroupLayoutDescriptor,
    compute_pipeline: CachedComputePipelineId,
    cloud_layout: BindGroupLayoutDescriptor,
    cloud_group: Option<(bevy::render::render_resource::BufferId, BindGroup)>,
    ready: bool,
}

impl PhysicalAerialGpu {
    /// `@group(1)` bind group for `medium_trace.wesl` once the LUT has been computed at least once.
    pub fn cloud_trace_bind_group(&self) -> Option<&BindGroup> {
        self.ready.then(|| self.cloud_group.as_ref().map(|(_, g)| g)).flatten()
    }
}

/// Standalone `@group(1)` layout helper for tests and pipeline descriptors.
pub fn cloud_aerial_layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "physical_aerial_cloud_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<PhysicalAerialUniform>(false),
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    )
}

fn init_physical_aerial_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    assets: Res<AssetServer>,
) {
    let mut uniform = UniformBuffer::from(PhysicalAerialUniform::default());
    uniform.set_label(Some("nvf_physical_aerial_uniform"));
    uniform.write_buffer(&device, &queue);

    let texture = device.create_texture(&TextureDescriptor {
        label: Some("nvf_physical_aerial_lut_3d"),
        size: Extent3d { width: AERIAL_LUT_X, height: AERIAL_LUT_Y, depth_or_array_layers: AERIAL_LUT_Z },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D3,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let lut_view = texture.create_view(&TextureViewDescriptor::default());
    let lut_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_physical_aerial_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });

    let compute_layout = BindGroupLayoutDescriptor::new(
        "nvf_physical_aerial_compute_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<PhysicalAerialUniform>(false),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_storage_3d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let compute_pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_physical_aerial_lut_pipeline".into()),
        layout: vec![compute_layout.clone()],
        shader: assets.load("embedded://nvforever/physical_aerial_lut.wesl"),
        entry_point: Some("aerial_lut_compute".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });

    commands.insert_resource(PhysicalAerialGpu {
        uniform,
        lut_view,
        sampler: lut_sampler,
        compute_layout,
        compute_pipeline,
        cloud_layout: cloud_aerial_layout(),
        cloud_group: None,
        ready: false,
    });
}

fn extract_physical_aerial(
    mut commands: Commands,
    main: Extract<Option<Res<MainPhysicalAerial>>>,
    cams: Extract<Query<RenderEntity, With<FlyCam>>>,
    bound: Query<Entity, With<NvfAerialLutBindings>>,
    gpu: Option<Res<PhysicalAerialGpu>>,
    mut extracted: ResMut<ExtractedPhysicalAerial>,
) {
    let Some(main) = main.as_deref() else {
        extracted.active = false;
        return;
    };
    extracted.active = main.active;
    extracted.uniform = main.uniform;
    extracted.atmo_lut = main.atmo_lut.clone();

    let Some(gpu) = gpu else { return };
    let buffer = gpu.uniform.buffer().cloned();
    if main.active && gpu.ready {
        if let Some(buf) = buffer {
            let bindings = NvfAerialLutBindings {
                uniform: buf,
                texture: gpu.lut_view.clone(),
                sampler: gpu.sampler.clone(),
            };
            for e in &cams {
                commands.entity(e).try_insert(bindings.clone());
            }
            return;
        }
    }
    for e in &bound {
        commands.entity(e).try_remove::<NvfAerialLutBindings>();
    }
}

fn prepare_physical_aerial(
    extracted: Res<ExtractedPhysicalAerial>,
    mut gpu: Option<ResMut<PhysicalAerialGpu>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };
    if !extracted.active {
        gpu.ready = false;
        return;
    }
    gpu.uniform.set(extracted.uniform);
    gpu.uniform.write_buffer(&device, &queue);
    if let Some(buf) = gpu.uniform.buffer() {
        let id = buf.id();
        if gpu.cloud_group.as_ref().is_none_or(|(k, _)| *k != id) {
            let layout = cache.get_bind_group_layout(&gpu.cloud_layout);
            if let Some(binding) = gpu.uniform.binding() {
                let bg = device.create_bind_group(
                    "nvf_physical_aerial_cloud_bg",
                    &layout,
                    &BindGroupEntries::sequential((binding, &gpu.lut_view, &gpu.sampler)),
                );
                gpu.cloud_group = Some((id, bg));
            }
        }
    }
}

fn compute_physical_aerial_lut(
    extracted: Res<ExtractedPhysicalAerial>,
    mut gpu: Option<ResMut<PhysicalAerialGpu>>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let Some(gpu) = gpu.as_deref_mut() else { return };
    if !extracted.active {
        return;
    }
    let Some(handle) = extracted.atmo_lut.as_ref() else { return };
    let Some(atmo_gpu) = gpu_images.get(handle.id()) else { return };
    let Some(pipeline) = cache.get_compute_pipeline(gpu.compute_pipeline) else { return };
    let Some(uniform_binding) = gpu.uniform.binding() else { return };

    let layout = cache.get_bind_group_layout(&gpu.compute_layout);
    let bg = device.create_bind_group(
        "nvf_physical_aerial_compute_bg",
        &layout,
        &BindGroupEntries::sequential((
            uniform_binding,
            &atmo_gpu.texture_view,
            &atmo_gpu.sampler,
            &gpu.lut_view,
        )),
    );

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
        label: Some("nvf_physical_aerial_lut"),
        timestamp_writes: None,
    });
    let span = diagnostics.time_span(&mut pass, "nvf_physical_aerial_lut");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.dispatch_workgroups(AERIAL_LUT_X.div_ceil(8), AERIAL_LUT_Y.div_ceil(8), 1);
    span.end(&mut pass);
    gpu.ready = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::ShaderSize;

    #[test]
    fn uniform_layout_is_224_bytes() {
        assert_eq!(PhysicalAerialUniform::SHADER_SIZE.get(), 2 * 64 + 6 * 16);
    }

    #[test]
    fn mist_params_stay_zero_on_clear_sky_and_rise_for_overcast_and_rain() {
        let clear = mist_params(0.92, 0.29, 1, false, false);
        assert_eq!(clear.z, 0.0, "clear sky stays free of overcast mist: {clear:?}");
        let deck_overcast = mist_params(0.85, 0.88, 1, false, false);
        assert!(deck_overcast.z > 0.04, "heavy cloud deck triggers horizon mist even without cloudy bit: {deck_overcast:?}");
        let overcast = mist_params(0.18, 0.80, 2, false, false);
        assert!(overcast.z > 0.04, "overcast adds horizon mist: {overcast:?}");
        let rain = mist_params(0.15, 0.90, 4, true, true);
        assert!(rain.z > overcast.z, "rain thickens mist beyond dry overcast: {rain:?}");
    }

    #[test]
    fn compute_shader_is_valid_wgsl() {
        use wgpu::naga;
        let source = include_str!("physical_aerial_lut.wesl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(module
            .entry_points
            .iter()
            .any(|e| e.stage == naga::ShaderStage::Compute && e.name == "aerial_lut_compute"));
    }

    /// The far air floor of physical_aerial_lut.wesl, the same arithmetic in Rust: the share
    /// of a point's light hidden at least, at `distance` game units along a ray whose
    /// direction rises `ray_y` (Bevy y), under the weather's fog (`near`, `far`, `power`,
    /// `alpha`), the preset's `aerial_strength` and the clear-air weight `clear_air`.
    const AIR_FLOOR_SHARE: f32 = 0.6;
    const AIR_FLOOR_START: f32 = 30_000.0;
    const AIR_FLOOR_FULL: f32 = 80_000.0;
    const AIR_FLOOR_RISE_START: f32 = 8_000.0;
    const AIR_FLOOR_RISE_END: f32 = 20_000.0;
    #[allow(clippy::too_many_arguments)]
    fn far_air_hidden(distance: f32, ray_y: f32, near: f32, far: f32, power: f32, alpha: f32, aerial_strength: f32, clear_air: f32) -> f32 {
        let far = far.max(near + 1.0);
        let fog_t = ((distance * aerial_strength.max(0.0) - near) / (far - near).max(1.0)).clamp(0.0, 1.0);
        let rise = ray_y.max(0.0) * distance;
        let low_air = 1.0 - smoothstep(AIR_FLOOR_RISE_START, AIR_FLOOR_RISE_END, rise);
        let curve = if fog_t > 0.0 { fog_t.powf(power.max(0.01)) } else { 0.0 };
        curve * alpha * AIR_FLOOR_SHARE * smoothstep(AIR_FLOOR_START, AIR_FLOOR_FULL, distance) * low_air * clear_air
    }

    /// The shader holds the mirror's constants and arithmetic.
    #[test]
    fn far_air_floor_matches_the_shader() {
        let src: String = include_str!("physical_aerial_lut.wesl").chars().filter(|c| !c.is_whitespace()).collect();
        for (name, v) in [
            ("AIR_FLOOR_SHARE", AIR_FLOOR_SHARE),
            ("AIR_FLOOR_START", AIR_FLOOR_START),
            ("AIR_FLOOR_FULL", AIR_FLOOR_FULL),
            ("AIR_FLOOR_RISE_START", AIR_FLOOR_RISE_START),
            ("AIR_FLOOR_RISE_END", AIR_FLOOR_RISE_END),
        ] {
            let at = src.find(&format!("const{name}:f32=")).unwrap_or_else(|| panic!("{name} not in the shader"));
            let rest = &src[at + name.len() + 10..];
            let lit: f32 = rest[..rest.find(';').unwrap()].parse().unwrap();
            assert_eq!(lit, v, "{name}");
        }
        for line in [
            "letaerial_strength=1.0;",
            "letfloor_fog_t=clamp((cur_d*aerial_strength-fog_near)/max(fog_far-fog_near,1.0),0.0,1.0);",
            "letrise=max(ray_dir.y,0.0)*cur_d;",
            "letlow_air=1.0-smoothstep(AIR_FLOOR_RISE_START,AIR_FLOOR_RISE_END,rise);",
            "letfloor_hidden=select(0.0,pow(floor_fog_t,fog_power),floor_fog_t>0.0)*fog_alpha*AIR_FLOOR_SHARE*smoothstep(AIR_FLOOR_START,AIR_FLOOR_FULL,cur_d)*low_air*clear_air;",
            "iffloor_t<phys_t{phys_l+=air_rgb*(phys_t-floor_t);phys_t=floor_t;}",
        ] {
            assert!(src.contains(line), "shader: {line}");
        }
    }

    /// With NVWastelandClear's fog (near -10, far 200,000, power 0.6) and an aerial scale of
    /// 0.88 the floor leaves the first ~35,000 units alone, hides about a sixth at 60,000,
    /// about 0.4 at 120,000 and the whole share from the fog's far distance on; it hides
    /// nothing up in the sky, without clear air or (almost) without air.
    #[test]
    fn far_air_floor_follows_the_weathers_fog_distance() {
        let level = |d: f32| far_air_hidden(d, 0.0, -10.0, 200_000.0, 0.6, 1.0, 0.88, 1.0);
        assert_eq!(level(20_000.0), 0.0, "crisp near ground");
        assert!(level(35_000.0) < 0.02, "{}", level(35_000.0));
        assert!((0.13..0.24).contains(&level(60_000.0)), "{}", level(60_000.0));
        assert!((0.36..0.46).contains(&level(120_000.0)), "{}", level(120_000.0));
        assert!((level(250_000.0) - AIR_FLOOR_SHARE).abs() < 1e-6, "{}", level(250_000.0));
        let mut last = 0.0;
        for i in 0..=72 {
            let h = level(i as f32 * 5_000.0);
            assert!(h >= last, "rises with distance");
            last = h;
        }
        // Looking down at the valley: all of it; up at the clouds: none.
        assert_eq!(far_air_hidden(250_000.0, -0.1, -10.0, 200_000.0, 0.6, 1.0, 0.88, 1.0), level(250_000.0));
        assert_eq!(far_air_hidden(250_000.0, 0.2, -10.0, 200_000.0, 0.6, 1.0, 0.88, 1.0), 0.0);
        assert_eq!(far_air_hidden(250_000.0, 0.0, -10.0, 200_000.0, 0.6, 1.0, 0.88, 0.0), 0.0, "hazy and overcast skies keep the weather blend");
        assert!(far_air_hidden(250_000.0, 0.0, -10.0, 200_000.0, 0.6, 1.0, 0.0, 1.0) < 0.01, "aerial_strength 0: almost no air");
        assert!(far_air_hidden(120_000.0, 0.0, -10.0, 200_000.0, 0.6, 1.0, 2.0, 1.0) > level(120_000.0), "more strength, more air");
    }

    /// At twilight the air leans toward the dome's horizon colour (`weather_fog`, sky.rs
    /// `physical_horizon_color`, which carries the twilight glow in the weather's colour)
    /// rather than a fixed colour of its own.
    #[test]
    fn twilight_air_leans_to_the_domes_horizon_colour() {
        let src: String = include_str!("physical_aerial_lut.wesl").chars().filter(|c| !c.is_whitespace()).collect();
        assert!(src.contains("constTWILIGHT_AIR_SHARE:f32=0.8;"), "the share, a look choice");
        assert!(src.contains("phys_l=mix(phys_l,air_rgb*(1.0-phys_t),twilight*TWILIGHT_AIR_SHARE);"));
        // At twilight both terms add the horizon colour dimmed, so far land stays dark; by
        // day (the gate 0) they add it in full.
        assert!(src.contains("constTWILIGHT_AIR_DIM:f32=0.9;"), "the dimming, a look choice");
        assert!(src.contains("letdusk_light=1.0-TWILIGHT_AIR_DIM*twilight;letair_rgb=weather_fog_rgb*dusk_light;"));
        assert!(!src.contains("twi_air"), "no fixed twilight colour is added to the air");
    }

    #[test]
    fn effective_km_per_unit_scales_monotonically_with_fog_far() {
        assert!((effective_km_per_unit(120_000.0) - AERIAL_KM_PER_UNIT).abs() < 1e-8);
        assert!(effective_km_per_unit(20_000.0) > AERIAL_KM_PER_UNIT);
        assert!(effective_km_per_unit(300_000.0) < AERIAL_KM_PER_UNIT);
        assert_eq!(effective_km_per_unit(0.0), AERIAL_KM_PER_UNIT);
    }
}
