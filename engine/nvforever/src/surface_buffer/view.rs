//! The surface buffer's developer view (#6151, slice S2; docs/design/graphics-enhanced.md §3.28)
//! [design]: a developer aid ([`AID`], builds with `dev-aids`), which also puts the buffer on.
//!
//! - **The count**, every frame, by a compute pass right after the first-sample resolve
//!   (surface_buffer_count.wesl): of the pixels the main pass drew (the main pass's rectangle
//!   under an upscaler), those with data (a mark above 0), and of those the ones with a
//!   roughness under 0.3, 0.45, 0.6 and 0.75, and the ones the screen-space reflections trace at
//!   the current reach (slice S3); and the pixels with bounce data (a kind above 0 in target 1's
//!   alpha, #8634 slice a), and of those the foliage. Read back every [`STATS_EVERY`] seconds
//!   (Bevy's `ReadbackOnce`) and said in one line ([`Stats::line`]): `surface buffer stats: ...`.
//! - **The picture**, unless the aid asks for the count alone (`stats`): one channel over the
//!   whole screen after the post-processing and the save thumbnail's capture, before the HDR
//!   output's expansion and the interface (surface_buffer_view.wesl):
//!   `normal` (the decoded world-space normal, 0.5 + 0.5 n) and `roughness` (grey) wherever a
//!   kind or a mark is set; `mark` (blue for the view's cube, orange for the probes, white for
//!   the mark kept for later) and `weight` (the stored square root of W, per channel) where a
//!   mark is set; `bounce` (the kind: white solid, green foliage, orange the kind kept for
//!   later) where a kind is set; any other pixel is dark purple.

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::NvfSurfaceBuffer;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{storage_buffer_sized, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, ComputePassDescriptor, ComputePipelineDescriptor, FragmentState, LoadOp, Operations,
    PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, StoreOp, TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::view::ViewTarget;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderDefVal;
use std::num::NonZeroU64;

/// The developer aid: `normal`, `roughness`, `mark`, `weight`, `albedo`, `metallic`, `flags` or
/// `bounce` shows that channel and says the count; `stats` says the count alone; unset, empty or
/// `0` leaves the view off. Read once at the start.
pub(crate) const AID: &str = "NVF_PLAY_DEBUG_SURFACE_BUFFER_VIEW";

/// The main texture's format of an HDR view (the buffer is on HDR views alone; scope_view.rs
/// takes the same), which the view's pipeline draws into.
const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// Seconds between two counts said.
pub(crate) const STATS_EVERY: f32 = 3.0;

/// What the view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Channel {
    /// The count alone, no picture.
    Stats,
    Normal,
    Roughness,
    Mark,
    Weight,
    Albedo,
    Metallic,
    Flags,
    /// The bounce light's kind (#8634, derived from target 1's material flags).
    Bounce,
}

impl Channel {
    /// The view shader's def for the channel; none for the count alone.
    pub(crate) fn def(self) -> Option<&'static str> {
        match self {
            Channel::Stats => None,
            Channel::Normal => Some("VIEW_NORMAL"),
            Channel::Roughness => Some("VIEW_ROUGHNESS"),
            Channel::Mark => Some("VIEW_MARK"),
            Channel::Weight => Some("VIEW_WEIGHT"),
            Channel::Albedo => Some("VIEW_ALBEDO"),
            Channel::Metallic => Some("VIEW_METALLIC"),
            Channel::Flags => Some("VIEW_FLAGS"),
            Channel::Bounce => Some("VIEW_BOUNCE"),
        }
    }
}

/// The channel the aid's value asks for; `Err` with the warning for an unknown value (which
/// leaves the view off).
pub(crate) fn asked(value: Option<&str>) -> Result<Option<Channel>, String> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(None),
        Some("stats") => Ok(Some(Channel::Stats)),
        Some("normal") => Ok(Some(Channel::Normal)),
        Some("roughness") => Ok(Some(Channel::Roughness)),
        Some("mark") => Ok(Some(Channel::Mark)),
        Some("weight") => Ok(Some(Channel::Weight)),
        Some("albedo") => Ok(Some(Channel::Albedo)),
        Some("metallic") => Ok(Some(Channel::Metallic)),
        Some("flags") => Ok(Some(Channel::Flags)),
        Some("bounce") => Ok(Some(Channel::Bounce)),
        Some(other) => Err(format!("{AID}={other:?} is not normal, roughness, mark, weight, albedo, metallic, flags, bounce or stats; the surface buffer view stays off")),
    }
}

/// One count: the pixels with data, those of them with a roughness under 0.3, 0.45, 0.6 and
/// 0.75, the pixels counted, those the reflections trace, the reach they were counted at
/// (surface_buffer_count.wesl `counts`; 0: the reflections do not run), and the pixels with bounce
/// data and the foliage among them (#8634).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stats {
    pub data: u32,
    pub under_0_3: u32,
    pub under_0_45: u32,
    pub pixels: u32,
    pub under_0_6: u32,
    pub under_0_75: u32,
    pub traced: u32,
    pub reach: f32,
    pub bounce: u32,
    pub foliage: u32,
}

/// The read-back buffer's bytes (ten little-endian u32s).
pub(crate) const STATS_BYTES: usize = 40;

impl Stats {
    /// The read-back buffer's ten little-endian u32s.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let word = |i: usize| bytes.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Some(Stats {
            data: word(0)?,
            under_0_3: word(1)?,
            under_0_45: word(2)?,
            pixels: word(3)?,
            under_0_6: word(4)?,
            under_0_75: word(5)?,
            traced: word(6)?,
            reach: f32::from_bits(word(7)?),
            bounce: word(8)?,
            foliage: word(9)?,
        })
    }

    /// The line said every [`STATS_EVERY`] seconds: each share of the pixels counted.
    pub(crate) fn line(self) -> String {
        if self.pixels == 0 {
            return "surface buffer stats: no pixel counted this frame".to_string();
        }
        let share = |n: u32| 100.0 * f64::from(n) / f64::from(self.pixels);
        let traced = if self.reach > 0.0 {
            format!("; traced at reach {:.2}: {:.1}%", self.reach, share(self.traced))
        } else {
            "; the screen-space reflections do not run".to_string()
        };
        format!(
            "surface buffer stats: {:.1}% of {} pixels with data; roughness under 0.3: {:.1}%, under 0.45: {:.1}%, under 0.6: {:.1}%, under 0.75: {:.1}%{traced}; with bounce data: {:.1}% (foliage {:.1}%)",
            share(self.data),
            self.pixels,
            share(self.under_0_3),
            share(self.under_0_45),
            share(self.under_0_6),
            share(self.under_0_75),
            share(self.bounce),
            share(self.foliage)
        )
    }
}

/// The count's storage buffer: made in the main world (where Bevy's readback takes it from),
/// filled in the render world.
#[derive(Resource, Clone)]
struct StatsBuffer(Handle<ShaderBuffer>);

impl ExtractResource<RenderApp> for StatsBuffer {
    type Source = StatsBuffer;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

/// The channel, in the render world.
#[derive(Resource, Clone, Copy)]
struct ViewChannel(Channel);

/// The main world's part: the count's buffer and its readback every [`STATS_EVERY`] seconds.
pub(super) fn build_main(app: &mut App, channel: Channel) {
    let channel_name = format!("{channel:?}").to_lowercase();
    app.add_plugins(ExtractResourcePlugin::<StatsBuffer>::default())
        .add_systems(Startup, move |mut commands: Commands, mut buffers: ResMut<Assets<ShaderBuffer>>| {
            let mut buffer = ShaderBuffer::from(vec![0u32; STATS_BYTES / 4]);
            buffer.buffer_usage |= BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
            commands.insert_resource(StatsBuffer(buffers.add(buffer)));
            info!("surface buffer view: {channel_name} (developer aid {AID}); stats every {STATS_EVERY} s");
        })
        .add_systems(Update, ask_stats);
}

/// The render world's part: the count after the resolve, and the picture after the
/// post-processing.
pub(super) fn build_render(render_app: &mut bevy::app::SubApp, channel: Channel) {
    render_app
        .insert_resource(ViewChannel(channel))
        .add_systems(RenderStartup, init)
        .add_systems(Render, reset_stats.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            count
                .in_set(Core3dSystems::MainPass)
                .after(super::resolve::first_sample_resolve)
                .before(bevy::pbr::main_transmissive_pass_3d),
        );
    // The picture after the save thumbnail's capture (a save made with the view on keeps the
    // game's picture) and before the HDR output's expansion (hdr.rs `hdr_expand`, which comes
    // before frame generation's HUD-less copy): the view is expanded with the frame it covers.
    if channel != Channel::Stats {
        render_app.add_systems(
            Core3d,
            draw.after(Core3dSystems::PostProcess)
                .after(nvf_play::save::SaveShotSystems)
                .before(crate::hdr::hdr_expand)
                .before(bevy::ui_render::ui_pass),
        );
    }
}

/// Live-switchable surface buffer debug view for `shader_overlay`: queues pipelines lazily only
/// when a channel is selected and costs nothing while inactive.
pub(super) fn build_live_render(render_app: &mut bevy::app::SubApp) {
    render_app
        .add_systems(RenderStartup, init_live)
        .add_systems(Render, prepare_live.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            draw_live
                .after(Core3dSystems::PostProcess)
                .after(nvf_play::save::SaveShotSystems)
                .before(crate::hdr::hdr_expand)
                .before(bevy::ui_render::ui_pass),
        );
}

#[derive(Resource)]
struct LiveViewPipelines {
    view_layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    vertex: bevy::render::render_resource::VertexState,
    pipelines: bevy::platform::collections::HashMap<Channel, CachedRenderPipelineId>,
    view_rect: Buffer,
}

fn init_live(
    mut commands: Commands,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    device: Res<RenderDevice>,
) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let view_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_live_view_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer_sized(false, NonZeroU64::new(16)),
            ),
        ),
    );
    let view_rect = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_surface_live_view_rect"),
        size: 16,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    commands.insert_resource(LiveViewPipelines {
        view_layout,
        shader: assets.load("embedded://nvforever/surface_buffer_view.wesl"),
        vertex: fullscreen.to_vertex_state(),
        pipelines: Default::default(),
        view_rect,
    });
}

fn prepare_live(
    live: Option<Res<super::SurfaceBufferLiveConsumers>>,
    mut pipelines: ResMut<LiveViewPipelines>,
    cache: Res<PipelineCache>,
) {
    let Some(channel) = live.and_then(|l| l.debug_view) else { return };
    let Some(def) = channel.def() else { return };
    if pipelines.pipelines.contains_key(&channel) {
        return;
    }
    let id = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("nvf_surface_live_view".into()),
        layout: vec![pipelines.view_layout.clone()],
        vertex: pipelines.vertex.clone(),
        fragment: Some(FragmentState {
            shader: pipelines.shader.clone(),
            entry_point: Some("view".into()),
            shader_defs: vec![ShaderDefVal::from(def)],
            targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    pipelines.pipelines.insert(channel, id);
}

fn draw_live(
    view: ViewQuery<(&ViewTarget, &NvfSurfaceBuffer, Option<&MainPassResolutionOverride>)>,
    live: Option<Res<super::SurfaceBufferLiveConsumers>>,
    pipelines: Res<LiveViewPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let Some(channel) = live.and_then(|l| l.debug_view) else { return };
    let Some(pipeline) = pipelines.pipelines.get(&channel).and_then(|&id| cache.get_render_pipeline(id)) else { return };
    let (target, buffer, over) = view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    if buffer.attachments(target.main_texture().size(), samples).is_err() {
        return;
    }
    let (Some(surface_0), Some(surface_1), Some(surface_2), Some(texture)) =
        (buffer.reader_view(0), buffer.reader_view(1), buffer.reader_view(2), buffer.textures.first())
    else {
        return;
    };
    let size = texture.resolved.texture.size();
    let (_, bytes) = rect_bytes(UVec2::new(size.width, size.height), over, 0.0);
    queue.write_buffer(&pipelines.view_rect, 0, &bytes);
    let layout = cache.get_bind_group_layout(&pipelines.view_layout);
    let group = device.create_bind_group(
        "nvf_surface_live_view_group",
        &layout,
        &BindGroupEntries::sequential((surface_0, surface_1, surface_2, pipelines.view_rect.as_entire_binding())),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_surface_live_view"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target.main_texture_view(),
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

/// Every [`STATS_EVERY`] seconds of real time, one readback of this frame's count.
fn ask_stats(mut commands: Commands, buffer: Option<Res<StatsBuffer>>, time: Res<Time<Real>>, mut next: Local<f32>) {
    let Some(buffer) = buffer else { return };
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + STATS_EVERY;
    commands.spawn((Name::new("Surface buffer stats readback"), ReadbackOnce::buffer(buffer.0.clone()))).observe(
        |ev: On<ReadbackComplete>, mut commands: Commands| {
            match Stats::decode(&ev.data) {
                Some(stats) => info!("{}", stats.line()),
                None => warn!("surface buffer stats: a readback of {} bytes, not {STATS_BYTES}", ev.data.len()),
            }
            commands.entity(ev.entity).despawn();
        },
    );
}

/// The count's and the picture's pipelines.
#[derive(Resource)]
struct ViewPipelines {
    count_layout: BindGroupLayoutDescriptor,
    count: CachedComputePipelineId,
    view_layout: BindGroupLayoutDescriptor,
    view: Option<CachedRenderPipelineId>,
    /// The count's and the picture's rectangles ([`rect_bytes`]), written each frame: two, as
    /// their reach differs and both writes land before the frame's commands.
    count_rect: Buffer,
    view_rect: Buffer,
}

fn init(mut commands: Commands, channel: Res<ViewChannel>, cache: Res<PipelineCache>, assets: Res<AssetServer>, fullscreen: Res<FullscreenShader>, device: Res<RenderDevice>) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let count_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_count_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (texture_2d(unfiltered), texture_2d(unfiltered), uniform_buffer_sized(false, NonZeroU64::new(16)), storage_buffer_sized(false, NonZeroU64::new(STATS_BYTES as u64))),
        ),
    );
    let count = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_surface_count".into()),
        layout: vec![count_layout.clone()],
        shader: assets.load("embedded://nvforever/surface_buffer_count.wesl"),
        entry_point: Some("count".into()),
        zero_initialize_workgroup_memory: true,
        ..default()
    });
    let view_layout = BindGroupLayoutDescriptor::new(
        "nvf_surface_view_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer_sized(false, NonZeroU64::new(16)),
            ),
        ),
    );
    let view = channel.0.def().map(|def| {
        cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("nvf_surface_view".into()),
            layout: vec![view_layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: assets.load("embedded://nvforever/surface_buffer_view.wesl"),
                entry_point: Some("view".into()),
                shader_defs: vec![ShaderDefVal::from(def)],
                targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        })
    });
    let rect = |label: &'static str| device.create_buffer(&BufferDescriptor { label: Some(label), size: 16, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
    let (count_rect, view_rect) = (rect("nvf_surface_count_rect"), rect("nvf_surface_view_rect"));
    commands.insert_resource(ViewPipelines { count_layout, count, view_layout, view, count_rect, view_rect });
}

/// Each frame's count starts from zero: the write lands before the frame's commands.
fn reset_stats(buffer: Option<Res<StatsBuffer>>, buffers: Res<RenderAssets<GpuShaderBuffer>>, queue: Res<RenderQueue>) {
    if let Some(gpu) = buffer.and_then(|b| buffers.get(b.0.id())) {
        queue.write_buffer(&gpu.buffer, 0, &[0u8; STATS_BYTES]);
    }
}

/// The rectangle the main pass drew into, from the origin: the override's under an upscaler,
/// else the whole texture; as the shaders' uniform (x, y, the reach's bits, 0).
fn rect_bytes(size: UVec2, over: Option<&MainPassResolutionOverride>, reach: f32) -> (UVec2, [u8; 16]) {
    let rect = over.map_or(size, |o| o.0.min(size));
    let mut bytes = [0u8; 16];
    for (i, v) in [rect.x, rect.y, reach.to_bits(), 0].iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    (rect, bytes)
}

#[allow(clippy::too_many_arguments)]
fn count(
    view: ViewQuery<(&NvfSurfaceBuffer, Option<&MainPassResolutionOverride>)>,
    pipelines: Res<ViewPipelines>,
    stats: Option<Res<StatsBuffer>>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    (pass, reach): (Option<Res<super::reflect::PassSettings>>, Option<Res<super::reflect::ReflectionReach>>),
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let (buffer, over) = view.into_inner();
    let (Some(surface_0), Some(surface_1), Some(texture)) = (buffer.reader_view(0), buffer.reader_view(1), buffer.textures.first()) else { return };
    let Some(gpu) = stats.and_then(|s| buffers.get(s.0.id())) else { return };
    let Some(pipeline) = cache.get_compute_pipeline(pipelines.count) else { return };
    let size = texture.resolved.texture.size();
    // The reach the reflections trace at, where they run (0 otherwise).
    let reach = pass.as_deref().map_or(0.0, |p| super::reflect::cut_now(Some(p), reach.as_deref()).1);
    let (rect, bytes) = rect_bytes(UVec2::new(size.width, size.height), over, reach);
    queue.write_buffer(&pipelines.count_rect, 0, &bytes);
    let layout = cache.get_bind_group_layout(&pipelines.count_layout);
    let group = device.create_bind_group(
        "nvf_surface_count_group",
        &layout,
        &BindGroupEntries::sequential((surface_0, surface_1, pipelines.count_rect.as_entire_binding(), gpu.buffer.as_entire_binding())),
    );
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("nvf_surface_count"), timestamp_writes: None });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(rect.x.div_ceil(8), rect.y.div_ceil(8), 1);
}

/// The channel over the whole screen, the buffer's rectangle stretched over it (the picture is
/// the output's size after an upscaler). Every pixel is drawn (the shader never discards), so
/// the main texture is cleared rather than loaded.
fn draw(
    view: ViewQuery<(&ViewTarget, &NvfSurfaceBuffer, Option<&MainPassResolutionOverride>)>,
    pipelines: Res<ViewPipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let (target, buffer, over) = view.into_inner();
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let samples = target.sampled_main_texture().map_or(1, |t| t.sample_count());
    if buffer.attachments(target.main_texture().size(), samples).is_err() {
        return;
    }
    let (Some(surface_0), Some(surface_1), Some(surface_2), Some(texture)) =
        (buffer.reader_view(0), buffer.reader_view(1), buffer.reader_view(2), buffer.textures.first())
    else {
        return;
    };
    let Some(pipeline) = pipelines.view.and_then(|id| cache.get_render_pipeline(id)) else { return };
    let size = texture.resolved.texture.size();
    let (_, bytes) = rect_bytes(UVec2::new(size.width, size.height), over, 0.0);
    queue.write_buffer(&pipelines.view_rect, 0, &bytes);
    let layout = cache.get_bind_group_layout(&pipelines.view_layout);
    let group = device.create_bind_group(
        "nvf_surface_view_group",
        &layout,
        &BindGroupEntries::sequential((surface_0, surface_1, surface_2, pipelines.view_rect.as_entire_binding())),
    );
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("nvf_surface_view"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target.main_texture_view(),
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aid_names_a_channel() {
        assert_eq!(asked(None), Ok(None));
        assert_eq!(asked(Some("")), Ok(None));
        assert_eq!(asked(Some("0")), Ok(None));
        assert_eq!(asked(Some("stats")), Ok(Some(Channel::Stats)));
        assert_eq!(asked(Some(" normal ")), Ok(Some(Channel::Normal)));
        assert_eq!(asked(Some("roughness")), Ok(Some(Channel::Roughness)));
        assert_eq!(asked(Some("mark")), Ok(Some(Channel::Mark)));
        assert_eq!(asked(Some("weight")), Ok(Some(Channel::Weight)));
        assert_eq!(asked(Some("albedo")), Ok(Some(Channel::Albedo)));
        assert_eq!(asked(Some("metallic")), Ok(Some(Channel::Metallic)));
        assert_eq!(asked(Some("flags")), Ok(Some(Channel::Flags)));
        assert_eq!(asked(Some("bounce")), Ok(Some(Channel::Bounce)));
        assert!(asked(Some("1")).is_err());
        assert_eq!(Channel::Stats.def(), None, "the count alone draws nothing");
    }

    /// Each channel's def is one the view shader has, and the count's order is the shader's.
    #[test]
    fn the_shaders_agree() {
        let view = include_str!("../surface_buffer_view.wesl");
        for channel in [
            Channel::Normal,
            Channel::Roughness,
            Channel::Mark,
            Channel::Weight,
            Channel::Albedo,
            Channel::Metallic,
            Channel::Flags,
            Channel::Bounce,
        ] {
            assert!(view.contains(&format!("@if({})", channel.def().unwrap())), "{channel:?}");
        }
        let count = include_str!("../surface_buffer_count.wesl");
        for (n, name) in ["data", "under 0.3", "under 0.45", "pixels", "under 0.6", "under 0.75", "traced", "reach", "bounce", "foliage"].iter().enumerate() {
            assert!(count.contains(&format!("// {n}: {name}")), "{name}");
        }
    }

    #[test]
    fn the_stats_line() {
        let bytes: Vec<u8> = [250u32, 50, 100, 1000, 150, 200, 120, 0.6f32.to_bits(), 700, 90].iter().flat_map(|v| v.to_le_bytes()).collect();
        let stats = Stats::decode(&bytes).unwrap();
        assert_eq!(stats, Stats { data: 250, under_0_3: 50, under_0_45: 100, pixels: 1000, under_0_6: 150, under_0_75: 200, traced: 120, reach: 0.6, bounce: 700, foliage: 90 });
        assert_eq!(
            stats.line(),
            "surface buffer stats: 25.0% of 1000 pixels with data; roughness under 0.3: 5.0%, under 0.45: 10.0%, under 0.6: 15.0%, under 0.75: 20.0%; traced at reach 0.60: 12.0%; with bounce data: 70.0% (foliage 9.0%)"
        );
        let off = Stats { reach: 0.0, ..stats };
        assert!(off.line().ends_with("under 0.75: 20.0%; the screen-space reflections do not run; with bounce data: 70.0% (foliage 9.0%)"), "{}", off.line());
        assert_eq!(Stats::decode(&bytes[..36]), None);
        assert_eq!(bytes.len(), STATS_BYTES);
        assert_eq!(Stats { data: 0, pixels: 0, ..stats }.line(), "surface buffer stats: no pixel counted this frame");
    }
}
