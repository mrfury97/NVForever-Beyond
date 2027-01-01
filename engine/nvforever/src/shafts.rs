//! Sun shafts of the enhanced graphics (`graphics.rs`, docs/design/graphics-enhanced.md
//! §3.7): the sky around the sun, where nothing stands in front of it, is blurred along
//! the lines towards the sun and added to the picture, so light streams past the
//! mountains, roofs and poles that cut into it (screen-space light scattering, the way
//! games of the original's era and after drew "god rays").
//!
//! Tied to the weather: the source is the game's own sky and sun as drawn (their colours,
//! the clouds in front of the sun), and how strongly the light scatters follows the
//! weather's fog: the nearer its fog far distance, the hazier the air and the stronger
//! the shafts ([`HAZE_REF`]). None indoors, none once the sun is down, fading out as the
//! sun leaves the screen.
//!
//! Bevy's volumetric fog was tried for this and dropped (the design note §4).
//!
//! Quarter-size passes on the tonemapped picture after the temporal anti-aliasing and
//! before bloom and sharpening; on the main camera only, while it carries [`LightShafts`].
//!
//! **Yielding to the light in the air** [design, #3032 stage 3: only while the
//! air actually draws]: decided in the render world,
//! per view and per frame. The light's composite (medium_air_compose.rs `air_compose_pass`,
//! before early post) records a view when it issued its draw of the light
//! (`AirComposedViews`); this pass, after tonemapping in the same frame, skips on such a view
//! ([`shafts_skip`]), so the two never add rays to the same picture, and the shafts stay
//! whenever the light did not draw (a refused view, a pipeline still compiling, the gate
//! shut). The shafts' own uniform is left as it is. One log line when a view's shafts start
//! yielding and one when they resume. The game's settings page greys the Sun shafts row while
//! the light is wanted at a strength above 0 (settings.rs `shafts_status`).

use crate::fly::FlyCam;
use crate::sky::SkyState;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    Extent3d, FilterMode, FragmentState, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, TextureDescriptor, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages, TextureView,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

/// Strength of the shafts in the clearest air [engineering choice, by eye at Goodsprings
/// at dusk in NVWastelandClear, fog far 200,000].
const STRENGTH_CLEAR: f32 = 0.6;
/// Added strength in the haziest air (fog far at or below [`HAZE_REF`]).
const STRENGTH_HAZE: f32 = 0.9;
/// Fog far distance (game units) at which the air counts as fully hazy: the haze is
/// `HAZE_REF / fog far`, up to 1 [engineering choice].
const HAZE_REF: f32 = 20_000.0;
/// The shafts reach this share of the way from a pixel towards the sun [engineering choice].
const LENGTH: f32 = 0.85;
/// The source: sky within this distance of the sun on the screen (share of the picture's
/// height) [engineering choice].
const SOURCE_RADIUS: f32 = 0.3;

/// Sun shafts on a camera, kept up to date by [`follow_sun`].
#[derive(Component, ExtractComponent, Clone, Copy, Default, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct LightShafts {
    /// x, y: the sun on the screen (uv, may lie outside 0..1), z: strength (0: none this
    /// frame), w: the picture's width / height.
    pub sun: Vec4,
    /// rgb: tint (display values), w: length (share of the way to the sun).
    pub tint: Vec4,
    /// x: source radius, y: distance (game units) beyond which the depth is the sky dome's,
    /// z: the projection's near plane, w unused.
    pub source: Vec4,
}

/// Live overlay tuning parameters for Sun Shafts (`shafts.rs`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ShaftsTuning {
    pub strength_scale: f32,
    pub length: f32,
    pub source_radius: f32,
}

impl Default for ShaftsTuning {
    fn default() -> Self {
        Self {
            strength_scale: 1.0,
            length: LENGTH,
            source_radius: SOURCE_RADIUS,
        }
    }
}

pub struct ShaftsPlugin;

impl Plugin for ShaftsPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "shafts.wesl");
        app.init_resource::<ShaftsTuning>()
            .add_plugins((ExtractComponentPlugin::<LightShafts>::default(), UniformComponentPlugin::<LightShafts>::default()))
            .add_systems(
                PostUpdate,
                follow_sun
                    .after(bevy::camera::CameraUpdateSystems)
                    .after(bevy::transform::TransformSystems::Propagate)
                    .after(crate::underwater::underwater_fog),
            );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<crate::medium_air_compose::AirComposedViews>()
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(Render, (drop_stale, prepare, crate::medium_air_compose::forget_composed).in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                shafts_pass
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .after(crate::ssao::ao_pass)
                    .after(crate::taa::taa_pass)
                    .after(bevy::anti_alias::fxaa::fxaa)
                    .after(bevy::anti_alias::smaa::smaa)
                    .before(crate::imagespace::blur_pass),
            );
    }
}

/// How hazy the weather's air is (0..1) from its fog far distance and the fog's
/// strength (the alpha of a weather fade into or out of no fog).
pub fn haze(fog_far: f32, fog_strength: f32) -> f32 {
    if !fog_far.is_finite() || !fog_strength.is_finite() {
        return 0.0;
    }
    (HAZE_REF / fog_far.max(1.0)).min(1.0) * fog_strength.clamp(0.0, 1.0)
}

/// The log lines of the yield: one when the shafts start yielding to the light in the air,
/// one when they resume; none while the answer is the one before.
pub(crate) fn yield_step(was: &mut bool, now: bool) -> Option<&'static str> {
    if *was == now {
        return None;
    }
    *was = now;
    Some(if now { "sun shafts: yielding to the light in the air" } else { "sun shafts: the light in the air no longer draws, the shafts resume" })
}

/// Whether a view's shafts skip this frame: the light in the air composited on that view in
/// this render frame (`composed.now`). Keeps `composed.yielded` and returns the yield's log
/// line when the answer changed for that view ([`yield_step`]) [design].
pub(crate) fn shafts_skip(composed: &mut crate::medium_air_compose::AirComposedViews, view: Entity) -> (bool, Option<&'static str>) {
    let now = composed.now.contains(&view);
    let mut was = composed.yielded.contains(&view);
    let line = yield_step(&mut was, now);
    if line.is_some() {
        if was {
            composed.yielded.push(view);
        } else {
            composed.yielded.retain(|v| *v != view);
        }
    }
    (now, line)
}

/// The sun's place on the screen and the strength and tint of its shafts this frame.
#[expect(clippy::too_many_arguments, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn follow_sun(
    sky: Res<SkyState>,
    submerged: Option<Res<crate::underwater::CameraSubmerged>>,
    presets: Option<Res<crate::tone_presets::TonePresets>>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    tuning: Option<Res<ShaftsTuning>>,
    photo: Option<Res<nvf_play::photo_mode::PhotoMode>>,
    mut held_sun: Local<Option<(Vec3, f32)>>,
    mut cams: Query<(&GlobalTransform, &Projection, &mut LightShafts), With<FlyCam>>,
) {
    let Ok((gt, proj, mut shafts)) = cams.single_mut() else { return };
    let Projection::Perspective(p) = proj else { return };
    let t = tuning.as_deref().copied().unwrap_or_default();
    let mut strength = 0.0;
    let mut uv = Vec2::splat(0.5);
    if sky.interior.is_none() && !submerged.is_some_and(|s| s.0) {
        let (to_sun, elev) = if photo.as_deref().is_some_and(|m| m.holds_view()) {
            held_sun.unwrap_or_else(|| (sky.sun_light_dir(), sky.sun_light_elevation()))
        } else {
            let live = (sky.sun_light_dir(), sky.sun_light_elevation());
            *held_sun = Some(live);
            live
        };
        // The sun as a point at infinity: its direction in view space, projected.
        let v = gt.compute_transform().rotation.inverse() * to_sun;
        let clip = proj.get_clip_from_view() * v.extend(0.0);
        if clip.w > 1e-4 {
            let ndc = clip.xy() / clip.w;
            uv = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            // Fades out as the sun leaves the screen, and as it sets [the sun disc's own
            // fade: sky.rs SkyState::light].
            let edge = ndc.x.abs().max(ndc.y.abs());
            let on_screen = 1.0 - smoothstep(1.0, 1.6, edge);
            let up = smoothstep(-2.0, 3.0, elev);
            let haze = crate::fog::weather_curve(&sky).map_or(0.0, |c| haze(c.far, c.strength));
            let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
            let preset_shafts = presets.as_deref().map_or(1.0, |t| t.effective_atmosphere(in_studio, sky.interior.is_some(), elev).shafts);
            strength = (STRENGTH_CLEAR + STRENGTH_HAZE * haze) * on_screen * up;
            if preset_shafts != 1.0 {
                strength *= preset_shafts;
            }
            if (t.strength_scale - 1.0).abs() > 1e-4 {
                strength *= t.strength_scale;
            }
            if !strength.is_finite() {
                strength = 0.0;
            }
        }
    }
    let tint = Vec3::ONE;
    let new = LightShafts {
        sun: Vec4::new(uv.x, uv.y, strength, p.aspect_ratio),
        tint: tint.extend(t.length),
        source: Vec4::new(t.source_radius, crate::sky::SKY_DEPTH_FROM, p.near, 0.0),
    };
    if shafts.sun != new.sun || shafts.tint != new.tint || shafts.source != new.source {
        *shafts = new;
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Resource)]
pub(crate) struct ShaftsPipelines {
    /// The source pass's layouts with a single-sampled and a multisampled depth.
    source_layouts: [BindGroupLayoutDescriptor; 2],
    /// One texture, sampler, uniform (radial blurs); and with the shafts (composite).
    single: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    base: RenderPipelineDescriptor,
    source: HashMap<bool, CachedRenderPipelineId>,
    /// radial_fine, radial_coarse (into RAYS_FORMAT).
    radial: [CachedRenderPipelineId; 2],
    composite: HashMap<TextureFormat, CachedRenderPipelineId>,
}

#[derive(Component)]
pub(crate) struct ShaftsView {
    source: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
    multi: bool,
    /// The picture's format the composite pipeline was built for.
    format: TextureFormat,
    /// Quarter-res scratch buffers; allocated only while `LightShafts::sun.z > 0.0` (#5065).
    targets: Option<(CachedTexture, CachedTexture)>,
}

/// Remove [`ShaftsView`] (and its quarter-res textures) once [`LightShafts`] leaves a view (#5065).
fn drop_stale(mut commands: Commands, stale: Query<Entity, (With<ShaftsView>, Without<LightShafts>)>) {
    for entity in &stale {
        commands.entity(entity).remove::<ShaftsView>();
    }
}

const RAYS_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

fn init_pipelines(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>, cache: Res<PipelineCache>) {
    let tex = || texture_2d(TextureSampleType::Float { filterable: true });
    let source_layout = |multi: bool| {
        let depth = if multi { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        BindGroupLayoutDescriptor::new(
            "shafts_source_layout",
            &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), uniform_buffer::<LightShafts>(true), depth)),
        )
    };
    let single = BindGroupLayoutDescriptor::new(
        "shafts_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), uniform_buffer::<LightShafts>(true))),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "shafts_composite_layout",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (tex(), sampler(SamplerBindingType::Filtering), uniform_buffer::<LightShafts>(true), tex())),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });
    let base = RenderPipelineDescriptor {
        label: Some("shafts_pipeline".into()),
        layout: vec![single.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader: assets.load("embedded://nvforever/shafts.wesl"), ..default() }),
        ..default()
    };
    let radial = ["radial_fine", "radial_coarse"].map(|entry| {
        let mut d = base.clone();
        if let Some(f) = d.fragment.as_mut() {
            f.entry_point = Some(entry.into());
            f.targets = vec![Some(ColorTargetState { format: RAYS_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
        }
        cache.queue_render_pipeline(d)
    });
    commands.insert_resource(ShaftsPipelines {
        source_layouts: [source_layout(false), source_layout(true)],
        single,
        composite_layout,
        sampler,
        base,
        source: HashMap::default(),
        radial,
        composite: HashMap::default(),
    });
}

fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<ShaftsPipelines>,
    mut textures: ResMut<TextureCache>,
    mut transient: Option<ResMut<crate::vram_transient::TransientAliasCache>>,
    device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedView, &Msaa, &LightShafts)>,
) {
    for (entity, view, msaa, shafts) in &views {
        let multi = msaa.samples() > 1;
        let format = view.target_format;
        let source = match pipelines.source.get(&multi) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                d.layout = vec![pipelines.source_layouts[multi as usize].clone()];
                if let Some(f) = d.fragment.as_mut() {
                    f.entry_point = Some("source".into());
                    f.targets = vec![Some(ColorTargetState { format: RAYS_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
                    f.shader_defs.push("SOURCE".into());
                    if multi {
                        f.shader_defs.push("MULTISAMPLED".into());
                    }
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.source.insert(multi, id);
                id
            }
        };
        let composite = match pipelines.composite.get(&format) {
            Some(id) => *id,
            None => {
                let mut d = pipelines.base.clone();
                d.layout = vec![pipelines.composite_layout.clone()];
                if let Some(f) = d.fragment.as_mut() {
                    f.entry_point = Some("composite".into());
                    f.targets = vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })];
                }
                let id = cache.queue_render_pipeline(d);
                pipelines.composite.insert(format, id);
                id
            }
        };
        let targets = if shafts.sun.z.is_finite() && shafts.sun.z > 0.0 {
            let size = UVec2::new(view.viewport.z.div_ceil(4), view.viewport.w.div_ceil(4)).max(UVec2::ONE);
            let mut quarter = |label: &'static str| {
                let desc = TextureDescriptor {
                    label: Some(label),
                    size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: RAYS_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                };
                match transient.as_deref_mut() {
                    Some(alias) => alias.get(&device, &mut textures, crate::vram_transient::TransientPassGroup::Shafts, desc),
                    None => textures.get(&device, desc),
                }
            };
            Some((quarter("shafts_a"), quarter("shafts_b")))
        } else {
            None
        };
        commands.entity(entity).insert(ShaftsView { source, composite, multi, format, targets });
    }
}

fn draw(ctx: &mut RenderContext, label: &'static str, target: &TextureView, pipeline: &RenderPipeline, bind_group: &BindGroup, offset: u32) {
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: Operations::default() })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[offset]);
    pass.draw(0..3, 0..1);
}

/// The sky near the sun into a quarter-size texture, blurred towards the sun twice, added
/// to the picture.
pub(crate) fn shafts_pass(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<LightShafts>, &LightShafts, &ShaftsView, &ViewPrepassTextures)>,
    pipelines: Res<ShaftsPipelines>,
    cache: Res<PipelineCache>,
    (uniforms, composed): (Res<ComponentUniforms<LightShafts>>, Option<ResMut<crate::medium_air_compose::AirComposedViews>>),
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    // The light in the air drew on this view this frame: the shafts yield (the module doc).
    if let Some(mut composed) = composed {
        let (skip, line) = shafts_skip(&mut composed, entity);
        if let Some(line) = line {
            info!("{line}");
        }
        if skip {
            return;
        }
    }
    let (target, index, shafts, sv, prepass) = view.into_inner();
    if !shafts.sun.z.is_finite() || shafts.sun.z <= 0.0 {
        return;
    }
    let Some((a, b)) = &sv.targets else { return };
    if crate::ssao::depth_multisampled(prepass) != Some(sv.multi) || !crate::ssao::format_matches(target, sv.format) {
        return;
    }
    let Some(depth) = prepass.depth_only_view() else { return };
    let (Some(source), Some(composite)) = (cache.get_render_pipeline(sv.source), cache.get_render_pipeline(sv.composite)) else { return };
    let radial: Option<Vec<_>> = pipelines.radial.iter().map(|id| cache.get_render_pipeline(*id)).collect();
    let Some(radial) = radial else { return };
    let Some(binding) = uniforms.uniforms().binding() else { return };
    // GPU time of the pass (recorded with --log-frame-times, graphics.rs).
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "nvf_sun_shafts");
    let offset = index.index();
    let post = target.post_process_write();
    let layout = cache.get_bind_group_layout(&pipelines.source_layouts[sv.multi as usize]);
    let bg = device.create_bind_group("shafts_source", &layout, &BindGroupEntries::sequential((post.source, &pipelines.sampler, binding.clone(), depth)));
    draw(&mut ctx, "shafts_source_pass", &a.default_view, source, &bg, offset);
    let single = cache.get_bind_group_layout(&pipelines.single);
    let bg = device.create_bind_group("shafts_fine", &single, &BindGroupEntries::sequential((&a.default_view, &pipelines.sampler, binding.clone())));
    draw(&mut ctx, "shafts_fine_pass", &b.default_view, radial[0], &bg, offset);
    let bg = device.create_bind_group("shafts_coarse", &single, &BindGroupEntries::sequential((&b.default_view, &pipelines.sampler, binding.clone())));
    draw(&mut ctx, "shafts_coarse_pass", &a.default_view, radial[1], &bg, offset);
    let layout = cache.get_bind_group_layout(&pipelines.composite_layout);
    let bg = device.create_bind_group("shafts_composite", &layout, &BindGroupEntries::sequential((post.source, &pipelines.sampler, binding, &a.default_view)));
    draw(&mut ctx, "shafts_composite_pass", post.destination, composite, &bg, offset);
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::{drop_stale, follow_sun, haze, shafts_skip, yield_step, LightShafts, ShaftsView};
    use crate::fly::FlyCam;
    use crate::medium_air_compose::AirComposedViews;
    use crate::sky::SkyState;
    use crate::underwater::CameraSubmerged;
    use bevy::prelude::*;
    use bevy::render::render_resource::{CachedRenderPipelineId, TextureFormat};
    use bevy::shader::ShaderDefVal;

    #[test]
    fn haze_follows_the_fog_far_distance() {
        assert!((haze(200_000.0, 1.0) - 0.1).abs() < 1e-6);
        assert_eq!(haze(10_000.0, 1.0), 1.0);
        assert_eq!(haze(10_000.0, 0.0), 0.0);
    }

    #[test]
    fn haze_sanitizes_non_finite_inputs() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(haze(bad, 1.0), 0.0, "non-finite fog_far {bad}");
            assert_eq!(haze(20_000.0, bad), 0.0, "non-finite fog_strength {bad}");
        }
    }

    /// The yield's log: a line when it starts and one when it ends, nothing in between.
    #[test]
    fn the_yield_says_when_it_starts_and_ends() {
        let mut was = false;
        assert_eq!(yield_step(&mut was, false), None);
        assert_eq!(yield_step(&mut was, true), Some("sun shafts: yielding to the light in the air"));
        assert_eq!(yield_step(&mut was, true), None);
        assert_eq!(yield_step(&mut was, false), Some("sun shafts: the light in the air no longer draws, the shafts resume"));
        assert_eq!(yield_step(&mut was, false), None);
    }

    /// The render pass's decision, per view and per frame: skip only on a view whose air
    /// composite drew this frame; another view keeps its shafts; a frame without the
    /// composite (refused, compiling, gate shut) gives them back, each change said once.
    #[test]
    fn the_shafts_skip_only_where_the_air_composited_this_frame() {
        let (a, b) = (Entity::from_raw_u32(7).unwrap(), Entity::from_raw_u32(8).unwrap());
        let mut c = AirComposedViews::default();
        assert_eq!(shafts_skip(&mut c, a), (false, None), "nothing composited: the shafts draw");
        c.now.push(a);
        assert_eq!(shafts_skip(&mut c, a), (true, Some("sun shafts: yielding to the light in the air")));
        assert_eq!(shafts_skip(&mut c, a), (true, None), "said once");
        assert_eq!(shafts_skip(&mut c, b), (false, None), "another view keeps its shafts");
        // The next frame: emptied before the graph (forget_composed); the composite did not draw.
        c.now.clear();
        assert_eq!(shafts_skip(&mut c, a), (false, Some("sun shafts: the light in the air no longer draws, the shafts resume")));
        assert_eq!(shafts_skip(&mut c, a), (false, None));
        assert!(c.yielded.is_empty());
    }

    /// The frame's list is emptied before the graph runs (the render world's PrepareResources).
    #[test]
    fn the_composited_views_are_forgotten_each_frame() {
        let mut world = World::new();
        world.insert_resource(AirComposedViews { now: vec![Entity::from_raw_u32(3).unwrap()], yielded: vec![Entity::from_raw_u32(3).unwrap()] });
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(crate::medium_air_compose::forget_composed);
        schedule.run(&mut world);
        let c = world.resource::<AirComposedViews>();
        assert!(c.now.is_empty() && c.yielded.len() == 1, "{c:?}: the yield's memory stays for its resume line");
    }

    /// The main world no longer touches the shafts' strength for the light: a day sun in view
    /// draws its shafts (the yield is the render pass's alone).
    #[test]
    fn follow_sun_leaves_the_strength_to_the_sun() {
        let mut app = App::new();
        let mut sky = SkyState::default();
        sky.interior = None;
        sky.climate.sunrise = (6.0, 7.0);
        sky.climate.sunset = (18.0, 19.0);
        sky.hour = 13.0;
        let to_sun = sky.sun_dir();
        app.insert_resource(sky).add_systems(Update, follow_sun);
        let look = Transform::default().looking_to(to_sun, Vec3::Y);
        app.world_mut().spawn((FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }, Projection::default(), GlobalTransform::from(look), LightShafts::default()));
        app.update();
        let mut q = app.world_mut().query::<&LightShafts>();
        assert!(q.single(app.world()).expect("one camera").sun.z > 0.0);
    }

    /// Sun shafts turn off while the camera is submerged and return when it surfaces (#5065).
    #[test]
    fn follow_sun_turns_off_when_submerged() {
        let mut app = App::new();
        let mut sky = SkyState::default();
        sky.interior = None;
        sky.climate.sunrise = (6.0, 7.0);
        sky.climate.sunset = (18.0, 19.0);
        sky.hour = 13.0;
        let to_sun = sky.sun_dir();
        app.insert_resource(sky).insert_resource(CameraSubmerged(true)).add_systems(Update, follow_sun);
        let look = Transform::default().looking_to(to_sun, Vec3::Y);
        let cam = app.world_mut().spawn((FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }, Projection::default(), GlobalTransform::from(look), LightShafts::default())).id();
        app.update();
        assert_eq!(app.world().entity(cam).get::<LightShafts>().unwrap().sun.z, 0.0, "submerged camera must disable shafts");
        app.world_mut().resource_mut::<CameraSubmerged>().0 = false;
        app.update();
        assert!(app.world().entity(cam).get::<LightShafts>().unwrap().sun.z > 0.0, "surfacing restores shafts");
    }

    /// Removing `LightShafts` from a view must drop its `ShaftsView` on the next prepare (#5065).
    #[test]
    fn drop_stale_removes_shafts_view_when_light_shafts_removed() {
        let mut world = World::new();
        let view = || ShaftsView {
            source: CachedRenderPipelineId::INVALID,
            composite: CachedRenderPipelineId::INVALID,
            multi: false,
            format: TextureFormat::Rgba16Float,
            targets: None,
        };
        let active = world.spawn((LightShafts::default(), view())).id();
        let stale = world.spawn(view()).id();
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(drop_stale);
        schedule.run(&mut world);
        assert!(world.entity(active).contains::<ShaftsView>(), "active view keeps ShaftsView");
        assert!(!world.entity(stale).contains::<ShaftsView>(), "view without LightShafts drops ShaftsView");
    }

    /// All shader variants of `shafts.wesl` (source single/MSAA and radial+composite) compose
    /// and pass naga validation, keeping the HDR clamp in `source` and `composite` (#5065).
    #[test]
    fn shafts_shader_variants_compose_and_validate() {
        let modules = vec![
            (
                "embedded://bevy_core_pipeline/fullscreen_vertex_shader.wesl".into(),
                "struct FullscreenVertexOutput { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }".into(),
            ),
            ("embedded://nvforever/shafts.wesl".into(), include_str!("shafts.wesl").into()),
        ];
        let src_single = crate::mesh_blend_shader_tests::compose(&modules, "embedded://nvforever/shafts.wesl", &[ShaderDefVal::Bool("SOURCE".into(), true)]);
        let src_msaa = crate::mesh_blend_shader_tests::compose(
            &modules,
            "embedded://nvforever/shafts.wesl",
            &[ShaderDefVal::Bool("SOURCE".into(), true), ShaderDefVal::Bool("MULTISAMPLED".into(), true)],
        );
        let composite = crate::mesh_blend_shader_tests::compose(&modules, "embedded://nvforever/shafts.wesl", &[]);
        assert!(src_single.contains("fn source(") && src_msaa.contains("textureNumSamples"));
        assert!(composite.contains("fn radial_fine(") && composite.contains("fn radial_coarse(") && composite.contains("fn composite("));
    }
}
