//! The render world's part of the RT effects (rt_shadows.rs): the device's answer, once; the view's
//! bindings (vendored bevy_pbr `NvfRtEffectsBindings`), given or taken at extraction alone so that
//! the key, the layout and the bind group agree in each frame; the lamp slots resolved against this
//! frame's clustered lights into the view's uniform; the room bound with its tables for the
//! effects' compute pass and probed once a binding; the spike's one-triangle structure; with the
//! `hard` arm (slice S1b) the visibility pass after the depth prepass (pass.rs), its textures at half
//! the main pass's size, its rays counted, and the travel's pending RT pipelines watched.

use super::admit::{admit, fragment_totals, Refusal, RtCounts};
use super::choose::{resolve, RtSlots, Slots, K, NONE};
use super::pass::{half_contact_at, half_size, is_half, params_words, LampIn, PassPipeline, RoomIn, Targets, PARAMS_BYTES};
use super::effects::{check_verdict, check_words, door_probes, doors_covered, left_opening, met, moved, moved_probe, rows_affine, CheckPipeline, Probe, Scene, CHECK_MASK, HEADROOM, OPEN_FRAMES, REST_FRAMES, ROOM_MASK, SHADOW_MASK};
use super::split::{promote, RoomParts};
use std::collections::BTreeSet;
use super::{Arm, Mode, Refuse};
use crate::rtgi_volume::Place;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::pbr::{ExtractedPointLight, GlobalClusterableObjectMeta, MeshPipeline, MeshPipelineViewLayouts, NvfRtEffectsBindings};
use bevy::render::render_resource::PipelineDescriptor;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::view::ExtractedView;
use bevy::prelude::*;
use bevy::camera::MainPassResolutionOverride;
use bevy::render::camera::{ExtractedCamera, TemporalJitter};
use bevy::render::render_resource::{Buffer, BufferDescriptor, BufferUsages, PipelineCache};
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderQueue};
use bevy::render::sync_world::RenderEntity;
use bevy::render::{Extract, ExtractSchedule, Render, RenderSystems};
use nvf_rtgi_live::{scoped, Room};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::sync::atomic::{AtomicBool, Ordering};

/// The effects' probe (one ray from the eye along the view, against the room, its tables bound).
const PROBE: &str = include_str!("probe.wgsl");
/// Units the probe ray goes at the most.
const PROBE_FAR: f32 = 16384.0;
/// Bytes of the view's uniform (`NvfRtSlots` of rt_shadows.wesl): the slots' clustered-light
/// indices; the number resolved, K, the mode, 0; the half-resolution size of the visibility, 0, 0.
const UNIFORM_BYTES: u64 = 48;
/// Dispatched frames of a visit's sample of the pass's counts (one sample a visit and size).
const SAMPLE_FRAMES: u32 = 120;
/// Frames without a dispatch before the pass counts as unavailable (its lamps back to ALC).
const MISSES: u32 = 30;

/// Render world: the visit's room as the bounce light's live updates hold it, written by
/// rtgi_volume/entry/live/render.rs each frame (a weak handle: the room goes with its owner), and
/// the room a visit refused, with why.
#[derive(Resource, Default)]
pub(crate) struct RoomShare {
    pub(crate) room: Option<(Place, Weak<Room>)>,
    pub(crate) refused: Option<(Place, String)>,
    /// The room taken apart for the effects' own structure (slice S2), written with `room`: none
    /// where it was not (the aid's other arms, or the parts refused on the entry's worker).
    pub(crate) parts: Option<super::split::PartsSlot>,
    /// The bounce light's budget, which the effects' structure reserves its bytes on.
    pub(crate) budget: Option<nvf_rtgi_live::Budget>,
}

/// Four bytes in the previously unused counts.w of binding 59. The shader reads the
/// lateral slope in 1/127.5 units; this keeps the shader free of angle conversions.
pub(super) fn contact_word(strength: f32, spread_degrees: f32, range: u8, pairs: u8) -> u32 {
    u32::from_le_bytes([
        (strength * 255.0).round() as u8,
        (spread_degrees.to_radians().tan() * 127.5).round() as u8,
        range,
        pairs,
    ])
}

pub(super) fn add(app: &mut SubApp, arm: Arm, refuse: Option<Refuse>, shared: super::Shared) {
    nvf_assets::nif_material::set_rt_spike(arm == Arm::Spike);
    nvf_assets::nif_material::set_rt_shadows(arm == Arm::Hard);
    // The look's contact rays (rt_settings.rs: the Bounce light look row, or its aids).
    let look = crate::rt_settings::tuning().filter(|t| t.contact && arm == Arm::Hard);
    let contact = look.is_some();
    let half_contact = look.is_some_and(|t| t.half);
    let ao = if half_contact { crate::rt_settings::contact_ao(crate::dev_aids::var) } else { nvf_assets::nif_material::ContactAo::Stack };
    nvf_assets::nif_material::set_rt_bounce_contact(contact, half_contact, ao);
    let contact = if let Some(t) = look {
        let strength = t.strength;
        let degrees = t.spread;
        let range = t.range.round() as u8;
        let pairs = t.pairs.round() as u8;
        let rays = if degrees == 0.0 { 1 } else { 1 + 2 * pairs };
        let path = if half_contact { "half-resolution effects scene" } else { "forward entry scene" };
        let look = crate::rt_settings::contact_look_word();
        info!("rtgi: short overhead contact rays on the {look} bounce: strength {strength:.3}, spread {degrees:.1} degrees, range {range} units, {rays} rays, {path}");
        contact_word(strength, degrees, range, pairs)
    } else {
        0
    };
    let super::Shared { bound, sizes, mode, active, asked, s2, scene_place, opened } = shared;
    // The frame's mode starts as the arm's (off for the contact rays alone), so the first frame
    // says no change of F6.
    app.insert_resource(RtState { arm: Some(arm), refuse, s2, contact, contact_ao: look.map(|_| ao), half_contact, frame_mode: mode.get(), ..RtState::default() }).insert_resource(bound).insert_resource(sizes).insert_resource(mode).insert_resource(active).insert_resource(asked).insert_resource(scene_place).insert_resource(opened).init_resource::<RoomShare>();
    app.add_systems(ExtractSchedule, extract);
    app.add_systems(Render, (prepare.in_set(RenderSystems::PrepareResources), heard.in_set(RenderSystems::Cleanup)));
    if arm == Arm::Hard {
        // After the depth prepass is complete, before the main pass reads the visibility (where
        // the ambient occlusion's lighting pass is, ssao.rs).
        app.add_systems(bevy::core_pipeline::Core3d, rt_shadow_pass.after(bevy::core_pipeline::Core3dSystems::Prepass).before(bevy::core_pipeline::Core3dSystems::MainPass));
    }
}

/// The world camera's view in this frame, as extraction found it.
#[derive(Clone, Copy, Debug)]
struct ViewIn {
    entity: Entity,
    eye: Vec3,
    forward: Vec3,
    /// The lamps of its slots as render-world entities.
    slots: Slots<Entity>,
}

#[derive(Resource, Default)]
struct RtState {
    arm: Option<Arm>,
    /// Short-range bounce contact tuning for the eligible NIF pipelines; zero when disabled.
    contact: u32,
    contact_ao: Option<nvf_assets::nif_material::ContactAo>,
    screen_ao_said: Option<bool>,
    /// A requested rg32float kernel. An optional texture or pipeline failure switches the
    /// pass back to direct-only with its original R32F depth and four lamp slots.
    half_contact: bool,
    /// The current visit's F8 mode displays bounce.
    half_visible: bool,
    refuse: Option<Refuse>,
    /// The device's answer, asked once (the fullest pipeline's fragment counts with it).
    capability: Option<(Result<(), Refusal>, RtCounts)>,
    uniform: Option<Buffer>,
    /// The last indices written to it.
    written: Option<[u32; K]>,
    spike: Option<Result<SpikeAccel, String>>,
    effects: Option<Result<Effects, String>>,
    /// The room bound for the effects' compute pass, of the current visit only.
    bound: Option<Bound>,
    /// A visit whose room could not be bound for the effects, and why: latched for the visit (no
    /// try again, no line again).
    bind_failed: Option<(Place, String)>,
    view: Option<ViewIn>,
    /// The visit the main world is in, as extraction read it.
    current: Option<Place>,
    /// The last state line said.
    said: Option<String>,
    /// The visit whose first resolved slots were said.
    slots_said: Option<Place>,
    /// The pipeline list told of the admission; its line about the recipes that trace rays said.
    released: bool,
    ray_said: bool,
    /// The 1x1 stand-ins of bindings 60-61 for the arms that trace nothing (and the hard arm before
    /// its textures are made).
    stand_ins: Option<Targets>,
    /// The hard arm's visibility pass: its pipelines (single, multisampled depth), uniform,
    /// textures and counts.
    pass: Option<ShadowPass>,
    /// The words last written to the view's uniform.
    uniform_said: Option<[u32; 12]>,
    /// The visit whose travel is watched for pending RT pipelines, the most seen pending since.
    travel: Option<TravelWatch>,
    /// The visit the last frame was in.
    last_visit: Option<Place>,
    /// The F6 mode of this frame, read once (prepare), which the uniform and the pass both take.
    frame_mode: Mode,
    /// The RT main-pass pipelines (their number and a sum of their ids) when F6 stopped the pass.
    stopped_with: Option<(u32, u64)>,
    /// Slice S2: the effects' own structure of the bound room's visit, or why it has none (latched for
    /// the visit); the aids that measure it; the door check (a test aid's) and its pipeline.
    scene: Option<(Place, Result<Scene, String>)>,
    s2: super::S2Aids,
    doors: Option<DoorCheck>,
    check_pipeline: Option<Result<CheckPipeline, String>>,
    /// The references repositioned in the visit (nvf_play moved.rs), kept from its first frame for
    /// every build of its structure.
    repositioned: Option<(Place, BTreeSet<u32>)>,
    /// The visit's last structure let go to be made again with references placed on their own, set
    /// once the queue is past it: the new one is built only then, so that the two are not counted on
    /// the budget at once (#8341).
    draining: Option<(Place, Arc<AtomicBool>)>,
}

/// What this frame's pass draws, settled in prepare: the half-resolution size, the main pass's size
/// and its viewport's origin in the depth texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameIn {
    half: UVec2,
    main: UVec2,
    origin: UVec2,
    contact: bool,
}

/// A visit's sample of the pass's counts: taken with the visit and the size it began in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    visit: Place,
    size: UVec2,
    frames: u32,
    direct_frames: u32,
    contact_frames: u32,
}

/// The hard arm's visibility pass's GPU objects and books.
struct ShadowPass {
    /// Indexed first by depth/contact format, then by the prepass's MSAA state.
    pipelines: [[Option<Result<PassPipeline, String>>; 2]; 2],
    params: wgpu::Buffer,
    counts: wgpu::Buffer,
    readback: wgpu::Buffer,
    targets: Option<Targets>,
    /// This frame's: what the pass draws, where prepare wrote its uniform (a bound room, a view, a
    /// size, the shadows acting); none: it does not run.
    frame: Option<FrameIn>,
    /// The last state of it said.
    ready_said: Option<bool>,
    /// The last dispatch: its visit and prepare's frame (an unavailable pass gives its lamps back to
    /// ALC, aged in prepare); prepare's frames; whether one was made since F6 last resumed it; the
    /// dispatches made, and their number when F6 stopped the pass.
    last_dispatch: Option<(Place, u64)>,
    frames: u64,
    resumed: bool,
    dispatches: u64,
    stopped_at: u64,
    /// The prepass depth's kind the pass last saw (multisampled or not): the one whose pipeline's
    /// failure counts.
    variant: Option<bool>,
    /// The visit's sample on its way: counting; copied, to be mapped; mapping (its flag). The visit
    /// last sampled. Rays and alpha candidates a frame of the last read, with its visit and size.
    sample: Option<Sample>,
    copy: Option<Sample>,
    mapping: Option<(Sample, Arc<Mutex<Option<bool>>>)>,
    sampled: Option<(Place, UVec2)>,
    rate: Option<(f64, f64)>,
}

impl ShadowPass {
    fn new(device: &wgpu::Device) -> ShadowPass {
        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        ShadowPass {
            pipelines: [[None, None], [None, None]],
            params: buffer("rt_shadows_params", PARAMS_BYTES, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST),
            counts: buffer("rt_shadows_counts", super::pass::COUNTS_BYTES, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
            readback: buffer("rt_shadows_counts_readback", super::pass::COUNTS_BYTES, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            targets: None,
            frame: None,
            ready_said: None,
            last_dispatch: None,
            frames: 0,
            resumed: true,
            dispatches: 0,
            stopped_at: 0,
            variant: None,
            sample: None,
            copy: None,
            mapping: None,
            sampled: None,
            rate: None,
        }
    }

    /// Whether the pipeline of the depth kind in use failed for good (the other kind's failure does
    /// not take this one away).
    fn failed(&self) -> bool {
        self.targets.as_ref().zip(self.variant).is_some_and(|(t, m)| {
            matches!(self.pipelines[t.half_contact as usize][m as usize], Some(Err(_)))
        })
    }
}

// `Arm` in the state is an `Option` only so that the state has a default.
impl RtState {
    fn arm(&self) -> Arm {
        self.arm.unwrap_or(Arm::Off)
    }
}

/// What the view's structure is, or why it has none: the state line ([`state_line`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ViewState {
    On(String),
    Off(String),
}

/// The line said when the view's state changes; none while it is the same.
pub(super) fn state_line(said: &mut Option<String>, state: &ViewState) -> Option<String> {
    let line = match state {
        ViewState::On(what) => format!("rt shadows: on for the world view: {what}"),
        ViewState::Off(why) => format!("rt shadows: off for the world view: {why}; the ALC shadows and the reflection cube act as chosen"),
    };
    (said.as_deref() != Some(line.as_str())).then(|| {
        *said = Some(line.clone());
        line
    })
}

/// The plumbing's room for this frame, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pick<R> {
    Room(Place, R),
    Off(String),
}

fn at(p: Place) -> String {
    format!("{:08X} visit {}", p.cell, p.travels)
}

/// Why a view without a single world camera has no structure.
const NO_VIEW: &str = "no single world camera to give it to";

/// The plumbing's room [design]: the room aid's refusal first; nothing without a single world
/// camera (`has_view`: no binding, no probe from nowhere); then only what is of the visit the main
/// world is in now (`current`, read at this extraction): the live updates' render world publishes
/// the room after extraction, so on a travel the share still holds the last visit's for a frame,
/// and a refusal or a failed binding is the visit's own and goes with it.
pub(super) fn pick_room<R>(current: Option<Place>, has_view: bool, room: Option<(Place, R)>, refused: Option<&(Place, String)>, failed: Option<&(Place, String)>, refuse_aid: bool) -> Pick<R> {
    if refuse_aid {
        return Pick::Off(Refusal::Room(format!("test aid {}", super::REFUSE_AID)).text());
    }
    if !has_view {
        return Pick::Off(NO_VIEW.into());
    }
    let no_room = || Pick::Off("no room (outdoors, the stock light, or the room not kept yet)".into());
    let Some(here) = current else { return no_room() };
    if let Some((_, why)) = failed.filter(|f| f.0 == here) {
        return Pick::Off(Refusal::Room(format!("{}: its group for the effects was not made: {why}", at(here))).text());
    }
    if let Some((_, why)) = refused.filter(|r| r.0 == here) {
        return Pick::Off(Refusal::Room(format!("{}: {why}", at(here))).text());
    }
    match room {
        Some((p, r)) if p == here => Pick::Room(p, r),
        _ => no_room(),
    }
}

/// The world camera, its place and its slots, as extraction reads them.
type WorldCams = Query<'static, 'static, (RenderEntity, &'static GlobalTransform, Option<&'static RtSlots>), crate::fly::WorldCamera>;

/// The main world's side of extraction.
#[derive(bevy::ecs::system::SystemParam)]
struct Main<'w, 's> {
    cams: Extract<'w, 's, WorldCams>,
    lamps: Extract<'w, 's, Query<'static, 'static, &'static RenderEntity>>,
    streamer: Extract<'w, 's, Option<Res<'static, crate::world::Streamer>>>,
    request: Extract<'w, 's, Option<Res<'static, crate::rtgi_volume::RtgiRequest>>>,
    script: Extract<'w, 's, Option<Res<'static, nvf_play::script::ScriptState>>>,
    /// The shapes the effects' structure places on their own (slice S2): where they are now.
    shapes: Extract<'w, 's, Query<'static, 'static, (&'static GlobalTransform, &'static InheritedVisibility)>>,
    /// References repositioned this frame (nvf_play moved.rs: a script, the console, physics): their
    /// drawn root's pose baked anew.
    repositioned: Extract<'w, 's, Query<'static, 'static, &'static nvf_play::RefVisual, bevy::ecs::query::Changed<nvf_play::moved::Baked>>>,
}

/// Extraction: the world camera's view, its slots and the visit; the plumbing's room bound for the
/// effects' compute pass and probed (once a binding, the visit's own, a failure latched for the
/// visit) before the view is given its structure, so that the view and the pass agree in the
/// frame; the view's bindings given, changed or taken (on no other view: shadow views, the
/// reflection camera, extra cameras and prepasses never get them); the state line on a change.
#[allow(clippy::type_complexity)]
fn extract(
    mut commands: Commands,
    mut state: ResMut<RtState>,
    share: Res<RoomShare>,
    flag: Res<super::ViewBound>,
    main: Main,
    (device, queue, pipelines, asked, scene_place, opened): (Res<RenderDevice>, Res<RenderQueue>, Res<PipelineCache>, Res<super::AskedCell>, Res<super::ScenePlace>, Res<super::DoorsOpened>),
    mut bound: Query<(Entity, &mut NvfRtEffectsBindings)>,
) {
    let state = &mut *state;
    let view = main.cams.single().ok().map(|(e, at, slots)| ViewIn {
        entity: e,
        eye: at.translation(),
        forward: at.forward().as_vec3(),
        slots: slots.map_or([None; K], |s| s.0.map(|l| l.and_then(|l| main.lamps.get(l).ok().map(|r| r.id())))),
    });
    state.view = view;
    state.current = crate::rtgi_volume::place(main.streamer.as_deref(), main.script.as_deref());
    state.half_visible = state.half_contact && main.request.as_ref().is_some_and(|r| r.shows_bounce(state.current));
    let (tlas, view_state) = view_structure(state, &share, device.wgpu_device(), &queue);
    // Slice S2: the effects' own structure of the bound room (binding 58 keeps the bounce light's:
    // the main pass traces nothing), its movables where they are now.
    if state.arm() == Arm::Hard {
        let moved_refs: Vec<u32> = main.repositioned.iter().map(|r| r.0).collect();
        effects_scene(state, &share, device.wgpu_device(), &queue, &scene_place, &moved_refs);
        let at = |e: Entity| main.shapes.get(e).ok().filter(|(_, shown)| shown.get()).map(|(g, _)| g.affine());
        let doors_opened = opened.0.lock().unwrap_or_else(PoisonError::into_inner).clone().filter(|(p, _)| Some(*p) == state.current).map(|(_, ids)| ids);
        follow_scene(state, at, doors_opened);
    }
    // Nothing is said before the device is asked (the next prepare asks it).
    if state.capability.is_some() {
        if let Some(line) = state_line(&mut state.said, &view_state) {
            info!("{line}");
        }
    }
    let target = view_target(view.map(|v| v.entity), tlas.is_some());
    flag.0.store(target.is_some(), std::sync::atomic::Ordering::Relaxed);
    // The textures bound at 60-61: the pass's where it has them, else the stand-ins (prepare puts
    // the pass's in when it makes them anew).
    let textures = state.pass.as_ref().and_then(|p| p.targets.as_ref()).or(state.stand_ins.as_ref()).map(|t| (t.visibility_view.clone(), t.distances_view.clone()));
    for (e, mut b) in &mut bound {
        match (&tlas, &state.uniform, &textures) {
            (Some(t), Some(u), Some(_)) if Some(e) == target => {
                if !Arc::ptr_eq(&b.tlas, t) || b.uniform.id() != u.id() {
                    b.tlas = t.clone();
                    b.uniform = u.clone();
                }
            }
            _ => {
                commands.entity(e).try_remove::<NvfRtEffectsBindings>();
            }
        }
    }
    if let (Some(e), Some(t), Some(u), Some((visibility, depth))) = (target, tlas, state.uniform.clone(), textures) {
        if !bound.iter().any(|(b, _)| b == e) {
            commands.entity(e).try_insert(NvfRtEffectsBindings { tlas: t, uniform: u, visibility, depth });
        }
    }
    let asked = *asked.0.lock().unwrap_or_else(PoisonError::into_inner);
    watch_travel(state, &pipelines, target.is_some(), asked);
}

/// A cached pipeline's state as the travel watch counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PipeState {
    /// Queued or being made.
    Pending,
    Ready,
    Failed,
}

impl PipeState {
    fn of(state: &bevy::render::render_resource::CachedPipelineState) -> PipeState {
        use bevy::render::render_resource::CachedPipelineState as C;
        match state {
            C::Queued | C::Creating(_) => PipeState::Pending,
            C::Ok(_) => PipeState::Ready,
            C::Err(e) => PipeState::of_error(e),
        }
    }

    /// A cached error: the shader not loaded or an import not yet there Bevy queues again
    /// (pipeline_cache.rs `process_pipeline`): pending, not failed.
    pub(super) fn of_error(e: &bevy::shader::ShaderCacheError) -> PipeState {
        use bevy::shader::ShaderCacheError as E;
        match e {
            E::ShaderNotLoaded(_) | E::ShaderImportNotYetAvailable => PipeState::Pending,
            _ => PipeState::Failed,
        }
    }
}

/// The RT pipelines in Bevy's cache (render pipelines whose layouts hold an acceleration structure):
/// queued or being made, ready in the main pass, failed, and any of a prepass or a shadow pass (which
/// must be none: those views never get the bindings).
pub(super) fn rt_pipelines<'a>(all: impl Iterator<Item = (&'a PipelineDescriptor, PipeState)>) -> RtPipelines {
    let mut out = RtPipelines::default();
    for (i, (d, state)) in all.enumerate() {
        let PipelineDescriptor::RenderPipelineDescriptor(d) = d else { continue };
        if !d.layout.iter().flat_map(|l| l.entries.iter()).any(|e| matches!(e.ty, wgpu::BindingType::AccelerationStructure { .. })) {
            continue;
        }
        if d.vertex.shader_defs.iter().any(|x| *x == bevy::shader::ShaderDefVal::from("PREPASS_PIPELINE")) {
            out.prepass += 1;
            continue;
        }
        match state {
            PipeState::Pending => out.pending += 1,
            PipeState::Failed => out.failed += 1,
            PipeState::Ready => {
                out.ready += 1;
                // The cache's ids (their places in its list) summed through a mixer: the same
                // pipelines give the same set.
                out.set = out.set.wrapping_add((i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17));
            }
        }
    }
    out
}

/// The RT pipelines of the cache ([`rt_pipelines`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RtPipelines {
    pub(super) pending: u32,
    pub(super) ready: u32,
    pub(super) failed: u32,
    pub(super) prepass: u32,
    /// The ready main-pass ones, as a set.
    pub(super) set: u64,
}

fn rt_pipelines_of(cache: &PipelineCache) -> RtPipelines {
    rt_pipelines(cache.pipelines().map(|c| (&c.descriptor, PipeState::of(&c.state))))
}

/// Frames the travel watch goes on after the new visit's view has its structure: the RT pipelines
/// (their layouts with the structure, the NIF ones with the shadows' def) are asked for only once
/// the view has the bindings, in the frames after.
pub(super) const WATCH_FRAMES: u32 = 60;

/// A travel's watch: its visit, the most RT pipelines seen queued or compiling since the travel, and
/// the frames since its view was given its structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TravelWatch {
    pub(super) visit: Place,
    pub(super) most: u32,
    pub(super) bound_frames: Option<u32>,
    /// Queued or compiling at the crossing itself (the first frame of the new visit).
    pub(super) at_crossing: u32,
    /// The interior the travel asked for (nvf_play `TravelRequest`, `Travel`), as it stood when the
    /// visit's view was given its structure (its travel long asked for by then); none before.
    pub(super) asked: Option<u32>,
}

/// The interior the watch holds its visit against: the one asked for as the visit's view is given its
/// structure (the frame its binding is first seen), kept from then on; none before (the request and
/// the visit's change may come in either order, in frames apart).
pub(super) fn asked_at_binding(w: TravelWatch, asked: Option<u32>) -> Option<u32> {
    match w.bound_frames {
        Some(0) => asked,
        Some(_) => w.asked.or(asked),
        None => None,
    }
}

/// Whether a visit's cell is the one its travel asked for, in words.
pub(super) fn asked_words(visit: Place, asked: Option<u32>) -> &'static str {
    match asked {
        Some(c) if c == visit.cell => "yes",
        Some(_) => "no",
        None => "not known",
    }
}

/// One frame of a travel's watch: the next state, and whether its line is due (the view had its
/// structure for [`WATCH_FRAMES`] frames).
pub(super) fn watch_step(w: TravelWatch, pending: u32, bound: bool) -> (TravelWatch, bool) {
    let most = w.most.max(pending);
    let bound_frames = match w.bound_frames {
        Some(n) => Some(n + 1),
        None if bound => Some(0),
        None => None,
    };
    let next = TravelWatch { most, bound_frames, ..w };
    (next, bound_frames.is_some_and(|n| n >= WATCH_FRAMES))
}

/// A travel (the visit changed) watched from the travel until [`WATCH_FRAMES`] frames after the new
/// visit's view has its structure: the most RT pipelines seen queued or being made (failed ones
/// apart), said with the main-pass, failed and prepass ones; a watch cut short by the next travel is
/// said so.
fn watch_travel(state: &mut RtState, pipelines: &PipelineCache, bound: bool, asked: Option<u32>) {
    let visit = state.current;
    if visit != state.last_visit {
        if let Some(w) = state.travel.take().filter(|w| w.bound_frames.is_some()) {
            say_travel(w, rt_pipelines_of(pipelines), " (cut short by the next travel)");
        }
        if let Some(p) = visit.filter(|_| state.last_visit.is_some()) {
            let at_crossing = rt_pipelines_of(pipelines).pending;
            state.travel = Some(TravelWatch { visit: p, most: at_crossing, bound_frames: None, at_crossing, asked: None });
        }
        state.last_visit = visit;
    }
    let Some(w) = state.travel else { return };
    if visit != Some(w.visit) {
        state.travel = None;
        return;
    }
    let rt = rt_pipelines_of(pipelines);
    let (mut next, due) = watch_step(w, rt.pending, bound);
    next.asked = asked_at_binding(next, asked);
    if due {
        say_travel(next, rt, "");
        state.travel = None;
    } else {
        state.travel = Some(next);
    }
}

fn say_travel(w: TravelWatch, rt: RtPipelines, tail: &str) {
    info!(
        "rt shadows: {}: the view's structure given after a travel with up to {} RT pipelines queued or compiling from the travel to {} frames after it, {} at the crossing ({} RT main-pass pipelines ready, {} failed, {} RT prepass or shadow pipelines; the cell its travel asked for: {}){tail}",
        at(w.visit),
        w.most,
        w.bound_frames.unwrap_or(0),
        w.at_crossing,
        rt.ready,
        rt.failed,
        rt.prepass,
        asked_words(w.visit, w.asked)
    );
}

/// The view that gets the structure this frame: the single world camera's, where there is one and a
/// structure; [`super::ViewBound`] says whether there is one.
pub(super) fn view_target(view: Option<Entity>, has_structure: bool) -> Option<Entity> {
    view.filter(|_| has_structure)
}

/// The view's structure, or why it has none: the device's answer, the arm and its structure; for
/// the plumbing the room of the current visit ([`pick_room`]), bound for the effects here (the
/// group of a room off this frame is let go: no pass, no probe).
fn view_structure(state: &mut RtState, share: &RoomShare, device: &wgpu::Device, queue: &wgpu::Queue) -> (Option<Arc<wgpu::Tlas>>, ViewState) {
    let off = |why: String| (None, ViewState::Off(why));
    match &state.capability {
        None => return off("the device not asked yet".into()),
        Some((Err(why), _)) => return off(why.text()),
        Some((Ok(()), _)) => {}
    }
    if state.uniform.is_none() || state.stand_ins.is_none() {
        return off("the view's uniform not made".into());
    }
    if state.arm() == Arm::Hard && hook_state() != HookState::Installed {
        return off("the lamp loop's hook is not in place (lights.rs)".into());
    }
    match state.arm() {
        Arm::Off => off("the aid off".into()),
        Arm::Spike if state.refuse == Some(Refuse::Room) => off(Refusal::Room(format!("test aid {}", super::REFUSE_AID)).text()),
        Arm::Spike if state.view.is_none() => off(NO_VIEW.into()),
        Arm::Spike => match &state.spike {
            Some(Ok(s)) => (Some(s.tlas.clone()), ViewState::On("the spike's one-triangle structure bound at binding 58".into())),
            Some(Err(why)) => off(format!("the spike's structure: {why}")),
            None => off("the spike's structure not built yet".into()),
        },
        Arm::Plumb | Arm::Hard => {
            let room = share.room.as_ref().and_then(|(p, w)| Some((*p, w.upgrade()?)));
            let view = state.view;
            let what = if state.arm() == Arm::Hard { "the slotted lamps' visibility traced at half resolution" } else { "nothing traced" };
            match (pick_room(state.current, view.is_some(), room, share.refused.as_ref(), state.bind_failed.as_ref(), state.refuse == Some(Refuse::Room)), view) {
                (Pick::Room(p, room), Some(view)) => match bind_room(state, p, &room, view, device, queue) {
                    Ok(()) => (Some(room.view().tlas.clone()), ViewState::On(format!("{}: its room bound at binding 58, {what} (the view in {})", at(p), visit_of(state.current)))),
                    Err(why) => off(Refusal::Room(format!("{}: its group for the effects was not made: {why}", at(p))).text()),
                },
                (Pick::Off(why), _) => {
                    state.bound = None;
                    off(why)
                }
                (Pick::Room(..), None) => {
                    state.bound = None;
                    off(NO_VIEW.into())
                }
            }
        }
    }
}

/// The visit the main world is in, for the lines (none: outdoors or no game).
fn visit_of(current: Option<Place>) -> String {
    current.map_or_else(|| "no visit".into(), at)
}

/// The room bound for the effects and probed from the selected view's eye, unless it already is; a
/// failure latched for the visit and said once.
fn bind_room(state: &mut RtState, p: Place, room: &Room, view: ViewIn, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
    if state.bound.as_ref().is_some_and(|b| b.place == p && Arc::ptr_eq(&b.tlas, room.view().tlas)) {
        return Ok(());
    }
    state.bound = None;
    let result = match &state.effects {
        Some(Ok(effects)) => Bound::bind(effects, room, p, view.eye, view.forward, device, queue),
        Some(Err(why)) => Err(format!("the effects' pipeline: {why}")),
        None => Err("the effects' pipeline not made".into()),
    };
    match result {
        Ok(b) => {
            let v = room.view();
            info!("rt shadows: {}: the room bound for the effects ({} triangles, {} opaque, {} bytes of tables), a probe ray sent from the eye (the view in {})", at(p), v.triangles, v.opaque, room.bytes(), visit_of(state.current));
            state.bound = Some(b);
            Ok(())
        }
        Err(why) => {
            warn!("rt shadows: {}: the room was not bound for the effects: {why}; not tried again in this visit", at(p));
            state.bind_failed = Some((p, why.clone()));
            Err(why)
        }
    }
}

/// Little-endian bytes of 32-bit words (what the GPU reads; no cast crate here).
pub(super) fn bytes_of(words: &[f32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The first four 32-bit floats of mapped bytes.
pub(super) fn floats_of(bytes: &[u8]) -> Option<[f32; 4]> {
    let mut out = [0.0; 4];
    for (i, w) in bytes.as_chunks::<4>().0.iter().take(4).enumerate() {
        out[i] = f32::from_le_bytes(*w);
    }
    (bytes.len() >= 16).then_some(out)
}

/// The view's uniform's words (`NvfRtSlots` of rt_shadows.wesl): the slots' clustered-light
/// indices; the number resolved, K, the mode (0 off: the main pass takes nothing of it), 0; the
/// visibility's half-resolution size (0: none, fully lit), 0, 0.
pub(super) fn uniform_words(indices: [u32; K], mode: u32, half: UVec2, origin: UVec2) -> [u32; 12] {
    let n = indices.iter().filter(|i| **i != NONE).count() as u32;
    let mut words = [0u32; 12];
    words[..K].copy_from_slice(&indices);
    words[K] = n;
    words[K + 1] = K as u32;
    words[K + 2] = mode;
    words[8] = half.x;
    words[9] = half.y;
    words[10] = origin.x;
    words[11] = origin.y;
    words
}

/// The main pass's and the output's sizes of a view: the upscaler's override where it has one (the
/// main pass drawn smaller), else the viewport; the output the camera's target.
pub(super) fn frame_sizes(viewport: Option<UVec2>, target: Option<UVec2>, main_pass: Option<UVec2>) -> Option<[UVec2; 2]> {
    let output = target.or(viewport)?;
    Some([main_pass.or(viewport).unwrap_or(output), output])
}

/// Whether the visit's first-resolution line is due: a visit, a lamp resolved, not said for it.
pub(super) fn slots_due(current: Option<Place>, said: Option<Place>, indices: &[u32; K]) -> Option<Place> {
    current.filter(|p| said != Some(*p) && indices.iter().any(|i| *i != NONE))
}

/// A view as the visibility pass reads it: its projection, its jitter and its main-pass size.
type ViewParts = (&'static ExtractedView, Option<&'static TemporalJitter>, Option<&'static MainPassResolutionOverride>, Has<bevy::pbr::NvfAmbientOcclusionBindings>);

/// Prepare, after bevy_pbr's `prepare_lights` (CreateViews): the device asked once (each pipeline
/// that can be drawn in the view counted); where it admits them the pipeline list told, the view's
/// uniform, the spike's structure and the effects' pipeline made once; the slots resolved against
/// this frame's `entity_to_index` and written where they changed; the visit's first resolution
/// said once.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut state: ResMut<RtState>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    layouts: Option<Res<MeshPipelineViewLayouts>>,
    mesh: Option<Res<MeshPipeline>>,
    meta: Res<GlobalClusterableObjectMeta>,
    pipelines: Res<PipelineCache>,
    (sizes, cams, adapter): (Res<super::FrameSizes>, Query<(&ExtractedCamera, Option<&MainPassResolutionOverride>)>, Res<RenderAdapter>),
    (views, lights, mut bound, mode, share, active): (Query<ViewParts>, Query<&ExtractedPointLight>, Query<&mut NvfRtEffectsBindings>, Res<super::RtMode>, Res<RoomShare>, Res<super::RtActive>),
) {
    let state = &mut *state;
    let sizes_now = state.view.and_then(|v| cams.get(v.entity).ok()).and_then(|(c, o)| frame_sizes(c.physical_viewport_size, c.physical_target_size, o.map(|o| o.0)));
    if let Some(sizes_now) = sizes_now {
        let mut held = sizes.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.0 != Some(sizes_now) {
            *held = (Some(sizes_now), held.1 + 1);
        }
    }
    if state.capability.is_none() {
        let (Some(layouts), Some(mesh)) = (layouts, mesh) else { return };
        if state.half_contact {
            let format = adapter.get_texture_format_features(super::pass::CONTACT_FORMAT);
            let usages = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
            if !format.allowed_usages.contains(usages) || !format.flags.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY) {
                warn!("rtgi contact: half-resolution depth/contact format unavailable; keeping direct shadows without contact");
                state.half_contact = false;
            }
        }
        let totals = fragment_totals(&device, &layouts, &mesh.mesh_layouts);
        // The bounce light's known-crash rule (#8069), after the ray queries (the device's
        // features, nothing made), before anything of the effects is made.
        let rule = crate::rtgi_volume::driver_rule(&adapter.get_info());
        let known_crash = rule == crate::rtgi_volume::DriverRule::KnownCrash && device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        let answer = match state.refuse {
            Some(Refuse::Rays) => Err(Refusal::NoRayQueries),
            Some(Refuse::Limit) => Err(Refusal::Limit(format!("test aid {}", super::REFUSE_AID))),
            _ if known_crash => Err(Refusal::KnownCrash),
            _ => admit(device.features(), &device.limits(), &totals).and_then(|c| nvf_rtgi_live::supported(device.wgpu_device()).map(|()| c).map_err(Refusal::Limit)),
        };
        if let Some(line) = rule.admitted_anyway().filter(|_| answer.is_ok()) {
            info!("rt shadows: {line}");
        }
        let limits = device.limits();
        // For the settings page (rt_settings.rs): a refusal of the device greys the row.
        crate::rt_settings::heard(crate::rt_settings::Feature::Effects, match &answer {
            Ok(_) => crate::rt_settings::Answer::Admitted,
            Err(Refusal::NoRayQueries) => crate::rt_settings::Answer::NoRayTracing,
            Err(Refusal::KnownCrash) => crate::rt_settings::Answer::KnownCrash,
            Err(_) => crate::rt_settings::Answer::Short,
        });
        match answer {
            Ok(c) => {
                info!(
                    "rt shadows: the device admits the RT bindings: of {} pipelines' fragment stages the fullest has {} storage buffers, {} acceleration structures and {} uniforms, {} of {} buffers and structures",
                    totals.len(),
                    c.storage,
                    c.structures,
                    c.uniforms,
                    c.combined(),
                    limits.max_buffers_and_acceleration_structures_per_shader_stage
                );
                state.capability = Some((Ok(()), c));
            }
            Err(why) => {
                info!("rt shadows: the device refuses the RT bindings: {}", why.text());
                state.capability = Some((Err(why), RtCounts::default()));
            }
        }
        // Admitted: the pipeline list may build the recipes that trace rays from now on.
        if matches!(state.capability, Some((Ok(()), _))) {
            if let Some(list) = pipelines.pipeline_manifest() {
                let n = list.admit_ray_queries();
                info!("pipeline list: the RT effects admitted: {n} held recipes that trace rays handed on to be built ahead");
                state.released = true;
            }
        }
    }
    if !matches!(state.capability, Some((Ok(()), _))) {
        return;
    }
    // Once the list's file is read (it may come after the admission) and every recipe handed on
    // has an outcome: said once, whole, never a part of it.
    if let (true, false, Some(list)) = (state.released, state.ray_said, pipelines.pipeline_manifest()) {
        let r = list.ray_stats();
        if r.complete() {
            state.ray_said = true;
            info!(
                "pipeline list: of the {} recipes that trace rays handed on after the RT admission, {} replayed, {} failed, {} built by the game's own task, {} given up waiting for their shaders",
                r.released, r.replayed, r.failed, r.claimed, r.dropped
            );
        }
    }
    let (wdevice, wqueue) = (device.wgpu_device(), &**queue);
    if state.uniform.is_none() {
        state.uniform = Some(device.create_buffer(&BufferDescriptor { label: Some("rt_effects_slots"), size: UNIFORM_BYTES, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false }));
        state.written = None;
        state.uniform_said = None;
    }
    if state.stand_ins.is_none() {
        let t = Targets::new(&device, UVec2::ONE, false, false);
        wqueue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t.visibility, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &[255; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        state.stand_ins = Some(t);
    }
    if state.arm() == Arm::Spike && state.spike.is_none() {
        let built = SpikeAccel::build(wdevice, wqueue);
        match &built {
            Ok(_) => info!("rt shadows: spike: a one-triangle structure built (z = 1; rays from the origin along +z meet it, along -z do not)"),
            Err(why) => warn!("rt shadows: spike: the structure was not built: {why}"),
        }
        state.spike = Some(built);
    }
    if matches!(state.arm(), Arm::Plumb | Arm::Hard) && state.effects.is_none() {
        let made = Effects::new(wdevice);
        if let Err(why) = &made {
            warn!("rt shadows: the effects' pipeline was not made: {why}");
        }
        state.effects = Some(made);
    }
    // The slots resolved against this frame's clustered lights.
    let slots = state.view.map_or([None; K], |v| v.slots);
    let indices = resolve(&slots, |e| meta.entity_to_index.get(&e).copied());
    state.written = Some(indices);
    // The hard arm: the F6 mode read once for the frame; the pass's textures at half the main pass's
    // size; its uniform for this frame. The view's uniform is written each frame with no size: only a
    // dispatch of this frame's pass puts its size in (rt_shadow_pass), so a frame without one is lit.
    let mode_now = if state.arm() == Arm::Hard { mode.get() } else { Mode::Off };
    if mode_now != state.frame_mode && state.arm() == Arm::Hard {
        let rt = rt_pipelines_of(&pipelines);
        if mode_now == Mode::Off {
            let at = state.pass.as_ref().map_or(0, |p| p.dispatches);
            info!("rt shadows: F6 {}: the visibility pass stops (RT main-pass pipelines: {} ready, set {:016X}; {at} dispatches so far)", mode_now.name(), rt.ready, rt.set);
            state.stopped_with = Some((rt.ready, rt.set));
            if let Some(pass) = state.pass.as_mut() {
                pass.stopped_at = pass.dispatches;
            }
        } else if state.frame_mode == Mode::Off {
            let same = state.stopped_with == Some((rt.ready, rt.set));
            // Counted by the pass's own node: none may have run while F6 had it off.
            let while_off = state.pass.as_ref().map_or(0, |p| p.dispatches - p.stopped_at);
            info!("rt shadows: F6 {}: the visibility pass resumes (RT main-pass pipelines: {} ready, set {:016X}; the same set as when it stopped: {}; dispatches while off: {while_off})", mode_now.name(), rt.ready, rt.set, if same { "yes" } else { "no" });
            if let Some(pass) = state.pass.as_mut() {
                pass.resumed = false;
            }
        }
    }
    state.frame_mode = mode_now;
    let mut origin = UVec2::ZERO;
    // The slots the main pass takes: none while the hard arm's pass is not available to them (no
    // structure, refused, not dispatching), so a lamp ALC has back is not taken as RT-shadowed (its
    // ambient occlusion kept).
    let mut shader_slots = indices;
    if state.arm() == Arm::Hard {
        let bound_place = state.bound.as_ref().map(|b| b.place);
        let scene_ready = state.scene.as_ref().is_some_and(|(p, r)| Some(*p) == bound_place && r.is_ok());
        let pass = state.pass.get_or_insert_with(|| ShadowPass::new(wdevice));
        let viewed = state.view.and_then(|v| views.get(v.entity).ok());
        // The main pass's viewport (an upscaler's size, the camera's origin) and the projection the
        // prepass drew with: jittered as Bevy jitters it (TAA, DLSS, FSR) by that viewport.
        if let (Some(mode), Some((_, _, _, screen_ao))) = (state.contact_ao, viewed) {
            if scene_ready && state.screen_ao_said != Some(screen_ao) {
                state.screen_ao_said = Some(screen_ao);
                if screen_ao {
                    info!("rtgi: indoor bounce contact AO mode {}", mode.name());
                } else {
                    info!("rtgi: screen-space occlusion off: contact alone");
                }
            }
        }
        let frame_view = viewed.map(|(view, jitter, over, _)| {
            let vp = view.main_pass_viewport(over);
            let mut clip_from_view = view.clip_from_view;
            if let Some(j) = jitter {
                j.jitter_projection(&mut clip_from_view, vp.zw().as_vec2());
            }
            (view.world_from_view.to_matrix(), clip_from_view, vp)
        });
        let main = frame_view.map(|(_, _, vp)| vp.zw()).filter(|m| m.x > 0 && m.y > 0);
        origin = frame_view.map_or(UVec2::ZERO, |(_, _, vp)| vp.xy());
        pass.frames += 1;
        // A frame whose textures are made anew (a resize, an upscaler's change) draws nothing of
        // them: lit, as R1.2.6 has it; the next frame's pass writes them first.
        let mut made_anew = false;
        if let Some(main) = main {
            let want = half_size(main);
            let contact = half_contact_at(state.half_contact, want);
            if pass.targets.as_ref().is_none_or(|t| t.size != want || t.half_contact != contact) {
                info!("rt shadows: the visibility textures made for {}x{} (half the main pass's {}x{}: {}); this frame lit", want.x, want.y, main.x, main.y, if is_half(want, main) { "each side half, rounded up" } else { "not half" });
                if state.half_contact && !contact {
                    warn!("rtgi contact: {}x{} exceeds the half-resolution contact budget; keeping direct shadows without contact at this size", want.x, want.y);
                }
                let wide = if contact {
                    match scoped(wdevice, "half-resolution contact targets", || Targets::new(&device, want, true, true)) {
                        Ok(targets) => Some(targets),
                        Err(why) => {
                            warn!("rtgi contact: {why}; keeping direct shadows without contact");
                            state.half_contact = false;
                            None
                        }
                    }
                } else {
                    None
                };
                pass.targets = Some(wide.unwrap_or_else(|| Targets::new(&device, want, true, false)));
                made_anew = true;
            }
        }
        // The component made at extraction holds the stand-ins or older textures: these are the
        // frame's (allowed before the bind groups are made, the vendored component's rule).
        if let (Some(t), Some(v)) = (pass.targets.as_ref(), state.view) {
            if let Ok(mut b) = bound.get_mut(v.entity) {
                if b.visibility.id() != t.visibility_view.id() {
                    b.visibility = t.visibility_view.clone();
                    b.depth = t.distances_view.clone();
                }
            }
        }
        let room = share.room.as_ref().and_then(|(p, w)| Some((*p, w.upgrade()?))).filter(|(p, _)| Some(*p) == state.current && state.bound.as_ref().is_some_and(|b| b.place == *p));
        // Slice S2: the effects' own structure leaves the fixtures out; the bounce light's is traced
        // whole (the pass takes the same structure by the same rule).
        // Slice S2: nothing traced without the effects' own structure (refused, or not made: the
        // slotted lamps go back to ALC), but in the comparison's arm, which traces the bounce light's.
        let traced = scene_ready || state.s2.room_only;
        let lamps: [Option<LampIn>; K] = std::array::from_fn(|k| {
            let e = slots[k].filter(|_| indices[k] != NONE)?;
            let l = lights.get(e).ok()?;
            let spot = l.spot_light_angles.map(|(_, outer)| (l.transform.forward().as_vec3(), outer));
            Some(LampIn { at: l.transform.translation(), range: l.range, spot })
        });
        // ALC's housing rule for the movables at their poses and the slotted lamps' now.
        if let Some((_, Ok(scene))) = state.scene.as_mut().filter(|(p, _)| Some(*p) == bound_place) {
            scene.house(&housing_lamps(mode_now, lamps.map(|l| l.map(|l| l.at))));
        }
        let contact_now = pass.targets.as_ref().is_some_and(|t| t.half_contact) && state.half_visible && scene_ready && (state.contact & 255) != 0;
        pass.frame = match (room.filter(|_| traced), frame_view, main, (mode_now != Mode::Off || contact_now) && !made_anew, pass.failed()) {
            (Some((_, room)), Some((world_from_view, clip_from_view, _)), Some(main), true, false) => {
                let v = room.view();
                let mask = if scene_ready { SHADOW_MASK } else { ROOM_MASK };
                let room_in = RoomIn { opaque: v.opaque, textures_at: v.starts[0], colors_at: v.starts[1], mask };
                let half = half_size(main);
                // F6 controls direct lamps alone. An empty lamp list executes no direct
                // rays during a contact-only dispatch. F8 does not change the lamp list.
                let direct_lamps = if mode_now == Mode::Off { &[None; K] } else { &lamps };
                let mut words = params_words(super::pass::ViewIn { world_from_view, clip_from_view, origin }, half, main, room_in, direct_lamps);
                // Pass.origin.w is reserved in the direct pipeline.
                words[31] = if contact_now { state.contact } else { 0 };
                wqueue.write_buffer(&pass.params, 0, &bytes_of(&words.iter().map(|w| f32::from_bits(*w)).collect::<Vec<_>>()));
                Some(FrameIn { half, main, origin, contact: contact_now })
            }
            _ => None,
        };
        let ready = pass.frame.is_some();
        if pass.ready_said != Some(ready) && mode_now != Mode::Off {
            pass.ready_said = Some(ready);
            match pass.frame {
                Some(f) => info!("rt shadows: the visibility pass runs: {}x{} half res, {K} slots, hard rays", f.half.x, f.half.y),
                None => info!("rt shadows: the visibility pass waits (no room bound for this visit, no effects' structure of it, no view or no size yet, or its pipeline failed): the slotted lamps are lit as without it, ALC takes them back"),
            }
        }
        // Available (its lamps kept from ALC) while it dispatched within the last frames and the
        // shadows act; a failed pipeline never dispatches, and gives them back.
        // Not traced (no structure of the effects', refused): unavailable at once, not after the
        // frames a missing dispatch takes to age.
        let available = traced && available(mode_now, pass.last_dispatch, state.current, pass.frames, pass.failed());
        active.0.store(available, std::sync::atomic::Ordering::Relaxed);
        shader_slots = slots_shown(indices, available);
    }
    let mut words = uniform_words(shader_slots, mode_now as u32, UVec2::ZERO, origin);
    words[7] = state.contact;
    if let Some(u) = &state.uniform {
        wqueue.write_buffer(u, 0, &bytes_of(&words.map(f32::from_bits)));
    }
    state.uniform_said = Some(words);
    update_debug_words(state, mode_now, &indices);
    // Once a visit, whether the indices changed in this frame or not.
    if let Some(p) = slots_due(state.current, state.slots_said, &indices) {
        state.slots_said = Some(p);
        info!("rt shadows: {}: first lamp slots resolved against this frame's clustered lights: {:?} (of {K}; {NONE} none)", at(p), indices);
    }
}

/// Cleanup: the pass's counts mapped once copied, read once mapped (never waited for), the visit's
/// rays line said once; the probe's answer, once it is mapped, said once.
fn heard(mut state: ResMut<RtState>) {
    if let Some(pass) = state.pass.as_mut() {
        read_counts(pass);
    }
    if let Some((_, Ok(scene))) = state.scene.as_mut() {
        scene.heard();
    }
    {
        let state = &mut *state;
        if let Some(check) = state.doors.as_mut() {
            let scene = state.scene.as_ref().filter(|(p, _)| *p == check.place).and_then(|(_, r)| r.as_ref().ok());
            read_check(check, scene);
        }
    }
    let current = state.current;
    let Some(b) = state.bound.as_mut() else { return };
    let Some(words) = b.answer() else { return };
    let state_current = current;
    let p = b.place;
    let [t, candidates, words_bound, _] = words;
    let view = visit_of(state_current);
    if t >= 0.0 {
        info!("rt shadows: {}: the probe ray met a surface at {t:.1} units ({candidates} candidates; {words_bound} words of tables bound; the view in {view})", at(p));
    } else {
        info!("rt shadows: {}: the probe ray met nothing within {PROBE_FAR} units ({words_bound} words of tables bound; the view in {view})", at(p));
    }
}

/// The spike's structure: one opaque triangle at z = 1 around the z axis.
struct SpikeAccel {
    tlas: Arc<wgpu::Tlas>,
    _blas: wgpu::Blas,
    _corners: wgpu::Buffer,
}

/// The one triangle's corners: (-1,-1,1), (1,-1,1), (0,1,1), which hold (0,0,1).
pub(super) const SPIKE_TRIANGLE: [[f32; 3]; 3] = [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [0.0, 1.0, 1.0]];

const FLAGS: wgpu::AccelerationStructureFlags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
const SAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

impl SpikeAccel {
    /// Made and built in a submit of its own.
    fn build(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<SpikeAccel, String> {
        scoped(device, "the spike's structure", || {
            use wgpu::util::DeviceExt;
            let corners = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_spike_corners"), contents: &bytes_of(SPIKE_TRIANGLE.as_flattened()), usage: wgpu::BufferUsages::BLAS_INPUT });
            let size = wgpu::BlasTriangleGeometrySizeDescriptor { vertex_format: wgpu::VertexFormat::Float32x3, vertex_count: 3, index_format: None, index_count: None, flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE };
            let update_mode = wgpu::AccelerationStructureUpdateMode::Build;
            let blas = device.create_blas(&wgpu::CreateBlasDescriptor { label: Some("rt_spike_blas"), flags: FLAGS, update_mode }, wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![size.clone()] });
            let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor { label: Some("rt_spike_tlas"), max_instances: 1, flags: FLAGS, update_mode });
            tlas[0] = Some(wgpu::TlasInstance::new(&blas, SAME, 0, 0xff));
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rt_spike_build") });
            let geometry = wgpu::BlasTriangleGeometry { size: &size, vertex_buffer: &corners, first_vertex: 0, vertex_stride: 12, index_buffer: None, first_index: None, transform_buffer: None, transform_buffer_offset: None };
            let entry = wgpu::BlasBuildEntry { blas: &blas, geometry: wgpu::BlasGeometries::TriangleGeometries(vec![geometry]) };
            encoder.build_acceleration_structures([&entry], [&tlas]);
            queue.submit([encoder.finish()]);
            SpikeAccel { tlas: Arc::new(tlas), _blas: blas, _corners: corners }
        })
    }
}

/// The effects' compute pipeline (probe.wgsl) and its group: the room's structure (0), its four
/// tables (1-4, read-only storage), the ray (5, uniform) and what it met (6).
struct Effects {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl Effects {
    fn new(device: &wgpu::Device) -> Result<Effects, String> {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let storage = |read_only| wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None };
        let mut entries = vec![entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false })];
        entries.extend((1..5).map(|b| entry(b, storage(true))));
        entries.push(entry(5, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(32) }));
        entries.push(entry(6, storage(false)));
        scoped(device, "the effects' pipeline", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("rt_effects_probe"), source: wgpu::ShaderSource::Wgsl(PROBE.into()) });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("rt_effects"), entries: &entries });
            let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("rt_effects"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("rt_effects_probe"), layout: Some(&whole), module: &module, entry_point: Some("probe"), compilation_options: Default::default(), cache: None });
            Effects { layout, pipeline }
        })
    }
}

/// The room bound for the effects: its group, and the probe's answer on its way back.
struct Bound {
    place: Place,
    tlas: Arc<wgpu::Tlas>,
    /// The room's tables, for the visibility pass's group (made each frame: its textures change).
    faces: wgpu::Buffer,
    data: wgpu::Buffer,
    texels: wgpu::Buffer,
    /// The geometry table of the room's own structure (effects.rs `room_firsts`), for the pass when
    /// the effects have no structure of their own.
    room_firsts: wgpu::Buffer,
    /// A 16-byte stand-in of the housing table (binding 10: an array of vec4 binds at least one) for
    /// the bounce light's structure, which has none (never read).
    no_housings: wgpu::Buffer,
    _bind: wgpu::BindGroup,
    readback: Option<wgpu::Buffer>,
    mapped: Arc<Mutex<Option<bool>>>,
}

impl Bound {
    /// The group made with the room's structure and tables; the probe dispatched and its answer
    /// copied out in a submit of its own, mapped without waiting.
    fn bind(effects: &Effects, room: &Room, place: Place, eye: Vec3, forward: Vec3, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Bound, String> {
        let v = room.view();
        let ray = [eye.x, eye.y, eye.z, 0.0, forward.x, forward.y, forward.z, PROBE_FAR];
        let mapped = Arc::new(Mutex::new(None));
        let (bind, readback, room_firsts, no_housings) = scoped(device, "binding the room", || {
            use wgpu::util::DeviceExt;
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_ray"), contents: &bytes_of(&ray), usage: wgpu::BufferUsages::UNIFORM });
            let out = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rt_effects_out"), size: 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
            let readback = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rt_effects_readback"), size: 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let firsts: Vec<u8> = super::effects::room_firsts(v.opaque, v.triangles).iter().flat_map(|w| w.to_le_bytes()).collect();
            let room_firsts = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_room_firsts"), contents: &firsts, usage: wgpu::BufferUsages::STORAGE });
            let no_housings = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_no_housings"), contents: &[0; 16], usage: wgpu::BufferUsages::STORAGE });
            let buffers = [(1, v.corners), (2, v.faces), (3, v.data), (4, v.texels), (5, &params), (6, &out)];
            let mut entries: Vec<_> = buffers.into_iter().map(|(binding, b)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }).collect();
            entries.push(wgpu::BindGroupEntry { binding: 0, resource: v.tlas.as_binding() });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("rt_effects"), layout: &effects.layout, entries: &entries });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rt_effects_probe") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rt_effects_probe"), timestamp_writes: None });
                pass.set_pipeline(&effects.pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, 16);
            queue.submit([encoder.finish()]);
            (bind, readback, room_firsts, no_housings)
        })?;
        let set = mapped.clone();
        readback.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
        Ok(Bound { place, tlas: v.tlas.clone(), faces: v.faces.clone(), data: v.data.clone(), texels: v.texels.clone(), room_firsts, no_housings, _bind: bind, readback: Some(readback), mapped })
    }

    /// The probe's four words once mapped (then the readback is let go); none before, or after.
    fn answer(&mut self) -> Option<[f32; 4]> {
        let ok = (*self.mapped.lock().unwrap_or_else(PoisonError::into_inner))?;
        let readback = self.readback.take()?;
        if !ok {
            warn!("rt shadows: {:08X} visit {}: the probe's answer was not mapped", self.place.cell, self.place.travels);
            return None;
        }
        let words = readback.get_mapped_range(..).ok().and_then(|b| floats_of(&b));
        readback.unmap();
        words
    }
}


/// Frames of the pass after which the visit's line of the effects' structure is said.
const SCENE_FRAMES: u32 = 300;

/// A phase of the door check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The leaves as captured: each probe must meet its own leaf.
    Before,
    /// After the leaves the aid opened came to rest: per probe, the old opening (nothing met) and the
    /// leaf where it is now (its own instance met).
    After,
}

/// The door check of a visit (a test aid's, `NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS`): its probes (shape
/// and captured ray), the phase due, copied and being mapped, what the first phase found and the
/// leaves' offsets then, where each leaf was when the aid opened the doors, frames since, how long each
/// has held still and where it was last.
struct DoorCheck {
    place: Place,
    probes: Vec<(usize, Probe)>,
    due: Option<Phase>,
    copied: Option<Phase>,
    mapping: Option<(Phase, Arc<Mutex<Option<bool>>>)>,
    readback: wgpu::Buffer,
    before: Option<Vec<bool>>,
    at_open: Option<Vec<Option<[f32; 12]>>>,
    open_frames: u32,
    still: Vec<u32>,
    last: Vec<Option<[f32; 12]>>,
    /// The rays of the phase copied, and whether each is to meet nothing.
    asked: Vec<bool>,
    /// The doors the aid opened (their references), as it told them with the visit.
    opened: Option<Vec<u32>>,
    /// The leaves' transforms the after phase's rays were made from (at its dispatch).
    dispatched: Vec<Option<[f32; 12]>>,
    /// The after phase was due by rest (not by the wait running out); which probes' leaves have left
    /// their opening now (rest is looked at again at the dispatch).
    rested: bool,
    left_now: Vec<bool>,
    done: bool,
}

/// A movable shape's transform now in a scene (none: not placed on its own, or taken).
fn now_of(scene: &Scene, shape: usize) -> Option<[f32; 12]> {
    scene.slot_of(shape).and_then(|m| scene.now[m])
}

/// Where a structure let go to be made again stands ([`drain_wait`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Drain {
    /// None let go for this visit.
    None,
    /// The queue is not past it yet: nothing is built.
    Waiting,
    /// The queue is past it: the new one is built now (forgotten here).
    Drained,
}

/// Of the structure let go to be made again (`draining`), for the visit `place`: one of another
/// visit forgotten (its own visit's structure is made afresh), this visit's waited for until the
/// queue is past it (#8341).
pub(super) fn drain_wait(draining: &mut Option<(Place, Arc<AtomicBool>)>, place: Place) -> Drain {
    let state = match draining.as_ref() {
        None => return Drain::None,
        Some((p, _)) if *p != place => Drain::None,
        Some((_, done)) if !done.load(Ordering::Acquire) => return Drain::Waiting,
        Some(_) => Drain::Drained,
    };
    *draining = None;
    state
}

/// The lamps whose housings the effects' structure skips ([`Scene::house`]): none with the lamp
/// shadows off (`Mode::Off`, the contact rays alone), as no direct ray is traced for them then; a
/// housing judged for them would only rebuild the top level structure (#8342).
pub(super) fn housing_lamps(mode: Mode, at: [Option<Vec3>; K]) -> [Option<Vec3>; K] {
    if mode == Mode::Off { [None; K] } else { at }
}

/// Extraction, slice S2: the effects' own structure of the bound room's visit, made once a visit from
/// the room and its parts on the bounce light's budget (a failure latched for the visit, said once;
/// its lamps go back to ALC), made again when a reference is repositioned since the capture
/// (`moved`), a structure of another visit let go. Its visit published for the main world's door aid.
fn effects_scene(state: &mut RtState, share: &RoomShare, device: &wgpu::Device, queue: &wgpu::Queue, scene_place: &super::ScenePlace, moved_refs: &[u32]) {
    let place = state.bound.as_ref().map(|b| b.place);
    if state.scene.as_ref().is_some_and(|(p, _)| Some(*p) != place) {
        if let Some((_, Ok(old))) = state.scene.take() {
            old.retire(queue);
        }
        state.doors = None;
        *scene_place.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
    // The visit's repositioned references, kept from its first frame: every build takes them, the
    // first too (a reference moved between the capture and the first build is placed on its own).
    if let Some(here) = state.current {
        let kept = state.repositioned.get_or_insert_with(|| (here, BTreeSet::new()));
        if kept.0 != here {
            *kept = (here, BTreeSet::new());
        }
        kept.1.extend(moved_refs.iter().copied());
    }
    let Some(place) = place else { return };
    if state.s2.room_only {
        return;
    }
    // A structure made again waits for the last one's bytes to leave the budget (#8341).
    let again = match drain_wait(&mut state.draining, place) {
        Drain::Waiting => return,
        Drain::Drained => true,
        Drain::None => false,
    };
    let first = state.scene.is_none() && !again;
    // Made: looked at again only when a reference was repositioned this frame.
    let (parts, base) = match &state.scene {
        Some((_, Ok(s))) if !moved_refs.is_empty() => (s.parts.clone(), s.promoted.clone()),
        Some(_) => return,
        None => match share.parts.as_ref().map(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone()) {
            // Still being taken apart on its own thread: nothing traced yet, the lamps ALC's.
            Some(None) => return,
            Some(Some(Ok(p))) => (p, BTreeSet::new()),
            Some(Some(Err(why))) => {
                warn!("rt shadows: {}: the effects' structure was not made: the room was not taken apart for them: {why}; the slotted lamps go back to ALC for the visit", at(place));
                state.scene = Some((place, Err(why)));
                return;
            }
            None => {
                let why = "the room was not taken apart for them".to_string();
                warn!("rt shadows: {}: the effects' structure was not made: {why}; the slotted lamps go back to ALC for the visit", at(place));
                state.scene = Some((place, Err(why)));
                return;
            }
        },
    };
    let retained = state.repositioned.as_ref().filter(|(p, _)| *p == place).map(|(_, r)| r.iter().copied().collect::<Vec<u32>>()).unwrap_or_default();
    let promoted = promote(&parts, &base, retained).unwrap_or_else(|| base.clone());
    if !first && !again && promoted == base {
        return;
    }
    let Some(room) = share.room.as_ref().filter(|(p, _)| *p == place).and_then(|(_, w)| w.upgrade()) else { return };
    if !first && !again {
        info!("rt shadows: {}: references repositioned since the capture ({:?}): the effects' structure made again with them placed on their own once the GPU is done with the last one", at(place), promoted.difference(&base).map(|r| format!("{r:08X}")).collect::<Vec<_>>());
        if let Some((_, Ok(old))) = state.scene.take() {
            // Built in a later frame, once the queue is past the last one's work and its bytes
            // left the budget: built now, both would be counted and a refusal latched for the
            // visit (#8341). The lamps go back to ALC until then.
            state.draining = Some((place, old.retire(queue)));
            *scene_place.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
            return;
        }
    }
    let parts = Some(parts);
    let mut made = match (parts, share.budget.as_ref()) {
        (Some(parts), Some(budget)) => Scene::build(device, queue, &room, parts, promoted, budget, state.s2.count),
        (None, _) => Err("the room was not taken apart for them (the entry's worker said why)".into()),
        (Some(_), None) => Err("no budget to reserve on".into()),
    };
    match &mut made {
        Ok(s) => {
            // The initial build has no housings. This selects their mask on subsequent updates.
            s.half_contact = state.half_contact;
            let (p, c) = (&s.parts, &s.classes);
            let [doors, rigs, physics, items, repositioned] = p.kinds(c);
            let moving: u32 = c.movables.iter().map(|i| RoomParts::count(&p.shapes[*i].runs)).sum();
            let usage = share.budget.as_ref().map_or(0, |b| b.usage().held);
            info!(
                "rt shadows: {}: the effects' structure built: a static copy of {} primitives in {} geometries, {} fixture primitives in {} geometries (skipped by shadow rays), {} small shapes judged as housings (passed by a lamp's rays within 16 units of their box), {} shapes placed on their own ({doors} doors, {rigs} rigs, {physics} moved by physics, {items} items, {repositioned} repositioned since the capture; {moving} primitives), {} instances in {} slots{}; {} slots of movables, {} housings in the static copy's structure; first build {:.2} ms on the CPU in one submit; {:.1} MiB reserved on the bounce light's budget ({:.1} MiB held, {} MiB kept free for it); build times on the GPU: {}",
                at(place),
                RoomParts::count(&c.statics),
                c.statics.len(),
                RoomParts::count(&c.fixtures),
                c.fixtures.len(),
                c.housings.len(),
                c.movables.len(),
                s.instances(),
                s.slots(),
                state.s2.count.map_or(String::new(), |n| format!(" (test aid {}={n})", super::INSTANCES_AID)),
                s.movable_slots(),
                c.housings.len(),
                s.built_ms,
                s.bytes.kept() as f64 / f64::from(1 << 20),
                usage as f64 / f64::from(1 << 20),
                HEADROOM >> 20,
                if s.timed() { "timestamps" } else { "no timestamps inside encoders on this device" },
            );
            *scene_place.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(place);
            if state.s2.doors.is_some() && first {
                let probes = door_probes(p, c);
                let records = c.movables.iter().filter(|i| p.shapes[**i].door).count();
                info!("rt shadows: {}: door check: {} door shapes probed through their captured leaves", at(place), probes.len());
                info!("rt shadows: {}: door check: {} DOOR leaves probed (of {records} shapes of DOOR records placed on their own; {doors} under a door's rig)", at(place), probes.len());
                let n = probes.len();
                state.doors = Some(DoorCheck {
                    place,
                    probes,
                    due: (n > 0).then_some(Phase::Before),
                    copied: None,
                    mapping: None,
                    readback: CheckPipeline::readback(device),
                    before: None,
                    at_open: None,
                    open_frames: 0,
                    still: vec![0; n],
                    last: vec![Some(SAME); n],
                    asked: Vec::new(),
                    opened: None,
                    dispatched: Vec::new(),
                    rested: false,
                    left_now: vec![false; n],
                    done: n == 0,
                });
                if n == 0 {
                    info!("rt shadows: {}: door check: no DOOR leaf that is a plate among the shapes placed on their own: FAIL", at(place));
                }
            }
        }
        Err(why) => warn!("rt shadows: {}: the effects' structure was not made: {why}; the slotted lamps go back to ALC for the visit", at(place)),
    }
    state.scene = Some((place, made));
}

/// Extraction, slice S2: each movable of the effects' structure where its entity is now (`at`); the
/// door check's leaves taken where they are when the aid opens the doors (`opened`), then watched
/// until those that left their opening held still for [`REST_FRAMES`] frames (or [`OPEN_FRAMES`]
/// passed).
fn follow_scene(state: &mut RtState, at: impl Fn(Entity) -> Option<bevy::math::Affine3A>, opened: Option<Vec<u32>>) {
    let Some((place, Ok(scene))) = state.scene.as_mut() else { return };
    scene.follow(at);
    // Sampled while the after phase waits for its dispatch too (rest is looked at again there).
    let Some(check) = state.doors.as_mut().filter(|c| c.place == *place && !c.done && c.before.is_some() && c.copied.is_none() && c.mapping.is_none()) else { return };
    let now: Vec<Option<[f32; 12]>> = check.probes.iter().map(|(i, _)| now_of(scene, *i)).collect();
    if check.at_open.is_none() {
        if opened.is_some() {
            check.at_open = Some(now.clone());
            check.opened = opened;
        }
        return;
    }
    check.open_frames += 1;
    let at_open = check.at_open.clone().unwrap_or_default();
    let (mut left_any, mut all_still) = (false, true);
    for (k, (_, p)) in check.probes.iter().enumerate() {
        let same = match (now[k], check.last[k]) {
            (Some(a), Some(b)) => !moved(&a, &b),
            (None, None) => true,
            _ => false,
        };
        check.still[k] = if same { check.still[k] + 1 } else { 0 };
        check.last[k] = now[k];
        check.left_now[k] = left_opening(p, at_open[k], now[k]);
        if check.left_now[k] {
            left_any = true;
            all_still &= check.still[k] >= REST_FRAMES;
        }
    }
    if check.due.is_some() {
        return;
    }
    if left_any && all_still {
        check.rested = true;
        check.due = Some(Phase::After);
    } else if check.open_frames >= OPEN_FRAMES {
        check.due = Some(Phase::After);
    }
}

/// The rays of a door check's phase against `scene`, each with whether it is to meet nothing: before,
/// each leaf as captured (to meet its own); after, each leaf's old opening (to meet nothing) and the
/// leaf where it is now (to meet its own); with the leaves' transforms the rays were made from.
/// A check's rays (each the ray and the instance it is to meet, and whether it is to meet nothing),
/// and the leaves' transforms they were made from.
type CheckRays = (Vec<((Probe, u32), bool)>, Vec<Option<[f32; 12]>>);

fn check_rays(check: &DoorCheck, scene: &Scene, phase: Phase) -> CheckRays {
    let custom = |i: usize| scene.slot_of(i).map_or(u32::MAX, |m| scene.layout().movables[m]);
    let mut out = Vec::new();
    let mut poses = Vec::new();
    for (i, p) in &check.probes {
        let now = now_of(scene, *i);
        poses.push(now);
        match phase {
            Phase::Before => out.push(((*p, custom(*i)), false)),
            Phase::After => {
                out.push(((*p, u32::MAX), true));
                let there = now.map_or(*p, |t| moved_probe(p, &t));
                out.push(((there, custom(*i)), false));
            }
        }
    }
    (out, poses)
}

/// Whether a movable is away from where it was captured (or gone).
pub(super) fn away(now: Option<[f32; 12]>) -> bool {
    now.is_none_or(|t| moved(&t, &SAME))
}

/// Cleanup, slice S2: the door check's answer mapped once copied, read once mapped (never waited
/// for); its verdict said once.
fn read_check(check: &mut DoorCheck, scene: Option<&Scene>) {
    if let Some(phase) = check.copied.take() {
        let flag = Arc::new(Mutex::new(None));
        let set = flag.clone();
        check.readback.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
        check.mapping = Some((phase, flag));
        return;
    }
    let Some((phase, flag)) = check.mapping.as_ref() else { return };
    let Some(ok) = *flag.lock().unwrap_or_else(PoisonError::into_inner) else { return };
    let phase = *phase;
    check.mapping = None;
    if !ok {
        check.done = true;
        return warn!("rt shadows: {}: door check: its answer was not mapped: FAIL", at(check.place));
    }
    let answer = check.readback.get_mapped_range(..).ok().map(|b| met(&b, check.asked.len()));
    check.readback.unmap();
    let Some(answer) = answer else { return };
    // The leaves where the rays were made from (at the dispatch), not where they are at the answer.
    let now: Vec<Option<[f32; 12]>> = if check.dispatched.len() == check.probes.len() { check.dispatched.clone() } else { check.probes.iter().map(|(i, _)| scene.and_then(|s| now_of(s, *i))).collect() };
    match phase {
        Phase::Before => {
            let own: Vec<bool> = answer.iter().map(|(_, own)| *own).collect();
            // Off their captured place already (before any opening), and by how much at the most.
            let offsets: Vec<f32> = check.probes.iter().zip(&now).filter(|(_, n)| away(**n)).map(|((_, p), n)| n.map_or(f32::INFINITY, |t| rows_affine(&t).transform_point3(p.centre()).distance(p.centre()))).collect();
            let most = offsets.iter().copied().fold(0.0f32, f32::max);
            info!(
                "rt shadows: {}: door check: before: {} of {} rays met their own door's instance, their own leaf (the check's mask {CHECK_MASK:#04x}); {} leaves already off their captured place, by up to {most:.2} units",
                at(check.place),
                own.iter().filter(|o| **o).count(),
                own.len(),
                offsets.len()
            );
            check.before = Some(own);
        }
        Phase::After => {
            check.done = true;
            let at_open = check.at_open.clone().unwrap_or_default();
            // Of the probed leaves, those of a door the aid opened: each must have left its opening.
            let opened_refs = check.opened.clone().unwrap_or_default();
            let opened: Vec<bool> = check.probes.iter().map(|(i, _)| scene.and_then(|s| s.parts.shapes.get(*i)).is_some_and(|sh| opened_refs.contains(&sh.reference))).collect();
            let left: Vec<bool> = check.probes.iter().enumerate().map(|(k, (_, p))| opened[k] && left_opening(p, at_open.get(k).copied().flatten(), now[k])).collect();
            let before = check.before.clone().unwrap_or_default();
            let (n_opened, n, hit_before, clear, met_now) = check_counts(&opened, &left, &before, &answer);
            // Every door the aid opened must be covered by a probed leaf whose rays all held.
            let probe_refs: Vec<u32> = check.probes.iter().map(|(i, _)| scene.and_then(|s| s.parts.shapes.get(*i)).map_or(u32::MAX, |sh| sh.reference)).collect();
            let held: Vec<bool> = (0..check.probes.len()).map(|k| opened[k] && left[k] && before.get(k) == Some(&true) && answer.get(2 * k).is_some_and(|(m, _)| !m) && answer.get(2 * k + 1).is_some_and(|(_, own)| *own)).collect();
            let covered = doors_covered(&opened_refs, &probe_refs, &held);
            let pass = check_verdict(n_opened, n, hit_before, clear, met_now, check.rested) && covered == opened_refs.len();
            let uncovered: Vec<String> = opened_refs.iter().filter(|r| doors_covered(&[**r], &probe_refs, &held) == 0).map(|r| format!("{r:08X}")).collect();
            info!(
                "rt shadows: {}: door check: {n} door shapes moved ({n} DOOR leaves left their opening, of {n_opened} probed of the {} doors opened, {} probed in all); before, {hit_before} of {n_opened} rays met their own leaf; after they came to rest, the old opening clear for {clear} of {n_opened} and the leaf met where it is now for {met_now} of {n_opened}; {covered} of {} opened doors covered{}: {}{}",
                at(check.place),
                opened_refs.len(),
                check.probes.len(),
                opened_refs.len(),
                if check.rested { "" } else { " (the wait for rest ran out: no PASS)" },
                if pass { "PASS" } else { "FAIL" },
                if uncovered.is_empty() { String::new() } else { format!(" (doors opened without a probed leaf that held: {})", uncovered.join(", ")) }
            );
        }
    }
}

/// Of the probes of the doors the aid opened (`opened`): how many; how many left their opening; how
/// many met their own leaf before; of the after phase's pairs of rays (`after`: per probe the old
/// opening's (met, own), then the new place's), how many old openings met nothing and how many leaves
/// were met where they are now (a leaf that did not leave counts in neither).
pub(super) fn check_counts(opened: &[bool], left: &[bool], before: &[bool], after: &[(bool, bool)]) -> (usize, usize, usize, usize, usize) {
    let of = |k: usize, f: &dyn Fn(usize) -> bool| opened[k] && f(k);
    let n_opened = opened.iter().filter(|o| **o).count();
    let n_left = (0..opened.len()).filter(|k| of(*k, &|k| left.get(k) == Some(&true))).count();
    let hit_before = (0..opened.len()).filter(|k| of(*k, &|k| before.get(k) == Some(&true))).count();
    let clear = (0..opened.len()).filter(|k| of(*k, &|k| left.get(k) == Some(&true) && after.get(2 * k).is_some_and(|(met, _)| !met))).count();
    let met_now = (0..opened.len()).filter(|k| of(*k, &|k| left.get(k) == Some(&true) && after.get(2 * k + 1).is_some_and(|(_, own)| *own))).count();
    (n_opened, n_left, hit_before, clear, met_now)
}

/// The pass's counts: a visit's sample copied out after its frames is mapped after the frame's
/// submit, read once mapped (never waited for) and said once, with the visit and the size it was
/// taken in.
fn read_counts(pass: &mut ShadowPass) {
    if let Some(sample) = pass.copy.take() {
        let flag = Arc::new(Mutex::new(None));
        let set = flag.clone();
        pass.readback.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
        pass.mapping = Some((sample, flag));
        return;
    }
    let Some((sample, flag)) = pass.mapping.as_ref() else { return };
    let Some(ok) = *flag.lock().unwrap_or_else(PoisonError::into_inner) else { return };
    let sample = *sample;
    pass.mapping = None;
    if !ok {
        return;
    }
    let words = pass.readback.get_mapped_range(..).ok().map(|b| {
        let w = b.as_chunks::<4>().0;
        (u32::from_le_bytes(w[0]), u32::from_le_bytes(w[1]), u32::from_le_bytes(w[2]), u32::from_le_bytes(w[3]))
    });
    pass.readback.unmap();
    let Some((rays, candidates, housings, contact_rays)) = words else { return };
    if sample.contact_frames > 0 {
        let per_frame = f64::from(contact_rays) / f64::from(sample.contact_frames);
        info!("rtgi contact: {}: effects scene, {per_frame:.0} contact rays a frame over {} active frames ({}x{} half res)", at(sample.visit), sample.contact_frames, sample.size.x, sample.size.y);
    }
    let Some((r, c)) = sample_rates(rays, candidates, sample.direct_frames) else { return };
    let h = f64::from(housings) / f64::from(sample.direct_frames);
    pass.rate = Some((r, c));
    info!(
        "rt shadows: {}: hard: {:.0} rays and {:.0} alpha candidates a frame, {h:.0} housing candidates a frame, over {} frames ({K} slots, {}x{} half res)",
        at(sample.visit),
        r,
        c,
        sample.direct_frames,
        sample.size.x,
        sample.size.y
    );
}

/// Rays and alpha candidates a frame of a sample's summed counts (cleared at its start).
pub(super) fn sample_rates(rays: u32, candidates: u32, frames: u32) -> Option<(f64, f64)> {
    (frames > 0).then(|| (f64::from(rays) / f64::from(frames), f64::from(candidates) / f64::from(frames)))
}


/// The top-left debug line's words of the RT shadows (rtgi_volume/entry.rs `debug_line`).
fn update_debug_words(state: &RtState, mode: Mode, indices: &[u32; K]) {
    if state.arm() != Arm::Hard {
        return;
    }
    let n = indices.iter().filter(|i| **i != NONE).count();
    let rate = state.pass.as_ref().and_then(|p| p.rate).map_or_else(|| "rays not read yet".to_string(), |(r, c)| format!("{:.2} M rays/f, {:.0} k alpha/f", r / 1e6, c / 1e3));
    let words = format!("RT F6: {} | {n}/{K} slots | {rate}", mode.name());
    super::set_debug_words(words);
}

/// Core3d, after the depth prepass and before the main pass, the world view alone: the hard arm's
/// visibility pass where this frame's is settled (prepare's [`FrameIn`]: a bound room, a view, a
/// size, the frame's F6 mode not off), its pipeline for the prepass depth's kind made, its textures
/// of the frame's half size, and the prepass depth holding the drawn rectangle; then, and only then,
/// the frame's size goes into the view's uniform, so the main pass never takes another frame's
/// visibility (without it: fully lit). The visit's sample of its counts taken.
fn rt_shadow_pass(view: ViewQuery<(Entity, Option<&ViewPrepassTextures>)>, mut state: ResMut<RtState>, (device, queue, link): (Res<RenderDevice>, Res<RenderQueue>, Option<Res<crate::rtgi_volume::entry::Link>>), mut ctx: RenderContext) {
    let (entity, prepass) = view.into_inner();
    let state = &mut *state;
    if state.view.is_none_or(|v| v.entity != entity) || (state.frame_mode == Mode::Off && !state.half_visible) {
        return;
    }
    let current = state.current;
    let bound = state.bound.as_ref().map(|b| (b.place, b.tlas.clone(), b.faces.clone(), b.data.clone(), b.texels.clone(), b.room_firsts.clone(), b.no_housings.clone()));
    let room_only = state.s2.room_only;
    let uniform = state.uniform.clone();
    let every = state.s2.every;
    let Some(pass) = state.pass.as_mut() else { return };
    let (Some(frame), Some(targets)) = (pass.frame, pass.targets.as_ref()) else { return };
    if targets.size != frame.half {
        return;
    }
    let Some(depth) = prepass.and_then(|p| p.depth.as_ref()) else { return };
    // The drawn rectangle must lie in the prepass's depth.
    let depth_size = UVec2::new(depth.texture.texture.width(), depth.texture.texture.height());
    if !drawn_fits(frame.origin, frame.main, depth_size) {
        return;
    }
    let m = depth.texture.texture.sample_count() > 1;
    pass.variant = Some(m);
    let wdevice = device.wgpu_device();
    let format = targets.half_contact as usize;
    let slot = &mut pass.pipelines[format][m as usize];
    if slot.is_none() {
        let made = PassPipeline::new(wdevice, m, targets.half_contact);
        if targets.half_contact {
            if let Err(why) = &made {
                warn!("rtgi contact: optional compute pipeline refused: {why}; keeping direct shadows without contact");
                state.half_contact = false;
                pass.targets = None;
                pass.last_dispatch = None;
                return;
            }
        }
        if let Err(why) = &made {
            warn!("rt shadows: the visibility pass's pipeline was not made: {why}; the slotted lamps stay lit, ALC takes them back");
        }
        *slot = Some(made);
    }
    let (Some(Ok(pipeline)), Some((place, room_tlas, faces, data, texels, room_firsts, no_housings)), Some(depth_view), Some(uniform), Some(visit)) = (pass.pipelines[format][m as usize].as_ref(), bound, prepass.and_then(|p| p.depth_only_view()), uniform, current) else { return };
    // Slice S2: the effects' own structure of the bound room's visit where it was made (prepare chose
    // its mask by the same rule), built again first where an instance changed; else the room's own.
    let mut scene = state.scene.as_mut().filter(|(p, _)| *p == place).and_then(|(_, r)| r.as_mut().ok());
    let encoder = ctx.command_encoder();
    if let Some(s) = scene.as_deref_mut() {
        s.rebuild(encoder, every);
    }
    let (tlas, firsts, housings): (&wgpu::Tlas, &wgpu::Buffer, &wgpu::Buffer) = match scene.as_deref() {
        Some(s) => (s.tlas(), &s.firsts, &s.housing_table),
        // The bounce light's structure: the comparison's arm alone (no housing: a 16-byte stand-in of
        // the housing table, never read).
        None if room_only => (&*room_tlas, &room_firsts, &no_housings),
        None => return,
    };
    let entries = [
        wgpu::BindGroupEntry { binding: 0, resource: tlas.as_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: faces.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 2, resource: data.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 3, resource: texels.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 4, resource: pass.params.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(depth_view) },
        wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&targets.visibility_view) },
        wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&targets.distances_view) },
        wgpu::BindGroupEntry { binding: 8, resource: pass.counts.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 9, resource: firsts.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 10, resource: housings.as_entire_binding() },
    ];
    let group = wdevice.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("rt_shadows_pass"), layout: &pipeline.layout, entries: &entries });
    // A visit's sample: the counts cleared where it begins.
    // A frame with contact rays counts only once the entry said the visit's admitted line, so the
    // contact line always follows it: the count's window starts later, what is drawn is the same.
    // The sample is one buffer for the lamp shadows' rays and the contact rays, so with both rows on
    // the lamp shadows' window (the "hard:" line, the debug line's rate) starts after the admitted
    // line too; frames with lamp shadows alone before contact rays begin still count.
    let counting = pass.sample.map(|s| (s.visit, s.size));
    let step = if may_count(frame.contact, || link.as_ref().map(|l| l.admitted()), visit) { next_sample(counting, pass.sampled, visit, frame.half) } else { SampleStep::Drop };
    match step {
        SampleStep::Keep => {}
        SampleStep::Drop => pass.sample = None,
        SampleStep::Start if pass.copy.is_none() && pass.mapping.is_none() => {
            encoder.clear_buffer(&pass.counts, 0, None);
            pass.sample = Some(Sample { visit, size: frame.half, frames: 0, direct_frames: 0, contact_frames: 0 });
        }
        // A read still out: none begun now (and none partial counted under it).
        SampleStep::Start => pass.sample = None,
    }
    {
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rt_shadows_visibility"), timestamp_writes: None });
        cpass.set_pipeline(&pipeline.pipeline);
        cpass.set_bind_group(0, &group, &[]);
        cpass.dispatch_workgroups(frame.half.x.div_ceil(8), frame.half.y.div_ceil(8), 1);
    }
    // This frame's size and origin into the view's uniform: the main pass may take the visibility.
    let size_words = [frame.half.x, frame.half.y, frame.origin.x, frame.origin.y];
    queue.write_buffer(&uniform, 32, &bytes_of(&size_words.map(f32::from_bits)));
    if state.frame_mode != Mode::Off {
        pass.last_dispatch = Some((visit, pass.frames));
        pass.dispatches += 1;
        if !pass.resumed {
            pass.resumed = true;
            info!("rt shadows: the visibility pass dispatched again after F6 resumed it");
        }
    }
    if let Some(sample) = pass.sample.as_mut() {
        sample.frames += 1;
        sample.direct_frames += u32::from(state.frame_mode != Mode::Off);
        sample.contact_frames += u32::from(frame.contact);
        if sample.frames >= SAMPLE_FRAMES {
            encoder.copy_buffer_to_buffer(&pass.counts, 0, &pass.readback, 0, super::pass::COUNTS_BYTES);
            pass.copy = Some(*sample);
            pass.sampled = Some((sample.visit, sample.size));
            pass.sample = None;
        }
    }
    let Some(s) = scene else { return };
    // The door check (a test aid's), after this frame's build, against what the pass traced.
    if let Some(check) = state.doors.as_mut().filter(|c| c.place == place && c.due.is_some() && c.copied.is_none() && c.mapping.is_none()) {
        let made = state.check_pipeline.get_or_insert_with(|| {
            let made = CheckPipeline::new(wdevice);
            if let Err(why) = &made {
                warn!("rt shadows: the door check's pipeline was not made: {why}");
            }
            made
        });
        // Rest looked at again at the dispatch: a leaf that moved since waits for rest anew.
        let still = check.left_now.iter().zip(&check.still).all(|(left, still)| !left || *still >= REST_FRAMES);
        if check.due == Some(Phase::After) && check.rested && !still {
            check.due = None;
            check.rested = false;
        }
        if let (Ok(p), Some(phase)) = (made, check.due) {
            let (rays, poses) = check_rays(check, s, phase);
            let words = check_words(&rays.iter().map(|(r, _)| *r).collect::<Vec<_>>(), CHECK_MASK);
            p.record(wdevice, encoder, s.tlas(), &words, &check.readback);
            check.asked = rays.iter().map(|(_, none)| *none).collect();
            check.dispatched = poses;
            check.copied = check.due.take();
        }
    }
    // The visit's line of the structure, once, after its frames.
    s.frames += 1;
    if s.frames == SCENE_FRAMES && !s.said {
        s.said = true;
        let r = s.rebuilds;
        let mean = r.mean().map_or_else(|| "none".to_string(), |m| format!("{m:.3} ms mean, {:.3} ms most", r.most_ms));
        let gpu = match (s.timed(), r.gpu_mean()) {
            (false, _) => "no GPU timestamps inside encoders".to_string(),
            (true, None) => "none timed on the GPU yet".to_string(),
            (true, Some(m)) => format!("{m:.4} ms mean on the GPU over {} timed builds, diagnostic", r.gpu_count),
        };
        info!(
            "rt shadows: {}: the effects' structure over {} frames of the pass: {} instance changes of movables, built again {} times ({mean} on the CPU to record; {} instances in {} slots){}",
            at(place),
            s.frames,
            s.changes,
            r.count,
            s.instances(),
            s.slots(),
            if every { "; test aid: built again every frame" } else { "" }
        );
        info!(
            "rt shadows: {}: the effects' structure's builds over {} frames: the CPU's time with the instance writes; {gpu}; {} slots of movables, {} movables a housing of a slotted lamp now, {} housings in the static copy's structure",
            at(place),
            s.frames,
            s.movable_slots(),
            s.housing_movables(),
            s.classes.housings.len()
        );
    }
}

/// The lamp slots the main pass is given: the frame's while the pass is available to them, else none
/// (ALC has them back, and their ambient occlusion is not held off as if RT-shadowed).
pub(super) fn slots_shown(indices: [u32; K], available: bool) -> [u32; K] {
    if available { indices } else { [NONE; K] }
}

/// Whether the pass is available to the slotted lamps (ALC leaves them): F6 not off, its pipeline
/// for the depth in use not failed, and a dispatch of this very visit within the last [`MISSES`]
/// frames of prepare (aged here, so a node that stops running ages out too, and the last room's
/// dispatches never stand for the new room's).
pub(super) fn available(mode: Mode, last: Option<(Place, u64)>, current: Option<Place>, frame: u64, failed: bool) -> bool {
    mode != Mode::Off && !failed && last.is_some_and(|(v, f)| Some(v) == current && frame.saturating_sub(f) < u64::from(MISSES))
}

/// What a dispatch does with the visit's sample of the counts ([`next_sample`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SampleStep {
    /// Count on (the same visit and size), or nothing to count (sampled already, none counting).
    Keep,
    /// Begin one: the counts cleared.
    Start,
    /// A partial one of another visit or size dropped (never reported under this one), none begun.
    Drop,
}

/// A dispatch of `visit` at `size` against the sample counting (`counting`) and the one last taken:
/// another visit or size drops the partial sample; one not yet taken begins.
pub(super) fn next_sample(counting: Option<(Place, UVec2)>, sampled: Option<(Place, UVec2)>, visit: Place, size: UVec2) -> SampleStep {
    match counting {
        Some(c) if c == (visit, size) => SampleStep::Keep,
        _ if sampled == Some((visit, size)) => if counting.is_some() { SampleStep::Drop } else { SampleStep::Keep },
        _ => SampleStep::Start,
    }
}

/// Whether a dispatch may count toward `visit`'s sample: one with contact rays only once the entry
/// has said the visit's admitted line (`admitted`: the visit it last said it for, rtgi_volume/entry.rs
/// `conclude`; `None` without the entry), so that the contact line is always logged after it; one
/// without contact rays always, and without asking `admitted` (no lock taken). A partial sample is
/// dropped where it may not ([`SampleStep::Drop`]).
pub(super) fn may_count(contact: bool, admitted: impl FnOnce() -> Option<Option<Place>>, visit: Place) -> bool {
    !contact || admitted().is_none_or(|a| a == Some(visit))
}

/// Whether the main pass's drawn rectangle (its viewport's origin and size) lies in a depth texture
/// of `depth` pixels.
pub(super) fn drawn_fits(origin: UVec2, main: UVec2, depth: UVec2) -> bool {
    main.x > 0 && main.y > 0 && (origin + main).cmple(depth).all()
}

/// The lamp loop's hook in `pbr_functions` (`NVF_LIGHTS_RT_SHADOWS`), as lights.rs turned it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookState {
    Pending,
    Installed,
    Failed,
}

static HOOK_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub(crate) fn set_hook_state(state: HookState) {
    HOOK_STATE.store(state as u8, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn hook_state() -> HookState {
    match HOOK_STATE.load(std::sync::atomic::Ordering::Relaxed) {
        0 => HookState::Pending,
        1 => HookState::Installed,
        _ => HookState::Failed,
    }
}
