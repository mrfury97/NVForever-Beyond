//! The window's render world [design] (#3009 exterior S4, rtgi-volume.md "The exterior window:
//! driver"): the device's answer and the window's kernel, once; the points the main world hands on
//! taken on as soon as the texture they were laid out for is bound (5b's extraction, gpu.rs), the
//! overlap of the last window's texture copied into a new one first, in the same encoder; and each
//! frame, before the cameras, a fixed budget of points solved into the bound texture, in the order
//! schedule.rs keeps. Every ~5 s one line of what was done, with what the kernel said of the points
//! solved (read back without waiting) and the GPU's milliseconds a frame (its timestamps), and one
//! of the light it solved in. The exterior's light, as the main world hands it on (link.rs
//! `SkyLight` and `LampLight`), is put into the kernel between frames: the current sky over the
//! latest fixture grid for the installed scene [design].

use super::link::{gate, Install, LampLight, Link, SceneGpu, SkyLight};
use super::schedule::{self, overlap, slab_copies, Schedule};
use super::Aids;
use crate::rtgi_volume::{driver_rule, hook_state, window_device, DriverRule, HookState, Place, RtgiGpu, KNOWN_CRASH_WHY};
use bevy::core_pipeline::schedule::camera_driver;
use bevy::pbr::MeshPipelineViewLayouts;
use bevy::prelude::*;
use bevy::render::render_resource::{Texture, TextureId};
use bevy::render::renderer::{RenderAdapter, RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::{Render, RenderSystems};
use nvf_rtgi_live::{scoped, Budget, Config, Kernel, Live, PackedLight, Relight, Reservation, Target};
use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// [design] Seconds between two lines of what was solved.
const LINE: Duration = Duration::from_secs(5);
/// Frames before points refused (the budget, a device error) are tried again.
const RETRY_FRAMES: u32 = 60;
/// Frames before refused points are tried again where the last points' buffers were let go in the
/// same frame (#8341) [hypothesis: the queue is past them within a few frames].
const DRAIN_FRAMES: u32 = 3;
/// [design] Seconds between two lines of the same refusal.
const SAY_AGAIN: Duration = Duration::from_secs(10);
/// Delay a refused light before trying it or a newer one again.
const LIGHT_RETRY: Duration = Duration::from_millis(500);

pub(super) fn add(render_app: &mut bevy::app::SubApp, link: Link, aids: Aids) {
    render_app
        .insert_resource(link)
        .insert_resource(aids)
        .init_resource::<WindowGpu>()
        .add_systems(Render, answer.in_set(RenderSystems::Cleanup))
        .add_systems(RenderGraph, run.in_set(RenderGraphSystems::Begin).before(camera_driver));
}

/// The device's handles, as the answer needs them.
#[derive(bevy::ecs::system::SystemParam)]
struct Device<'w> {
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    adapter: Option<Res<'w, RenderAdapter>>,
    layouts: Option<Res<'w, MeshPipelineViewLayouts>>,
    /// Its driver cache, kept on disk (pipeline_disk_cache.rs), for the kernel too.
    pipelines: Option<Res<'w, bevy::render::render_resource::PipelineCache>>,
}

/// Once a frame: the device's answer once the lighting hook is known (a hook that failed refuses
/// it), and the window's kernel on a thread of its own; and the visit 5b's extraction ended.
fn answer(link: Res<Link>, gpu: Device, state: Option<Res<RtgiGpu>>) {
    let mut s = link.lock();
    s.ended = state.as_deref().and_then(RtgiGpu::ended_visit);
    if s.capability.is_some() || hook_state() == HookState::Pending {
        return;
    }
    let (Some(device), Some(queue), Some(adapter), Some(layouts)) = (&gpu.device, &gpu.queue, &gpu.adapter, &gpu.layouts) else { return };
    let hook_failed = hook_state() == HookState::Failed;
    // The known-crash rule (#8069, rtgi_volume/admit.rs `driver_rule`), as the entry's stage one
    // asks it, after the ray queries (the device's features, nothing made): both rows refused alike.
    let rule = driver_rule(&adapter.get_info());
    let rays = crate::rt_settings::has_ray_queries(device.wgpu_device());
    let known_crash = !hook_failed && rays && rule == DriverRule::KnownCrash;
    let answer = if hook_failed {
        Err("the lighting hook is not installed".to_string())
    } else if known_crash {
        Err(KNOWN_CRASH_WHY.to_string())
    } else {
        window_device(device, adapter, layouts)
    };
    if let Some(line) = rule.admitted_anyway().filter(|_| answer.is_ok()) {
        info!("rtgi window: the device: {line}");
    }
    // For the settings page (rt_settings.rs): the device's answer (the known-crash rule's as its
    // own); a hook that failed is none.
    if !hook_failed {
        let page = if known_crash { crate::rt_settings::Answer::KnownCrash } else { crate::rt_settings::Answer::of_result(&answer, rays) };
        crate::rt_settings::heard(crate::rt_settings::Feature::Outdoors, page);
    }
    match &answer {
        Ok(()) => {
            info!("rtgi window: the device: admitted (ray queries, the kernels' limits, the lighting hook, the fullest view's layout, stores to the volume's format)");
            s.gpu = Some(super::link::Gpu { device: device.wgpu_device().clone(), queue: wgpu::Queue::clone(queue) });
            if !s.kernel_asked {
                s.kernel_asked = true;
                let cache = gpu.pipelines.as_deref().and_then(bevy::render::render_resource::PipelineCache::wgpu_pipeline_cache).cloned();
                if let Err(why) = make_kernel(link.clone(), device.wgpu_device().clone(), cache) {
                    s.kernel = Some(Err(why));
                }
            }
        }
        Err(why) => info!("rtgi window: the device: refused, {why}; the stock light outdoors, nothing taken"),
    }
    s.capability = Some(answer);
}

/// The window's kernel (`Target::Texture`) on a thread of its own, under the gate as Bevy's
/// pipelines are made; in no list of pipelines, but through the renderer's driver cache where it
/// has one (as the entry's kernels, rtgi_volume/entry/device.rs).
fn make_kernel(link: Link, device: wgpu::Device, cache: Option<wgpu::PipelineCache>) -> Result<(), String> {
    std::thread::Builder::new()
        .name("rtgi window kernel".into())
        .spawn(move || {
            let start = Instant::now();
            let kernel = {
                let _gate = super::link::gate();
                Kernel::cached(&device, Target::Texture, cache.as_ref()).map(Arc::new)
            };
            info!("rtgi window: the kernel: {:.1} ms on a thread of its own ({})", start.elapsed().as_secs_f64() * 1e3, kernel.as_ref().map_or_else(String::as_str, |_| "made"));
            if kernel.is_ok() {
                crate::pipeline_disk_cache::outside_pipelines_made();
            }
            link.lock().kernel = Some(kernel);
        })
        .map(|_| ())
        .map_err(|e| format!("no thread: {e}"))
}

/// What the render world does with the points handed on, by what is bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decide {
    /// Their texture is bound (made for live writes) and the kernel is there: taken on now.
    Take,
    /// Of another visit, an older scene than the one built, or a texture older than the one bound.
    Drop,
    /// Their texture is not bound yet, or the kernel not made.
    Wait,
}

/// [`Decide`] for points of `revision` of `place` from scene `gen`: the visit driven `visit`, scenes
/// let go below `retire_below`, what is bound (its visit, revision, whether solved, whether made
/// for live writes) and whether the kernel is there.
pub(super) fn decide((place, revision, gen): (Place, u64, u64), visit: Place, retire_below: u64, bound: Option<((Place, u64, bool), bool)>, kernel: bool) -> Decide {
    if place != visit || gen < retire_below {
        return Decide::Drop;
    }
    match bound.filter(|((p, ..), _)| *p == place) {
        Some(((_, r, solved), live)) if r == revision && solved && live => {
            if kernel {
                Decide::Take
            } else {
                Decide::Wait
            }
        }
        Some(((_, r, _), _)) if r > revision => Decide::Drop,
        _ => Decide::Wait,
    }
}

/// The points taken on: their kernel's buffers, the scene they trace, and the texture they write.
struct Current {
    live: Live,
    revision: u64,
    texture: TextureId,
    buffers: Option<Reservation>,
    scene: SceneGpu,
    queue: wgpu::Queue,
    /// The light's own buffers where it was rebound (their allowance).
    light_buffers: Option<Reservation>,
}

impl Drop for Current {
    fn drop(&mut self) {
        let held = (self.buffers.take(), self.light_buffers.take());
        self.queue.on_submitted_work_done(move || drop(held));
    }
}

/// The light actually installed, also retained while a same-scene recentre rebuilds point buffers.
#[derive(Clone)]
struct WindowLight {
    lamps: Arc<LampLight>,
    sky: Option<SkyLight>,
}

impl WindowLight {
    fn next(&self, lamps: Option<&Arc<LampLight>>, sky: Option<SkyLight>) -> Option<Self> {
        let lamps = lamps.filter(|l| l.gen == self.lamps.gen && l.revision > self.lamps.revision);
        if lamps.is_none() && sky.as_ref().map_or(0, |s| s.number) == self.sky_number() {
            return None;
        }
        Some(WindowLight { lamps: lamps.unwrap_or(&self.lamps).clone(), sky })
    }

    fn packed(&self) -> Result<Cow<'_, PackedLight>, String> {
        match &self.sky {
            Some(sky) => self.lamps.packed.relit(sky.ambient, &sky.directionals).map(Cow::Owned),
            None => Ok(Cow::Borrowed(&self.lamps.packed)),
        }
    }

    fn sky_number(&self) -> u64 {
        self.sky.as_ref().map_or(0, |s| s.number)
    }
}

/// Write the light between frames, or rebind it after admitting new buffers. Old buffers stay
/// charged while the GPU uses them. Errors leave the installed light in place.
fn relight(c: &mut Current, wanted: &WindowLight, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget) -> Result<(), String> {
    let light = wanted.packed()?;
    let write = budget.reserve("window light write", light.bytes()).map_err(|e| e.to_string())?;
    match c.live.update_light(queue, &light) {
        Relight::Written => queue.on_submitted_work_done(move || drop(write)),
        Relight::Rebind { bytes, .. } => {
            drop(write);
            let held = budget.reserve("window light", bytes).map_err(|e| e.to_string())?;
            let upload = budget.reserve("window light upload", bytes).map_err(|e| e.to_string())?;
            let _gate = gate();
            if let Err(why) = c.live.rebind(device, &light) {
                queue.on_submitted_work_done(move || drop((held, upload)));
                return Err(why);
            }
            let old = c.light_buffers.replace(held);
            queue.on_submitted_work_done(move || drop((upload, old)));
        }
    }
    Ok(())
}

fn lamp_line(before: &LampLight, after: &LampLight) {
    info!(
        "rtgi window: scene {}: lamp revision {} applied ({} -> {} lamps, display sum {:.4} -> {:.4})",
        after.gen,
        after.revision,
        before.packed.lamps(),
        after.packed.lamps(),
        before.display_sum,
        after.display_sum,
    );
}

/// The texture last written, its visit, revision and window: what a new one keeps of it.
struct Written {
    place: Place,
    low: schedule::Place,
    raw: Texture,
}

/// What was done since the last line.
struct Tally {
    since: Instant,
    points: u64,
    frames: u32,
    gpu_ms: f64,
    timed: u32,
    /// The exterior's light put into the kernel.
    relit: u32,
}

impl Tally {
    fn new() -> Tally {
        Tally { since: Instant::now(), points: 0, frames: 0, gpu_ms: 0.0, timed: 0, relit: 0 }
    }
}

#[derive(Resource, Default)]
struct WindowGpu {
    visit: Option<Place>,
    current: Option<Current>,
    light: Option<WindowLight>,
    light_retry: Option<Instant>,
    missing_light_gen: Option<u64>,
    written: Option<Written>,
    schedule: Option<Schedule>,
    schedule_gen: u64,
    /// Points refused, tried again after so many frames.
    retry: Option<(Install, u32)>,
    stamps: Option<Option<Stamps>>,
    reading: Option<Reading>,
    tally: Option<Tally>,
    said: Option<Instant>,
}

impl WindowGpu {
    /// Everything let go (another visit, or none).
    fn reset(&mut self) {
        (self.current, self.written, self.schedule, self.retry, self.reading, self.tally) = (None, None, None, None, None, None);
        (self.light, self.light_retry) = (None, None);
    }

    /// The points taken on let go, and a reading of theirs with them (its counts and its readback's
    /// bytes are theirs, not the next scene's, #8341).
    fn let_go_current(&mut self) {
        (self.current, self.reading) = (None, None);
    }

}

/// A refusal's line, at most every [`SAY_AGAIN`] (`said`: when the last was).
fn say(said: &mut Option<Instant>, line: String) {
    if said.is_none_or(|t| t.elapsed() >= SAY_AGAIN) {
        warn!("{line}");
        *said = Some(Instant::now());
    }
}

/// Once a frame, before the cameras: the points handed on taken on where their texture is bound,
/// then a frame's batches of them.
#[allow(clippy::too_many_arguments)]
fn run(mut gpu: ResMut<WindowGpu>, link: Res<Link>, aids: Res<Aids>, state: Option<Res<RtgiGpu>>, (device, queue): (Res<RenderDevice>, Res<RenderQueue>), mut ctx: RenderContext) {
    let g = &mut *gpu;
    let (device, queue) = (device.wgpu_device(), &**queue);
    let (visit, retire_below, eye, kernel, sky, lamps) = {
        let s = link.lock();
        (s.visit, s.retire_below, s.eye, s.kernel.as_ref().and_then(|k| k.as_ref().ok()).cloned(), s.sky.clone(), s.lamps.clone())
    };
    if g.visit != visit {
        if let Some(p) = g.visit.filter(|_| g.current.is_some() || g.written.is_some()) {
            info!("rtgi window: {:08X} visit {}: let go in the render world", p.cell, p.travels);
        }
        g.reset();
        g.visit = visit;
    }
    let Some(place) = visit else {
        let left = link.lock().install.take();
        drop(left);
        return;
    };
    // A new scene is being built: solving pauses, the texture keeps its values.
    if g.current.as_ref().is_some_and(|c| c.scene.gen < retire_below) {
        g.let_go_current();
    }
    if g.light.as_ref().is_some_and(|l| l.lamps.gen < retire_below) {
        (g.light, g.light_retry) = (None, None);
    }
    let held = state.as_deref().and_then(RtgiGpu::bound).filter(|h| h.of().0 == place);
    let bound = held.map(|h| (h.of(), h.live()));
    // The points handed on: newer ones in the link replace any refused ones. One lock for the
    // decision and the take (#8341): the main world may hand on a newer install between two.
    let (shared, taken) = take_shared(&mut link.lock().install, |i| decide((i.place, i.revision, i.scene.gen), place, retire_below, bound, kernel.is_some()));
    let install = match shared {
        Some(Decide::Take) => {
            g.retry = None;
            taken
        }
        Some(Decide::Drop) => {
            drop(taken);
            None
        }
        Some(Decide::Wait) => None,
        None => match g.retry.take() {
            Some((i, 0)) => match decide((i.place, i.revision, i.scene.gen), place, retire_below, bound, kernel.is_some()) {
                Decide::Take => Some(i),
                Decide::Wait => {
                    g.retry = Some((i, 0));
                    None
                }
                Decide::Drop => None,
            },
            Some((i, n)) => {
                g.retry = Some((i, n - 1));
                None
            }
            None => None,
        },
    };
    let budget = crate::rtgi_volume::shared_budget();
    if let (Some(i), Some(h), Some(kernel)) = (install, held, kernel.clone()) {
        take_on(g, i, h, kernel, sky.as_ref(), device, queue, &budget, &aids, &mut ctx);
    }
    // The points solved, a frame's batches into the bound texture.
    let Some(c) = g.current.as_mut() else { return };
    if held.map(|h| h.raw().id()) != Some(c.texture) {
        // Unbound, or another texture bound than the one the points were laid out for.
        g.let_go_current();
        return;
    }
    // Combine the newest sky with a packed fixture revision for this scene. A refusal never
    // overwrites the last good state. Sky updates can still use that state's lamps.
    let Some(active) = g.light.as_mut().filter(|light| light.lamps.gen == c.scene.gen) else {
        if g.missing_light_gen != Some(c.scene.gen) {
            warn!("rtgi window: scene {} has no matching light; skipping its solve", c.scene.gen);
            g.missing_light_gen = Some(c.scene.gen);
        }
        return;
    };
    let light_ready = g.light_retry.is_none_or(|at| Instant::now() >= at);
    if let Some(next) = light_ready.then(|| active.next(lamps.as_ref(), sky)).flatten() {
        let lamps_changed = next.lamps.revision != active.lamps.revision;
        let sky_changed = next.sky_number() != active.sky_number();
        match relight(c, &next, device, queue, &budget) {
            Ok(()) => {
                if lamps_changed {
                    lamp_line(&active.lamps, &next.lamps);
                }
                *active = next;
                g.light_retry = None;
                g.tally.get_or_insert_with(Tally::new).relit += 1;
            }
            Err(why) => {
                g.light_retry = Some(Instant::now() + LIGHT_RETRY);
                say(&mut g.said, format!("rtgi window: the exterior's light not put into the kernel ({why}); it keeps the last"));
                if lamps_changed && sky_changed {
                    let sky_only = WindowLight { lamps: active.lamps.clone(), sky: next.sky };
                    if relight(c, &sky_only, device, queue, &budget).is_ok() {
                        *active = sky_only;
                        g.tally.get_or_insert_with(Tally::new).relit += 1;
                    }
                }
            }
        }
    }
    let Some(schedule) = g.schedule.as_mut() else { return };
    let emission = {
        let mut shared = link.lock();
        shared.emission.take_if(|(gen, _)| *gen == c.scene.gen)
    };
    if let Some((gen, rows)) = emission {
        match budget.reserve("window source upload", size_of_val(rows.as_ref()) as u64) {
            Ok(upload) => match c.scene.room().write_window_emission(queue, &rows) {
                Ok(()) => {
                    queue.on_submitted_work_done(move || drop(upload));
                    schedule.stale_all();
                    info!("rtgi window: scene {gen}: translucent source emission applied; relighting the window");
                }
                Err(why) => say(&mut g.said, format!("rtgi window: scene {gen}: source upload refused ({why})")),
            },
            Err(why) => {
                let mut shared = link.lock();
                if shared.retire_below <= gen { shared.emission.get_or_insert((gen, rows)); }
                say(&mut g.said, format!("rtgi window: scene {gen}: source upload deferred ({why})"));
            }
        }
    }
    let spacing = aids.shape.spacing;
    let at = schedule::anchor(schedule.low, schedule.dims, (aids.shape.below / spacing).round() as i32);
    let eye = eye.map_or(Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32), |e| e / spacing);
    let per = c.live.batch_points();
    let batches = prepare_batches(schedule, eye, per, aids.points.div_ceil(per), &budget, &mut g.said, |order, write| {
        c.live.set_order(queue, order)?;
        queue.on_submitted_work_done(move || drop(write));
        Ok(())
    });
    let (count, len) = (batches.end - batches.start, schedule.len() as u32);
    let points: u32 = batches.clone().map(|b| per.min(len.saturating_sub(b * per))).sum();
    let mut stamps = g.stamps.get_or_insert_with(|| Stamps::new(device, queue)).as_mut();
    let ms = stamps.as_mut().and_then(|s| s.poll());
    let encoder = ctx.command_encoder();
    let stamps = stamps.filter(|s| s.free());
    for (i, b) in batches.enumerate() {
        c.live.encode(encoder, b, stamps.as_ref().and_then(|s| s.writes(i as u32, count)));
    }
    if let Some(s) = stamps.filter(|_| count > 0) {
        s.resolve(encoder);
    }
    let tally = g.tally.get_or_insert_with(Tally::new);
    tally.points += u64::from(points);
    tally.frames += 1;
    if let Some(ms) = ms {
        tally.gpu_ms += f64::from(ms);
        tally.timed += 1;
    }
    // The line: the kernel's words read back once a line is due, said when they are in. A reading
    // made in an earlier frame is stepped first (its map is asked for only after the frame that
    // encoded its copy was submitted), then a new one is made where none is out.
    let lit = (active.sky.as_ref(), active.lamps.packed.lamps());
    if let Some(answer) = g.reading.as_mut().and_then(Reading::step) {
        g.reading = None;
        line(g.tally.take(), g.schedule.as_ref(), Some(answer), place, c.revision, lit);
    }
    let due = g.tally.as_ref().is_some_and(|t| t.since.elapsed() >= LINE);
    if g.reading.is_none() && due {
        let schedule = g.schedule.as_ref().expect("there is one");
        g.reading = Reading::copy(&c.live, schedule, device, encoder, &budget);
        if g.reading.is_none() {
            line(g.tally.take(), g.schedule.as_ref(), None, place, c.revision, lit);
        }
    }
}

/// The points handed on, their texture bound: the last texture's overlap copied into it first (in
/// this frame's encoder, before any batch writes it), the schedule carried over, then the kernel's
/// buffers made (admitted first).
#[allow(clippy::too_many_arguments)]
fn take_on(g: &mut WindowGpu, i: Install, held: &crate::rtgi_volume::Held, kernel: Arc<Kernel>, sky: Option<&SkyLight>, device: &wgpu::Device, queue: &wgpu::Queue, budget: &Budget, aids: &Aids, ctx: &mut RenderContext) {
    let start = Instant::now();
    let dims = aids.shape.points;
    let raw = held.raw();
    // The last points' buffers let go before these are admitted (their reading with them: its
    // counts are the last scene's, #8341). Their bytes leave the budget once the queue is past
    // them, so a refusal now may only be those: tried again after a few frames, not a full wait.
    let draining = g.current.is_some();
    g.let_go_current();
    let config = Config { points: aids.points, emission_gain: aids.emission_gain, window: true, ..Config::default() };
    let groups = device.limits().max_compute_workgroups_per_dimension;
    let mut installed = g.light.as_ref().filter(|l| l.lamps.gen == i.scene.gen).cloned().unwrap_or_else(|| WindowLight { lamps: i.scene.light.clone(), sky: sky.cloned() });
    let (light, light_refused) = match installed.packed() {
        Ok(light) => (light, false),
        Err(why) => {
            say(&mut g.said, format!("rtgi window: the exterior's light not put into the kernel ({why}); the scene's as taken"));
            g.light_retry = Some(Instant::now() + LIGHT_RETRY);
            (Cow::Borrowed(&installed.lamps.packed), true)
        }
    };
    let [bytes, staged] = Live::estimate(i.scene.room(), &i.points, &light, &config, groups, Target::Texture);
    let admitted = budget.reserve("window buffers", bytes).and_then(|b| budget.reserve("window upload", staged).map(|u| (b, u)));
    let (buffers, upload) = match admitted {
        Ok(both) => both,
        Err(why) => {
            let frames = retry_frames(draining);
            say(&mut g.said, format!("rtgi window: {:08X} visit {}: the points' buffers refused ({why}); tried again in {frames} frames", i.place.cell, i.place.travels));
            g.retry = Some((i, frames));
            return;
        }
    };
    let view: wgpu::TextureView = (**held.texture()).clone();
    let built = Live::texture(device, kernel, i.scene.room().clone(), &i.points, &light, &config, &view);
    drop(light);
    if light_refused {
        installed.sky = None;
    }
    match built {
        Ok(live) => {
            queue.on_submitted_work_done(move || drop(upload));
            // Only now, with the points admitted and built, the last texture's overlap copied (in
            // this frame's encoder, before any batch writes it) and the schedule and what was
            // written moved on: a refusal leaves them for the retry (#8341).
            carry_over(g, &i, raw, dims, ctx);
            debug!(
                "rtgi window: {:08X} visit {}, revision {}: {} points from {:?} taken on in batches of {}, {} bytes of buffers, in {:.2} ms",
                i.place.cell,
                i.place.travels,
                i.revision,
                live.points(),
                i.low,
                live.batch_points(),
                bytes,
                start.elapsed().as_secs_f64() * 1e3
            );
            g.current = Some(Current { live, revision: i.revision, texture: raw.id(), buffers: Some(buffers), scene: i.scene, queue: queue.clone(), light_buffers: None });
            g.light = Some(installed);
        }
        Err(why) => {
            queue.on_submitted_work_done(move || drop((upload, buffers)));
            say(&mut g.said, format!("rtgi window: {:08X} visit {}: the points refused ({why}); tried again in {RETRY_FRAMES} frames", i.place.cell, i.place.travels));
            g.retry = Some((i, RETRY_FRAMES));
        }
    }
}

/// The last texture's overlap copied into the one bound for `i` (in this frame's encoder, before
/// any batch writes it), the schedule carried over (the states of the places kept; all stale after
/// another scene) and what is written moved on to `raw`.
fn carry_over(g: &mut WindowGpu, i: &Install, raw: &Texture, dims: [u32; 3], ctx: &mut RenderContext) {
    if let Some(w) = g.written.as_ref().filter(|w| w.place == i.place && w.raw.id() != raw.id() && w.raw.size() == raw.size()) {
        if let Some(o) = overlap(w.low, i.low, dims) {
            let encoder = ctx.command_encoder();
            for (from, to, size) in slab_copies(&o, dims, nvf_rtgi::SLABS as u32) {
                encoder.copy_texture_to_texture(at(&w.raw, from), at(raw, to), wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] });
            }
        }
    }
    let same_place = g.written.as_ref().is_some_and(|w| w.place == i.place);
    g.schedule = Some(rebuild_schedule(g.schedule.take(), same_place, i.scene.gen, &mut g.schedule_gen, i.low, dims));
    g.written = Some(Written { place: i.place, low: i.low, raw: raw.clone() });
}

/// Frames before refused points are tried again: a few where the last points' buffers were let go
/// in the same frame (their bytes leave the budget once the queue is past them, so the refusal may
/// be theirs alone), [`RETRY_FRAMES`] otherwise (#8341).
pub(super) fn retry_frames(draining: bool) -> u32 {
    if draining { DRAIN_FRAMES } else { RETRY_FRAMES }
}

/// One lock's work on the install handed on (#8341): `decide` asked of it and, where it says take
/// or drop, the install taken out under the same lock, so that the main world cannot hand on a
/// newer one between the decision and the take.
pub(super) fn take_shared<T>(install: &mut Option<T>, decide: impl FnOnce(&T) -> Decide) -> (Option<Decide>, Option<T>) {
    let d = install.as_ref().map(decide);
    let taken = match d {
        Some(Decide::Take | Decide::Drop) => install.take(),
        _ => None,
    };
    (d, taken)
}

/// Rebuilds the window schedule when a fresh `Live` is taken on, keeping point states for the same
/// visit/scene and forcing the retained order to be uploaded to the new `Live` buffer.
pub(super) fn rebuild_schedule(existing: Option<Schedule>, same_place: bool, scene_gen: u64, schedule_gen: &mut u64, low: schedule::Place, dims: [u32; 3]) -> Schedule {
    let mut schedule = match existing {
        Some(s) if same_place => {
            if s.low == low { s } else { s.moved(low) }
        }
        _ => Schedule::new(low, dims),
    };
    if *schedule_gen != scene_gen && schedule.counts()[2] > 0 {
        schedule.stale_all();
    }
    // A freshly constructed Live initializes its order buffer to identity (`Points::words`).
    schedule.written = false;
    *schedule_gen = scene_gen;
    schedule
}

/// Uploads the schedule order when dirty and returns the batches to encode for this frame.
pub(super) fn prepare_batches(
    schedule: &mut Schedule,
    eye: Vec3,
    per: u32,
    batch_count: u32,
    budget: &Budget,
    said: &mut Option<Instant>,
    upload: impl FnOnce(&[u32], Reservation) -> Result<(), String>,
) -> std::ops::Range<u32> {
    let batches = schedule.due(eye, per, batch_count);
    if !schedule.written {
        let words = 4 * schedule.order.len() as u64;
        match budget.reserve("window order", words) {
            Ok(write) => match upload(&schedule.order, write) {
                Ok(()) => schedule.written = true,
                Err(why) => say(said, format!("rtgi window: the order: {why}")),
            },
            Err(why) => {
                let line = format!("rtgi window: the order not written ({why}); no points solved until it is");
                say(said, line);
            }
        }
    }
    // The batches go to the device, and count as solved, only with their order on it: else the
    // device would solve the last order's points while these were counted.
    if schedule.written {
        schedule.solved(batches.clone(), per);
        batches
    } else {
        batches.start..batches.start
    }
}

/// A texel of a texture, for a copy.
fn at(texture: &wgpu::Texture, [x, y, z]: [u32; 3]) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z }, aspect: wgpu::TextureAspect::All }
}

/// What the kernel said of the points solved by the time of the copy: valid, not held (no number
/// or past a half float), inside.
type Said = Result<[usize; 3], String>;

/// The line of what was solved since the last, and the line of the light it was solved in: the
/// exterior's light the kernel has (`lit`: none where it has the scene's own, as taken) and the
/// scene's lamps.
#[allow(clippy::too_many_arguments)]
fn line(tally: Option<Tally>, schedule: Option<&Schedule>, said: Option<Said>, place: Place, revision: u64, lit: (Option<&SkyLight>, u32)) {
    let (Some(t), Some(s)) = (tally, schedule) else { return };
    let secs = t.since.elapsed().as_secs_f64();
    let sun = match lit.0 {
        Some(sky) if !sky.directionals.is_empty() => sky
            .directionals
            .iter()
            .map(|d| {
                let ([x, y, z], [r, g, b]) = (d.to_source.0, d.display.0);
                format!("towards ({x:.3}, {y:.3}, {z:.3}) display ({r:.3}, {g:.3}, {b:.3})")
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(_) => "no directional".into(),
        None => "the scene's light as taken".into(),
    };
    let ambient = lit.0.map_or_else(String::new, |sky| format!(", ambient ({:.3}, {:.3}, {:.3})", sky.ambient.0[0], sky.ambient.0[1], sky.ambient.0[2]));
    info!("rtgi window: the light solved in: sun {sun}{ambient}; {} lamps; the exterior's light put in {} times in {secs:.1} s", lit.1, t.relit);
    let [never, stale, fresh] = s.counts();
    let words = match said {
        Some(Ok([valid, held, inside])) => format!("{valid} valid, {inside} inside, {held} not held"),
        Some(Err(why)) => format!("validity not read ({why})"),
        None => "validity not read (no room for the copy)".into(),
    };
    let gpu = if t.timed > 0 { format!("GPU {:.3} ms per frame ({} of {} frames timed)", t.gpu_ms / f64::from(t.timed), t.timed, t.frames) } else { format!("GPU ms per frame not timed ({} frames)", t.frames) };
    info!(
        "rtgi window: {} points solved in {secs:.1} s, sweep {:.0} % (pass {}), {words}; never {never}, stale {stale}, fresh {fresh} of {}; {gpu}; {:08X} visit {}, revision {revision}",
        t.points,
        s.sweep() * 100.0,
        s.passes + 1,
        s.len(),
        place.cell,
        place.travels
    );
}

/// The kernel's words of the points (`Live::out`), copied in a frame's encoder and read back without
/// waiting, with the states of the points when they were copied.
struct Reading {
    buffer: wgpu::Buffer,
    solved: Vec<bool>,
    state: Read,
    _held: Reservation,
}

/// Where a reading is. Its buffer is made for it alone and mapped once: the copy into it is encoded
/// in a frame whose submit comes before the map is asked for (wgpu refuses a submit that uses a
/// buffer mapped or with a map pending).
enum Read {
    /// The copy encoded in this frame's encoder, not submitted yet.
    Copied,
    /// The map asked for, after the copy's submit.
    Mapping(Arc<Mutex<Option<bool>>>),
}

impl Reading {
    fn copy(live: &Live, schedule: &Schedule, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, budget: &Budget) -> Option<Reading> {
        let size = live.out().size();
        let held = budget.reserve("window readback", size).ok()?;
        let buffer = scoped(device, "the window's readback", || device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_window_read"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false })).ok()?;
        encoder.copy_buffer_to_buffer(live.out(), 0, &buffer, 0, size);
        let solved = schedule.state.iter().map(|s| *s != schedule::State::Never).collect();
        Some(Reading { buffer, solved, state: Read::Copied, _held: held })
    }

    /// A step on, once a frame from the frame after the copy's (whose submit is done by then): the
    /// map asked for, then the counts once it is in, the buffer unmapped and let go with the reading.
    fn step(&mut self) -> Option<Said> {
        let done = match &self.state {
            Read::Copied => {
                let done = Arc::new(Mutex::new(None));
                let set = done.clone();
                self.buffer.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
                self.state = Read::Mapping(done);
                return None;
            }
            Read::Mapping(done) => done,
        };
        let ok = (*done.lock().unwrap_or_else(PoisonError::into_inner))?;
        if !ok {
            return Some(Err("the map failed".into()));
        }
        let counts = self.buffer.get_mapped_range(..).map(|b| count(&b, &self.solved)).map_err(|e| e.to_string());
        self.buffer.unmap();
        Some(counts)
    }
}

/// Of the kernel's words (one a point, by its number: 0 written, 1 not held, 2 inside), those of
/// the points solved: valid, not held, inside.
pub(super) fn count(bytes: &[u8], solved: &[bool]) -> [usize; 3] {
    let mut c = [0; 3];
    for (w, _) in bytes.as_chunks::<4>().0.iter().zip(solved).filter(|(_, s)| **s) {
        match u32::from_le_bytes(*w) {
            0 => c[0] += 1,
            2 => c[2] += 1,
            _ => c[1] += 1,
        }
    }
    c
}

/// The device's timestamps around a frame's batches, read back without waiting (as entry/live's).
struct Stamps {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Nanoseconds a tick.
    period: f32,
    state: Stamp,
}

enum Stamp {
    Free,
    Copied,
    Mapping(Arc<Mutex<Option<bool>>>),
}

impl Stamps {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Stamps> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        scoped(device, "the window's timestamps", || Stamps {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("rtgi_window_stamps"), ty: wgpu::QueryType::Timestamp, count: 2 }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_window_stamps"), size: 16, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
            read: device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_window_stamps_read"), size: 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false }),
            period: queue.get_timestamp_period(),
            state: Stamp::Free,
        })
        .ok()
    }

    /// A step on: a frame's batches' milliseconds, once they are there.
    fn poll(&mut self) -> Option<f32> {
        match &self.state {
            Stamp::Free => None,
            Stamp::Copied => {
                let done = Arc::new(Mutex::new(None));
                let set = done.clone();
                self.read.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
                self.state = Stamp::Mapping(done);
                None
            }
            Stamp::Mapping(done) => {
                let ok = (*done.lock().unwrap_or_else(PoisonError::into_inner))?;
                let mut ticks = None;
                if ok {
                    ticks = self.read.get_mapped_range(..).ok().map(|b| [0, 8].map(|i| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"))));
                    self.read.unmap();
                }
                self.state = Stamp::Free;
                let [a, b] = ticks?;
                (b > a).then(|| (b - a) as f32 * self.period * 1e-6)
            }
        }
    }

    fn free(&self) -> bool {
        matches!(self.state, Stamp::Free)
    }

    /// Of batch `i` of `n`: the first writes the beginning, the last the end.
    fn writes(&self, i: u32, n: u32) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let (first, last) = (i == 0, i + 1 == n);
        (first || last).then(|| wgpu::ComputePassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: first.then_some(0), end_of_pass_write_index: last.then_some(1) })
    }

    fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, 16);
        self.state = Stamp::Copied;
    }
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
