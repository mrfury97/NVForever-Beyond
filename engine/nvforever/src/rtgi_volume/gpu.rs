//! The render world's side: what plan.rs decided, carried out. The component is inserted, changed
//! and removed in the extraction alone, as bevy_pbr requires (mesh_view_bindings.rs).

use super::admit::{self, Asked};
use super::plan::{older, plan, Admission, Key, Latch, Now, Pipelines, Plan, Why};
use super::{here, hook_state, Charge, Did, Place, RtgiCounts, RtgiRequest, RtgiVolumeUniform};
use bevy::app::SubApp;
use bevy::ecs::system::SystemParam;
use bevy::pbr::{MeshPipelineViewLayouts, NvfRtgiVolumeBindings};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AddressMode, CachedPipelineState, Extent3d, FilterMode, PipelineCache, PipelineDescriptor, Sampler, SamplerDescriptor, Texture, TextureDataOrder, TextureDescriptor, TextureDimension, TextureUsages, TextureView, TextureViewDescriptor, UniformBuffer,
};
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderQueue};
use bevy::render::sync_world::RenderEntity;
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderSystems};
use nvf_assets::nif_material::RTGI_VOLUME_DEF;

pub(super) fn add(render_app: &mut SubApp) {
    render_app
        .init_gpu_resource::<RtgiGpu>()
        .add_systems(ExtractSchedule, extract.after(crate::sun_visibility::SunVisibilityExtracted))
        .add_systems(Render, observe.in_set(RenderSystems::Cleanup));
}

/// What is bound.
pub(crate) struct Held {
    pub(super) key: Key,
    atlas: [u32; 3],
    buffer: UniformBuffer<RtgiVolumeUniform>,
    written: RtgiVolumeUniform,
    texture: TextureView,
    /// The texture itself, for live updates' writes and the check's copies; made with their usages
    /// where `live`.
    raw: Texture,
    live: bool,
    sampler: Sampler,
    /// The texture's bytes' allowance (`Solved::charge`), let go once the GPU is done with it.
    charge: Option<Charge>,
}

impl Held {
    pub(crate) fn texture(&self) -> &TextureView {
        &self.texture
    }

    pub(crate) fn raw(&self) -> &Texture {
        &self.raw
    }

    /// Made for live updates ([`admit::LIVE_USAGE`]).
    pub(crate) fn live(&self) -> bool {
        self.live
    }

    /// The visit and the revision of the request it was made of (the exterior window's driver,
    /// #3009 exterior S4, writes the window's texture by them), and whether it is a solved one.
    pub(crate) fn of(&self) -> (Place, u64, bool) {
        (self.key.place, self.key.revision, self.key.solved)
    }

    /// The texture's allowance, for whoever else holds the texture (live updates' bind group): let
    /// go when the last holder is.
    pub(super) fn charge(&self) -> Option<Charge> {
        self.charge.clone()
    }
}

/// An allowance let go after the work submitted so far, the last that can use what it is for: no
/// later frame binds that texture any more.
fn retire(charge: Option<Charge>, queue: Option<&RenderQueue>) {
    match (charge, queue) {
        (Some(charge), Some(queue)) => queue.on_submitted_work_done(move || drop(charge)),
        (charge, _) => drop(charge),
    }
}

#[derive(Resource, Default)]
pub(crate) struct RtgiGpu {
    pub(super) held: Option<Held>,
    latch: Latch,
    pub(super) asked: Option<Asked>,
    /// The visit that has the stock light to its end; the log has why.
    pub(super) ended: Option<(Place, Why)>,
    /// The visit whose pipelines the log has.
    told_ready: Option<Place>,
    /// The visit a texture was last bound for ([`Now::bound_before`]).
    bound_before: Option<Place>,
    /// The cache size when the pipelines for that visit were last all ready.
    ready_pipeline_count: Option<usize>,
}

impl RtgiGpu {
    /// What is bound, for the exterior window's driver (#3009 exterior S4).
    pub(crate) fn bound(&self) -> Option<&Held> {
        self.held.as_ref()
    }

    /// The visit that has the stock light to its end.
    pub(crate) fn ended_visit(&self) -> Option<Place> {
        self.ended.map(|e| e.0)
    }
}

/// The main world's, at the extraction.
#[derive(SystemParam)]
struct Main<'w, 's> {
    request: Option<Res<'w, RtgiRequest>>,
    streamer: Option<Res<'w, crate::world::Streamer>>,
    script: Option<Res<'w, nvf_play::script::ScriptState>>,
    /// The worldspace drawn, for a visit of the exterior (`super::exterior_place`).
    world: Option<Res<'w, crate::world::WorldData>>,
    loading: Option<Res<'w, nvf_play::loading::Loading>>,
    /// A New Game or seamless arrival with no screen of its own (#8339, `entry::Arrival`).
    arrival: Option<Res<'w, super::entry::Arrival>>,
    cams: Query<'w, 's, (RenderEntity, &'static Camera), crate::fly::WorldCamera>,
}

/// Whether a camera has a view in this frame, as bevy_render's `extract_cameras` decides it; the
/// render entity stays without one.
fn drawn(camera: &Camera) -> bool {
    camera.is_active && camera.physical_viewport_rect().is_some() && camera.physical_target_size().is_some_and(|s| s.x > 0 && s.y > 0)
}

/// The device, and what the question of admission needs beside it.
#[derive(SystemParam)]
struct Device<'w> {
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    adapter: Option<Res<'w, RenderAdapter>>,
    layouts: Option<Res<'w, MeshPipelineViewLayouts>>,
    sun: Option<Res<'w, crate::sun_visibility::SunVisibilityGpu>>,
}

impl Device<'_> {
    /// Whether the view may have a texture of these sides, asked again where the answer may be
    /// another one: the sides, or the light volume's arrays, which this frame's extraction of the
    /// sun visibility has decided.
    fn admission(&self, asked: &mut Option<Asked>, atlas: [u32; 3]) -> Admission {
        let (Some(device), Some(adapter), Some(layouts), true) = (&self.device, &self.adapter, &self.layouts, self.queue.is_some()) else { return Admission::Deferred };
        let clouds = self.sun.as_ref().is_some_and(|s| s.light_volume_bound());
        if asked.as_ref().is_none_or(|a| !a.is_of(clouds, atlas)) {
            *asked = Some(Asked::of(device, adapter, layouts, clouds, atlas));
        }
        if asked.as_ref().is_some_and(|a| a.granted.is_ok()) {
            Admission::Granted
        } else {
            Admission::Refused
        }
    }
}

/// The device is needed for [`Plan::Bind`] alone, which is never planned without (it is admitted first).
fn extract(mut commands: Commands, main: Extract<Main>, mut bound: Query<(Entity, &mut NvfRtgiVolumeBindings)>, mut state: ResMut<RtgiGpu>, gpu: Device, counts: Res<RtgiCounts>) {
    let state = &mut *state;
    let loading = main.loading.as_deref();
    // Indoors or out: an exterior visit is a place too (the window's, #3009 exterior S3).
    let here = here(main.streamer.as_deref(), main.script.as_deref(), main.world.as_deref());
    // A travel under the start's screen settles before the start does: the start's own settle closes it.
    let open = state.latch.step(loading.is_some_and(|l| l.starting() || l.travelling()), loading.is_some_and(|l| l.settling() && !(l.starting() && l.travelling())), here);
    // A seamless swap or New Game has no ordinary screen. Admit just its matching
    // visit, through the same hook, capability, visibility and refusal checks below.
    let open = open || main.arrival.as_deref().is_some_and(|a| a.admits(here));
    let request = main.request.as_deref();
    if request.is_none() && state.held.is_none() && bound.is_empty() {
        return;
    }
    let cams: Vec<Entity> = main.cams.iter().map(|(e, _)| e).collect();
    let views = main.cams.iter().any(|(_, camera)| drawn(camera));
    let admission = match (request.filter(|r| here == Some(r.place)), &state.held) {
        (None, _) => Admission::Deferred,
        // What would stay bound is what is asked about.
        (Some(r), Some(h)) if older(r.key(), h.key) => gpu.admission(&mut state.asked, h.atlas),
        (Some(r), _) => gpu.admission(&mut state.asked, r.atlas().0),
    };
    let now = Now { here, hook: hook_state(), admission, open, views, ended: state.ended, bound_before: state.bound_before };
    let plan = plan(request.map(RtgiRequest::key), &now, state.held.as_ref().map(|h| h.key));
    tell(state, request, plan);
    match (plan, request) {
        (Plan::Bind { new }, Some(request)) => {
            state.bound_before = Some(request.place);
            let (device, queue) = gpu.device.as_deref().zip(gpu.queue.as_deref()).expect("a device that granted it");
            let uniform = request.uniform();
            if new {
                // The GPU lets go of what was held when it is done with it; the buffer and the
                // sampler stay.
                let atlas = request.atlas();
                let live = request.live();
                let usage = if live { admit::LIVE_USAGE } else { admit::USAGE };
                // Made and filled on the entry's worker where it was (no upload here); else here.
                let premade = request.solved.as_ref().and_then(|s| s.premade.as_ref()).filter(|p| p.usage == usage && p.atlas == atlas.0);
                let (raw, texture) = premade.map_or_else(|| make_texture(device, queue, atlas, usage), Premade::parts);
                let charge = request.solved.as_ref().and_then(|s| s.charge.clone());
                counts.add(Did::Allocation, 1);
                counts.add(Did::Upload, 1);
                match &mut state.held {
                    Some(h) => {
                        (h.key, h.atlas, h.texture, h.raw, h.live) = (request.key(), atlas.0, texture, raw, live);
                        retire(std::mem::replace(&mut h.charge, charge), Some(queue));
                    }
                    held => {
                        let mut buffer = UniformBuffer::from(uniform);
                        buffer.set_label(Some("nvf_rtgi_volume"));
                        buffer.write_buffer(device, queue);
                        counts.add(Did::Allocation, 2);
                        counts.add(Did::Upload, 1);
                        *held = Some(Held { key: request.key(), atlas: atlas.0, buffer, written: uniform, texture, raw, live, sampler: make_sampler(device), charge });
                    }
                }
            }
            if let Some(h) = state.held.as_mut().filter(|h| h.written != uniform) {
                h.buffer.set(uniform);
                h.buffer.write_buffer(device, queue);
                h.written = uniform;
                counts.add(Did::Upload, 1);
            }
        }
        (Plan::Keep, _) => {}
        _ => retire(state.held.take().and_then(|h| h.charge), gpu.queue.as_deref()),
    }
    let shown = state.held.as_ref().and_then(|h| Some((h, h.buffer.buffer()?)));
    for (e, mut b) in bound.iter_mut() {
        match shown.filter(|_| cams.contains(&e)) {
            Some((h, buffer)) => {
                if b.texture.id() != h.texture.id() || b.uniform.id() != buffer.id() {
                    *b = NvfRtgiVolumeBindings { uniform: buffer.clone(), texture: h.texture.clone(), sampler: h.sampler.clone() };
                    counts.add(Did::Bind, 1);
                }
            }
            None => {
                commands.entity(e).try_remove::<NvfRtgiVolumeBindings>();
            }
        }
    }
    let Some((h, buffer)) = shown else { return };
    for e in cams.iter().filter(|e| !bound.contains(**e)) {
        commands.entity(*e).try_insert(NvfRtgiVolumeBindings { uniform: buffer.clone(), texture: h.texture.clone(), sampler: h.sampler.clone() });
        counts.add(Did::Bind, 1);
    }
}

/// The log's line of a change, and the end of a visit's light.
fn tell(state: &mut RtgiGpu, request: Option<&RtgiRequest>, plan: Plan) {
    match (plan, request) {
        (Plan::Bind { new: true }, Some(r)) => {
            let what = if r.solved.is_some() { "a solved texture" } else { "the empty texture" };
            // The exterior window's place is its worldspace.
            let of = if r.exterior { "exterior" } else { "cell" };
            info!("rtgi: {of} {:08X}, revision {}: {what} of {:?} bound", r.place.cell, r.revision, r.atlas().0);
        }
        (Plan::Stock(why), _) => {
            if state.held.is_some() {
                info!("rtgi: unbound ({why:?}), the stock light");
            }
            let Some(r) = request.filter(|r| why.ends_visit() && state.ended.is_none_or(|e| e.0 != r.place)) else { return };
            state.ended = Some((r.place, why));
            let refusal = state.asked.as_ref().and_then(|a| a.granted.as_ref().err());
            match (why, refusal) {
                (Why::Hook, _) => error!("rtgi: the hook is not in the lighting; the stock light"),
                (Why::Refused, Some(refusal)) => warn!("rtgi: {refusal}; the stock light"),
                // Also a request asked for under the screen and kept in play unbound (the entry's
                // warm texture where the hook or the admission was still waited for as the screen
                // came down: entry/visit.rs `Visit::stocked`); the words keep their start, which the
                // smoke scenarios forbid.
                _ => info!("rtgi: cell {:08X}: asked for with no screen up that waits for its pipelines, or not bound while one was; the stock light", r.place.cell),
            }
        }
        _ => {}
    }
}

/// The volume's texture: one level, one sample, of these sides.
fn descriptor(sides: [u32; 3], usage: TextureUsages) -> TextureDescriptor<'static> {
    let [width, height, depth_or_array_layers] = sides;
    TextureDescriptor {
        label: Some("nvf_rtgi_volume"),
        size: Extent3d { width, height, depth_or_array_layers },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D3,
        format: admit::FORMAT,
        usage,
        view_formats: &[],
    }
}

/// One level, one sample; its bytes uploaded once, here. A volume given without bytes (the exterior
/// window's cleared one, `RtgiRequest::window_cleared`) is uploaded nothing: wgpu zero-initialises
/// a texture before its first use (wgpu-core 30's texture init tracking: a binding, or a copy that
/// covers only part of it, clears what was never written), which is m = 0, the stock light.
fn make_texture(device: &RenderDevice, queue: &RenderQueue, (sides, bytes): ([u32; 3], &[u8]), usage: TextureUsages) -> (Texture, TextureView) {
    let texture = if bytes.is_empty() { device.create_texture(&descriptor(sides, usage)) } else { device.create_texture_with_data(queue, &descriptor(sides, usage), TextureDataOrder::LayerMajor, bytes) };
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
}

/// A volume's texture made and filled off the render thread (the entry's worker): the extraction
/// binds it as it is where its usages and sides are the ones it would make (`Solved::premade`).
/// Its bytes go through the queue's staging, so they are in the texture before any later
/// submission, and so before the first frame that binds it. The texture and its view are let go
/// under the device's gate by whichever thread holds them last ([`Gated`]): the main world (a
/// result dropped as stale or past the give-up limit, a request replaced or removed), or the
/// worker where nobody took its result any more (a run's end).
#[derive(Clone)]
pub(crate) struct Premade {
    made: std::sync::Arc<Gated<(Texture, TextureView)>>,
    usage: TextureUsages,
    atlas: [u32; 3],
}

impl Premade {
    /// The texture and its view, for the extraction's holder (clones of the same texture: the
    /// render world's holder lets them go its own way, gpu.rs `retire`).
    fn parts(&self) -> (Texture, TextureView) {
        self.made.get().clone()
    }
}

/// A driver object let go under the read side of the device's gate, the side pipeline creation
/// and the poll thread hold (gpu_poll.rs), as vendored bevy_render lets an unclaimed pipeline go
/// (`PipelineTaskOutput`) and the entry its room (nvf-rtgi-live `gated_drop`): never while DLSS
/// frame generation's switch holds the write side. Never dropped on a thread that already holds
/// the gate (the read side is not taken twice).
pub(crate) struct Gated<T>(Option<T>);

impl<T> Gated<T> {
    pub(crate) fn new(value: T) -> Gated<T> {
        Gated(Some(value))
    }

    pub(crate) fn get(&self) -> &T {
        self.0.as_ref().expect("taken only as it is dropped")
    }
}

impl<T> Drop for Gated<T> {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            let _gate = bevy::render::render_resource::RENDER_DEVICE_API_GATE.read().unwrap_or_else(std::sync::PoisonError::into_inner);
            drop(value);
        }
    }
}

/// [`Premade`], each driver call under the device's gate (the read side pipeline creation holds),
/// with the live usages where `live`. Refused before anything is made where the bind's admission
/// would refuse its sides or bytes ([`admit::texture`], against the device's limits): a side past
/// the device's would otherwise be a validation error at the creation, outside any scope, and only
/// then would the bind refuse it. The creation and the upload in an error scope of their own
/// (nvf-rtgi-live `scoped`): an error there is a refusal of the visit too.
pub(super) fn premake(device: &wgpu::Device, queue: &wgpu::Queue, (sides, bytes): ([u32; 3], &[u8]), live: bool) -> Result<Premade, String> {
    use wgpu::util::DeviceExt;
    let usage = if live { admit::LIVE_USAGE } else { admit::USAGE };
    admit::texture(device.limits().max_texture_dimension_3d, sides)?;
    let _gate = bevy::render::render_resource::RENDER_DEVICE_API_GATE.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    let raw = nvf_rtgi_live::scoped(device, "the volume's texture", || device.create_texture_with_data(queue, &descriptor(sides, usage), TextureDataOrder::LayerMajor, bytes))?;
    let view = raw.create_view(&TextureViewDescriptor::default());
    Ok(Premade { made: std::sync::Arc::new(Gated::new((Texture::from(raw), TextureView::from(view)))), usage, atlas: sides })
}

fn make_sampler(device: &RenderDevice) -> Sampler {
    device.create_sampler(&SamplerDescriptor {
        label: Some("nvf_rtgi_volume"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    })
}

/// Whether a pipeline's fragment reads the volume, by its def.
pub(super) fn reads(descriptor: &PipelineDescriptor) -> bool {
    let PipelineDescriptor::RenderPipelineDescriptor(d) = descriptor else { return false };
    d.fragment.as_ref().is_some_and(|f| f.shader_defs.contains(&RTGI_VOLUME_DEF.into()))
}

/// The pipelines that read, once a frame while a texture is bound: one that failed for good ends the
/// visit's light (the next extraction takes the component away, before anything is specialised). It
/// is told by the def alone, so one whose stock twin is broken too counts as well [design].
fn observe(cache: Res<PipelineCache>, mut state: ResMut<RtgiGpu>) {
    let Some(place) = state.held.as_ref().map(|h| h.key.place).filter(|p| state.ended.is_none_or(|e| e.0 != *p)) else { return };
    let pipeline_count = cache.pipelines().count();
    // Shader reloads can requeue the existing pipelines without growing the cache.
    if state.told_ready == Some(place) && state.ready_pipeline_count == Some(pipeline_count)
        && cache.waiting_pipelines().next().is_none() {
        return;
    }
    let mut n = Pipelines::default();
    for p in cache.pipelines().filter(|p| reads(&p.descriptor)) {
        n.count(&p.state);
        if let CachedPipelineState::Err(e) = &p.state {
            debug!("rtgi: a pipeline that reads the volume: {e}");
        }
    }
    let ready = n.there > 0 && n.waiting == 0 && n.failed == 0;
    state.ready_pipeline_count = ready.then_some(pipeline_count);
    if n.failed > 0 {
        state.ended = Some((place, Why::Failed));
        error!("rtgi: {} pipelines that read the volume failed ({} are there); the stock light in this visit", n.failed, n.there);
    } else if ready && state.told_ready != Some(place) {
        state.told_ready = Some(place);
        info!("rtgi: pipelines that read the volume: {} there, 0 to come, 0 failed", n.there);
    }
}
